//! The key exchange this TLS settles on, against real servers on this
//! machine: one that speaks only the post-quantum hybrid, and one that
//! speaks only classical X25519.

use std::{sync::Arc, time::Duration};

use agent_workspace_tls::{
    POST_QUANTUM_GROUP, Policy, client_config_with, http_client_builder_with, probe,
};
use rustls::{
    NamedGroup, RootCertStore, ServerConfig,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

const WAIT: Duration = Duration::from_secs(10);

struct Server {
    port: u16,
    roots: RootCertStore,
    /// The group each accepted connection settled on.
    groups: mpsc::UnboundedReceiver<Option<NamedGroup>>,
}

/// A TLS server on localhost speaking only `group`, answering any request
/// with `200 OK`.
async fn server(group: NamedGroup) -> Server {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
        .expect("self-signed certificate");
    let certificate = CertificateDer::from(certified.cert.der().to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        certified.signing_key.serialize_der(),
    ));
    let mut roots = RootCertStore::empty();
    roots
        .add(certificate.clone())
        .expect("trust the certificate");

    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups.retain(|offered| offered.name() == group);
    assert_eq!(provider.kx_groups.len(), 1, "the provider has {group:?}");
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .expect("server config");
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    let (sender, groups) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            let sender = sender.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    return;
                };
                let group = stream
                    .get_ref()
                    .1
                    .negotiated_key_exchange_group()
                    .map(|group| group.name());
                let _ = sender.send(group);
                let mut request = [0_u8; 1024];
                if matches!(stream.read(&mut request).await, Ok(read) if read > 0) {
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
                        )
                        .await;
                    let _ = stream.shutdown().await;
                }
            });
        }
    });
    Server {
        port,
        roots,
        groups,
    }
}

#[tokio::test]
async fn a_post_quantum_server_gets_the_hybrid_key_exchange() {
    let mut server = server(POST_QUANTUM_GROUP).await;
    let negotiated = probe(
        "localhost",
        server.port,
        client_config_with(server.roots.clone(), Policy::Prefer),
        WAIT,
    )
    .await
    .expect("handshake");
    assert!(negotiated.post_quantum(), "{negotiated:?}");
    assert_eq!(negotiated.version, Some(rustls::ProtocolVersion::TLSv1_3));
    assert_eq!(server.groups.recv().await, Some(Some(POST_QUANTUM_GROUP)));

    // The HTTP clients every outbound call uses settle on it too.
    let client = http_client_builder_with(client_config_with(server.roots.clone(), Policy::Prefer))
        .timeout(WAIT)
        .build()
        .expect("client");
    let response = client
        .get(format!("https://localhost:{}/", server.port))
        .send()
        .await
        .expect("request");
    assert!(response.status().is_success());
    assert_eq!(server.groups.recv().await, Some(Some(POST_QUANTUM_GROUP)));
}

#[tokio::test]
async fn a_classical_server_is_reached_unless_post_quantum_is_required() {
    let mut server = server(NamedGroup::X25519).await;
    let negotiated = probe(
        "localhost",
        server.port,
        client_config_with(server.roots.clone(), Policy::Prefer),
        WAIT,
    )
    .await
    .expect("handshake");
    assert!(!negotiated.post_quantum());
    assert_eq!(negotiated.key_exchange, Some(NamedGroup::X25519));
    assert_eq!(server.groups.recv().await, Some(Some(NamedGroup::X25519)));

    let refused = probe(
        "localhost",
        server.port,
        client_config_with(server.roots.clone(), Policy::Require),
        WAIT,
    )
    .await;
    assert!(refused.is_err(), "required, a classical server is refused");
}

#[tokio::test]
async fn a_certificate_from_outside_the_roots_is_refused() {
    let server = server(POST_QUANTUM_GROUP).await;
    let refused = probe(
        "localhost",
        server.port,
        client_config_with(RootCertStore::empty(), Policy::Prefer),
        WAIT,
    )
    .await;
    assert!(refused.is_err(), "certificates are still checked");
}
