use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use std::sync::Arc;

use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;
use tokio_util::codec::Framed;
use tracing::{error, info, warn};

use super::codec::MessageCodec;
use crate::input::translate::PeerOs;
use super::protocol::{ClipboardContent, ClipboardFrames, WireMessage};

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
        /// Fingerprint of the certificate the peer presented and proved it holds
        /// the key for in the TLS handshake (TOFU identity; ADR 0038) — not the
        /// self-reported copy in its Hello.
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
    /// A peer has disconnected. `conn_id`: which connection (see below).
    Disconnected { machine_id: String, conn_id: u64 },
    /// A message was received from a peer.
    Message {
        machine_id: String,
        /// The connection it arrived on (`PeerConnectionHandle::conn_id`). The
        /// coordinator ignores events from a connection that is no longer the
        /// peer's current one: a replaced connection's queued messages, or its
        /// late disconnect, used to be attributed to its successor (plan 1.9).
        conn_id: u64,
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
            PeerEvent::Disconnected { machine_id, .. } => {
                f.debug_struct("Disconnected").field("machine_id", machine_id).finish()
            }
            PeerEvent::Message { machine_id, message, .. } => {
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
    /// Unique per connection for the life of the process (plan 1.9).
    pub conn_id: u64,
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

/// Sender to a peer, with three sources the writer task drains in strict order.
///
/// 1. **Priority** — everything the user can feel: input, focus handoff,
///    heartbeat. Always written first.
/// 2. **Clipboard** — at most one job, the latest copy. The writer cuts it into
///    `CLIPBOARD_CHUNK_BYTES` frames as it goes and checks priority between
///    every frame; a newer copy replaces the job mid-stream, which cancels the
///    old transfer (its `ClipboardBegin` supersedes the partial one on the
///    peer).
/// 3. **Bulk** — file-transfer frames.
///
/// Clipboard and bulk also pause for a moment after a handoff (`hold_bulk`),
/// so nothing large is in the way while the cursor is arriving. Together with
/// the small unsent-bytes cap on the socket (`limit_unsent`), a handoff never
/// waits behind more than a few kilobytes of anything.
#[derive(Clone)]
pub struct PeerWriter {
    prio_tx: mpsc::Sender<WireMessage>,
    bulk_tx: mpsc::Sender<WireMessage>,
    slot: Arc<BulkSlot>,
}

/// Shared between a `PeerWriter` and its writer task.
#[derive(Default)]
struct BulkSlot {
    clipboard: std::sync::Mutex<Option<ClipboardJob>>,
    hold_until: std::sync::Mutex<Option<Instant>>,
    wake: Notify,
}

/// The clipboard work pending for one peer: the latest copy, either streamed
/// or — when large — only offered (ADR 0016). Either replaces the other.
enum ClipboardJob {
    Stream { frames: ClipboardFrames, queued_at: Instant },
    Offer(WireMessage),
}

impl BulkSlot {
    /// Time left in a post-handoff hold, if any.
    fn held_for(&self) -> Option<std::time::Duration> {
        let until = (*self.hold_until.lock().unwrap())?;
        until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())
    }

    /// The next frame of the clipboard job, clearing the job after its last.
    fn next_clipboard_frame(&self, peer: &str) -> Option<WireMessage> {
        let mut slot = self.clipboard.lock().unwrap();
        match slot.as_mut()? {
            ClipboardJob::Offer(_) => match slot.take() {
                Some(ClipboardJob::Offer(msg)) => Some(msg),
                _ => None,
            },
            ClipboardJob::Stream { frames, queued_at } => {
                let frame = frames.next();
                if frames.remaining() == 0 {
                    crate::timing::mark("clipboard_sent", format_args!(
                        "to={} bytes={} took_ms={}",
                        peer, frames.content().byte_len(), queued_at.elapsed().as_millis(),
                    ));
                    *slot = None;
                }
                frame
            }
        }
    }

    /// Payload bytes of the clipboard job not yet written.
    fn clipboard_in_flight(&self) -> usize {
        match self.clipboard.lock().unwrap().as_ref() {
            Some(ClipboardJob::Stream { frames, .. }) => frames.remaining(),
            _ => 0,
        }
    }

    /// Replace the clipboard job, noting a transfer it cuts short.
    fn replace_clipboard(&self, job: ClipboardJob) {
        let mut slot = self.clipboard.lock().unwrap();
        if let Some(ClipboardJob::Stream { frames, .. }) = slot.as_ref() {
            if frames.started() && frames.remaining() > 0 {
                crate::timing::mark("clipboard_superseded", format_args!(
                    "id={} unsent_bytes={} of={}",
                    frames.id(), frames.remaining(), frames.content().byte_len(),
                ));
            }
        }
        *slot = Some(job);
        drop(slot);
        self.wake.notify_one();
    }
}

impl PeerWriter {
    /// Stream clipboard content to the peer in the background, replacing (and
    /// so cancelling) any clipboard transfer still in flight. Never blocks.
    pub fn send_clipboard(&self, content: Arc<ClipboardContent>, id: u64) {
        self.slot.replace_clipboard(ClipboardJob::Stream {
            frames: ClipboardFrames::new(content, id),
            queued_at: Instant::now(),
        });
    }

    /// Offer a large clipboard instead of sending it (ADR 0016), replacing —
    /// and so cancelling — any clipboard transfer still in flight.
    pub fn offer_clipboard(&self, content: &ClipboardContent, id: u64, hash: u64) {
        self.slot.replace_clipboard(ClipboardJob::Offer(WireMessage::ClipboardOffer {
            id,
            kind: content.kind(),
            total_bytes: content.byte_len() as u64,
            hash,
        }));
    }

    /// Hold clipboard and bulk frames back for `d` — used right after a focus
    /// handoff, while the cursor is arriving. Priority traffic is unaffected.
    pub fn hold_bulk(&self, d: std::time::Duration) {
        *self.slot.hold_until.lock().unwrap() = Some(Instant::now() + d);
    }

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

/// Cap the bytes a peer socket may hold unsent in the kernel.
///
/// The writer already puts priority frames first, but only among frames it has
/// not written yet. Once bulk data sits in the kernel's send buffer — which
/// auto-tunes to megabytes — a keystroke or handoff written after it waits for
/// all of it to drain. `TCP_NOTSENT_LOWAT` keeps that backlog to a few
/// kilobytes, so priority frames overtake bulk at the socket as well. The
/// writer simply waits for room; throughput on a LAN is unaffected.
pub fn limit_unsent(stream: &TcpStream) {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::os::fd::AsRawFd;
        #[cfg(target_os = "macos")]
        const TCP_NOTSENT_LOWAT: libc::c_int = 0x201;
        #[cfg(target_os = "linux")]
        const TCP_NOTSENT_LOWAT: libc::c_int = 25;
        let bytes: libc::c_int = UNSENT_LIMIT_BYTES as libc::c_int;
        let rc = unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::IPPROTO_TCP,
                TCP_NOTSENT_LOWAT,
                &bytes as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            warn!("Could not limit unsent bytes on peer socket: {}", std::io::Error::last_os_error());
        }
    }
    // Windows has no equivalent option; the priority ordering still applies
    // to every frame not yet written.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = stream;
}

