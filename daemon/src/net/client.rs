use std::sync::Arc;
use std::time::Duration;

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
use crate::input::translate::PeerOs;
use crate::security::cert::fingerprint_presented;

/// Accepts any server certificate at the TLS layer (we have no CA — this is a
/// TOFU model). Identity is *not* trusted here: after the handshake we
/// fingerprint the certificate the server actually presented and check that
/// fingerprint against the user-accepted trust store.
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
        Err(crate::security::cert::refuse_tls12())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        // The certificate is accepted without a CA (TOFU), but the peer must
        // prove it holds the certificate's private key.
        crate::security::cert::verify_possession(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Build the shared TLS client configuration. It TOFU-accepts any server
/// certificate (identity is bound *after* the handshake by fingerprinting the
/// presented certificate) and presents our own client certificate, so peers we
/// connect to can likewise bind our identity to the TLS session.
pub fn build_client_config(cert_pem: &str, key_pem: &str) -> Result<rustls::ClientConfig> {
    let certs = super::server::parse_certs(cert_pem)?;
    let key = super::server::parse_key(key_pem)?;
    let config = rustls::ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCertVerifier))
        .with_client_auth_cert(certs, key)?;
    Ok(config)
}

/// How long one address gets to accept a TCP connection. mDNS advertises
/// addresses that silently drop packets (a deprecated ULA prefix), and without
/// a bound the OS waits ~2 minutes on each before giving up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// How long the TLS handshake plus Hello/HelloAck may take once TCP is up.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Try each address in order and return the first TCP connection that opens.
async fn connect_first(addresses: &[String]) -> Result<(TcpStream, String)> {
    let mut errors = Vec::new();
    for address in addresses {
        info!("Connecting to peer at {}", address);
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address.as_str())).await {
            Ok(Ok(stream)) => return Ok((stream, address.clone())),
            Ok(Err(e)) => errors.push(format!("{}: {}", address, e)),
            Err(_) => errors.push(format!("{}: no answer in {}s", address, CONNECT_TIMEOUT.as_secs())),
        }
    }
    if errors.is_empty() {
        anyhow::bail!("no address to connect to");
    }
    anyhow::bail!("{}", errors.join("; "))
}

/// Everything an outbound connection attempt needs, so every dial path — mDNS
/// auto-connect, reconnect after a drop, the periodic retry sweep, a manual
/// connect from the UI — goes through one place that always reports failure.
#[derive(Clone)]
pub struct Dialer {
    pub tls: Arc<rustls::ClientConfig>,
    pub machine_id: String,
    pub hostname: String,
    pub fingerprint: String,
    pub screen_width: u32,
    pub screen_height: u32,
    pub events: mpsc::Sender<PeerEvent>,
}

impl Dialer {
    /// Dial `addresses` in order after `delay`, on a background task. When
    /// `peer` names a known machine, failure is reported as `ConnectFailed` so
    /// the coordinator can clear its in-flight guard for that peer.
    pub fn dial(&self, peer: Option<String>, addresses: Vec<String>, delay: Duration) {
        let d = self.clone();
        tokio::spawn(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let result = connect_to_peer(
                d.tls,
                &addresses,
                &d.machine_id,
                &d.hostname,
                d.screen_width,
                d.screen_height,
                &d.fingerprint,
                d.events.clone(),
            )
            .await;
            if let Err(e) = result {
                warn!("Connect to {} failed: {}", peer.as_deref().unwrap_or("peer"), e);
                if let Some(machine_id) = peer {
                    let _ = d.events.send(PeerEvent::ConnectFailed { machine_id }).await;
                }
            }
        });
    }
}

/// Connect to a peer at the first of `addresses` that answers, perform TLS +
/// Hello/HelloAck handshake, and send a HandshakeComplete event to the
/// coordinator.
#[allow(clippy::too_many_arguments)]
pub async fn connect_to_peer(
    tls_config: Arc<rustls::ClientConfig>,
    addresses: &[String],
    local_machine_id: &str,
    local_hostname: &str,
    local_screen_width: u32,
    local_screen_height: u32,
    local_fingerprint: &str,
    coordinator_tx: mpsc::Sender<PeerEvent>,
) -> Result<()> {
    let (stream, address) = connect_first(addresses).await?;
    let address = address.as_str();
    stream.set_nodelay(true)?;
    super::connection::limit_unsent(&stream);
    info!("TCP connected to peer at {}", address);

    let handshake = handshake(
        tls_config,
        stream,
        address,
        local_machine_id,
        local_hostname,
        local_screen_width,
        local_screen_height,
        local_fingerprint,
    );
    let event = tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake)
        .await
        .map_err(|_| anyhow::anyhow!("handshake with {} timed out", address))??;
    let _ = coordinator_tx.send(event).await;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handshake(
    tls_config: Arc<rustls::ClientConfig>,
    stream: TcpStream,
    address: &str,
    local_machine_id: &str,
    local_hostname: &str,
    local_screen_width: u32,
    local_screen_height: u32,
    local_fingerprint: &str,
) -> Result<PeerEvent> {
    // TLS handshake.
    let connector = TlsConnector::from(tls_config);
    let server_name = ServerName::try_from("openkb-kvm.local")?;
    let tls_stream = connector.connect(server_name, stream).await?;

    // Bind identity to the TLS session: the peer's TOFU identity is the
    // fingerprint of the certificate it actually presented, NOT the self-reported
    // `cert_fingerprint` field in the HelloAck (which a peer can set to anything).
    let peer_fingerprint = fingerprint_presented(tls_stream.get_ref().1.peer_certificates())
        .ok_or_else(|| anyhow::anyhow!("peer at {} presented no TLS certificate", address))?;
    info!(
        "TLS handshake complete with {} (peer cert fingerprint {})",
        address, peer_fingerprint
    );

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
            os: PeerOs::local(),
        })
        .await?;

    info!("Sent Hello to {}", address);

    // Wait for HelloAck.
    let response = framed
        .next()
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection closed before HelloAck"))??;

    let (peer_machine_id, peer_hostname, peer_sw, peer_sh, peer_os) = match response {
        WireMessage::HelloAck {
            machine_id,
            hostname,
            screen_width,
            screen_height,
            // Self-reported fingerprint is ignored for trust — we use the
            // TLS-presented cert fingerprint (`peer_fingerprint`) instead.
            cert_fingerprint: _,
            os,
        } => {
            info!(
                "Received HelloAck from {} ({}) - {}x{}",
                hostname, machine_id, screen_width, screen_height
            );
            (machine_id, hostname, screen_width, screen_height, os)
        }
        other => {
            warn!("Expected HelloAck, got {:?}", other);
            return Err(anyhow::anyhow!("Expected HelloAck message"));
        }
    };

    Ok(PeerEvent::HandshakeComplete {
        machine_id: peer_machine_id,
        hostname: peer_hostname,
        address: address.to_string(),
        screen_width: peer_sw,
        screen_height: peer_sh,
        peer_os,
        cert_fingerprint: peer_fingerprint,
        framed,
        is_initiator: true,
    })
}
