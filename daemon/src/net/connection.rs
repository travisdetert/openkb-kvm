use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::codec::Framed;
use tracing::{error, info, warn};

use super::codec::MessageCodec;
use crate::input::translate::PeerOs;
use super::protocol::WireMessage;

/// TLS-wrapped stream that can be either a client or server TLS connection.
pub enum PeerStream {
    ClientTls(tokio_rustls::client::TlsStream<TcpStream>),
    ServerTls(tokio_rustls::server::TlsStream<TcpStream>),
}

impl AsyncRead for PeerStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            PeerStream::ClientTls(s) => Pin::new(s).poll_read(cx, buf),
            PeerStream::ServerTls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for PeerStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            PeerStream::ClientTls(s) => Pin::new(s).poll_write(cx, buf),
            PeerStream::ServerTls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            PeerStream::ClientTls(s) => Pin::new(s).poll_flush(cx),
            PeerStream::ServerTls(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            PeerStream::ClientTls(s) => Pin::new(s).poll_shutdown(cx),
            PeerStream::ServerTls(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Events sent from peer connection handlers to the coordinator.
pub enum PeerEvent {
    /// A handshake completed (inbound or outbound). The coordinator should call
    /// `PeerConnectionHandle::spawn` with the framed stream.
    HandshakeComplete {
        machine_id: String,
        hostname: String,
        address: String,
        screen_width: u32,
        screen_height: u32,
        /// The peer's OS, so forwarded shortcuts can be translated to what that
        /// platform actually means by them (`input::translate`).
        peer_os: PeerOs,
        /// The peer's self-reported TLS certificate fingerprint (TOFU identity).
        cert_fingerprint: String,
        framed: Framed<PeerStream, MessageCodec>,
        /// True if we initiated the connection (client), false if peer connected to us (server).
        is_initiator: bool,
    },
    /// An inbound handshake failed (TLS or protocol error).
    HandshakeFailed { address: String },
    /// An outbound attempt to reach a known peer failed on every address. The
    /// coordinator clears its `connecting` guard so the next attempt can run.
    /// Distinct from `HandshakeFailed`: an unreachable address is a network
    /// fact, not evidence of a TLS or version problem.
    ConnectFailed { machine_id: String },
    /// A peer has disconnected.
    Disconnected { machine_id: String },
    /// A message was received from a peer.
    Message {
        machine_id: String,
        message: WireMessage,
    },
}

impl std::fmt::Debug for PeerEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PeerEvent::HandshakeComplete { machine_id, hostname, address, screen_width, screen_height, cert_fingerprint, is_initiator, .. } => {
                f.debug_struct("HandshakeComplete")
                    .field("machine_id", machine_id)
                    .field("hostname", hostname)
                    .field("address", address)
                    .field("screen_width", screen_width)
                    .field("screen_height", screen_height)
                    .field("cert_fingerprint", cert_fingerprint)
                    .field("is_initiator", is_initiator)
                    .finish()
            }
            PeerEvent::HandshakeFailed { address } => {
                f.debug_struct("HandshakeFailed").field("address", address).finish()
            }
            PeerEvent::ConnectFailed { machine_id } => {
                f.debug_struct("ConnectFailed").field("machine_id", machine_id).finish()
            }
            PeerEvent::Disconnected { machine_id } => {
                f.debug_struct("Disconnected").field("machine_id", machine_id).finish()
            }
            PeerEvent::Message { machine_id, message } => {
                f.debug_struct("Message")
                    .field("machine_id", machine_id)
                    .field("message", message)
                    .finish()
            }
        }
    }
}

/// Handle to a live peer connection. Dropping this will cancel the tasks.
pub struct PeerConnectionHandle {
    pub machine_id: String,
    pub hostname: String,
    pub address: String,
    pub screen_width: u32,
    pub screen_height: u32,
    /// The peer's OS. Drives keyboard translation on every forwarded keystroke.
    pub peer_os: PeerOs,
    pub last_heartbeat: Instant,
    /// Send outbound messages to the peer. Prefer `send()`, which routes to the
    /// right lane; this is exposed for tasks that own a clone of the sender.
    pub write_tx: PeerWriter,
    _reader_task: JoinHandle<()>,
    _writer_task: JoinHandle<()>,
}

