use std::sync::Arc;

use anyhow::Result;
use futures::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::DigitallySignedStruct;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;
use tracing::{info, warn};

use super::codec::MessageCodec;
use super::connection::PeerEvent;
use super::connection::PeerStream;
use super::protocol::WireMessage;

/// Accepts any server certificate (TOFU model — verification happens at the
/// application layer via fingerprints in the Hello/HelloAck handshake).
#[derive(Debug)]
struct AcceptAnyCertVerifier;

impl ServerCertVerifier for AcceptAnyCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Connect to a peer, perform TLS + Hello/HelloAck handshake, and send
/// a HandshakeComplete event to the coordinator.
pub async fn connect_to_peer(
    address: &str,
    local_machine_id: &str,
    local_hostname: &str,
    local_screen_width: u32,
    local_screen_height: u32,
    local_fingerprint: &str,
    coordinator_tx: mpsc::Sender<PeerEvent>,
) -> Result<()> {
    info!("Connecting to peer at {}", address);
    let stream = TcpStream::connect(address).await?;
    stream.set_nodelay(true)?;
    info!("TCP connected to peer at {}", address);

    // TLS handshake.
    let client_config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCertVerifier))
        .with_no_client_auth();

    let connector = TlsConnector::from(Arc::new(client_config));
    let server_name = ServerName::try_from("openkb-kvm.local")?;
    let tls_stream = connector.connect(server_name, stream).await?;
    info!("TLS handshake complete with {}", address);

    let peer_stream = PeerStream::ClientTls(tls_stream);
    let mut framed = Framed::new(peer_stream, MessageCodec);

    // Send Hello.
    framed
        .send(WireMessage::Hello {
            machine_id: local_machine_id.to_string(),
            hostname: local_hostname.to_string(),
            screen_width: local_screen_width,
            screen_height: local_screen_height,
            cert_fingerprint: local_fingerprint.to_string(),
            group_id: None,
        })
        .await?;

    info!("Sent Hello to {}", address);

    // Wait for HelloAck.
    let response = framed
        .next()
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection closed before HelloAck"))??;

    let (peer_machine_id, peer_hostname, peer_sw, peer_sh, peer_fingerprint) = match response {
        WireMessage::HelloAck {
            machine_id,
            hostname,
            screen_width,
            screen_height,
            cert_fingerprint,
        } => {
            info!(
                "Received HelloAck from {} ({}) - {}x{}",
                hostname, machine_id, screen_width, screen_height
            );
            (machine_id, hostname, screen_width, screen_height, cert_fingerprint)
        }
        other => {
            warn!("Expected HelloAck, got {:?}", other);
            return Err(anyhow::anyhow!("Expected HelloAck message"));
        }
    };

    // Send the completed handshake to the coordinator.
    let _ = coordinator_tx
        .send(PeerEvent::HandshakeComplete {
            machine_id: peer_machine_id,
            hostname: peer_hostname,
            address: address.to_string(),
            screen_width: peer_sw,
            screen_height: peer_sh,
            cert_fingerprint: peer_fingerprint,
            framed,
            is_initiator: true,
        })
        .await;

    Ok(())
}
