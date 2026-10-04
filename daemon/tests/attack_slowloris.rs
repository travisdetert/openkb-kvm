//! Attack: hold handshakes open to exhaust the server (plan M5). One address
//! may keep only MAX_PENDING_PER_IP unfinished handshakes; the next connection
//! is closed at once.
#![cfg(unix)]

mod common;

use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use openkb_kvm_daemon::net::server::{PeerServer, MAX_PENDING_PER_IP};

use common::{generate_test_certs, install_crypto};

#[tokio::test]
async fn stalled_handshakes_from_one_address_are_capped() {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let server = PeerServer::new(port, "s".into(), "s.local".into(), 1, 1, "S".into(), cert, key).unwrap();
    let (tx, _rx) = mpsc::channel(16);
    let task = tokio::spawn(async move {
        let _ = server.run(tx).await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Connect and send nothing: each holds a slot.
    let mut stalled = Vec::new();
    for _ in 0..MAX_PENDING_PER_IP {
        stalled.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;

    // One more: the server closes it straight away.
    let mut extra = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(2), extra.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0)) | Ok(Err(_))), "an over-limit connection must be closed at once, got {read:?}");

    // The stalled ones are still waiting (closed only by the 10 s timeout).
    let mut first = stalled.remove(0);
    let pending = tokio::time::timeout(Duration::from_millis(300), first.read(&mut byte)).await;
    assert!(pending.is_err(), "within-limit connections are kept until the handshake timeout");
    task.abort();
}
