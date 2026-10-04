//! Clipboard sharing.
//!
//! Two rules govern this module, and both exist to keep clipboard sync
//! invisible to the user:
//!
//! 1. **Nothing here ever runs on the coordinator's event loop.** Reading,
//!    PNG-encoding, decoding, hashing and writing the system clipboard all
//!    happen on dedicated threads. A megabyte-scale image must never be able
//!    to stall input forwarding.
//! 2. **Change detection is native, not content polling.** Each platform has a
//!    cheap "did the clipboard change?" signal; we use it and only touch the
//!    actual content when the answer is yes. Re-reading and re-encoding an
//!    image every tick is a CPU burn the user pays for in fan noise.


use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{debug, error, warn};

use crate::net::protocol::{ClipboardContent, ClipboardKind, MAX_CLIPBOARD_BYTES};

/// Event emitted when the local clipboard content changes.
pub struct ClipboardChangeEvent {
    pub content: ClipboardContent,
    /// `hash_content(&content)`, already computed by the watcher.
    pub hash: u64,
}

/// How many recently-written payloads the echo suppressor remembers.
const RECENT_SUPPRESS_SLOTS: usize = 16;

/// Remembers content we wrote to the local clipboard on a peer's behalf, so the
/// watcher recognises the resulting change as an echo and does not broadcast it
/// straight back.
///
/// This is a small set rather than a single slot. With three or more machines,
/// or a quick burst of copies, a one-slot suppressor gets overwritten before
/// the echo it was recording actually arrives — and the update then ping-pongs
/// around the mesh forever.
#[derive(Default)]
pub struct EchoSuppressor {
    recent: Mutex<VecDeque<Written>>,
}

/// One write we made on a peer's behalf.
struct Written {
    hash: u64,
    /// Image dimensions, for recognising an image echo whose bytes changed.
    dims: Option<(u32, u32)>,
    at: std::time::Instant,
}

/// How long after our own image write a same-sized image counts as its echo.
///
/// An image does not survive the system clipboard byte for byte: macOS hands it
/// back colour-converted, so the re-encoded PNG — and its hash — differ from what
/// we wrote. Matching on hash alone let a copied screenshot circle the mesh about
/// 25 times a second, each lap a full PNG decode and encode on every machine: the
/// daemons pegged four cores and cursor forwarding stuttered behind them.
const IMAGE_ECHO_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

impl EchoSuppressor {
    /// Record content we are about to write locally. Hashing large payloads is
    /// not cheap, so this is only ever called from the clipboard writer thread.
    pub fn remember(&self, content: &ClipboardContent) {
        let hash = hash_content(content);
        let dims = match content {
            ClipboardContent::Image { width, height, .. } => Some((*width, *height)),
            ClipboardContent::Text(_) => None,
        };
        let mut recent = self.recent.lock().unwrap();
        if let Some(w) = recent.iter_mut().find(|w| w.hash == hash) {
            w.at = std::time::Instant::now();
            return;
        }
        if recent.len() == RECENT_SUPPRESS_SLOTS {
            recent.pop_front();
        }
        recent.push_back(Written { hash, dims, at: std::time::Instant::now() });
    }

    /// Expect content we have not written ourselves: a peer's offered
    /// clipboard (ADR 0016) that may still reach the system clipboard another
    /// way — Universal Clipboard delivered one within two seconds — and must
    /// then not be taken for a new local copy and offered straight back.
    pub fn expect_hash(&self, hash: u64) {
        let mut recent = self.recent.lock().unwrap();
        if let Some(w) = recent.iter_mut().find(|w| w.hash == hash) {
            w.at = std::time::Instant::now();
            return;
        }
        if recent.len() == RECENT_SUPPRESS_SLOTS {
            recent.pop_front();
        }
        recent.push_back(Written { hash, dims: None, at: std::time::Instant::now() });
    }

    /// Is `content` (hashing to `hash`) an echo of our own write? Exact match
    /// first; for an image, also a same-sized image within `IMAGE_ECHO_WINDOW`
    /// of writing one, since the clipboard round-trip changes its bytes.
    fn take_echo(&self, content: &ClipboardContent, hash: u64) -> bool {
        if self.take(hash) {
            return true;
        }
        let ClipboardContent::Image { width, height, .. } = content else {
            return false;
        };
        let mut recent = self.recent.lock().unwrap();
        match recent
            .iter()
            .position(|w| w.dims == Some((*width, *height)) && w.at.elapsed() <= IMAGE_ECHO_WINDOW)
        {
            Some(pos) => {
                recent.remove(pos);
                true
            }
            None => false,
        }
    }

