use std::time::Instant;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::codec::Framed;
use tracing::{error, info, warn};

use super::codec::MessageCodec;
use super::protocol::WireMessage;

/// Events sent from peer connection handlers to the coordinator.
#[derive(Debug)]
pub enum PeerEvent {
    /// A handshake completed (inbound or outbound). The coordinator should call
    /// `PeerConnectionHandle::spawn` with the framed stream.
    HandshakeComplete {
        machine_id: String,
        hostname: String,
        address: String,
        screen_width: u32,
        screen_height: u32,
        framed: Framed<TcpStream, MessageCodec>,
    },
    /// A peer has disconnected.
    Disconnected { machine_id: String },
    /// A message was received from a peer.
    Message {
        machine_id: String,
        message: WireMessage,
    },
}

/// Handle to a live peer connection. Dropping this will cancel the tasks.
pub struct PeerConnectionHandle {
    pub machine_id: String,
    pub hostname: String,
    pub address: String,
    pub screen_width: u32,
    pub screen_height: u32,
    pub last_heartbeat: Instant,
    /// Send outbound messages to the peer.
    pub write_tx: mpsc::Sender<WireMessage>,
    _reader_task: JoinHandle<()>,
    _writer_task: JoinHandle<()>,
}

impl PeerConnectionHandle {
    /// Spawn reader/writer tasks for a framed TCP connection that has already
    /// completed the Hello/HelloAck handshake.
    pub fn spawn(
        machine_id: String,
        hostname: String,
        address: String,
        screen_width: u32,
        screen_height: u32,
        framed: Framed<TcpStream, MessageCodec>,
        coordinator_tx: mpsc::Sender<PeerEvent>,
    ) -> Self {
        let (sink, mut stream) = framed.split();

        // Channel for outbound messages from coordinator → writer task.
        let (write_tx, mut write_rx) = mpsc::channel::<WireMessage>(256);

        // Reader task: decode messages from peer → coordinator.
        let reader_machine_id = machine_id.clone();
        let reader_coord_tx = coordinator_tx.clone();
        let disconnect_tx = coordinator_tx;
        let _reader_task = tokio::spawn(async move {
            while let Some(result) = stream.next().await {
                match result {
                    Ok(msg) => {
                        if reader_coord_tx
                            .send(PeerEvent::Message {
                                machine_id: reader_machine_id.clone(),
                                message: msg,
                            })
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) => {
                        warn!("Error reading from peer {}: {}", reader_machine_id, e);
                        break;
                    }
                }
            }
            info!("Reader task ended for peer {}", reader_machine_id);
            let _ = disconnect_tx
                .send(PeerEvent::Disconnected {
                    machine_id: reader_machine_id,
                })
                .await;
        });

        // Writer task: receive from coordinator → encode and send to peer.
        let writer_machine_id = machine_id.clone();
        let _writer_task = tokio::spawn(async move {
            let mut sink = sink;
            while let Some(msg) = write_rx.recv().await {
                if let Err(e) = sink.send(msg).await {
                    error!("Error writing to peer {}: {}", writer_machine_id, e);
                    break;
                }
            }
            info!("Writer task ended for peer {}", writer_machine_id);
        });

        Self {
            machine_id,
            hostname,
            address,
            screen_width,
            screen_height,
            last_heartbeat: Instant::now(),
            write_tx,
            _reader_task,
            _writer_task,
        }
    }

    /// Send a message to the peer.
    pub async fn send(&self, msg: WireMessage) -> Result<(), mpsc::error::SendError<WireMessage>> {
        self.write_tx.send(msg).await
    }

    pub fn is_alive(&self) -> bool {
        self.last_heartbeat.elapsed() < std::time::Duration::from_secs(6)
    }

    pub fn update_heartbeat(&mut self) {
        self.last_heartbeat = Instant::now();
    }
}

impl Drop for PeerConnectionHandle {
    fn drop(&mut self) {
        self._reader_task.abort();
        self._writer_task.abort();
    }
}
