//! Uses Unix-domain-socket IPC test helpers; not applicable on Windows.
#![cfg(unix)]

use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn auth_line() -> String {
    format!("{{\"type\":\"Authenticate\",\"payload\":{{\"token\":\"{}\"}}}}\n", TEST_TOKEN)
}

/// Helper: find the socket path (matches daemon's default).
fn socket_path() -> String {
    let tmpdir = std::env::var("TMPDIR")
        .unwrap_or_else(|_| "/tmp".to_string());
    format!("{}/openkb-kvm-test.sock", tmpdir.trim_end_matches('/'))
}

/// Helper: start the daemon in-process for testing.
async fn start_test_daemon(socket_path: &str) -> tokio::task::JoinHandle<()> {
    use tokio::sync::mpsc;

    let socket_path = socket_path.to_string();
    tokio::spawn(async move {
        let (ui_request_tx, mut ui_request_rx) = mpsc::channel(256);
        let (broadcast_tx, broadcast_rx) = mpsc::channel(256);

        // We need to import the daemon crate's IPC server and handler.
        // Since this is an integration test, we use the binary's modules.
        let ipc_server = openkb_kvm_daemon::ipc::IpcServer::new(
            socket_path,
            ui_request_tx,
            openkb_kvm_daemon::ipc::auth::IpcToken::parse(TEST_TOKEN).unwrap(),
        );

        tokio::spawn(async move {
            let _ = ipc_server.run(broadcast_rx).await;
        });

        let handler = openkb_kvm_daemon::ipc::handler::RequestHandler::new(
            "test-machine-id".to_string(),
            "test-host".to_string(),
            broadcast_tx,
        );

        while let Some(request) = ui_request_rx.recv().await {
            handler.handle(request).await;
        }
    })
}

/// Helper: connect to the daemon and exchange messages.
async fn connect_and_send(
    socket_path: &str,
    request: &str,
) -> Vec<serde_json::Value> {
    let stream = UnixStream::connect(socket_path).await.unwrap();
    let (reader, mut writer) = stream.into_split();
    writer.write_all(auth_line().as_bytes()).await.unwrap();
    let mut buf_reader = BufReader::new(reader);

    writer
        .write_all(format!("{}\n", request).as_bytes())
        .await
        .unwrap();

    // Collect responses for a short window.
    let mut responses = Vec::new();
    let mut line = String::new();

    let timeout = tokio::time::sleep(Duration::from_millis(500));
    tokio::pin!(timeout);

    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            responses.push(val);
                        }
                        line.clear();
                    }
                    Err(_) => break,
                }
            }
            _ = &mut timeout => break,
        }
    }

    responses
}

