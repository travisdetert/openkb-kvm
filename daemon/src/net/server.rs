use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use anyhow::Result;
use futures::{SinkExt, StreamExt};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::Framed;
use tracing::{error, info, warn};

use super::codec::MessageCodec;
use super::connection::{PeerEvent, PeerStream};
use super::protocol::WireMessage;
use crate::input::translate::PeerOs;
use crate::security::cert::fingerprint_presented;

/// Requires *a* client certificate but accepts any (TOFU — no CA). Mandating a
/// client cert is what lets the server bind the initiator's identity to the TLS
/// session: after the handshake we fingerprint the presented cert and check it
/// against the user-accepted trust store.
#[derive(Debug)]
struct AcceptAnyClientCert;

impl ClientCertVerifier for AcceptAnyClientCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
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

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// How long an inbound connection has for TLS plus Hello (the client side
/// bounds its own the same way).
const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Unfinished handshakes allowed from one address, and in total.
pub const MAX_PENDING_PER_IP: usize = 4;
pub const MAX_PENDING_TOTAL: usize = 32;

/// Counts unfinished inbound handshakes (plan M5). A claimed slot is released
/// when its `Slot` drops — at the end of the handshake task, however it ends.
#[derive(Clone, Default)]
pub struct HandshakeSlots(Arc<std::sync::Mutex<std::collections::HashMap<IpAddr, usize>>>);

pub struct Slot {
    slots: HandshakeSlots,
    ip: IpAddr,
}

impl HandshakeSlots {
    pub fn try_claim(&self, ip: IpAddr) -> Option<Slot> {
        let mut map = self.0.lock().unwrap();
        let total: usize = map.values().sum();
        let mine = map.get(&ip).copied().unwrap_or(0);
        if mine >= MAX_PENDING_PER_IP || total >= MAX_PENDING_TOTAL {
            return None;
        }
        map.insert(ip, mine + 1);
        Some(Slot { slots: self.clone(), ip })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut map = self.slots.0.lock().unwrap();
        if let Some(n) = map.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// P2P server that listens for incoming peer connections.
pub struct PeerServer {
    port: u16,
    local_machine_id: String,
    local_hostname: String,
    local_screen_width: u32,
    local_screen_height: u32,
    local_fingerprint: String,
    tls_acceptor: TlsAcceptor,
}

impl PeerServer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        port: u16,
        local_machine_id: String,
        local_hostname: String,
        local_screen_width: u32,
        local_screen_height: u32,
        local_fingerprint: String,
        cert_pem: String,
        key_pem: String,
    ) -> Result<Self> {
        let certs = parse_certs(&cert_pem)?;
        let key = parse_key(&key_pem)?;

        let server_config = rustls::ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_client_cert_verifier(Arc::new(AcceptAnyClientCert))
            .with_single_cert(certs, key)?;

        let tls_acceptor = TlsAcceptor::from(Arc::new(server_config));

        Ok(Self {
            port,
            local_machine_id,
            local_hostname,
            local_screen_width,
            local_screen_height,
            local_fingerprint,
            tls_acceptor,
        })
    }