    /// Consume a suppression entry, if present. Returns true when this content
    /// is an echo of our own write and should not be re-broadcast.
    fn take(&self, hash: u64) -> bool {
        let mut recent = self.recent.lock().unwrap();
        match recent.iter().position(|w| w.hash == hash) {
            Some(pos) => {
                recent.remove(pos);
                true
            }
            None => false,
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.recent.lock().unwrap().len()
    }
}

/// Writes peer clipboard content to the local clipboard, off the event loop.
///
/// Callers hand content to `queue_write` and it returns immediately; the PNG
/// decode and the platform clipboard call happen on a dedicated thread.
pub struct ClipboardManager {
    write_tx: std::sync::mpsc::Sender<ClipboardContent>,
}

impl ClipboardManager {
    pub fn new(suppressor: Arc<EchoSuppressor>) -> Result<Self> {
        // Probe access up front so the platform adapter can report clipboard
        // availability honestly, rather than discovering the failure later on
        // a background thread where nobody is listening.
        arboard::Clipboard::new()
            .map_err(|e| anyhow::anyhow!("Failed to initialize clipboard: {}", e))?;

        let (write_tx, write_rx) = std::sync::mpsc::channel::<ClipboardContent>();

        std::thread::Builder::new()
            .name("clipboard-writer".into())
            .spawn(move || {
                let mut clipboard = match arboard::Clipboard::new() {
                    Ok(cb) => cb,
                    Err(e) => {
                        error!("Failed to create clipboard in writer thread: {}", e);
                        return;
                    }
                };

                while let Ok(content) = write_rx.recv() {
                    // Coalesce: if newer content arrived while we were busy,
                    // only the newest matters. Skipped payloads are never
                    // written, so they cannot produce an echo and do not need
                    // to be remembered.
                    let mut content = content;
                    while let Ok(newer) = write_rx.try_recv() {
                        content = newer;
                    }

                    suppressor.remember(&content);
                    let started = std::time::Instant::now();
                    if let Err(e) = write_content(&mut clipboard, &content) {
                        warn!("Failed to write clipboard content: {}", e);
                    }
                    crate::timing::mark("clipboard_written", format_args!(
                        "bytes={} hash={:x} took_ms={}",
                        content.byte_len(), hash_content(&content), started.elapsed().as_millis(),
                    ));
                }
                debug!("Clipboard writer thread stopping");
            })
            .map_err(|e| anyhow::anyhow!("Failed to spawn clipboard writer thread: {}", e))?;

        Ok(Self { write_tx })
    }

    /// Queue peer clipboard content for the local clipboard. Never blocks.
    pub fn queue_write(&self, content: ClipboardContent) {
        if self.write_tx.send(content).is_err() {
            warn!("Clipboard writer thread is gone; dropping update");
        }
    }
}

fn write_content(clipboard: &mut arboard::Clipboard, content: &ClipboardContent) -> Result<()> {
    if content.is_clear() {
        // A peer's clipboard was cleared (or turned concealed): drop what it
        // shared with us.
        return clipboard.clear().map_err(|e| anyhow::anyhow!("Clipboard clear error: {}", e));
    }
    match content {
        ClipboardContent::Text(text) => clipboard
            .set_text(text.to_owned())
            .map_err(|e| anyhow::anyhow!("Clipboard write error: {}", e)),
        ClipboardContent::Image { png_data, .. } => {
            let (width, height, rgba) = decode_png_to_rgba(png_data)?;
            let img = arboard::ImageData {
                width,
                height,
                bytes: std::borrow::Cow::Owned(rgba),
            };
            clipboard
                .set_image(img)
                .map_err(|e| anyhow::anyhow!("Clipboard image write error: {}", e))
        }
    }
}

/// Encode raw RGBA pixel data to PNG.
fn encode_rgba_to_png(width: usize, height: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let mut buf = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut buf);
    encoder
        .write_image(rgba, width as u32, height as u32, image::ColorType::Rgba8.into())
        .map_err(|e| anyhow::anyhow!("PNG encode error: {}", e))?;
    Ok(buf)
}

/// Decode PNG data to raw RGBA pixels. Returns (width, height, rgba_bytes).
fn decode_png_to_rgba(png_data: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    let img = image::load_from_memory_with_format(png_data, image::ImageFormat::Png)
        .map_err(|e| anyhow::anyhow!("PNG decode error: {}", e))?;
    let rgba = img.to_rgba8();
    Ok((rgba.width() as usize, rgba.height() as usize, rgba.into_raw()))
}