/// Unsent bytes a peer socket may hold (see `limit_unsent`).
#[cfg(any(target_os = "macos", target_os = "linux"))]
const UNSENT_LIMIT_BYTES: usize = 16 * 1024;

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
        static NEXT_CONN_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let conn_id = NEXT_CONN_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        // Two outbound lanes from coordinator → writer task. The bulk lane is
        // deep enough to hold a full chunked clipboard image in flight.
        let (prio_tx, mut prio_rx) = mpsc::channel::<WireMessage>(1024);
        let (bulk_tx, mut bulk_rx) = mpsc::channel::<WireMessage>(1024);
        let slot = Arc::new(BulkSlot::default());
        let write_tx = PeerWriter { prio_tx, bulk_tx, slot: slot.clone() };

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
                                conn_id,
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
                    conn_id,
                })
                .await;
        });

        // Writer task: receive from coordinator → encode and send to peer.
        let writer_machine_id = machine_id.clone();
        let _writer_task = tokio::spawn(async move {
            loop {
                // Strict order, re-decided before every single frame: priority,
                // then (unless held after a handoff) the clipboard job, then
                // file-transfer bulk.
                let held = slot.held_for();
                let next = match prio_rx.try_recv() {
                    Ok(msg) => Some(msg),
                    Err(_) if held.is_some() => None,
                    Err(_) => slot
                        .next_clipboard_frame(&writer_machine_id)
                        .or_else(|| bulk_rx.try_recv().ok()),
                };
                let msg = match next {
                    Some(msg) => msg,
                    // Nothing ready: sleep until something is.
                    None => tokio::select! {
                        biased;
                        msg = prio_rx.recv() => match msg {
                            Some(msg) => msg,
                            None => break,
                        },
                        _ = tokio::time::sleep(held.unwrap_or_default()), if held.is_some() => continue,
                        _ = slot.wake.notified(), if held.is_none() => continue,
                        msg = bulk_rx.recv(), if held.is_none() => match msg {
                            Some(msg) => msg,
                            None => break,
                        },
                    },
                };
                let is_enter = matches!(msg, WireMessage::FocusEnter { .. });
                if let Err(e) = sink.send(msg).await {
                    error!("Error writing to peer {}: {}", writer_machine_id, e);
                    break;
                }
                if is_enter {
                    crate::timing::mark("enter_written", format_args!(
                        "to={} clipboard_in_flight={}",
                        writer_machine_id,
                        slot.clipboard_in_flight(),
                    ));
                }
            }
            info!("Writer task ended for peer {}", writer_machine_id);
        });

        Self {
            conn_id,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::protocol::{CLIPBOARD_CHUNK_BYTES, CLIPBOARD_INLINE_MAX};

    fn big_text(fill: char, len: usize) -> Arc<ClipboardContent> {
        Arc::new(ClipboardContent::Text(std::iter::repeat(fill).take(len).collect()))
    }

    fn writer() -> (PeerWriter, mpsc::Receiver<WireMessage>, mpsc::Receiver<WireMessage>) {
        let (prio_tx, prio_rx) = mpsc::channel(8);
        let (bulk_tx, bulk_rx) = mpsc::channel(8);
        (PeerWriter { prio_tx, bulk_tx, slot: Arc::new(BulkSlot::default()) }, prio_rx, bulk_rx)
    }

    #[test]
    fn a_newer_copy_cancels_the_transfer_in_flight() {
        let (w, _p, _b) = writer();
        w.send_clipboard(big_text('a', CLIPBOARD_CHUNK_BYTES * 4), 1);
        // Begin + one chunk of the first copy go out...
        assert!(matches!(w.slot.next_clipboard_frame("peer"), Some(WireMessage::ClipboardBegin { id: 1, .. })));
        assert!(matches!(w.slot.next_clipboard_frame("peer"), Some(WireMessage::ClipboardChunk { id: 1, seq: 0, .. })));
        // ...then a new copy replaces it: the next frame starts the new stream,
        // and nothing more of the old one is ever sent.
        w.send_clipboard(big_text('b', CLIPBOARD_CHUNK_BYTES * 3), 2);
        let mut ids = Vec::new();
        while let Some(frame) = w.slot.next_clipboard_frame("peer") {
            match frame {
                WireMessage::ClipboardBegin { id, .. } | WireMessage::ClipboardChunk { id, .. } => ids.push(id),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(ids, vec![2, 2, 2, 2], "Begin + 3 chunks of the new copy only");
    }

    #[test]
    fn small_copies_go_inline_and_the_job_clears() {
        let (w, _p, _b) = writer();
        w.send_clipboard(big_text('x', CLIPBOARD_INLINE_MAX), 3);
        assert!(matches!(w.slot.next_clipboard_frame("peer"), Some(WireMessage::ClipboardUpdate { .. })));
        assert!(w.slot.next_clipboard_frame("peer").is_none());
        assert_eq!(w.slot.clipboard_in_flight(), 0);
    }

    #[test]
    fn an_offer_replaces_a_stream_in_flight() {
        let (w, _p, _b) = writer();
        w.send_clipboard(big_text('a', CLIPBOARD_CHUNK_BYTES * 4), 1);
        assert!(matches!(w.slot.next_clipboard_frame("peer"), Some(WireMessage::ClipboardBegin { id: 1, .. })));
        let big = big_text('b', CLIPBOARD_CHUNK_BYTES * 200);
        w.offer_clipboard(&big, 2, 0);
        assert!(matches!(
            w.slot.next_clipboard_frame("peer"),
            Some(WireMessage::ClipboardOffer { id: 2, total_bytes, .. }) if total_bytes == big.byte_len() as u64
        ));
        assert!(w.slot.next_clipboard_frame("peer").is_none(), "an offer is one frame; nothing else follows");
    }

    #[test]
    fn a_handoff_hold_expires() {
        let (w, _p, _b) = writer();
        assert!(w.slot.held_for().is_none());
        w.hold_bulk(std::time::Duration::from_millis(50));
        assert!(w.slot.held_for().is_some());
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(w.slot.held_for().is_none());
    }
}
