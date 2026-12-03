//! First-party signatures: what this server signs for someone else to check
//! without asking it (live tickets and the publishes to a live service).
//!
//! Every signature is hybrid: Ed25519 and ML-DSA-87 (FIPS 204, its highest
//! security level), each over the same domain-separated message, and it
//! holds only when both do. It stays unforgeable while either algorithm
//! does: a quantum computer that breaks Ed25519 still faces ML-DSA, and a
//! flaw found in the newer ML-DSA still faces Ed25519. Both come from
//! aws-lc-rs.
//!
//! Keys are never stored: each half is derived from the secrets keyring's
//! master key for its own purpose (`<purpose>/ed25519`,
//! `<purpose>/ml-dsa-87`), so every server sharing the keyring signs with
//! the same keys, and rotating the master key rotates them.
//!
//! On the wire a public key or a signature is its two halves, base64url
//! without padding, Ed25519 first, joined by a dot. Each half has a fixed
//! length, and anything else is refused before any check runs.

use aws_lc_rs::signature::{
    ED25519, Ed25519KeyPair, KeyPair as _, ML_DSA_87, ML_DSA_87_SIGNING, PqdsaKeyPair,
    UnparsedPublicKey,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

use crate::secrets::{KeyEncryption, SecretError};

/// The algorithm's name, as a key list and a contract say it.
pub const ALGORITHM: &str = "Ed25519+ML-DSA-87";

const ED25519_PUBLIC_KEY_BYTES: usize = 32;
const ED25519_SIGNATURE_BYTES: usize = 64;
/// FIPS 204, table 2.
pub const ML_DSA_87_PUBLIC_KEY_BYTES: usize = 2592;
pub const ML_DSA_87_SIGNATURE_BYTES: usize = 4627;

/// The longest encoded signature: both halves and the dot.
pub const MAX_ENCODED_SIGNATURE_BYTES: usize =
    encoded_len(ED25519_SIGNATURE_BYTES) + 1 + encoded_len(ML_DSA_87_SIGNATURE_BYTES);

const fn encoded_len(bytes: usize) -> usize {
    (bytes * 4).div_ceil(3)
}

/// What a signature is for. Each domain's signatures check only in that
/// domain, so a signed ticket can never pass as a signed publish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Domain(&'static str);

impl Domain {
    pub const LIVE_TICKET: Self = Self("live-ticket/v2");
    pub const LIVE_PUBLISH: Self = Self("live-publish/v2");

    /// What both halves sign: a fixed prefix, the domain, then the message.
    fn message(self, message: &[u8]) -> Vec<u8> {
        const PREFIX: &[u8] = b"agent-workspace signature\0";
        let mut signed = Vec::with_capacity(PREFIX.len() + self.0.len() + 1 + message.len());
        signed.extend_from_slice(PREFIX);
        signed.extend_from_slice(self.0.as_bytes());
        signed.push(0);
        signed.extend_from_slice(message);
        signed
    }
}

/// A signing key: both halves.
pub struct KeyPair {
    ed25519: Ed25519KeyPair,
    ml_dsa_87: PqdsaKeyPair,
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("signing::KeyPair(..)")
    }
}

impl KeyPair {
    /// The key pair two 32-byte seeds make, the same every time.
    pub fn from_seeds(ed25519: &[u8; 32], ml_dsa_87: &[u8; 32]) -> Option<Self> {
        Some(Self {
            ed25519: Ed25519KeyPair::from_seed_unchecked(ed25519).ok()?,
            ml_dsa_87: PqdsaKeyPair::from_seed(&ML_DSA_87_SIGNING, ml_dsa_87).ok()?,
        })
    }

    /// The key pair for `purpose`, derived from the master key
    /// `master_key_id` names (or the active one). Returns the master key's
    /// id with it, so a signature can name the key that checks it.
    pub fn derive(
        keys: &dyn KeyEncryption,
        master_key_id: Option<&str>,
        purpose: &str,
    ) -> Result<(String, Self), SecretError> {
        let (key_id, ed25519) = keys.derived(master_key_id, &format!("{purpose}/ed25519"))?;
        // The same master key for both halves, even if the active one
        // changes between the two reads.
        let (_, ml_dsa_87) = keys.derived(Some(&key_id), &format!("{purpose}/ml-dsa-87"))?;
        let pair = Self::from_seeds(&ed25519, &ml_dsa_87).ok_or(SecretError::Corrupt)?;
        Ok((key_id, pair))
    }

    pub fn public_key(&self) -> PublicKey {
        let mut ed25519 = [0_u8; ED25519_PUBLIC_KEY_BYTES];
        ed25519.copy_from_slice(self.ed25519.public_key().as_ref());
        PublicKey {
            ed25519,
            ml_dsa_87: self.ml_dsa_87.public_key().as_ref().to_vec(),
        }
    }

    /// Both halves' signatures over `message` in `domain`, encoded.
    pub fn sign(&self, domain: Domain, message: &[u8]) -> String {
        let signed = domain.message(message);
        let ed25519 = self.ed25519.sign(&signed);
        let mut ml_dsa_87 = vec![0_u8; ML_DSA_87_SIGNATURE_BYTES];
        // Signing with a well-formed key into a buffer of the right size
        // can't fail; an empty half would only fail to verify.
        let written = self.ml_dsa_87.sign(&signed, &mut ml_dsa_87).unwrap_or(0);
        ml_dsa_87.truncate(written);
        format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(ed25519.as_ref()),
            URL_SAFE_NO_PAD.encode(&ml_dsa_87)
        )
    }
}

