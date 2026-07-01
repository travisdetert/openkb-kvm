//! Uses Unix-domain-socket IPC test helpers; not applicable on Windows.
#![cfg(unix)]

mod common;

use std::time::Duration;

use common::{start_test_ipc, IpcClient};

#[tokio::test]
async fn test_broadcast_reaches_all_clients() {
    let (_daemon, sock) = start_test_ipc("broadcast-all").await;

    let mut c1 = IpcClient::connect(&sock).await;
    let mut c2 = IpcClient::connect(&sock).await;
    let mut c3 = IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // One client sends Ping → all 3 should receive Pong (broadcast).
    c1.send(r#"{"type":"Ping"}"#).await;

    let r1 = c1.collect(500).await;
    let r2 = c2.collect(500).await;
    let r3 = c3.collect(500).await;

    assert!(
        r1.iter().any(|r| r["type"] == "Pong"),
        "Client 1 should receive Pong"
    );
    assert!(
        r2.iter().any(|r| r["type"] == "Pong"),
        "Client 2 should receive Pong"
    );
    assert!(
        r3.iter().any(|r| r["type"] == "Pong"),
        "Client 3 should receive Pong"
    );

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_client_disconnect_doesnt_break_others() {
    let (_daemon, sock) = start_test_ipc("broadcast-disc").await;

    let c1 = IpcClient::connect(&sock).await;
    let mut c2 = IpcClient::connect(&sock).await;
    let mut c3 = IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Drop client 1.
    drop(c1);
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Client 2 sends Ping → clients 2 and 3 should still work.
    c2.send(r#"{"type":"Ping"}"#).await;

    let r2 = c2.collect(500).await;
    let r3 = c3.collect(500).await;

    assert!(r2.iter().any(|r| r["type"] == "Pong"));
    assert!(r3.iter().any(|r| r["type"] == "Pong"));

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_malformed_json_doesnt_crash_server() {
    let (_daemon, sock) = start_test_ipc("broadcast-malform").await;

    let mut c1 = IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Send garbage.
    c1.send("this is not json at all!!!").await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Then send a valid request.
    let responses = c1.send_and_collect(r#"{"type":"Ping"}"#, 500).await;
    assert!(
        responses.iter().any(|r| r["type"] == "Pong"),
        "Server should recover and process valid requests after malformed input"
    );

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_rapid_requests() {
    let (_daemon, sock) = start_test_ipc("broadcast-rapid").await;

    let mut client = IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Send 50 Pings in quick succession.
    for _ in 0..50 {
        client.send(r#"{"type":"Ping"}"#).await;
    }

    // Collect all responses.
    let responses = client.collect(2000).await;
    let pong_count = responses.iter().filter(|r| r["type"] == "Pong").count();

    assert_eq!(
        pong_count, 50,
        "Should receive exactly 50 Pongs, got {}",
        pong_count
    );

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_concurrent_requests_from_multiple_clients() {
    let (_daemon, sock) = start_test_ipc("broadcast-concurrent").await;

    let mut c1 = IpcClient::connect(&sock).await;
    let mut c2 = IpcClient::connect(&sock).await;
    let mut c3 = IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // All 3 clients send SimulatePeer simultaneously.
    let sim = |name: &str, addr: &str| {
        format!(
            r#"{{"type":"SimulatePeer","payload":{{"hostname":"{}","address":"{}","screen_width":1920,"screen_height":1080}}}}"#,
            name, addr
        )
    };
    c1.send(&sim("alpha.local", "10.0.0.1")).await;
    c2.send(&sim("beta.local", "10.0.0.2")).await;
    c3.send(&sim("gamma.local", "10.0.0.3")).await;

    // All 3 should receive all PeerDiscovered events (3 peers × broadcast).
    let r1 = c1.collect(1000).await;
    let r2 = c2.collect(1000).await;
    let r3 = c3.collect(1000).await;

    let count_discovered = |responses: &[serde_json::Value]| -> usize {
        responses
            .iter()
            .filter(|r| r["type"] == "PeerDiscovered")
            .count()
    };

    assert_eq!(
        count_discovered(&r1),
        3,
        "Client 1 should see 3 PeerDiscovered events"
    );
    assert_eq!(
        count_discovered(&r2),
        3,
        "Client 2 should see 3 PeerDiscovered events"
    );
    assert_eq!(
        count_discovered(&r3),
        3,
        "Client 3 should see 3 PeerDiscovered events"
    );

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_empty_line_ignored() {
    let (_daemon, sock) = start_test_ipc("broadcast-empty").await;

    let mut client = IpcClient::connect(&sock).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Send empty lines interspersed with valid requests.
    client.send("").await;
    client.send("   ").await;
    client.send(r#"{"type":"Ping"}"#).await;
    client.send("").await;
    client.send(r#"{"type":"Ping"}"#).await;

    let responses = client.collect(500).await;
    let pong_count = responses.iter().filter(|r| r["type"] == "Pong").count();

    assert_eq!(
        pong_count, 2,
        "Should only receive 2 Pongs for the 2 valid Pings, got {}",
        pong_count
    );

    let _ = std::fs::remove_file(&sock);
}
