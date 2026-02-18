pub mod handler;
pub mod protocol;

use anyhow::Result;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use tracing::{error, info, warn};

use protocol::{DaemonEvent, UiRequest};

/// IPC server that listens for UI connections over a Unix socket.
pub struct IpcServer {
    socket_path: String,
    event_tx: mpsc::Sender<UiRequest>,
}

impl IpcServer {
    pub fn new(socket_path: String, event_tx: mpsc::Sender<UiRequest>) -> Self {
        Self {
            socket_path,
            event_tx,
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
        // Remove stale socket file if it exists.
        let _ = std::fs::remove_file(&self.socket_path);

        // Ensure parent directory exists.
        if let Some(parent) = std::path::Path::new(&self.socket_path).parent() {
            std::fs::create_dir_all(parent)?;
        }

        let listener = UnixListener::bind(&self.socket_path)?;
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
                Ok((stream, _addr)) => {
                    info!("UI client connected");
                    let event_tx = self.event_tx.clone();
                    let mut event_rx = client_tx.subscribe();

                    tokio::spawn(async move {
                        let (reader, mut writer) = stream.into_split();
                        let mut buf_reader = BufReader::new(reader);
                        let mut line = String::new();

                        loop {
                            tokio::select! {
                                // Read requests from UI.
                                result = buf_reader.read_line(&mut line) => {
                                    match result {
                                        Ok(0) => {
                                            info!("UI client disconnected");
                                            break;
                                        }
                                        Ok(_) => {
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
                                            line.clear();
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
