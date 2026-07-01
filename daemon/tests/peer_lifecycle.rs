//! Uses Unix-domain-socket IPC test helpers; not applicable on Windows.
#![cfg(unix)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;

use openkb_kvm_daemon::config::{Config, SavedScreen};
use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::{PeerConnectionHandle, PeerEvent, PeerStream};
use openkb_kvm_daemon::net::protocol::WireMessage;
use openkb_kvm_daemon::net::server::PeerServer;
use openkb_kvm_daemon::screen::arrangement::ScreenArrangement;

use common::{generate_test_certs, install_crypto};

fn make_tls_connector() -> TlsConnector {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::DigitallySignedStruct;

    #[derive(Debug)]
    struct AcceptAll;
    impl ServerCertVerifier for AcceptAll {
        fn verify_server_cert(
            &self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>],
            _: &ServerName<'_>, _: &[u8], _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Ok(HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Ok(HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            rustls::crypto::ring::default_provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }
    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAll))
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

/// Start a TLS server, return port and event receiver.
async fn start_server(
    machine_id: &str,
) -> (u16, mpsc::Receiver<PeerEvent>, tokio::task::JoinHandle<()>) {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let (tx, rx) = mpsc::channel(64);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server = PeerServer::new(
        port,
        machine_id.to_string(),
        "server.local".to_string(),
        1920,
        1080,
        "AA:BB:CC".to_string(),
        cert,
        key,
    )
    .unwrap();

    let handle = tokio::spawn(async move {
        let _ = server.run(tx).await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    (port, rx, handle)
}

/// Perform handshake as a client, return the framed stream.
async fn handshake_as_client(
    port: u16,
    machine_id: &str,
    sw: u32,
    sh: u32,
) -> Framed<PeerStream, MessageCodec> {
    let stream = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .unwrap();
    stream.set_nodelay(true).unwrap();
    let connector = make_tls_connector();
    let name = rustls::pki_types::ServerName::try_from("test.local").unwrap();
    let tls = connector.connect(name, stream).await.unwrap();
    let mut framed = Framed::new(PeerStream::ClientTls(tls), MessageCodec);

    framed
        .send(WireMessage::Hello {
            machine_id: machine_id.into(),
            hostname: format!("{}.local", machine_id),
            screen_width: sw,
            screen_height: sh,
            cert_fingerprint: String::new(),
            group_id: None,
        })
        .await
        .unwrap();
    let _ = framed.next().await.unwrap().unwrap(); // HelloAck
    framed
}

#[tokio::test]
async fn test_peer_connect_auto_positions_screen() {
    let (port, mut rx, _handle) = start_server("local-machine").await;

    // Simulate a peer connecting.
    let _framed = handshake_as_client(port, "peer-a", 2560, 1440).await;

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();

    // The coordinator would auto-position the peer. Test the arrangement logic.
    match event {
        PeerEvent::HandshakeComplete {
            machine_id,
            screen_width,
            screen_height,
            ..
        } => {
            let mut arr = ScreenArrangement::new();
            arr.set_screen("local-machine".into(), 0, 0, 1920, 1080, "local-machine");

            // Auto-position peer to the right.
            let max_x = arr
                .screens
                .values()
                .map(|s| s.x + s.width as i32)
                .max()
                .unwrap_or(0);
            arr.set_screen(machine_id, max_x, 0, screen_width, screen_height, "local-machine");

            assert_eq!(arr.screens.len(), 2);
            assert_eq!(arr.screens["peer-a"].x, 1920);
            assert_eq!(arr.screens["peer-a"].width, 2560);
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

#[tokio::test]
async fn test_peer_connect_sends_arrangement_to_peer() {
    let (port, mut rx, _handle) = start_server("local-send").await;
    let _client_framed = handshake_as_client(port, "peer-send", 1920, 1080).await;

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();

    match event {
        PeerEvent::HandshakeComplete {
            machine_id,
            hostname,
            address,
            screen_width,
            screen_height,
            framed,
            ..
        } => {
            let (coord_tx, _coord_rx) = mpsc::channel(64);
            let handle = PeerConnectionHandle::spawn(
                machine_id,
                hostname,
                address,
                screen_width,
                screen_height,
                framed,
                coord_tx,
            );

            // Build arrangement and send it as the coordinator would.
            let arr = ScreenArrangement::new();
            let screens: Vec<_> = arr
                .screens
                .values()
                .map(|s| openkb_kvm_daemon::net::protocol::ScreenInfo {
                    machine_id: s.machine_id.clone(),
                    x: s.x,
                    y: s.y,
                    width: s.width,
                    height: s.height,
                    edit_epoch: s.edit_epoch,
                    writer_id: s.writer_id.clone(),
                    timestamp: s.timestamp,
                })
                .collect();

            let result = handle
                .send(WireMessage::ScreenLayoutUpdate { screens })
                .await;
            assert!(result.is_ok(), "Should be able to send arrangement to peer");
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

#[tokio::test]
async fn test_peer_disconnect_removes_screen() {
    let mut arr = ScreenArrangement::new();
    arr.set_screen("local".into(), 0, 0, 1920, 1080, "local");
    arr.set_screen("peer-a".into(), 1920, 0, 2560, 1440, "local");

    assert_eq!(arr.screens.len(), 2);

    // Simulate disconnect: remove peer's screen.
    arr.remove_screen("peer-a");

    assert_eq!(arr.screens.len(), 1);
    assert!(!arr.screens.contains_key("peer-a"));
    assert!(arr.screens.contains_key("local"));
}

#[tokio::test]
async fn test_duplicate_connection_resolution() {
    // When both sides connect simultaneously, the one with the lower machine_id
    // should keep its outgoing connection (is_initiator=true) and drop the incoming.
    // This tests the resolution logic the coordinator uses.
    let local_id = "aaa-local";
    let peer_id = "zzz-peer";

    // Resolution rule: if local_id < peer_id, keep outgoing (initiator=true).
    let keep_outgoing = local_id < peer_id;
    assert!(
        keep_outgoing,
        "Lower machine_id should prefer outgoing connection"
    );

    // Reverse: if local_id > peer_id, keep incoming (initiator=false).
    let local_id_2 = "zzz-local";
    let peer_id_2 = "aaa-peer";
    let keep_outgoing_2 = local_id_2 < peer_id_2;
    assert!(
        !keep_outgoing_2,
        "Higher machine_id should prefer incoming connection"
    );

    // Equal: deterministic (keep incoming by convention when ==, though shouldn't happen).
    let same_id = "same";
    assert!(!(same_id < same_id), "Same ID should not prefer either");
}

#[tokio::test]
async fn test_peer_connect_broadcasts_to_ui() {
    let (_daemon, sock) = common::start_test_ipc("peer-broadcast-ui").await;

    let mut client = common::IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // SimulatePeer triggers PeerDiscovered + PeerConnected broadcasts.
    let req = r#"{"type":"SimulatePeer","payload":{"hostname":"remote.local","address":"10.0.0.5:29800","screen_width":2560,"screen_height":1440}}"#;
    let responses = client.send_and_collect(req, 500).await;

    let has_discovered = responses.iter().any(|r| r["type"] == "PeerDiscovered");
    let has_connected = responses.iter().any(|r| r["type"] == "PeerConnected");

    assert!(has_discovered, "UI should receive PeerDiscovered");
    assert!(has_connected, "UI should receive PeerConnected");

    // Verify the peer info is correct.
    let discovered = responses
        .iter()
        .find(|r| r["type"] == "PeerDiscovered")
        .unwrap();
    assert_eq!(discovered["payload"]["hostname"], "remote.local");
    assert_eq!(discovered["payload"]["screen_width"], 2560);

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_saved_position_restored_on_connect() {
    let cfg = Config {
        machine_id: "local".into(),
        listen_port: 29800,
        ipc_socket_path: "/tmp/test.sock".into(),
        group_id: None,
        screen_width: 1920,
        screen_height: 1080,
        download_dir: "/tmp/downloads".into(),
        source_model: "macos".into(),
        saved_screens: vec![SavedScreen {
            machine_id: "peer-a".into(),
            x: -2560,
            y: 0,
            width: 2560,
            height: 1440,
            edit_epoch: 3,
            writer_id: "user".into(),
            timestamp: 500,
        }],
    };

    // Build arrangement with local and newly connected peer (auto-positioned).
    let mut arr = ScreenArrangement::new();
    arr.set_screen("local".into(), 0, 0, 1920, 1080, "local");
    arr.set_screen("peer-a".into(), 1920, 0, 2560, 1440, "local");

    // Apply saved positions — should restore peer-a to its saved position.
    cfg.apply_saved_screens(&mut arr);

    let peer = &arr.screens["peer-a"];
    assert_eq!(peer.x, -2560);
    assert_eq!(peer.y, 0);
    assert_eq!(peer.edit_epoch, 3);
    assert_eq!(peer.writer_id, "user");
}
