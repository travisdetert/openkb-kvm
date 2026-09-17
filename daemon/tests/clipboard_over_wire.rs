//! Clipboard synchronisation, asserted over a real connection.
//!
//! ADR 0003 moved clipboard work off the focus-switching path and made large
//! payloads travel as chunks on a bulk lane. The parts that were only ever
//! tested as pure functions — does a 3 MB image actually survive encode →
//! frame → TLS → decode → reassemble, and does an oversized one degrade to
//! "not shared" instead of killing the connection — are settled here.
//!
//! What this does not cover: whether the reassembled image lands on the real
//! system pasteboard. That needs a desktop session and is §3.4 of the manual
//! test plan.

#![cfg(unix)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;

use openkb_kvm_daemon::clipboard::ClipboardReassembly;
use openkb_kvm_daemon::input::translate::PeerOs;
use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::{PeerConnectionHandle, PeerEvent, PeerStream};
use openkb_kvm_daemon::net::protocol::{
    clipboard_messages, ClipboardContent, WireMessage, CLIPBOARD_INLINE_MAX, MAX_CLIPBOARD_BYTES,
};
use openkb_kvm_daemon::net::server::PeerServer;

use common::{generate_test_certs, install_crypto};

async fn connected_pair() -> (Framed<PeerStream, MessageCodec>, PeerConnectionHandle) {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let (server_tx, mut server_rx) = mpsc::channel(64);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server = PeerServer::new(
        port,
        "local-daemon".to_string(),
        "local.local".to_string(),
        1920,
        1080,
        "AA:BB:CC".to_string(),
        cert.clone(),
        key.clone(),
    )
    .unwrap();
    tokio::spawn(async move {
        let _ = server.run(server_tx).await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let config = openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap();
    let connector = TlsConnector::from(Arc::new(config));
    let stream = TcpStream::connect(format!("127.0.0.1:{}", port)).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let tls = connector
        .connect("localhost".try_into().unwrap(), stream)
        .await
        .unwrap();
    let mut client = Framed::new(PeerStream::ClientTls(tls), MessageCodec);

    client
        .send(WireMessage::Hello {
            machine_id: "remote-peer".into(),
            hostname: "peer.local".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: "DD:EE:FF".into(),
            group_id: None,
            os: PeerOs::local(),
        })
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(2), client.next()).await;

    let event = tokio::time::timeout(Duration::from_secs(2), server_rx.recv())
        .await
        .expect("handshake timed out")
        .expect("channel closed");
    let PeerEvent::HandshakeComplete {
        machine_id,
        hostname,
        address,
        screen_width,
        screen_height,
        peer_os,
        framed,
        ..
    } = event
    else {
        panic!("expected HandshakeComplete");
    };

    let (coord_tx, _rx) = mpsc::channel(64);
    let handle = PeerConnectionHandle::spawn(
        machine_id,
        hostname,
        address,
        screen_width,
        screen_height,
        peer_os,
        framed,
        coord_tx,
    );
    (client, handle)
}

/// Send content the way the coordinator does, then reassemble it on the far end
/// exactly as the receiving coordinator would.
async fn round_trip(content: &ClipboardContent) -> ClipboardContent {
    let (mut client, handle) = connected_pair().await;

    let messages = clipboard_messages(content, 1).expect("payload within limits");
    let count = messages.len();
    for msg in messages {
        handle.send(msg).await.unwrap();
    }

    let mut stream: Option<ClipboardReassembly> = None;
    for _ in 0..count {
        let msg = tokio::time::timeout(Duration::from_secs(10), client.next())
            .await
            .expect("timed out")
            .expect("stream closed")
            .expect("decode failed");
        match msg {
            WireMessage::ClipboardUpdate { content } => return content,
            WireMessage::ClipboardBegin { id, kind, total_bytes } => {
                stream = Some(
                    ClipboardReassembly::begin(id, kind, total_bytes)
                        .expect("declared size within limits"),
                );
            }
            WireMessage::ClipboardChunk { id, seq, data, last } => {
                let reassembly = stream.as_mut().expect("Begin must precede Chunk");
                if let Some(done) = reassembly.accept(id, seq, data, last).expect("valid chunk") {
                    return done;
                }
            }
            other => panic!("unexpected message: {:?}", other),
        }
    }
    panic!("stream never completed");
}

#[tokio::test]
async fn small_text_travels_inline_in_one_frame() {
    let text = "the quick brown fox — with non-ASCII — jumps over the lazy dog";
    let content = ClipboardContent::Text(text.to_string());

    assert_eq!(
        clipboard_messages(&content, 1).unwrap().len(),
        1,
        "an ordinary copy must not pay the three-message chunked cost"
    );

    match round_trip(&content).await {
        ClipboardContent::Text(received) => assert_eq!(received, text),
        other => panic!("expected text, got {:?}", other),
    }
}

#[tokio::test]
async fn a_large_image_survives_chunking_and_reassembly() {
    // Comfortably over the inline threshold and over one 64 KB chunk — this is
    // the path a screenshot takes.
    let png_data: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let content = ClipboardContent::Image {
        png_data: png_data.clone(),
        width: 3840,
        height: 2160,
    };

    assert!(
        clipboard_messages(&content, 1).unwrap().len() > 2,
        "a 3 MB payload must be chunked"
    );

    match round_trip(&content).await {
        ClipboardContent::Image { png_data: received, width, height } => {
            assert_eq!(received.len(), png_data.len(), "no bytes lost");
            assert_eq!(received, png_data, "bytes must be identical, not merely the right length");
            assert_eq!((width, height), (3840, 2160), "dimensions survive the round trip");
        }
        other => panic!("expected image, got {:?}", other),
    }
}

#[tokio::test]
async fn a_payload_just_over_the_inline_threshold_is_chunked_correctly() {
    // Boundary: one byte past inline. Off-by-one here would corrupt the most
    // common "slightly large" copy rather than an exotic one.
    let text: String = "x".repeat(CLIPBOARD_INLINE_MAX + 1);
    let content = ClipboardContent::Text(text.clone());

    assert!(clipboard_messages(&content, 1).unwrap().len() > 1);
    match round_trip(&content).await {
        ClipboardContent::Text(received) => assert_eq!(received.len(), text.len()),
        other => panic!("expected text, got {:?}", other),
    }
}

#[tokio::test]
async fn oversized_content_is_skipped_rather_than_sent() {
    let content = ClipboardContent::Text("y".repeat(MAX_CLIPBOARD_BYTES + 1));
    assert!(
        clipboard_messages(&content, 1).is_none(),
        "over-limit content must be skipped at the sender — the receiver treats an \
         oversized frame as fatal, so sending it would drop the connection"
    );
}

#[tokio::test]
async fn an_oversized_declared_stream_is_refused_before_allocating() {
    // A peer that lies about total_bytes must not be able to make us allocate.
    let refused = ClipboardReassembly::begin(
        1,
        openkb_kvm_daemon::net::protocol::ClipboardKind::Text,
        MAX_CLIPBOARD_BYTES as u64 + 1,
    );
    assert!(refused.is_none(), "declared size is checked before the buffer is reserved");
}

#[tokio::test]
async fn the_connection_survives_content_that_cannot_be_shared() {
    // The point of skipping at the sender: the peer stays usable afterwards.
    let (mut client, handle) = connected_pair().await;

    let too_big = ClipboardContent::Text("z".repeat(MAX_CLIPBOARD_BYTES + 1));
    assert!(clipboard_messages(&too_big, 1).is_none());

    // Nothing was sent; the connection still carries the next message fine.
    let ok = ClipboardContent::Text("still here".into());
    for msg in clipboard_messages(&ok, 2).unwrap() {
        handle.send(msg).await.unwrap();
    }

    let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
        .await
        .expect("connection should still be alive")
        .expect("stream closed")
        .expect("decode failed");
    match msg {
        WireMessage::ClipboardUpdate { content: ClipboardContent::Text(t) } => {
            assert_eq!(t, "still here")
        }
        other => panic!("expected the follow-up update, got {:?}", other),
    }
}

#[tokio::test]
async fn out_of_order_chunks_are_rejected() {
    let mut reassembly = ClipboardReassembly::begin(
        7,
        openkb_kvm_daemon::net::protocol::ClipboardKind::Text,
        128,
    )
    .unwrap();

    assert!(
        reassembly.accept(7, 1, vec![b'a'; 8], false).is_err(),
        "a chunk out of sequence must be an error, not silently appended"
    );
    assert!(
        reassembly.accept(9, 0, vec![b'a'; 8], false).is_err(),
        "a chunk from a different stream must be rejected"
    );
}