    /// Run the TCP+TLS listener. Accepted connections perform TLS handshake,
    /// then Hello/HelloAck, then send a HandshakeComplete event to the coordinator.
    pub async fn run(self, coordinator_tx: mpsc::Sender<PeerEvent>) -> Result<()> {
        let listener = TcpListener::from_std(bind_peer_listener(self.port)?)?;
        let slots = HandshakeSlots::default();

        loop {
            let (stream, addr) = listener.accept().await?;
            let addr = normalize_peer_addr(addr);
            stream.set_nodelay(true)?;
            super::connection::limit_unsent(&stream);
            info!("Incoming peer connection from {}", addr);

            let acceptor = self.tls_acceptor.clone();
            let coord_tx = coordinator_tx.clone();
            let coord_tx_timeout = coordinator_tx.clone();
            let local_machine_id = self.local_machine_id.clone();
            let local_hostname = self.local_hostname.clone();
            let local_sw = self.local_screen_width;
            let local_sh = self.local_screen_height;
            let local_fp = self.local_fingerprint.clone();

            // Bound unfinished handshakes (plan M5): per address and in total,
            // and each must finish within HANDSHAKE_TIMEOUT. An established
            // connection no longer holds a slot.
            let Some(slot) = slots.try_claim(addr.ip()) else {
                warn!("Refusing connection from {}: too many unfinished handshakes", addr);
                continue;
            };

            tokio::spawn(async move {
                let _slot = slot;
                let handshake = async move {
                // TLS handshake.
                let tls_stream = match acceptor.accept(stream).await {
                    Ok(s) => s,
                    Err(e) => {
                        error!("TLS accept from {} failed: {}", addr, e);
                        let _ = coord_tx
                            .send(PeerEvent::HandshakeFailed { address: addr.to_string() })
                            .await;
                        return;
                    }
                };
                // Bind identity to the TLS session: the initiator's TOFU identity
                // is the fingerprint of the client certificate it presented, not
                // the self-reported field in its Hello.
                let peer_fingerprint =
                    match fingerprint_presented(tls_stream.get_ref().1.peer_certificates()) {
                        Some(fp) => fp,
                        None => {
                            error!("peer {} presented no client certificate — rejecting", addr);
                            let _ = coord_tx
                                .send(PeerEvent::HandshakeFailed { address: addr.to_string() })
                                .await;
                            return;
                        }
                    };
                info!(
                    "TLS handshake complete with {} (peer cert fingerprint {})",
                    addr, peer_fingerprint
                );

                let peer_stream = PeerStream::ServerTls(tls_stream);
                if let Err(e) = handle_inbound(
                    peer_stream,
                    addr.to_string(),
                    local_machine_id,
                    local_hostname,
                    local_sw,
                    local_sh,
                    local_fp,
                    peer_fingerprint,
                    coord_tx.clone(),
                )
                .await
                {
                    error!("Inbound connection from {} failed: {}", addr, e);
                    let _ = coord_tx
                        .send(PeerEvent::HandshakeFailed { address: addr.to_string() })
                        .await;
                }
                };
                if tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await.is_err() {
                    warn!("Handshake from {} did not finish within {}s; dropped", addr, HANDSHAKE_TIMEOUT.as_secs());
                    let _ = coord_tx_timeout.send(PeerEvent::HandshakeFailed { address: addr.to_string() }).await;
                }
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_inbound(
    stream: PeerStream,
    addr: String,
    local_machine_id: String,
    local_hostname: String,
    local_screen_width: u32,
    local_screen_height: u32,
    local_fingerprint: String,
    peer_fingerprint: String,
    coordinator_tx: mpsc::Sender<PeerEvent>,
) -> Result<()> {
    let mut framed = Framed::new(stream, MessageCodec);

    // Wait for Hello from the connecting peer.
    let first_msg = framed
        .next()
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection closed before Hello"))??;

    let (peer_machine_id, peer_hostname, peer_sw, peer_sh, peer_os) = match first_msg {
        WireMessage::Hello {
            machine_id,
            hostname,
            screen_width,
            screen_height,
            // Self-reported fingerprint is ignored for trust — the TLS-presented
            // client cert fingerprint (`peer_fingerprint`) is authoritative.
            cert_fingerprint: _,
            os,
            ..
        } => {
            info!(
                "Received Hello from {} ({}) - {}x{}",
                hostname, machine_id, screen_width, screen_height
            );
            (machine_id, hostname, screen_width, screen_height, os)
        }
        other => {
            warn!("Expected Hello, got {:?}", other);
            return Err(anyhow::anyhow!("Expected Hello message"));
        }
    };

    // Send HelloAck.
    framed
        .send(WireMessage::HelloAck {
            machine_id: local_machine_id,
            hostname: local_hostname,
            screen_width: local_screen_width,
            screen_height: local_screen_height,
            cert_fingerprint: local_fingerprint,
            os: PeerOs::local(),
        })
        .await?;

    info!("Sent HelloAck to {} ({})", peer_hostname, peer_machine_id);

    // Send the completed handshake to the coordinator so it can spawn
    // the connection handler and store it.
    let _ = coordinator_tx
        .send(PeerEvent::HandshakeComplete {
            machine_id: peer_machine_id,
            hostname: peer_hostname,
            address: addr,
            screen_width: peer_sw,
            screen_height: peer_sh,
            peer_os,
            cert_fingerprint: peer_fingerprint,
            framed,
            is_initiator: false,
        })
        .await;

    Ok(())
}

pub fn parse_certs(pem: &str) -> Result<Vec<CertificateDer<'static>>> {
    let mut reader = std::io::Cursor::new(pem.as_bytes());
    let certs = rustls_pemfile::certs(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if certs.is_empty() {
        anyhow::bail!("No certificates found in PEM");
    }
    Ok(certs)
}

pub fn parse_key(pem: &str) -> Result<PrivateKeyDer<'static>> {
    let mut reader = std::io::Cursor::new(pem.as_bytes());
    // Try PKCS8 first (what rcgen generates for Ed25519).
    let keys: Vec<_> = rustls_pemfile::pkcs8_private_keys(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if let Some(key) = keys.into_iter().next() {
        return Ok(PrivateKeyDer::Pkcs8(key));
    }
    // Fallback: try reading as any private key type.
    let mut reader = std::io::Cursor::new(pem.as_bytes());
    match rustls_pemfile::private_key(&mut reader)? {
        Some(key) => Ok(key),
        None => anyhow::bail!("No private key found in PEM"),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn handshake_slots_cap_per_address_and_release_on_drop() {
        let slots = HandshakeSlots::default();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        let held: Vec<Slot> = (0..MAX_PENDING_PER_IP).map(|_| slots.try_claim(a).unwrap()).collect();
        assert!(slots.try_claim(a).is_none(), "one address is capped");
        assert!(slots.try_claim(b).is_some(), "others are not");
        drop(held);
        assert!(slots.try_claim(a).is_some(), "slots come back when handshakes end");
    }

    #[test]
    fn handshake_slots_cap_the_total() {
        let slots = HandshakeSlots::default();
        let held: Vec<Slot> = (0..MAX_PENDING_TOTAL)
            .map(|i| slots.try_claim(IpAddr::from([10, 0, (i / 250) as u8, (i % 250) as u8])).unwrap())
            .collect();
        assert!(slots.try_claim("10.9.9.9".parse().unwrap()).is_none());
        drop(held);
    }

    use super::*;

    fn generate_test_cert_and_key() -> (String, String) {
        let key_pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let mut params =
            rcgen::CertificateParams::new(vec!["test.local".to_string()]).unwrap();
        params.distinguished_name.push(
            rcgen::DnType::CommonName,
            rcgen::DnValue::Utf8String("Test".to_string()),
        );
        let cert = params.self_signed(&key_pair).unwrap();
        (cert.pem(), key_pair.serialize_pem())
    }

    #[test]
    fn parse_certs_valid_pem() {
        let (cert_pem, _) = generate_test_cert_and_key();
        let certs = parse_certs(&cert_pem).unwrap();
        assert_eq!(certs.len(), 1);
    }

    #[test]
    fn parse_certs_empty_pem_fails() {
        let result = parse_certs("");
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("No certificates"));
    }

    #[test]
    fn parse_certs_garbage_pem_fails() {
        let result = parse_certs("not a real certificate");
        assert!(result.is_err());
    }

    #[test]
    fn parse_key_valid_pem() {
        let (_, key_pem) = generate_test_cert_and_key();
        let key = parse_key(&key_pem);
        assert!(key.is_ok());
    }

    #[test]
    fn parse_key_empty_pem_fails() {
        let result = parse_key("");
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("No private key"));
    }

    #[test]
    fn parse_key_garbage_pem_fails() {
        let result = parse_key("not a real key");
        assert!(result.is_err());
    }

    fn install_crypto_provider() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }

    #[test]
    fn peer_server_new_with_valid_certs() {
        install_crypto_provider();
        let (cert_pem, key_pem) = generate_test_cert_and_key();
        let server = PeerServer::new(
            29800,
            "test-machine".into(),
            "test.local".into(),
            1920,
            1080,
            "AA:BB:CC".into(),
            cert_pem,
            key_pem,
        );
        assert!(server.is_ok());
    }

    #[test]
    fn peer_server_new_with_invalid_cert_fails() {
        install_crypto_provider();
        let (_, key_pem) = generate_test_cert_and_key();
        let result = PeerServer::new(
            29800,
            "test-machine".into(),
            "test.local".into(),
            1920,
            1080,
            "AA:BB:CC".into(),
            "bad cert".into(),
            key_pem,
        );
        assert!(result.is_err());
    }
}

/// Bind the peer listener so it accepts **both** IPv4 and IPv6.
///
/// mDNS advertises every address an interface has, so on an IPv6-enabled LAN
/// peers try to reach us over IPv6 first. A listener bound to `0.0.0.0` refuses
/// those connections and the two machines never pair — which presents as "peer
/// discovered but won't connect" and is very easily misread as a firewall
/// problem. It was: two local instances discovered each other and then failed
/// every connection attempt, because every address mDNS gave them was IPv6.
///
/// `IPV6_V6ONLY` is set explicitly rather than inherited, because its default
/// differs per platform — Windows defaults it *on* (IPv6 only), Linux and macOS
/// usually off. Inheriting it would make this work on two of the three targets,
/// which is the failure mode this project keeps running into.
///
/// Falls back to IPv4-only if IPv6 is unavailable, so a host with IPv6 disabled
/// still listens rather than failing to start.
fn bind_peer_listener(port: u16) -> Result<std::net::TcpListener> {
    match bind_dual_stack(port) {
        Ok(listener) => {
            info!("Peer server listening on port {} (TLS enabled, IPv4 + IPv6)", port);
            Ok(listener)
        }
        Err(e) => {
            warn!(
                "Dual-stack bind on port {} failed ({}); falling back to IPv4-only.                  Peers that reach this machine over IPv6 will not connect.",
                port, e
            );
            let listener = std::net::TcpListener::bind(("0.0.0.0", port))?;
            listener.set_nonblocking(true)?;
            info!("Peer server listening on port {} (TLS enabled, IPv4 only)", port);
            Ok(listener)
        }
    }
}

fn bind_dual_stack(port: u16) -> std::io::Result<std::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};

    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_only_v6(false)?;
    // Allows an immediate restart after the daemon exits, instead of waiting
    // out TIME_WAIT on a port the user is trying to relaunch on.
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

/// Report an IPv4 client that reached the dual-stack socket by its plain IPv4
/// address rather than as `::ffff:a.b.c.d`.
///
/// The address is logged, shown in the UI and stored against the peer, so the
/// mapped form would make the same machine look like two different ones
/// depending on which socket family it happened to arrive on.
pub fn normalize_peer_addr(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::new(IpAddr::V4(v4), v6.port()),
            None => addr,
        },
        v4 => v4,
    }
}

