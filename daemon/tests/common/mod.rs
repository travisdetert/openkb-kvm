#![allow(dead_code)]

use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Generate a self-signed Ed25519 certificate and key PEM for testing.
pub fn generate_test_certs() -> (String, String) {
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

/// Install the rustls ring crypto provider (idempotent).
pub fn install_crypto() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Unique socket path for a test to avoid conflicts.
pub fn socket_path(test_name: &str) -> String {
    let tmpdir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    format!(
        "{}/openkb-kvm-test-{}.sock",
        tmpdir.trim_end_matches('/'),
        test_name
    )
}

/// The IPC token every test server uses (ADR 0025): 64 hex characters.
pub const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

pub fn test_token() -> openkb_kvm_daemon::ipc::auth::IpcToken {
    openkb_kvm_daemon::ipc::auth::IpcToken::parse(TEST_TOKEN).unwrap()
}

/// The first line every client must send.
pub fn auth_line() -> String {
    format!("{{\"type\":\"Authenticate\",\"payload\":{{\"token\":\"{}\"}}}}\n", TEST_TOKEN)
}

/// Connected IPC client with split reader/writer.
pub struct IpcClient {
    pub reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    pub writer: tokio::net::unix::OwnedWriteHalf,
}

impl IpcClient {
    pub async fn connect(path: &str) -> Self {
        let stream = UnixStream::connect(path).await.unwrap();
        let (reader, mut writer) = stream.into_split();
        writer.write_all(auth_line().as_bytes()).await.unwrap();
        Self {
            reader: BufReader::new(reader),
            writer,
        }
    }

    /// Send a JSON request line.
    pub async fn send(&mut self, request: &str) {
        self.writer
            .write_all(format!("{}\n", request).as_bytes())
            .await
            .unwrap();
    }

    /// Collect JSON responses within a timeout window.
    pub async fn collect(&mut self, timeout_ms: u64) -> Vec<serde_json::Value> {
        let mut responses = Vec::new();
        let mut line = String::new();
        let timeout = tokio::time::sleep(Duration::from_millis(timeout_ms));
        tokio::pin!(timeout);

        loop {
            tokio::select! {
                result = self.reader.read_line(&mut line) => {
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

    /// Send a request and collect responses.
    pub async fn send_and_collect(
        &mut self,
        request: &str,
        timeout_ms: u64,
    ) -> Vec<serde_json::Value> {
        self.send(request).await;
        self.collect(timeout_ms).await
    }
}

/// Start a test daemon with IPC server and request handler.
/// Returns the join handle and lets the caller connect clients.
pub async fn start_test_ipc(test_name: &str) -> (JoinHandle<()>, String) {
    let sock = socket_path(test_name);
    let _ = std::fs::remove_file(&sock);

    let sock_clone = sock.clone();
    let handle = tokio::spawn(async move {
        let (ui_request_tx, mut ui_request_rx) = mpsc::channel(256);
        let (broadcast_tx, broadcast_rx) = mpsc::channel(256);

        let ipc_server =
            openkb_kvm_daemon::ipc::IpcServer::new(sock_clone, ui_request_tx, test_token());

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
    });

    // Wait for server to start listening.
    tokio::time::sleep(Duration::from_millis(200)).await;
    (handle, sock)
}

/// Drain events from an mpsc channel with a timeout.
pub async fn drain_events<T>(rx: &mut mpsc::Receiver<T>, timeout_ms: u64) -> Vec<T> {
    let mut events = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_millis(timeout_ms));
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            item = rx.recv() => {
                match item {
                    Some(event) => events.push(event),
                    None => break,
                }
            }
            _ = &mut deadline => break,
        }
    }
    events
}
