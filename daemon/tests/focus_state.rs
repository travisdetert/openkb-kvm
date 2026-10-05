//! Uses Unix-domain-socket IPC test helpers; not applicable on Windows.
#![cfg(unix)]

mod common;

use openkb_kvm_daemon::input::translate::PeerOs;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;

use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::{PeerConnectionHandle, PeerEvent, PeerStream};
use openkb_kvm_daemon::net::protocol::WireMessage;
use openkb_kvm_daemon::net::server::PeerServer;

use common::{generate_test_certs, install_crypto};

fn make_tls_connector() -> TlsConnector {
    // The server now requires a client certificate (TOFU identity is bound to
    // the presented cert), so present one — reuse the daemon's own config.
    install_crypto();
    let (cert, key) = generate_test_certs();
    let config = openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap();
    TlsConnector::from(Arc::new(config))
}

/// Full handshake returning (client_framed, server PeerConnectionHandle, coord_rx).
async fn setup_connected_pair(
    server_id: &str,
    client_id: &str,
) -> (
    Framed<PeerStream, MessageCodec>,
    PeerConnectionHandle,
    mpsc::Receiver<PeerEvent>,
) {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let (server_tx, mut server_rx) = mpsc::channel(64);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server = PeerServer::new(
        port,
        server_id.to_string(),
        "server.local".to_string(),
        1920,
        1080,
        "AA:BB:CC".to_string(),
        cert,
        key,
    )
    .unwrap();

    tokio::spawn(async move {
        let _ = server.run(server_tx).await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Client handshake.
    let stream = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .unwrap();
    stream.set_nodelay(true).unwrap();
    let connector = make_tls_connector();
    let name = rustls::pki_types::ServerName::try_from("test.local").unwrap();
    let tls = connector.connect(name, stream).await.unwrap();
    let mut client_framed = Framed::new(PeerStream::ClientTls(tls), MessageCodec);

    client_framed
        .send(WireMessage::Hello {
            os: PeerOs::local(),
            machine_id: client_id.into(),
            hostname: format!("{}.local", client_id),
            screen_width: 2560,
            screen_height: 1440,
            cert_fingerprint: String::new(),
        })
        .await
        .unwrap();
    let _ = client_framed.next().await.unwrap().unwrap(); // HelloAck

    // Get HandshakeComplete from server and spawn connection handle.
    let event = tokio::time::timeout(Duration::from_secs(2), server_rx.recv())
        .await
        .unwrap()
        .unwrap();

    let (coord_tx, coord_rx) = mpsc::channel(64);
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
            let handle = PeerConnectionHandle::spawn(
                machine_id,
                hostname,
                address,
                screen_width,
                screen_height,
                PeerOs::local(),
                framed,
                coord_tx,
            );
            (client_framed, handle, coord_rx)
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

/// Minimal focus state machine matching the coordinator's logic.
#[derive(Debug, Clone, PartialEq)]
enum FocusState {
    Local,
    Remote(String),
}

#[tokio::test]
async fn test_focus_enter_from_peer() {
    let (mut client, handle, mut rx) = setup_connected_pair("local-fe", "peer-fe").await;

    let mut focus = FocusState::Local;
    assert_eq!(focus, FocusState::Local, "focus starts local");

    // Peer sends FocusEnter.
    client
        .send(WireMessage::FocusEnter { x: 100, y: 200 })
        .await
        .unwrap();

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::Message {
            machine_id,
            conn_id,
            message: WireMessage::FocusEnter { x, y, .. },
        } => {
            // Every event names the connection it came on (plan 1.9).
            assert_eq!(conn_id, handle.conn_id);
            assert_eq!(x, 100);
            assert_eq!(y, 200);
            // Coordinator would transition focus.
            focus = FocusState::Remote(machine_id.clone());
            assert_eq!(focus, FocusState::Remote("peer-fe".into()));
        }
        other => panic!("Expected FocusEnter message, got {:?}", other),
    }
}

#[tokio::test]
async fn test_focus_leave_to_peer() {
    let (mut client, handle, _rx) = setup_connected_pair("local-fl", "peer-fl").await;

    // Local sends FocusLeave to the peer via the handle.
    handle.send(WireMessage::FocusLeave).await.unwrap();

    // Client should receive FocusLeave.
    let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(msg, WireMessage::FocusLeave));
}

#[tokio::test]
async fn test_focus_reclaim() {
    let (mut client, _handle, mut rx) = setup_connected_pair("local-fr", "peer-fr").await;

    let mut focus = FocusState::Remote("peer-fr".into());
    assert_eq!(focus, FocusState::Remote("peer-fr".into()), "focus starts remote");

    // Peer sends FocusReclaim.
    client.send(WireMessage::FocusReclaim).await.unwrap();

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::Message {
            message: WireMessage::FocusReclaim,
            ..
        } => {
            focus = FocusState::Local;
            assert_eq!(focus, FocusState::Local);
        }
        other => panic!("Expected FocusReclaim message, got {:?}", other),
    }
}

