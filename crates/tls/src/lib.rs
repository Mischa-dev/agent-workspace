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
    ClientConfig, NamedGroup, ProtocolVersion, RootCertStore,
    crypto::{CryptoProvider, aws_lc_rs},
    pki_types::ServerName,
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
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let handshake = async {
        let stream = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(ProbeError::Connect)?;
        connector
            .connect(name, stream)
            .await
            .map_err(ProbeError::Handshake)
    };
    let stream = tokio::time::timeout(timeout, handshake)
        .await
        .map_err(|_| ProbeError::Timeout)??;
    let (_, connection) = stream.get_ref();
    Ok(Negotiated {
        version: connection.protocol_version(),
        key_exchange: connection
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
    })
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
