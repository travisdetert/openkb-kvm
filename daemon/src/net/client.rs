use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use futures::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::DigitallySignedStruct;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;
use tracing::{debug, info, warn};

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
        debug!("Connecting to peer at {}", address);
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

/// How often a peer that keeps failing the same way is mentioned again.
pub const FAILURE_SUMMARY_EVERY: Duration = Duration::from_secs(600);

/// What to log for one failed dial of a known peer.
#[derive(Debug, PartialEq)]
pub enum FailureLog {
    /// First failure in a streak: log it in full.
    First,
    /// Same streak, but it now fails differently: log the new error.
    Changed,
    /// Same failure, and the summary interval has passed.
    StillFailing { attempts: u64, since: Duration },
    /// Same failure, already reported recently: say nothing.
    Quiet,
}

struct Streak {
    attempts: u64,
    started: Instant,
    last_logged: Instant,
    last_error: String,
}

/// Consecutive dial failures per peer, so a peer that refuses every 10-second
/// retry is reported once (and every `FAILURE_SUMMARY_EVERY`), not on every
/// attempt. Before this, one unreachable peer wrote ~43,000 lines a day and
/// rotated the 5 MB log in about four hours — taking with it the history a
/// memory leak needed (ADR 0053).
#[derive(Default)]
pub struct DialFailures {
    streaks: HashMap<String, Streak>,
}

impl DialFailures {
    pub fn failed(&mut self, peer: &str, error: &str, now: Instant) -> FailureLog {
        let Some(s) = self.streaks.get_mut(peer) else {
            self.streaks.insert(
                peer.to_string(),
                Streak { attempts: 1, started: now, last_logged: now, last_error: error.to_string() },
            );
            return FailureLog::First;
        };
        s.attempts += 1;
        if s.last_error != error {
            s.last_error = error.to_string();
            s.last_logged = now;
            return FailureLog::Changed;
        }
        if now.duration_since(s.last_logged) >= FAILURE_SUMMARY_EVERY {
            s.last_logged = now;
            return FailureLog::StillFailing { attempts: s.attempts, since: now.duration_since(s.started) };
        }
        FailureLog::Quiet
    }

    /// Ends a streak; returns how many attempts had failed, if any.
    pub fn succeeded(&mut self, peer: &str) -> Option<u64> {
        self.streaks.remove(peer).map(|s| s.attempts)
    }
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
    pub failures: Arc<Mutex<DialFailures>>,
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
            match (result, peer) {
                (Ok(()), Some(machine_id)) => {
                    let prior = d.failures.lock().ok().and_then(|mut f| f.succeeded(&machine_id));
                    if let Some(n) = prior {
                        info!("Connected to {} after {} failed attempts", machine_id, n);
                    }
                }
                (Ok(()), None) => {}
                (Err(e), Some(machine_id)) => {
                    let error = e.to_string();
                    let verdict = d
                        .failures
                        .lock()
                        .map(|mut f| f.failed(&machine_id, &error, Instant::now()))
                        .unwrap_or(FailureLog::First);
                    match verdict {
                        FailureLog::First => warn!("Connect to {} failed: {}", machine_id, error),
                        FailureLog::Changed => warn!("Connect to {} now failing differently: {}", machine_id, error),
                        FailureLog::StillFailing { attempts, since } => warn!(
                            "Connect to {} still failing: {} attempts over {} min: {}",
                            machine_id,
                            attempts,
                            since.as_secs() / 60,
                            error
                        ),
                        FailureLog::Quiet => debug!("Connect to {} failed again: {}", machine_id, error),
                    }
                    let _ = d.events.send(PeerEvent::ConnectFailed { machine_id }).await;
                }
                // An unnamed dial is a one-off (a manual connect): always say why.
                (Err(e), None) => warn!("Connect to peer failed: {}", e),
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

#[cfg(test)]
mod dial_failure_tests {
    use super::*;

    const REFUSED: &str = "[::1]:29800: Connection refused (os error 111)";

    #[test]
    fn a_repeating_failure_is_reported_once_then_summarised() {
        let mut f = DialFailures::default();
        let t0 = Instant::now();
        assert_eq!(f.failed("peer", REFUSED, t0), FailureLog::First);
        // Every 10 s for just under the summary interval: nothing.
        for i in 1..60 {
            assert_eq!(f.failed("peer", REFUSED, t0 + Duration::from_secs(10 * i)), FailureLog::Quiet);
        }
        assert_eq!(
            f.failed("peer", REFUSED, t0 + FAILURE_SUMMARY_EVERY),
            FailureLog::StillFailing { attempts: 61, since: FAILURE_SUMMARY_EVERY }
        );
        assert_eq!(f.failed("peer", REFUSED, t0 + FAILURE_SUMMARY_EVERY + Duration::from_secs(10)), FailureLog::Quiet);
    }

    #[test]
    fn a_different_failure_is_reported() {
        let mut f = DialFailures::default();
        let t0 = Instant::now();
        f.failed("peer", REFUSED, t0);
        assert_eq!(f.failed("peer", "no answer in 3s", t0 + Duration::from_secs(10)), FailureLog::Changed);
    }

    #[test]
    fn success_ends_the_streak_and_counts_it() {
        let mut f = DialFailures::default();
        let t0 = Instant::now();
        f.failed("peer", REFUSED, t0);
        f.failed("peer", REFUSED, t0 + Duration::from_secs(10));
        assert_eq!(f.succeeded("peer"), Some(2));
        assert_eq!(f.succeeded("peer"), None);
        assert_eq!(f.failed("peer", REFUSED, t0 + Duration::from_secs(20)), FailureLog::First);
    }

    #[test]
    fn peers_are_tracked_separately() {
        let mut f = DialFailures::default();
        let t0 = Instant::now();
        f.failed("a", REFUSED, t0);
        assert_eq!(f.failed("b", REFUSED, t0), FailureLog::First);
    }
}