fn hash_content(content: &ClipboardContent) -> u64 {
    let mut hasher = DefaultHasher::new();
    match content {
        ClipboardContent::Text(text) => {
            0u8.hash(&mut hasher); // discriminant
            text.hash(&mut hasher);
        }
        ClipboardContent::Image { png_data, width, height } => {
            1u8.hash(&mut hasher); // discriminant
            png_data.hash(&mut hasher);
            width.hash(&mut hasher);
            height.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Watches the system clipboard for local changes and emits them on a channel.
pub struct ClipboardWatcher {
    suppressor: Arc<EchoSuppressor>,
    last: Arc<Mutex<Option<ClipboardContent>>>,
    /// Hash of `last` (0 when empty), readable without cloning the content.
    last_hash: Arc<std::sync::atomic::AtomicU64>,
}

impl ClipboardWatcher {
    pub fn new(suppressor: Arc<EchoSuppressor>) -> Self {
        Self {
            suppressor,
            last: Arc::new(Mutex::new(None)),
            last_hash: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// The most recent local clipboard content, already encoded for the wire.
    ///
    /// Lets a newly connected peer be brought up to date without re-reading or
    /// re-encoding anything — which is also why a machine that copies an image
    /// while a peer is offline still pastes correctly once it reconnects.
    pub fn current(&self) -> Option<ClipboardContent> {
        self.last.lock().unwrap().clone()
    }

    /// Hash of `current()`, cheaply.
    pub fn current_hash(&self) -> Option<u64> {
        Some(self.last_hash.load(std::sync::atomic::Ordering::SeqCst)).filter(|h| *h != 0)
    }

    /// Start the clipboard watch loop on a dedicated thread.
    pub fn start(&self, tx: mpsc::Sender<ClipboardChangeEvent>) {
        let suppressor = self.suppressor.clone();
        let last = self.last.clone();
        let shared_hash = self.last_hash.clone();

        std::thread::Builder::new()
            .name("clipboard-watcher".into())
            .spawn(move || {
                let clipboard = match arboard::Clipboard::new() {
                    Ok(cb) => cb,
                    Err(e) => {
                        error!("Failed to create clipboard in watcher thread: {}", e);
                        return;
                    }
                };
                let mut state = WatchState {
                    clipboard,
                    suppressor,
                    last,
                    last_hash: 0,
                    shared_hash,
                    tx,
                };

                // Seed the cache with whatever is already on the clipboard, but
                // do not broadcast it — it predates the daemon and is not a
                // change the user just made.
                state.poll_once(false);

                watch_loop(&mut state);
            })
            .expect("failed to spawn clipboard watcher thread");
    }
}

/// Reassembles one peer's chunked clipboard payload.
///
/// Every bound here is checked against the declared size *before* allocating,
/// because the sender is remote: a peer that lies about `total_bytes` or
/// replays chunks must not be able to grow this buffer without limit.
pub struct ClipboardReassembly {
    id: u64,
    kind: ClipboardKind,
    expected: usize,
    next_seq: u32,
    buf: Vec<u8>,
}

impl ClipboardReassembly {
    /// Start a new stream, or `None` if the declared size is over the limit.
    pub fn begin(id: u64, kind: ClipboardKind, total_bytes: u64) -> Option<Self> {
        if total_bytes > MAX_CLIPBOARD_BYTES as u64 {
            return None;
        }
        let expected = total_bytes as usize;
        Some(Self {
            id,
            kind,
            expected,
            next_seq: 0,
            buf: Vec::with_capacity(expected),
        })
    }

    /// Accept the next chunk. Returns the finished content on the last chunk,
    /// `None` while more is expected, and an error on a malformed stream (which
    /// the caller should treat as fatal for this stream).
    pub fn accept(
        &mut self,
        id: u64,
        seq: u32,
        data: Vec<u8>,
        last: bool,
    ) -> Result<Option<ClipboardContent>> {
        if id != self.id {
            anyhow::bail!("chunk for stream {} arrived during stream {}", id, self.id);
        }
        if seq != self.next_seq {
            anyhow::bail!("out-of-order chunk: expected seq {}, got {}", self.next_seq, seq);
        }
        if self.buf.len() + data.len() > self.expected {
            anyhow::bail!(
                "stream overruns its declared size of {} bytes",
                self.expected
            );
        }

        self.buf.extend_from_slice(&data);
        self.next_seq += 1;

        if !last {
            return Ok(None);
        }
        if self.buf.len() != self.expected {
            anyhow::bail!(
                "stream ended at {} bytes, expected {}",
                self.buf.len(),
                self.expected
            );
        }
        ClipboardContent::from_parts(self.kind, std::mem::take(&mut self.buf)).map(Some)
    }
}

/// The clipboard subsystem as a platform adapter needs it: the writer thread,
/// the watcher, and the echo suppressor that ties them together.
pub struct ClipboardSubsystem {
    manager: ClipboardManager,
    watcher: ClipboardWatcher,
}

impl ClipboardSubsystem {
    /// Returns `None` when the platform clipboard is unavailable; clipboard
    /// sharing is then simply disabled rather than failing the daemon.
    pub fn new() -> Option<Self> {
        let suppressor = Arc::new(EchoSuppressor::default());
        match ClipboardManager::new(suppressor.clone()) {
            Ok(manager) => {
                debug!("Clipboard subsystem initialized");
                Some(Self {
                    manager,
                    watcher: ClipboardWatcher::new(suppressor),
                })
            }
            Err(e) => {
                warn!("Failed to initialize clipboard: {}. Clipboard sharing disabled.", e);
                None
            }
        }
    }

    pub fn start(&self, tx: mpsc::Sender<ClipboardChangeEvent>) {
        self.watcher.start(tx);
    }

    pub fn queue_write(&self, content: ClipboardContent) {
        self.manager.queue_write(content);
    }

    pub fn current(&self) -> Option<ClipboardContent> {
        self.watcher.current()
    }

    pub fn current_hash(&self) -> Option<u64> {
        self.watcher.current_hash()
    }

    /// See `EchoSuppressor::expect_hash`.
    pub fn expect(&self, hash: u64) {
        self.watcher.suppressor.expect_hash(hash);
    }
}

/// Shared read/dedupe/emit step used by every platform's watch loop.
struct WatchState {
    clipboard: arboard::Clipboard,
    suppressor: Arc<EchoSuppressor>,
    last: Arc<Mutex<Option<ClipboardContent>>>,
    last_hash: u64,
    /// `last_hash`, published for `ClipboardWatcher::current_hash`.
    shared_hash: Arc<std::sync::atomic::AtomicU64>,
    tx: mpsc::Sender<ClipboardChangeEvent>,
}

impl WatchState {
    /// Read the clipboard once and, if the content is genuinely new and not an
    /// echo of our own write, cache it and emit a change event.
    ///
    /// Returns false when the receiving channel has closed and the watcher
    /// should stop.
    fn poll_once(&mut self, emit: bool) -> bool {
        let clipboard = &mut self.clipboard;
        let content = match to_share(settled_marker(marker, std::thread::sleep), || read_current(clipboard)) {
            Some(c) => c,
            None => return true,
        };

        let content_hash = hash_content(&content);
        if content_hash == self.last_hash {
            return true;
        }
        self.last_hash = content_hash;

        if content.is_clear() {
            // Nothing to bring a new peer up to date with; peers that have
            // what we last shared are told to drop it (below).
            *self.last.lock().unwrap() = None;
            self.shared_hash.store(0, std::sync::atomic::Ordering::SeqCst);
        }

        if self.suppressor.take_echo(&content, content_hash) {
            crate::timing::mark("clipboard_echo_suppressed", format_args!("bytes={} hash={:x}", content.byte_len(), content_hash));
            // We wrote this ourselves on a peer's behalf. Cache it so a new
            // peer still gets the right content, but do not echo it back.
            *self.last.lock().unwrap() = Some(content);
            self.shared_hash.store(content_hash, std::sync::atomic::Ordering::SeqCst);
            debug!("Clipboard change suppressed (echo from peer write)");
            return true;
        }

        *self.last.lock().unwrap() = Some(content.clone());
        self.shared_hash.store(content_hash, std::sync::atomic::Ordering::SeqCst);

        if !emit {
            return true;
        }

        debug!("Local clipboard changed ({})", describe(&content));
        crate::timing::mark("clipboard_local_change", format_args!("bytes={} hash={:x}", content.byte_len(), content_hash));
        if self.tx.blocking_send(ClipboardChangeEvent { content, hash: content_hash }).is_err() {
            debug!("Clipboard watcher channel closed, stopping");
            return false;
        }
        true
    }
}

fn describe(content: &ClipboardContent) -> String {
    match content {
        ClipboardContent::Text(t) => format!("{} chars text", t.chars().count()),
        ClipboardContent::Image { png_data, width, height } => {
            format!("{}x{} image ({} bytes PNG)", width, height, png_data.len())
        }
    }
}

/// Read the clipboard, preferring an image, and enforce the payload cap.
fn read_current(clipboard: &mut arboard::Clipboard) -> Option<ClipboardContent> {
    let content = match clipboard.get_image() {
        Ok(img) => match encode_rgba_to_png(img.width, img.height, &img.bytes) {
            Ok(png_data) => ClipboardContent::Image {
                png_data,
                width: img.width as u32,
                height: img.height as u32,
            },
            Err(e) => {
                warn!("Failed to encode clipboard image as PNG: {}", e);
                read_text(clipboard)?
            }
        },
        Err(_) => read_text(clipboard)?,
    };

    // Skip rather than truncate: a partial image on the peer's clipboard would
    // be worse than leaving the previous content in place.
    if content.byte_len() > MAX_CLIPBOARD_BYTES {
        debug!(
            "Clipboard payload of {} bytes exceeds the {} byte limit; not sharing it",
            content.byte_len(),
            MAX_CLIPBOARD_BYTES
        );
        return None;
    }
    Some(content)
}

fn read_text(clipboard: &mut arboard::Clipboard) -> Option<ClipboardContent> {
    match clipboard.get_text() {
        Ok(text) if !text.is_empty() => Some(ClipboardContent::Text(text)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Concealed and empty clipboards (docs/security/pre-production-plan.md, H4)
// ---------------------------------------------------------------------------

/// What the clipboard holds, decided before its content is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Normal,
    /// Nothing on the clipboard — e.g. a password manager clearing it.
    Empty,
    /// Content its owner marked as not to be shared or recorded: a password
    /// manager's copy (macOS `org.nspasteboard.ConcealedType`/`TransientType`,
    /// Windows `ExcludeClipboardContentFromMonitorProcessing`, X11
    /// `x-kde-passwordManagerHint`).
    Concealed,
}

/// How long an empty clipboard must stay empty before it counts as cleared.
///
/// Every write empties the clipboard and then fills it — macOS's screenshot
/// tool, any app's copy, and our own write of a peer's content — so a watcher
/// can catch it empty for a moment. Propagating that as a clear wiped the copy
/// that was just being made: a screenshot on one Mac was sent to another,
/// whose write of it looked empty for an instant, so it sent the first a clear
/// and the screenshot vanished before it could be pasted (2026-10-03). A
/// password manager's timed clear stays empty, so it still propagates.
pub(crate) const EMPTY_SETTLE: std::time::Duration = std::time::Duration::from_millis(500);

/// The marker, with an empty reading confirmed after `EMPTY_SETTLE` (the
/// clock and the probe are parameters so this is testable).
pub(crate) fn settled_marker(probe: impl Fn() -> Marker, sleep: impl Fn(std::time::Duration)) -> Marker {
    let first = probe();
    if first != Marker::Empty {
        return first;
    }
    sleep(EMPTY_SETTLE);
    probe()
}

/// What to send peers for the clipboard's current state, or None to send
/// nothing. A concealed clipboard is never read at all; it and an empty one
/// become a clear, so that what we shared earlier does not outlive its
/// source on every peer. Until 2026-10-03 passwords went to every paired
/// peer and stayed there after the password manager cleared them. Pure.
pub(crate) fn to_share(marker: Marker, read: impl FnOnce() -> Option<ClipboardContent>) -> Option<ClipboardContent> {
    match marker {
        Marker::Concealed => {
            debug!("Clipboard content is marked concealed (password manager); not sharing it");
            Some(ClipboardContent::clear())
        }
        Marker::Empty => Some(ClipboardContent::clear()),
        Marker::Normal => read(),
    }
}

/// macOS: the general pasteboard's declared types.
#[cfg(target_os = "macos")]
fn marker() -> Marker {
    use std::ffi::c_void;
    type Id = *mut c_void;
    type Sel = *mut c_void;
    extern "C" {
        fn objc_getClass(name: *const u8) -> Id;
        fn sel_registerName(name: *const u8) -> Sel;
        // Declared exactly as watch_loop declares it (one symbol, one
        // signature); only its address is used, cast to exact types below.
        fn objc_msgSend(receiver: *mut c_void, sel: *mut c_void, ...) -> isize;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    // objc_msgSend must be called through its exact signature: passing
    // arguments through a variadic declaration is wrong on Apple Silicon.
    type Send0 = unsafe extern "C" fn(Id, Sel) -> Id;
    type SendCount = unsafe extern "C" fn(Id, Sel) -> usize;
    type SendStr = unsafe extern "C" fn(Id, Sel, *const u8) -> Id;
    type SendBool = unsafe extern "C" fn(Id, Sel, Id) -> u8;
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let msg = objc_msgSend as *const ();
        let send0: Send0 = std::mem::transmute(msg);
        let send_count: SendCount = std::mem::transmute(msg);
        let send_str: SendStr = std::mem::transmute(msg);
        let send_bool: SendBool = std::mem::transmute(msg);

        let pasteboard = send0(objc_getClass(c"NSPasteboard".as_ptr().cast()), sel_registerName(c"generalPasteboard".as_ptr().cast()));
        let types = send0(pasteboard, sel_registerName(c"types".as_ptr().cast()));
        let result = if types.is_null() || send_count(types, sel_registerName(c"count".as_ptr().cast())) == 0 {
            Marker::Empty
        } else {
            let ns_string = objc_getClass(c"NSString".as_ptr().cast());
            let from_utf8 = sel_registerName(c"stringWithUTF8String:".as_ptr().cast());
            let contains = sel_registerName(c"containsObject:".as_ptr().cast());
            let concealed = [c"org.nspasteboard.ConcealedType", c"org.nspasteboard.TransientType"]
                .iter()
                .any(|name| send_bool(types, contains, send_str(ns_string, from_utf8, name.as_ptr().cast())) != 0);
            if concealed {
                Marker::Concealed
            } else {
                Marker::Normal
            }
        };
        objc_autoreleasePoolPop(pool);
        result
    }
}

/// Windows: the registered exclusion format, and the format count.
#[cfg(target_os = "windows")]
fn marker() -> Marker {
    use windows::core::w;
    use windows::Win32::System::DataExchange::{CountClipboardFormats, IsClipboardFormatAvailable, RegisterClipboardFormatW};
    unsafe {
        if CountClipboardFormats() == 0 {
            return Marker::Empty;
        }
        let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if exclude != 0 && IsClipboardFormatAvailable(exclude).is_ok() {
            return Marker::Concealed;
        }
    }
    Marker::Normal
}

/// Linux/X11: the CLIPBOARD selection's owner and its TARGETS.
#[cfg(target_os = "linux")]
fn marker() -> Marker {
    use std::cell::RefCell;
    thread_local! {
        static PROBE: RefCell<Option<x11_probe::Probe>> = const { RefCell::new(None) };
    }
    PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        if probe.is_none() {
            *probe = x11_probe::Probe::new().ok();
        }
        match probe.as_ref().map(|p| p.marker()) {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                debug!("Clipboard TARGETS probe failed ({}); reconnecting next time", e);
                *probe = None;
                Marker::Normal
            }
            None => Marker::Normal,
        }
    })
}

#[cfg(target_os = "linux")]
mod x11_probe {
    use super::Marker;
    use std::time::{Duration, Instant};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, WindowClass,
    };
    use x11rb::protocol::Event;
    use x11rb::rust_connection::RustConnection;
    use x11rb::CURRENT_TIME;

    pub struct Probe {
        conn: RustConnection,
        window: u32,
        clipboard: Atom,
        targets: Atom,
        property: Atom,
        hint: Atom,
    }

    impl Probe {
        pub fn new() -> anyhow::Result<Self> {
            let (conn, screen) = x11rb::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let window = conn.generate_id()?;
            conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0,
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
            let atom = |name: &[u8]| -> anyhow::Result<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
            let probe = Self {
                clipboard: atom(b"CLIPBOARD")?,
                targets: atom(b"TARGETS")?,
                property: atom(b"OPENKB_TARGETS")?,
                hint: atom(b"x-kde-passwordManagerHint")?,
                conn,
                window,
            };
            probe.conn.flush()?;
            Ok(probe)
        }

        pub fn marker(&self) -> anyhow::Result<Marker> {
            if self.conn.get_selection_owner(self.clipboard)?.reply()?.owner == x11rb::NONE {
                return Ok(Marker::Empty);
            }
            self.conn.convert_selection(self.window, self.clipboard, self.targets, self.property, CURRENT_TIME)?;
            self.conn.flush()?;
            // The owner answers asynchronously; bound the wait so a stuck owner
            // cannot stall the watcher.
            let deadline = Instant::now() + Duration::from_millis(200);
            loop {
                match self.conn.poll_for_event()? {
                    Some(Event::SelectionNotify(e)) if e.requestor == self.window => {
                        if e.property == x11rb::NONE {
                            return Ok(Marker::Normal);
                        }
                        break;
                    }
                    Some(_) => continue,
                    None if Instant::now() > deadline => return Ok(Marker::Normal),
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            let reply = self.conn.get_property(true, self.window, self.property, AtomEnum::ATOM, 0, 1024)?.reply()?;
            let concealed = reply.value32().into_iter().flatten().any(|a| a == self.hint);
            Ok(if concealed { Marker::Concealed } else { Marker::Normal })
        }
    }
}

// ---------------------------------------------------------------------------
// Platform-native change detection
// ---------------------------------------------------------------------------

/// macOS: `NSPasteboard.changeCount` is a single `objc_msgSend`, so it can be
/// polled at frame rate essentially for free. Clipboard content is only read
/// when the count actually moves, which means copying an image costs one encode
/// rather than one encode every tick.
#[cfg(target_os = "macos")]
fn watch_loop(state: &mut WatchState) {
    use std::ffi::c_void;
    use std::time::Duration;

    extern "C" {
        fn objc_getClass(name: *const u8) -> *mut c_void;
        fn objc_msgSend(receiver: *mut c_void, sel: *mut c_void, ...) -> isize;
        fn sel_registerName(name: *const u8) -> *mut c_void;
    }

    let pasteboard = unsafe {
        let cls = objc_getClass(b"NSPasteboard\0".as_ptr());
        let sel = sel_registerName(b"generalPasteboard\0".as_ptr());
        objc_msgSend(cls, sel) as *mut c_void
    };
    let change_count_sel = unsafe { sel_registerName(b"changeCount\0".as_ptr()) };

    let mut last_change_count: isize = unsafe { objc_msgSend(pasteboard, change_count_sel) };
    debug!(
        "macOS clipboard watcher started (initial changeCount={})",
        last_change_count
    );

    loop {
        std::thread::sleep(Duration::from_millis(16));

        let current_count: isize = unsafe { objc_msgSend(pasteboard, change_count_sel) };
        if current_count == last_change_count {
            continue;
        }
        last_change_count = current_count;

        if !state.poll_once(true) {
            return;
        }
    }
}

/// Windows: `GetClipboardSequenceNumber` is the direct equivalent of the macOS
/// change count — a cheap counter that increments on every clipboard write.
#[cfg(target_os = "windows")]
fn watch_loop(state: &mut WatchState) {
    use std::time::Duration;
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

    let mut last_seq = unsafe { GetClipboardSequenceNumber() };
    debug!("Windows clipboard watcher started (initial sequence={})", last_seq);

    loop {
        std::thread::sleep(Duration::from_millis(16));

        let current_seq = unsafe { GetClipboardSequenceNumber() };
        if current_seq == last_seq {
            continue;
        }
        last_seq = current_seq;

        if !state.poll_once(true) {
            return;
        }
    }
}

/// Linux/X11: XFIXES delivers a selection-owner-changed event, so the watcher
/// blocks until the clipboard actually changes and burns no CPU at idle.
/// Falls back to content polling when XFIXES is unavailable (bare X server, or
/// a Wayland session without Xwayland).
#[cfg(target_os = "linux")]
fn watch_loop(state: &mut WatchState) {
    match xfixes_watch_loop(state) {
        Ok(()) => {}
        Err(e) => {
            warn!(
                "XFIXES clipboard notification unavailable ({}); falling back to polling",
                e
            );
            polling_watch_loop(state);
        }
    }
}

#[cfg(target_os = "linux")]
fn xfixes_watch_loop(state: &mut WatchState) -> Result<()> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xfixes::{self, SelectionEventMask};
    use x11rb::protocol::xproto::ConnectionExt as XprotoConnectionExt;
    use x11rb::protocol::Event;

    let (conn, screen_num) = x11rb::connect(None)?;
    // XFIXES must be version-negotiated before any of its requests are used.
    xfixes::query_version(&conn, 5, 0)?.reply()?;

    let root = conn.setup().roots[screen_num].root;
    let clipboard_atom = conn.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;

    let mask = SelectionEventMask::SET_SELECTION_OWNER
        | SelectionEventMask::SELECTION_WINDOW_DESTROY
        | SelectionEventMask::SELECTION_CLIENT_CLOSE;
    xfixes::select_selection_input(&conn, root, clipboard_atom, mask)?.check()?;
    conn.flush()?;

    debug!("Linux clipboard watcher started (XFIXES selection notification)");

    loop {
        match conn.wait_for_event()? {
            Event::XfixesSelectionNotify(_) => {
                if !state.poll_once(true) {
                    return Ok(());
                }
            }
            _ => continue,
        }
    }
}

/// Last-resort watcher for platforms with no change signal. Kept deliberately
/// slow: without a cheap change check, every tick costs a full clipboard read
/// (and a PNG encode when an image is on the clipboard).
#[cfg(target_os = "linux")]
fn polling_watch_loop(state: &mut WatchState) {
    use std::time::Duration;

    loop {
        std::thread::sleep(Duration::from_millis(250));
        if !state.poll_once(true) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {

    // -- Concealed and empty clipboards (H4) --

    /// Prints what the real clipboard is marked as. Driven by hand: put a
    /// concealed / plain / empty item on the clipboard, then run with
    /// `--ignored --nocapture` (docs/security/pre-production-plan.md, H4).
    #[test]
    #[ignore]
    fn live_marker() {
        println!("LIVE_MARKER={:?}", marker());
    }

    /// The bug: a write empties the clipboard for an instant before filling
    /// it. That moment must not become a clear sent to peers.
    #[test]
    fn a_momentary_empty_during_a_write_is_not_a_clear() {
        let readings = std::cell::RefCell::new(vec![Marker::Normal, Marker::Empty]); // popped from the end
        let slept = std::cell::Cell::new(std::time::Duration::ZERO);
        let m = settled_marker(|| readings.borrow_mut().pop().unwrap(), |d| slept.set(d));
        assert_eq!(m, Marker::Normal, "refilled by the time we look again");
        assert_eq!(slept.get(), EMPTY_SETTLE);
    }

    #[test]
    fn a_clipboard_that_stays_empty_is_a_clear() {
        let m = settled_marker(|| Marker::Empty, |_| {});
        assert_eq!(m, Marker::Empty);
        assert!(to_share(m, || None).unwrap().is_clear());
    }

    #[test]
    fn non_empty_readings_are_not_delayed() {
        let slept = std::cell::Cell::new(false);
        assert_eq!(settled_marker(|| Marker::Concealed, |_| slept.set(true)), Marker::Concealed);
        assert!(!slept.get());
    }

    #[test]
    fn concealed_clipboard_is_never_read_and_clears_peers() {
        let shared = to_share(Marker::Concealed, || panic!("a concealed clipboard must not even be read"));
        assert!(shared.unwrap().is_clear());
    }

    #[test]
    fn emptied_clipboard_clears_peers() {
        let shared = to_share(Marker::Empty, || panic!("nothing to read"));
        assert!(shared.unwrap().is_clear());
    }

    #[test]
    fn normal_clipboard_is_read_and_shared() {
        let shared = to_share(Marker::Normal, || Some(text("hello")));
        assert!(matches!(shared, Some(ClipboardContent::Text(t)) if t == "hello"));
        assert!(to_share(Marker::Normal, || None).is_none(), "unsupported content is not shared");
    }

    #[test]
    fn a_clear_is_empty_text_on_the_wire() {
        assert!(matches!(ClipboardContent::clear(), ClipboardContent::Text(t) if t.is_empty()));
        assert!(!text("x").is_clear());
        assert!(!image(vec![1]).is_clear());
    }

    use super::*;

    fn text(s: &str) -> ClipboardContent {
        ClipboardContent::Text(s.into())
    }

    fn image(bytes: Vec<u8>) -> ClipboardContent {
        ClipboardContent::Image { png_data: bytes, width: 10, height: 20 }
    }

    // -- Hashing --

    #[test]
    fn test_hash_content_deterministic() {
        assert_eq!(hash_content(&text("hello world")), hash_content(&text("hello world")));
    }

    #[test]
    fn test_hash_content_different_inputs_differ() {
        assert_ne!(hash_content(&text("hello")), hash_content(&text("world")));
    }

    #[test]
    fn test_hash_content_unicode() {
        assert_eq!(hash_content(&text("こんにちは")), hash_content(&text("こんにちは")));
        assert_ne!(hash_content(&text("こんにちは")), hash_content(&text("さようなら")));
    }

    #[test]
    fn test_hash_content_text_vs_image_differ() {
        assert_ne!(hash_content(&text("data")), hash_content(&image(b"data".to_vec())));
    }

    #[test]
    fn test_hash_content_image_deterministic() {
        assert_eq!(hash_content(&image(vec![1, 2, 3])), hash_content(&image(vec![1, 2, 3])));
    }

    #[test]
    fn test_hash_content_whitespace_sensitive() {
        assert_ne!(hash_content(&text("hello")), hash_content(&text("hello ")));
        assert_ne!(hash_content(&text("hello")), hash_content(&text(" hello")));
    }

    // -- Echo suppression --

    fn sized_image(bytes: &[u8], w: u32, h: u32) -> ClipboardContent {
        ClipboardContent::Image { png_data: bytes.to_vec(), width: w, height: h }
    }

    #[test]
    fn an_offered_clipboard_arriving_another_way_is_an_echo() {
        // A peer offered this content (ADR 0016); Universal Clipboard then
        // wrote the same bytes here. That is not a new local copy.
        let s = EchoSuppressor::default();
        let offered = text("the copy made on another Mac");
        s.expect_hash(hash_content(&offered));
        assert!(s.take_echo(&offered, hash_content(&offered)));
        // Consumed: copying the same text again later is a genuine copy.
        assert!(!s.take_echo(&offered, hash_content(&offered)));
    }

    #[test]
    fn an_image_echo_is_caught_even_when_its_bytes_changed() {
        // What we wrote vs what the clipboard hands back after colour conversion.
        let s = EchoSuppressor::default();
        s.remember(&sized_image(b"written-png", 2880, 1800));
        let back = sized_image(b"reencoded-png-differs", 2880, 1800);
        assert!(s.take_echo(&back, hash_content(&back)));
        // Consumed: a second copy is a genuine new copy.
        assert!(!s.take_echo(&back, hash_content(&back)));
    }

    #[test]
    fn a_different_sized_image_is_not_an_echo() {
        let s = EchoSuppressor::default();
        s.remember(&sized_image(b"a", 2880, 1800));
        let other = sized_image(b"b", 1024, 768);
        assert!(!s.take_echo(&other, hash_content(&other)));
    }

    #[test]
    fn text_still_needs_an_exact_match() {
        let s = EchoSuppressor::default();
        s.remember(&text("peer wrote this"));
        let edited = text("peer wrote this!");
        assert!(!s.take_echo(&edited, hash_content(&edited)));
    }

    #[test]
    fn suppressor_starts_empty() {
        let s = EchoSuppressor::default();
        assert!(!s.take(hash_content(&text("anything"))));
    }

    #[test]
    fn suppressor_consumes_a_remembered_write() {
        let s = EchoSuppressor::default();
        let c = text("from peer");
        s.remember(&c);
        assert!(s.take(hash_content(&c)));
        // Consumed: a second, genuinely-user-initiated copy of the same text
        // must be broadcast rather than swallowed.
        assert!(!s.take(hash_content(&c)));
    }

    #[test]
    fn suppressor_ignores_unrelated_content() {
        let s = EchoSuppressor::default();
        s.remember(&text("peer wrote this"));
        assert!(!s.take(hash_content(&text("user typed this"))));
    }

    /// The regression that a single-slot suppressor cannot survive: several
    /// peer writes land before any of their echoes come back.
    #[test]
    fn suppressor_handles_interleaved_writes_from_multiple_peers() {
        let s = EchoSuppressor::default();
        let a = text("from machine A");
        let b = image(vec![9, 9, 9]);
        let c = text("from machine C");

        s.remember(&a);
        s.remember(&b);
        s.remember(&c);

        // Echoes arrive out of order; every one must still be recognised.
        assert!(s.take(hash_content(&b)));
        assert!(s.take(hash_content(&a)));
        assert!(s.take(hash_content(&c)));
    }

    #[test]
    fn suppressor_does_not_duplicate_entries() {
        let s = EchoSuppressor::default();
        s.remember(&text("same"));
        s.remember(&text("same"));
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn suppressor_is_bounded() {
        let s = EchoSuppressor::default();
        for i in 0..RECENT_SUPPRESS_SLOTS * 4 {
            s.remember(&text(&format!("payload {}", i)));
        }
        assert_eq!(s.len(), RECENT_SUPPRESS_SLOTS);
        // Oldest entries were evicted, newest are retained.
        assert!(!s.take(hash_content(&text("payload 0"))));
        assert!(s.take(hash_content(&text(&format!(
            "payload {}",
            RECENT_SUPPRESS_SLOTS * 4 - 1
        )))));
    }

    // -- PNG --

    #[test]
    fn test_png_roundtrip() {
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, // red
            0, 255, 0, 255, // green
            0, 0, 255, 255, // blue
            255, 255, 0, 255, // yellow
        ];
        let png = encode_rgba_to_png(2, 2, &rgba).unwrap();
        let (w, h, decoded) = decode_png_to_rgba(&png).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn decode_rejects_non_png() {
        assert!(decode_png_to_rgba(b"definitely not a png").is_err());
    }
}
