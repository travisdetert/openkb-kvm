pub mod auth;
pub mod handler;
pub mod protocol;
pub mod transport;

use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tracing::{error, info, warn};

use auth::IpcToken;
use protocol::{DaemonEvent, UiRequest};
use transport::IpcListener;

/// A request line longer than this closes the client (ADR 0025).
const MAX_LINE_BYTES: u64 = 1024 * 1024;

/// A client must authenticate within this long of connecting.
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);

/// The only message accepted before authentication.
#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
enum AuthRequest {
    Authenticate { token: String },
}

/// Read one line of at most `MAX_LINE_BYTES`. `Ok(None)` at end of stream;
/// an error for an over-long line.
async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut String,
) -> std::io::Result<Option<()>> {
    line.clear();
    let n = (&mut *reader).take(MAX_LINE_BYTES + 1).read_line(line).await?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > MAX_LINE_BYTES && !line.ends_with('\n') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request line too long"));
    }
    Ok(Some(()))
}

/// IPC server that listens for UI connections over a Unix socket.
pub struct IpcServer {
    socket_path: String,
    event_tx: mpsc::Sender<UiRequest>,
    token: IpcToken,
}

impl IpcServer {
    pub fn new(socket_path: String, event_tx: mpsc::Sender<UiRequest>, token: IpcToken) -> Self {
        Self {
            socket_path,
            event_tx,
            token,
        }
    }

    pub fn socket_path(&self) -> &str {
        &self.socket_path
    }

    /// Start the IPC server. Returns a receiver for daemon events that should
    /// be broadcast to all connected UI clients.
    pub async fn run(
        self,
        mut broadcast_rx: mpsc::Receiver<DaemonEvent>,
    ) -> Result<()> {
        // Bind the platform-appropriate transport (Unix socket / named pipe):
        // 0600, and only clients running as this user (ADR 0025).
        let mut listener = IpcListener::bind(&self.socket_path)?;
        info!("IPC server listening on {}", self.socket_path);

        // Track connected UI clients for broadcasting.
        let (client_tx, _client_rx) = tokio::sync::broadcast::channel::<String>(256);
        let client_tx_clone = client_tx.clone();

        // Broadcast daemon events to all connected clients.
        tokio::spawn(async move {
            while let Some(event) = broadcast_rx.recv().await {
                if let Ok(json) = serde_json::to_string(&event) {
                    let _ = client_tx_clone.send(json);
                }
            }
        });

        loop {
            match listener.accept().await {
                Ok(stream) => {
                    let event_tx = self.event_tx.clone();
                    let client_tx = client_tx.clone();
                    let token = self.token.clone();

                    tokio::spawn(async move {
                        let (reader, mut writer) = tokio::io::split(stream);
                        let mut buf_reader = BufReader::new(reader);
                        let mut line = String::new();

                        // Authenticate first: no events go out and no request is
                        // accepted until the client has shown the token.
                        let first = tokio::time::timeout(AUTH_TIMEOUT, read_bounded_line(&mut buf_reader, &mut line)).await;
                        let authenticated = matches!(first, Ok(Ok(Some(()))))
                            && matches!(
                                serde_json::from_str::<AuthRequest>(line.trim()),
                                Ok(AuthRequest::Authenticate { token: t }) if token.matches(&t)
                            );
                        if !authenticated {
                            warn!("IPC client rejected: did not authenticate");
                            return;
                        }
                        info!("UI client connected");
                        let mut event_rx = client_tx.subscribe();

                        loop {
                            tokio::select! {
                                // Read requests from UI.
                                result = read_bounded_line(&mut buf_reader, &mut line) => {
                                    match result {
                                        Ok(None) => {
                                            info!("UI client disconnected");
                                            break;
                                        }
                                        Ok(Some(())) => {
                                            let trimmed = line.trim();
                                            if !trimmed.is_empty() {
                                                match serde_json::from_str::<UiRequest>(trimmed) {
                                                    Ok(request) => {
                                                        if let Err(e) = event_tx.send(request).await {
                                                            error!("Failed to forward UI request: {}", e);
                                                            break;
                                                        }
                                                    }
                                                    Err(e) => {
                                                        warn!("Invalid UI request: {}", e);
                                                    }
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            error!("Error reading from UI client: {}", e);
                                            break;
                                        }
                                    }
                                }
                                // Write events to UI.
                                result = event_rx.recv() => {
                                    match result {
                                        Ok(json) => {
                                            let msg = format!("{}\n", json);
                                            if let Err(e) = writer.write_all(msg.as_bytes()).await {
                                                error!("Error writing to UI client: {}", e);
                                                break;
                                            }
                                        }
                                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                                            warn!("UI client lagged by {} messages", n);
                                        }
                                        Err(_) => break,
                                    }
                                }
                            }
                        }
                    });
                }
                Err(e) => {
                    error!("Failed to accept UI connection: {}", e);
                }
            }
        }
    }
}