#[cfg(test)]
mod bind_tests {
    use super::*;

    #[test]
    fn ipv4_mapped_addresses_are_reported_as_ipv4() {
        let mapped: SocketAddr = "[::ffff:192.168.1.5]:29800".parse().unwrap();
        let normalized = normalize_peer_addr(mapped);
        assert_eq!(normalized, "192.168.1.5:29800".parse::<SocketAddr>().unwrap());
        assert!(normalized.is_ipv4(), "the same machine must not look like two peers");
    }

    #[test]
    fn real_ipv6_addresses_are_left_alone() {
        let real: SocketAddr = "[2600:1700:dbd4:10::43]:29800".parse().unwrap();
        assert_eq!(normalize_peer_addr(real), real);
    }

    #[test]
    fn ipv4_addresses_pass_through() {
        let v4: SocketAddr = "192.168.1.64:29800".parse().unwrap();
        assert_eq!(normalize_peer_addr(v4), v4);
    }

    #[test]
    fn the_listener_accepts_both_families() {
        // Port 0 lets the OS choose, so this is safe to run in parallel.
        let listener = bind_dual_stack(0).expect("dual-stack bind");
        let port = listener.local_addr().unwrap().port();

        for target in [
            format!("127.0.0.1:{}", port),
            format!("[::1]:{}", port),
        ] {
            let addr: SocketAddr = target.parse().unwrap();
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(2))
                .unwrap_or_else(|e| panic!("connecting to {} failed: {}", target, e));
        }
    }
}
