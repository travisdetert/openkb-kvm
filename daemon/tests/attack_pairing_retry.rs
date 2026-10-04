//! Attack: grind the pairing code by abandoning runs (ADR 0041).
//!
//! An interceptor learns a run's code from our reveal before it sends its own.
//! If it could abandon every run whose code did not match the other screen and
//! start another, it would eventually win. Against the real daemon, this test
//! plays that interceptor: commit, collect the daemon's reveal, send a bad
//! reveal, reconnect, repeat. The daemon may give out only
//! MAX_UNFINISHED_RUNS reveals in total.
#![cfg(unix)]

mod common;

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use rustls::pki_types::ServerName;
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;

use openkb_kvm_daemon::input::translate::PeerOs;
use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::PeerStream;
use openkb_kvm_daemon::net::protocol::WireMessage;
use openkb_kvm_daemon::security::pairing::MAX_UNFINISHED_RUNS;

use common::{generate_test_certs, install_crypto};

const PORT: u16 = 29877;

/// The protocol's commitment, computed independently of the daemon's code.
fn commit(nonce: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"openkb-kvm pairing commit v1\n");
    h.update(nonce);
    h.finalize().into()
}

/// One abandoned run. Returns whether the daemon revealed its nonce.
async fn one_run(attempt: usize) -> bool {
    let (cert, key) = generate_test_certs();
    let config = openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap();
    let Ok(stream) = TcpStream::connect(("127.0.0.1", PORT)).await else { return false };
    let name = ServerName::try_from("openkb-kvm.local").unwrap();
    let Ok(tls) = TlsConnector::from(Arc::new(config)).connect(name, stream).await else { return false };
    let mut framed = Framed::new(PeerStream::ClientTls(tls), MessageCodec);
    framed
        .send(WireMessage::Hello {
            machine_id: format!("attacker-{attempt}"),
            hostname: "victim-b.local".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: String::new(),
            os: PeerOs::MacOs,
        })
        .await
        .unwrap();
    let my_nonce = [attempt as u8; 32];
    framed.send(WireMessage::PairCommit { commitment: commit(&my_nonce) }).await.unwrap();

    let mut revealed = false;
    let deadline = tokio::time::sleep(Duration::from_millis(1500));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            msg = framed.next() => match msg {
                Some(Ok(WireMessage::PairReveal { .. })) => {
                    revealed = true;
                    // The code is known now; it "doesn't match", so abandon.
                    let _ = framed.send(WireMessage::PairReveal { nonce: [0xEE; 32] }).await;
                }
                Some(Ok(_)) => continue,
                _ => break, // dropped
            },
        }
    }
    revealed
}

#[tokio::test]
async fn abandoned_pairing_runs_cannot_be_retried_indefinitely() {
    install_crypto();
    let dir = tempfile::tempdir().unwrap();
    let socket = std::env::temp_dir().join(format!("okb-attack-{}.sock", std::process::id()));
    let mut daemon = tokio::process::Command::new(env!("CARGO_BIN_EXE_openkb-kvm-daemon"))
        .args(["--config-dir", dir.path().to_str().unwrap(), "--port", &PORT.to_string(), "--no-discovery"])
        .arg("--socket")
        .arg(&socket)
        .env("RUST_LOG", "warn")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    // Wait for the listener.
    for _ in 0..50 {
        if TcpStream::connect(("127.0.0.1", PORT)).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let mut reveals = 0;
    for attempt in 0..(MAX_UNFINISHED_RUNS + 5) {
        if one_run(attempt).await {
            reveals += 1;
        }
    }
    let _ = daemon.kill().await;
    let _ = std::fs::remove_file(&socket);
    assert!(reveals >= 1, "the daemon never paired at all — the test is not exercising the exchange");
    assert_eq!(reveals, MAX_UNFINISHED_RUNS, "the daemon kept revealing after abandoned runs");
}