#[tokio::test]
async fn test_focus_returns_on_disconnect() {
    let (client, handle, mut rx) = setup_connected_pair("local-fd", "peer-fd").await;

    let mut focus = FocusState::Remote("peer-fd".into());

    // Drop client to simulate disconnect.
    drop(client);

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::Disconnected { machine_id, .. } => {
            assert_eq!(machine_id, "peer-fd");
            // Coordinator would return focus to local.
            if focus == FocusState::Remote(machine_id.clone()) {
                focus = FocusState::Local;
            }
            assert_eq!(focus, FocusState::Local);
        }
        other => panic!("Expected Disconnected, got {:?}", other),
    }

    drop(handle);
}

/// Clipboard travels on its own, independent of focus. Keeping it off the
/// focus hand-off is what makes an edge crossing cost nothing.
#[tokio::test]
async fn test_clipboard_arrives_independently_of_focus() {
    use openkb_kvm_daemon::net::protocol::ClipboardContent;

    let (mut client, _handle, mut rx) = setup_connected_pair("local-clip", "peer-clip").await;

    client
        .send(WireMessage::ClipboardUpdate {
            content: ClipboardContent::Text("copied text from peer".into()),
        })
        .await
        .unwrap();

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::Message {
            message: WireMessage::ClipboardUpdate { content: ClipboardContent::Text(t) },
            ..
        } => assert_eq!(t, "copied text from peer"),
        other => panic!("Expected ClipboardUpdate, got {:?}", other),
    }
}

/// A clipboard image crosses the wire in chunks and reassembles byte-for-byte.
#[tokio::test]
async fn test_clipboard_image_streams_and_reassembles() {
    use openkb_kvm_daemon::clipboard::ClipboardReassembly;
    use openkb_kvm_daemon::net::protocol::{clipboard_messages, ClipboardContent};

    let (mut client, _handle, mut rx) = setup_connected_pair("local-img", "peer-img").await;

    let png: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let original = ClipboardContent::Image { png_data: png.clone(), width: 1920, height: 1080 };

    let messages = clipboard_messages(&original, 42).unwrap();
    assert!(messages.len() > 1, "a large image must be chunked, not sent whole");
    for message in messages {
        client.send(message).await.unwrap();
    }

    let mut stream: Option<ClipboardReassembly> = None;
    let received = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match event {
            PeerEvent::Message { message: WireMessage::ClipboardBegin { id, kind, total_bytes }, .. } => {
                assert_eq!(id, 42);
                stream = ClipboardReassembly::begin(id, kind, total_bytes);
                assert!(stream.is_some(), "declared size must be accepted");
            }
            PeerEvent::Message { message: WireMessage::ClipboardChunk { id, seq, data, last }, .. } => {
                let s = stream.as_mut().expect("chunk before begin");
                if let Some(content) = s.accept(id, seq, data, last).unwrap() {
                    break content;
                }
            }
            other => panic!("Unexpected event: {:?}", other),
        }
    };

    match received {
        ClipboardContent::Image { png_data, width, height } => {
            assert_eq!(png_data, png, "image must survive the round trip intact");
            assert_eq!((width, height), (1920, 1080));
        }
        other => panic!("Expected Image, got {:?}", other),
    }
}