/// Two-lane sender to a peer.
///
/// Everything the user can feel — input, focus handoff, heartbeat — goes down
/// the priority lane. Bulk payloads (clipboard images, file chunks) go down the
/// bulk lane, and the writer task always drains priority first. Without this,
/// a multi-megabyte clipboard image queued just before an edge crossing would
/// delay every keystroke behind it.
#[derive(Clone)]
pub struct PeerWriter {
    prio_tx: mpsc::Sender<WireMessage>,
    bulk_tx: mpsc::Sender<WireMessage>,
}

impl PeerWriter {
    pub async fn send(&self, msg: WireMessage) -> Result<(), mpsc::error::SendError<WireMessage>> {
        if msg.is_latency_critical() {
            self.prio_tx.send(msg).await
        } else {
            self.bulk_tx.send(msg).await
        }
    }

    /// Enqueue a bulk message without waiting for capacity. Used for clipboard
    /// streaming, where blocking the coordinator to wait on a backed-up bulk
    /// lane would defeat the point; a full lane means the peer is already
    /// behind, and dropping a superseded clipboard payload is correct.
    pub fn try_send_bulk(&self, msg: WireMessage) -> Result<(), mpsc::error::TrySendError<WireMessage>> {
        self.bulk_tx.try_send(msg)
    }
}

impl PeerConnectionHandle {
    /// Spawn reader/writer tasks for a framed TLS connection that has already
    /// completed the Hello/HelloAck handshake.
    pub fn spawn(
        machine_id: String,
        hostname: String,
        address: String,
        screen_width: u32,
        screen_height: u32,
        peer_os: PeerOs,
        framed: Framed<PeerStream, MessageCodec>,
        coordinator_tx: mpsc::Sender<PeerEvent>,
    ) -> Self {
        let (mut sink, mut stream) = framed.split();

        // Two outbound lanes from coordinator → writer task. The bulk lane is
        // deep enough to hold a full chunked clipboard image in flight.
        let (prio_tx, mut prio_rx) = mpsc::channel::<WireMessage>(1024);
        let (bulk_tx, mut bulk_rx) = mpsc::channel::<WireMessage>(1024);
        let write_tx = PeerWriter { prio_tx, bulk_tx };

        // Reader task: decode messages from peer → coordinator.
        let reader_machine_id = machine_id.clone();
        let reader_coord_tx = coordinator_tx.clone();
        let disconnect_tx = coordinator_tx;
        let _reader_task = tokio::spawn(async move {
            while let Some(result) = stream.next().await {
                match result {
                    Ok(msg) => {
                        if matches!(msg, WireMessage::FocusEnter { .. }) {
                            crate::timing::mark("enter_read", format_args!(
                                "from={} coordinator_backlog={}",
                                reader_machine_id,
                                reader_coord_tx.max_capacity() - reader_coord_tx.capacity(),
                            ));
                        }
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
            loop {
                // `biased` makes this a strict priority drain rather than a
                // random pick: bulk is only considered when priority is empty,
                // and it is re-checked between every single bulk frame.
                let msg = tokio::select! {
                    biased;
                    Some(msg) = prio_rx.recv() => msg,
                    Some(msg) = bulk_rx.recv() => msg,
                    else => break,
                };
                let is_enter = matches!(msg, WireMessage::FocusEnter { .. });
                if let Err(e) = sink.send(msg).await {
                    error!("Error writing to peer {}: {}", writer_machine_id, e);
                    break;
                }
                if is_enter {
                    crate::timing::mark("enter_written", format_args!(
                        "to={} bulk_waiting={}", writer_machine_id, bulk_rx.len(),
                    ));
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
            peer_os,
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
