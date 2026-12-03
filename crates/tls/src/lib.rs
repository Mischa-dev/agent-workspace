//! The TLS every outbound connection uses.
//!
//! One place decides how this codebase speaks TLS as a client: rustls on
//! aws-lc-rs, with the hybrid post-quantum key exchange X25519MLKEM768
//! (X25519 together with ML-KEM-768, FIPS 203) offered first. A server that
//! speaks it gets a session a future quantum computer can't open from a
//! recording; one that doesn't falls back to X25519, unless the operator
//! sets `AGENT_WORKSPACE_TLS_POST_QUANTUM=require`, which offers nothing
//! else.
//!
//! Certificates are still checked against the web's roots (webpki-roots),
//! with the usual classical signatures: nobody's public certificates are
//! post-quantum yet. That protects against a forger now, which is the only
//! time a certificate matters.
//!
//! Build every `reqwest` client with [`http_client_builder`], and every raw
//! TLS connection with [`client_config`]. `reqwest` here has no crypto
//! provider of its own, so a client built any other way fails loudly rather
//! than quietly speaking classical TLS.

use std::{sync::Arc, time::Duration};

use rustls::{
    ClientConfig, DigitallySignedStruct, NamedGroup, ProtocolVersion, RootCertStore,
    SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{
        CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs, verify_tls12_signature,
        verify_tls13_signature,
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

/// The key exchange offered first.
pub const POST_QUANTUM_GROUP: NamedGroup = NamedGroup::X25519MLKEM768;

/// The environment variable that chooses the [`Policy`].
pub const POLICY_VARIABLE: &str = "AGENT_WORKSPACE_TLS_POST_QUANTUM";

/// How hard to insist on the post-quantum key exchange.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// Offer it first, and fall back to classical key exchange for a
    /// server that doesn't speak it yet (the default).
    #[default]
    Prefer,
    /// Offer only it: a server that doesn't speak it can't be reached.
    Require,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PolicyError {
    #[error("{POLICY_VARIABLE} must be prefer or require")]
    Unknown,
}

impl Policy {
    /// `prefer` or `require`; unset is `prefer`.
    pub fn parse(value: Option<&str>) -> Result<Self, PolicyError> {
        match value.map(str::trim) {
            None | Some("" | "prefer") => Ok(Self::Prefer),
            Some("require") => Ok(Self::Require),
            Some(_) => Err(PolicyError::Unknown),
        }
    }

    /// The policy the environment sets. A server checks it once at start
    /// ([`Policy::from_env`] returning an error stops it); everywhere else
    /// an unreadable value counts as `require`, the safer reading.
    pub fn from_env() -> Result<Self, PolicyError> {
        Self::parse(std::env::var(POLICY_VARIABLE).ok().as_deref())
    }

    fn current() -> Self {
        Self::from_env().unwrap_or(Self::Require)
    }
}

/// The crypto provider: aws-lc-rs, with the post-quantum hybrid first, or
/// alone under [`Policy::Require`].
pub fn provider_for(policy: Policy) -> CryptoProvider {
    let mut provider = aws_lc_rs::default_provider();
    // `prefer-post-quantum` already puts it first; say so here too, so a
    // feature change upstream can't quietly reorder it.
    provider
        .kx_groups
        .sort_by_key(|group| group.name() != POST_QUANTUM_GROUP);
    if policy == Policy::Require {
        provider
            .kx_groups
            .retain(|group| group.name() == POST_QUANTUM_GROUP);
    }
    provider
}

/// The web's root certificates.
pub fn web_roots() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

/// A client configuration trusting `roots`, under `policy`.
pub fn client_config_with(roots: RootCertStore, policy: Policy) -> ClientConfig {
    ClientConfig::builder_with_provider(Arc::new(provider_for(policy)))
        .with_safe_default_protocol_versions()
        // aws-lc-rs's defaults always include TLS 1.2 and 1.3.
        .unwrap_or_else(|_| unreachable!("the default protocol versions are supported"))
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// The client configuration for the web: its roots, the environment's
/// policy.
pub fn client_config() -> ClientConfig {
    client_config_with(web_roots(), Policy::current())
}

/// A `reqwest` client builder speaking this TLS. Every outbound HTTP client
/// starts here.
pub fn http_client_builder() -> reqwest::ClientBuilder {
    http_client_builder_with(client_config())
}

/// A `reqwest` client builder speaking `config` (a test's own roots).
pub fn http_client_builder_with(config: ClientConfig) -> reqwest::ClientBuilder {
    reqwest::Client::builder().use_preconfigured_tls(config)
}

/// Makes this TLS the process's default too, for libraries that build
/// their own configuration from it. Call it first thing in `main`; a second
/// call does nothing.
pub fn install_default() {
    let _ = provider_for(Policy::current()).install_default();
}

/// What a handshake settled on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Negotiated {
    pub version: Option<ProtocolVersion>,
    pub key_exchange: Option<NamedGroup>,
}

impl Negotiated {
    /// Whether the session's keys came from the post-quantum hybrid.
    pub fn post_quantum(&self) -> bool {
        self.key_exchange == Some(POST_QUANTUM_GROUP)
    }

    /// The key exchange's name, for a report.
    pub fn key_exchange_name(&self) -> String {
        self.key_exchange
            .map_or_else(|| "none".to_owned(), |group| format!("{group:?}"))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("not a host name")]
    Name,
    #[error("couldn't connect: {0}")]
    Connect(std::io::Error),
    #[error("the handshake failed: {0}")]
    Handshake(std::io::Error),
    #[error("timed out")]
    Timeout,
    #[error("not a PostgreSQL server")]
    NotPostgres,
}

/// Connects to `host:port` with `config`, finishes the handshake and says
/// what it settled on. Sends nothing after the handshake.
pub async fn probe(
    host: &str,
    port: u16,
    config: ClientConfig,
    timeout: Duration,
) -> Result<Negotiated, ProbeError> {
    let name = ServerName::try_from(host.to_owned()).map_err(|_| ProbeError::Name)?;
    tokio::time::timeout(timeout, async {
        let stream = TcpStream::connect((host, port))
            .await
            .map_err(ProbeError::Connect)?;
        handshake(stream, name, config).await
    })
    .await
    .map_err(|_| ProbeError::Timeout)?
}

/// What a PostgreSQL server settles on: `None` when it doesn't take TLS at
/// all. Asks for TLS the way a PostgreSQL client does (an `SSLRequest`),
/// then shakes hands offering only what `policy` allows.
///
/// The database driver (sqlx) builds its own TLS configuration and can't be
/// handed this one. It offers the post-quantum hybrid first as well, but
/// would fall back to X25519, so under [`Policy::Require`] the server asks
/// this at start and refuses to run against a database that can't. The
/// certificate is the driver's to check (its `sslmode`); this only asks
/// which key exchange the server agrees to, so it accepts any certificate,
/// while still checking that the server holds its key.
pub async fn probe_postgres(
    host: &str,
    port: u16,
    policy: Policy,
    timeout: Duration,
) -> Result<Option<Negotiated>, ProbeError> {
    /// PostgreSQL's `SSLRequest`: its length, then the code 1234/5679.
    const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f];
    let name = ServerName::try_from(host.to_owned()).map_err(|_| ProbeError::Name)?;
    tokio::time::timeout(timeout, async {
        let mut stream = TcpStream::connect((host, port))
            .await
            .map_err(ProbeError::Connect)?;
        stream
            .write_all(&SSL_REQUEST)
            .await
            .map_err(ProbeError::Connect)?;
        let mut answer = [0_u8; 1];
        stream
            .read_exact(&mut answer)
            .await
            .map_err(ProbeError::Connect)?;
        match answer[0] {
            b'S' => handshake(stream, name, key_exchange_config(policy))
                .await
                .map(Some),
            b'N' => Ok(None),
            _ => Err(ProbeError::NotPostgres),
        }
    })
    .await
    .map_err(|_| ProbeError::Timeout)?
}

async fn handshake(
    stream: TcpStream,
    name: ServerName<'static>,
    config: ClientConfig,
) -> Result<Negotiated, ProbeError> {
    let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
        .map_err(ProbeError::Handshake)?;
    let (_, connection) = stream.get_ref();
    Ok(Negotiated {
        version: connection.protocol_version(),
        key_exchange: connection
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
    })
}

/// A configuration that asks only which key exchange a server agrees to:
/// any certificate, but the handshake's signature must still verify.
fn key_exchange_config(policy: Policy) -> ClientConfig {
    let provider = Arc::new(provider_for(policy));
    let verifier = Arc::new(AnyCertificate(provider.signature_verification_algorithms));
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap_or_else(|_| unreachable!("the default protocol versions are supported"))
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth()
}

#[derive(Debug)]
struct AnyCertificate(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, certificate, signature, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signature, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hybrid_is_offered_first_and_alone_when_required() {
        let preferred = provider_for(Policy::Prefer);
        assert_eq!(preferred.kx_groups[0].name(), POST_QUANTUM_GROUP);
        assert!(
            preferred
                .kx_groups
                .iter()
                .any(|group| group.name() == NamedGroup::X25519),
            "a server without it is still reachable"
        );
        let required = provider_for(Policy::Require);
        let names = required
            .kx_groups
            .iter()
            .map(|group| group.name())
            .collect::<Vec<_>>();
        assert_eq!(names, [POST_QUANTUM_GROUP]);
    }

    #[test]
    fn the_policy_reads_only_known_words() {
        assert_eq!(Policy::parse(None), Ok(Policy::Prefer));
        assert_eq!(Policy::parse(Some("")), Ok(Policy::Prefer));
        assert_eq!(Policy::parse(Some("prefer")), Ok(Policy::Prefer));
        assert_eq!(Policy::parse(Some(" require ")), Ok(Policy::Require));
        assert_eq!(Policy::parse(Some("yes")), Err(PolicyError::Unknown));
    }
}
