//! Attack: impersonate a paired peer by replaying its certificate.
//!
//! A certificate is public — every daemon hands its own to anyone who connects.
//! Identity is the fingerprint of the presented certificate, so the TLS
//! handshake must prove the presenter holds the matching private key
//! (CertificateVerify). Until 2026-10-03 both verifiers skipped that check, and
//! any LAN host could present a trusted peer's certificate and be treated as
//! that peer (docs/security/pre-production-plan.md, C1).
//!
//! Each test plays the attacker: it presents peer B's certificate but signs
//! with its own key. The daemon must refuse it.
#![cfg(unix)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use futures::SinkExt;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::sign::CertifiedKey;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_util::codec::Framed;

use openkb_kvm_daemon::input::translate::PeerOs;
use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::{PeerEvent, PeerStream};
use openkb_kvm_daemon::net::protocol::WireMessage;
use openkb_kvm_daemon::net::server::{parse_certs, parse_key, PeerServer};
use openkb_kvm_daemon::security::cert::fingerprint_cert;

use common::{generate_test_certs, install_crypto};

/// Peer B's certificate paired with someone else's private key: what an
/// attacker holds after connecting to B once.
fn replayed_identity() -> (Arc<CertifiedKey>, String) {
    install_crypto();
    let (victim_cert, _victim_key) = generate_test_certs();
    let (_attacker_cert, attacker_key) = generate_test_certs();
    let certs: Vec<CertificateDer<'static>> = parse_certs(&victim_cert).unwrap();
    let key: PrivateKeyDer<'static> = parse_key(&attacker_key).unwrap();
    let signer = rustls::crypto::ring::sign::any_supported_type(&key).unwrap();
    let fingerprint = fingerprint_cert(&certs[0]);
    (Arc::new(CertifiedKey::new(certs, signer)), fingerprint)
}

#[derive(Debug)]
struct Present(Arc<CertifiedKey>);

impl rustls::client::ResolvesClientCert for Present {
    fn resolve(&self, _: &[&[u8]], _: &[rustls::SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
    fn has_certs(&self) -> bool {
        true
    }
}

impl rustls::server::ResolvesServerCert for Present {
    fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

/// Attacker as client: connects to our server presenting B's certificate and
/// claims to be B. The server must never complete a handshake as B.
#[tokio::test]
async fn server_rejects_a_replayed_client_certificate() {
    let (identity, victim_fp) = replayed_identity();

    let (cert, key) = generate_test_certs();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let server = PeerServer::new(port, "server".into(), "server.local".into(), 1920, 1080, "SERVER".into(), cert, key)
        .unwrap();
    let (tx, mut rx) = mpsc::channel(16);
    let server_task = tokio::spawn(async move {
        let _ = server.run(tx).await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // The attacker accepts any server cert; what matters is what it presents.
    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyServer))
        .with_client_cert_resolver(Arc::new(Present(identity)));
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let name = ServerName::try_from("openkb-kvm.local").unwrap();
    // Held open until the deadline, like a real attacker: dropping it would
    // break the server's HelloAck and fail the handshake for the wrong reason.
    let mut _held = None;
    if let Ok(tls) = TlsConnector::from(Arc::new(config)).connect(name, stream).await {
        let framed = _held.insert(Framed::new(PeerStream::ClientTls(tls), MessageCodec));
        let _ = framed
            .send(WireMessage::Hello {
                machine_id: "victim-b".into(),
                hostname: "victim-b.local".into(),
                screen_width: 1920,
                screen_height: 1080,
                cert_fingerprint: victim_fp.clone(),
                os: PeerOs::MacOs,
            })
            .await;
    }

    let deadline = tokio::time::sleep(Duration::from_secs(2));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            event = rx.recv() => match event {
                Some(PeerEvent::HandshakeComplete { cert_fingerprint, .. }) => {
                    panic!("server accepted an impostor presenting peer B's certificate ({cert_fingerprint})");
                }
                Some(_) => continue,
                None => break,
            },
        }
    }
    server_task.abort();
}

/// Attacker as server: our client connects (e.g. after a spoofed mDNS advert)
/// and is shown B's certificate. The handshake must fail, so no keystrokes
/// are ever forwarded to it.
#[tokio::test]
async fn client_rejects_a_replayed_server_certificate() {
    let (identity, _) = replayed_identity();
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Present(identity)));
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let _ = acceptor.accept(stream).await;
        }
    });

    let (cert, key) = generate_test_certs();
    let ours = openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let name = ServerName::try_from("openkb-kvm.local").unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), TlsConnector::from(Arc::new(ours)).connect(name, stream))
        .await
        .expect("handshake neither finished nor failed");
    assert!(result.is_err(), "client completed a handshake with a server presenting a certificate it cannot sign for");
}

/// The attacker's own verifier: accepts anything.
#[derive(Debug)]
struct AnyServer;

impl rustls::client::danger::ServerCertVerifier for AnyServer {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
    }
}
