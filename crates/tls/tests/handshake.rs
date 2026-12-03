//! The key exchange this TLS settles on, against real servers on this
//! machine: one that speaks only the post-quantum hybrid, and one that
//! speaks only classical X25519.

use std::{sync::Arc, time::Duration};

use agent_workspace_tls::{
    POST_QUANTUM_GROUP, Policy, client_config_with, http_client_builder_with, probe, probe_postgres,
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

/// A self-signed certificate for localhost, a TLS acceptor speaking only
/// `group` with it, and roots that trust it.
fn acceptor(group: NamedGroup) -> (tokio_rustls::TlsAcceptor, RootCertStore) {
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
    (tokio_rustls::TlsAcceptor::from(Arc::new(config)), roots)
}

/// A TLS server on localhost speaking only `group`, answering any request
/// with `200 OK`.
async fn server(group: NamedGroup) -> Server {
    let (acceptor, roots) = acceptor(group);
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

/// A PostgreSQL server's opening on localhost: it answers the `SSLRequest`
/// with `S` and a TLS handshake speaking only `group`, or with `N` (no TLS)
/// when there is none. Returns its port.
async fn postgres(group: Option<NamedGroup>) -> u16 {
    let acceptor = group.map(|group| acceptor(group).0);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let mut request = [0_u8; 8];
                if stream.read_exact(&mut request).await.is_err()
                    || request != [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f]
                {
                    return;
                }
                let Some(acceptor) = acceptor else {
                    let _ = stream.write_all(b"N").await;
                    return;
                };
                if stream.write_all(b"S").await.is_ok() {
                    let _ = acceptor.accept(stream).await;
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn a_database_is_asked_which_key_exchange_it_takes() {
    let port = postgres(Some(POST_QUANTUM_GROUP)).await;
    let negotiated = probe_postgres("localhost", port, Policy::Require, WAIT)
        .await
        .expect("handshake")
        .expect("the server takes TLS");
    assert!(negotiated.post_quantum(), "{negotiated:?}");

    let port = postgres(Some(NamedGroup::X25519)).await;
    let negotiated = probe_postgres("localhost", port, Policy::Prefer, WAIT)
        .await
        .expect("handshake")
        .expect("the server takes TLS");
    assert_eq!(negotiated.key_exchange, Some(NamedGroup::X25519));
    assert!(
        probe_postgres("localhost", port, Policy::Require, WAIT)
            .await
            .is_err(),
        "required, a classical database is refused"
    );

    let port = postgres(None).await;
    assert_eq!(
        probe_postgres("localhost", port, Policy::Require, WAIT)
            .await
            .expect("an answer"),
        None,
        "a database without TLS says so"
    );
}