#[tokio::test]
async fn test_ping_pong() {
    let sock = socket_path();
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let responses = connect_and_send(&sock, r#"{"type":"Ping"}"#).await;

    assert!(!responses.is_empty(), "Should receive at least one response");
    assert_eq!(responses[0]["type"], "Pong");

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_get_status() {
    let sock = format!("{}-status", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let responses = connect_and_send(&sock, r#"{"type":"GetStatus"}"#).await;

    assert!(!responses.is_empty());
    let status = &responses[0];
    assert_eq!(status["type"], "Status");
    assert_eq!(status["payload"]["running"], true);
    assert_eq!(status["payload"]["machine_id"], "test-machine-id");
    assert_eq!(status["payload"]["hostname"], "test-host");

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_simulate_peer_appears_in_device_list() {
    let sock = format!("{}-simpeer", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Connect a client.
    let stream = UnixStream::connect(&sock).await.unwrap();
    let (reader, mut writer) = stream.into_split();
    writer.write_all(auth_line().as_bytes()).await.unwrap();
    let mut buf_reader = BufReader::new(reader);

    // Step 1: Simulate a peer.
    let sim_req = r#"{"type":"SimulatePeer","payload":{"hostname":"test-peer.local","address":"10.0.0.50","screen_width":2560,"screen_height":1440}}"#;
    writer.write_all(format!("{}\n", sim_req).as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Read events (PeerDiscovered + PeerConnected).
    let mut events = Vec::new();
    let mut line = String::new();
    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            events.push(val);
                        }
                        line.clear();
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => break,
        }
    }

    let discovered = events.iter().find(|e| e["type"] == "PeerDiscovered");
    assert!(discovered.is_some(), "Should receive PeerDiscovered event");
    assert_eq!(discovered.unwrap()["payload"]["hostname"], "test-peer.local");
    assert_eq!(discovered.unwrap()["payload"]["connected"], true);

    let connected = events.iter().find(|e| e["type"] == "PeerConnected");
    assert!(connected.is_some(), "Should receive PeerConnected event");

    let peer_machine_id = connected.unwrap()["payload"]["machine_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Step 2: GetDevices should now include the simulated peer.
    let dev_req = r#"{"type":"GetDevices"}"#;
    writer.write_all(format!("{}\n", dev_req).as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    events.clear();
    line.clear();
    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            events.push(val);
                        }
                        line.clear();
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => break,
        }
    }

    let device_list = events.iter().find(|e| e["type"] == "DeviceList");
    assert!(device_list.is_some(), "Should receive DeviceList event");
    let devices = device_list.unwrap()["payload"]["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1, "Should have exactly 1 device");
    assert_eq!(devices[0]["hostname"], "test-peer.local");
    assert_eq!(devices[0]["screen_width"], 2560);

    // Step 3: Disconnect the peer.
    let disc_req = format!(
        r#"{{"type":"SimulatePeerDisconnect","payload":{{"machine_id":"{}"}}}}"#,
        peer_machine_id
    );
    writer.write_all(format!("{}\n", disc_req).as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    events.clear();
    line.clear();
    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            events.push(val);
                        }
                        line.clear();
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => break,
        }
    }

    let disconnected = events.iter().find(|e| e["type"] == "PeerDisconnected");
    assert!(disconnected.is_some(), "Should receive PeerDisconnected event");

    // Step 4: GetDevices should be empty again.
    let dev_req = r#"{"type":"GetDevices"}"#;
    writer.write_all(format!("{}\n", dev_req).as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    events.clear();
    line.clear();
    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            events.push(val);
                        }
                        line.clear();
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => break,
        }
    }

    let device_list = events.iter().find(|e| e["type"] == "DeviceList");
    assert!(device_list.is_some());
    let devices = device_list.unwrap()["payload"]["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 0, "Should have 0 devices after disconnect");

    let _ = std::fs::remove_file(&sock);
}

#[tokio::test]
async fn test_multiple_peers() {
    let sock = format!("{}-multi", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let stream = UnixStream::connect(&sock).await.unwrap();
    let (reader, mut writer) = stream.into_split();
    writer.write_all(auth_line().as_bytes()).await.unwrap();
    let mut buf_reader = BufReader::new(reader);

    // Add 3 peers.
    for (i, name) in ["alpha", "beta", "gamma"].iter().enumerate() {
        let req = format!(
            r#"{{"type":"SimulatePeer","payload":{{"hostname":"{}.local","address":"10.0.0.{}","screen_width":1920,"screen_height":1080}}}}"#,
            name,
            10 + i
        );
        writer.write_all(format!("{}\n", req).as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Drain discovery/connection events.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut line = String::new();
    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => { line.clear(); }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => break,
        }
    }

    // GetDevices should return all 3.
    writer.write_all(b"{\"type\":\"GetDevices\"}\n").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut events = Vec::new();
    line.clear();
    loop {
        tokio::select! {
            result = buf_reader.read_line(&mut line) => {
                match result {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                            events.push(val);
                        }
                        line.clear();
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => break,
        }
    }

    let device_list = events.iter().find(|e| e["type"] == "DeviceList").unwrap();
    let devices = device_list["payload"]["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 3, "Should have 3 devices");

    let hostnames: Vec<&str> = devices.iter().map(|d| d["hostname"].as_str().unwrap()).collect();
    assert!(hostnames.contains(&"alpha.local"));
    assert!(hostnames.contains(&"beta.local"));
    assert!(hostnames.contains(&"gamma.local"));

    let _ = std::fs::remove_file(&sock);
}

/// Read whatever the server sends within `ms`, and whether it closed on us.
async fn read_for(stream: UnixStream, ms: u64) -> (Vec<String>, bool) {
    let mut reader = BufReader::new(stream);
    let mut lines = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_millis(ms));
    tokio::pin!(deadline);
    loop {
        let mut line = String::new();
        tokio::select! {
            r = reader.read_line(&mut line) => match r {
                Ok(0) | Err(_) => return (lines, true),
                Ok(_) => lines.push(line),
            },
            _ = &mut deadline => return (lines, false),
        }
    }
}

#[tokio::test]
async fn a_client_without_the_token_gets_nothing_and_is_closed() {
    let sock = format!("{}-noauth", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Straight to a request, as an outside program would.
    let mut stream = UnixStream::connect(&sock).await.unwrap();
    stream.write_all(b"{\"type\":\"GetStatus\"}\n").await.unwrap();
    let (lines, closed) = read_for(stream, 800).await;
    assert!(lines.is_empty(), "unauthenticated client got: {lines:?}");
    assert!(closed, "unauthenticated client was left connected");
}

#[tokio::test]
async fn a_wrong_token_is_rejected() {
    let sock = format!("{}-badauth", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut stream = UnixStream::connect(&sock).await.unwrap();
    let wrong = auth_line().replace("0123", "3210");
    stream.write_all(wrong.as_bytes()).await.unwrap();
    stream.write_all(b"{\"type\":\"GetStatus\"}\n").await.unwrap();
    let (lines, closed) = read_for(stream, 800).await;
    assert!(lines.is_empty() && closed, "{lines:?} closed={closed}");
}

#[tokio::test]
async fn the_right_token_gets_answers() {
    let sock = format!("{}-goodauth", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut stream = UnixStream::connect(&sock).await.unwrap();
    stream.write_all(auth_line().as_bytes()).await.unwrap();
    stream.write_all(b"{\"type\":\"GetStatus\"}\n").await.unwrap();
    let (lines, _) = read_for(stream, 800).await;
    assert!(lines.iter().any(|l| l.contains("\"Status\"")), "{lines:?}");
}

#[tokio::test]
async fn an_endless_line_closes_the_client() {
    let sock = format!("{}-longline", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut stream = UnixStream::connect(&sock).await.unwrap();
    stream.write_all(auth_line().as_bytes()).await.unwrap();
    // 2 MiB with no newline: more than the 1 MiB a request may be.
    let junk = vec![b'x'; 2 * 1024 * 1024];
    let _ = stream.write_all(&junk).await;
    let (_, closed) = read_for(stream, 1500).await;
    assert!(closed, "an over-long request line did not close the client");
}

#[cfg(unix)]
#[tokio::test]
async fn the_socket_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let sock = format!("{}-perms", socket_path());
    let _daemon = start_test_daemon(&sock).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}