/// A checking key: both halves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub ed25519: [u8; ED25519_PUBLIC_KEY_BYTES],
    pub ml_dsa_87: Vec<u8>,
}

impl PublicKey {
    /// `<ed25519>.<ml-dsa-87>`, base64url.
    pub fn encode(&self) -> String {
        format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(self.ed25519),
            URL_SAFE_NO_PAD.encode(&self.ml_dsa_87)
        )
    }

    /// The key [`PublicKey::encode`] wrote, if both halves have their
    /// lengths.
    pub fn decode(text: &str) -> Option<Self> {
        let (ed25519, ml_dsa_87) =
            split_halves(text, ED25519_PUBLIC_KEY_BYTES, ML_DSA_87_PUBLIC_KEY_BYTES)?;
        Some(Self {
            ed25519: ed25519.try_into().ok()?,
            ml_dsa_87,
        })
    }

    /// Whether `signature` signs `message` in `domain`: both halves must.
    pub fn verify(&self, domain: Domain, message: &[u8], signature: &str) -> bool {
        let Some((ed25519, ml_dsa_87)) = split_halves(
            signature,
            ED25519_SIGNATURE_BYTES,
            ML_DSA_87_SIGNATURE_BYTES,
        ) else {
            return false;
        };
        if self.ml_dsa_87.len() != ML_DSA_87_PUBLIC_KEY_BYTES {
            return false;
        }
        let signed = domain.message(message);
        let classical = UnparsedPublicKey::new(&ED25519, &self.ed25519)
            .verify(&signed, &ed25519)
            .is_ok();
        let post_quantum = UnparsedPublicKey::new(&ML_DSA_87, &self.ml_dsa_87)
            .verify(&signed, &ml_dsa_87)
            .is_ok();
        classical && post_quantum
    }
}

/// `<a>.<b>`, each half base64url of exactly its length.
fn split_halves(text: &str, first: usize, second: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    if text.len() > encoded_len(first) + 1 + encoded_len(second) {
        return None;
    }
    let (a, b) = text.split_once('.')?;
    let a = URL_SAFE_NO_PAD.decode(a).ok()?;
    let b = URL_SAFE_NO_PAD.decode(b).ok()?;
    (a.len() == first && b.len() == second).then_some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(seed: u8) -> KeyPair {
        KeyPair::from_seeds(&[seed; 32], &[seed.wrapping_add(100); 32]).expect("key pair")
    }

    /// Replaces one half of `signature` with `other`'s.
    fn swap_half(signature: &str, other: &str, first: bool) -> String {
        let (a, b) = signature.split_once('.').expect("halves");
        let (other_a, other_b) = other.split_once('.').expect("halves");
        if first {
            format!("{other_a}.{b}")
        } else {
            format!("{a}.{other_b}")
        }
    }

    #[test]
    fn keys_derive_the_same_from_the_same_seeds() {
        assert_eq!(pair(1).public_key(), pair(1).public_key());
        assert_ne!(pair(1).public_key(), pair(2).public_key());
        let key = pair(1).public_key();
        assert_eq!(key.ml_dsa_87.len(), ML_DSA_87_PUBLIC_KEY_BYTES);
        assert_eq!(PublicKey::decode(&key.encode()), Some(key.clone()));
        assert_eq!(PublicKey::decode("AAAA.AAAA"), None);
        assert_eq!(
            PublicKey::decode(&URL_SAFE_NO_PAD.encode(key.ed25519)),
            None
        );
    }

    #[test]
    fn a_signature_holds_only_with_both_halves_in_its_domain() {
        let signer = pair(1);
        let key = signer.public_key();
        let message = b"the claims";
        let signature = signer.sign(Domain::LIVE_TICKET, message);
        assert!(signature.len() <= MAX_ENCODED_SIGNATURE_BYTES);
        assert!(key.verify(Domain::LIVE_TICKET, message, &signature));
        // Another message, another domain.
        assert!(!key.verify(Domain::LIVE_TICKET, b"other claims", &signature));
        assert!(!key.verify(Domain::LIVE_PUBLISH, message, &signature));

        // Another key's half in either place breaks it, even when that half
        // is itself a good signature of the same message: forging one
        // algorithm isn't enough.
        let other = pair(2).sign(Domain::LIVE_TICKET, message);
        assert!(!key.verify(
            Domain::LIVE_TICKET,
            message,
            &swap_half(&signature, &other, true)
        ));
        assert!(!key.verify(
            Domain::LIVE_TICKET,
            message,
            &swap_half(&signature, &other, false)
        ));

        // One half alone, an empty half, or junk.
        let (classical, post_quantum) = signature.split_once('.').expect("halves");
        for refused in [
            classical.to_owned(),
            post_quantum.to_owned(),
            format!("{classical}."),
            format!(".{post_quantum}"),
            format!("{classical}.{post_quantum}.{classical}"),
            format!("{post_quantum}.{classical}"),
            "x".repeat(MAX_ENCODED_SIGNATURE_BYTES + 1),
        ] {
            assert!(
                !key.verify(Domain::LIVE_TICKET, message, &refused),
                "{}",
                refused.len()
            );
        }

        // A bare Ed25519 signature over the message, as version 1 made.
        let bare = URL_SAFE_NO_PAD.encode(signer.ed25519.sign(message).as_ref());
        assert!(!key.verify(Domain::LIVE_TICKET, message, &bare));
    }
}
