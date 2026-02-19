use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{debug, error};

/// Event emitted when the local clipboard content changes.
pub struct ClipboardChangeEvent {
    pub content: String,
}

/// Wraps `arboard::Clipboard` for thread-safe clipboard access.
pub struct ClipboardManager {
    clipboard: Mutex<arboard::Clipboard>,
}

impl ClipboardManager {
    pub fn new() -> Result<Self> {
        let clipboard = arboard::Clipboard::new()
            .map_err(|e| anyhow::anyhow!("Failed to initialize clipboard: {}", e))?;
        Ok(Self {
            clipboard: Mutex::new(clipboard),
        })
    }

    /// Read the current clipboard text content.
    pub fn read_text(&self) -> Result<Option<String>> {
        let mut cb = self.clipboard.lock().unwrap();
        match cb.get_text() {
            Ok(text) if text.is_empty() => Ok(None),
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Clipboard read error: {}", e)),
        }
    }

    /// Write text to the clipboard.
    pub fn write_text(&self, text: &str) -> Result<()> {
        let mut cb = self.clipboard.lock().unwrap();
        cb.set_text(text.to_owned())
            .map_err(|e| anyhow::anyhow!("Clipboard write error: {}", e))
    }
}

fn hash_content(content: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

/// Watches the system clipboard for changes and sends events via a channel.
pub struct ClipboardWatcher {
    suppress_hash: Arc<AtomicU64>,
}

impl ClipboardWatcher {
    pub fn new() -> Self {
        Self {
            suppress_hash: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Call this before writing peer clipboard content locally to suppress
    /// the echo (our poller detecting the write as a "new" change).
    pub fn suppress_next(&self, content: &str) {
        self.suppress_hash
            .store(hash_content(content), Ordering::Release);
    }

    /// Start the clipboard polling loop in a background thread.
    /// Sends `ClipboardChangeEvent` on the provided channel when changes are detected.
    pub fn start(&self, tx: mpsc::Sender<ClipboardChangeEvent>) {
        let suppress_hash = self.suppress_hash.clone();

        std::thread::Builder::new()
            .name("clipboard-watcher".into())
            .spawn(move || {
                #[cfg(target_os = "macos")]
                macos_poll_loop(tx, suppress_hash);

                #[cfg(not(target_os = "macos"))]
                generic_poll_loop(tx, suppress_hash);
            })
            .expect("failed to spawn clipboard watcher thread");
    }
}

/// macOS: poll NSPasteboard.generalPasteboard.changeCount for cheap change detection.
/// Only reads clipboard content when the count changes.
#[cfg(target_os = "macos")]
fn macos_poll_loop(tx: mpsc::Sender<ClipboardChangeEvent>, suppress_hash: Arc<AtomicU64>) {
    use std::ffi::c_void;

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

    let mut last_change_count: isize =
        unsafe { objc_msgSend(pasteboard, change_count_sel) };
    let mut last_hash: u64 = 0;

    debug!(
        "macOS clipboard watcher started (initial changeCount={})",
        last_change_count
    );

    let mut clipboard = match arboard::Clipboard::new() {
        Ok(cb) => cb,
        Err(e) => {
            error!("Failed to create clipboard in watcher thread: {}", e);
            return;
        }
    };

    loop {
        std::thread::sleep(Duration::from_millis(250));

        let current_count: isize = unsafe { objc_msgSend(pasteboard, change_count_sel) };

        if current_count == last_change_count {
            continue;
        }
        last_change_count = current_count;

        // changeCount changed — read the actual content
        let content = match clipboard.get_text() {
            Ok(text) if !text.is_empty() => text,
            _ => continue,
        };

        let content_hash = hash_content(&content);

        // Skip if content hasn't actually changed (e.g. image was copied)
        if content_hash == last_hash {
            continue;
        }
        last_hash = content_hash;

        // Echo suppression: skip if this is content we just wrote from a peer
        let suppressed = suppress_hash.load(Ordering::Acquire);
        if suppressed != 0 && suppressed == content_hash {
            suppress_hash.store(0, Ordering::Release);
            debug!("Clipboard change suppressed (echo from peer write)");
            continue;
        }

        debug!("Local clipboard changed ({} chars)", content.len());
        if tx.blocking_send(ClipboardChangeEvent { content }).is_err() {
            debug!("Clipboard watcher channel closed, stopping");
            return;
        }
    }
}

/// Non-macOS: poll clipboard content by hash comparison every 250ms.
#[cfg(not(target_os = "macos"))]
fn generic_poll_loop(tx: mpsc::Sender<ClipboardChangeEvent>, suppress_hash: Arc<AtomicU64>) {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(cb) => cb,
        Err(e) => {
            error!("Failed to create clipboard in watcher thread: {}", e);
            return;
        }
    };

    let mut last_hash: u64 = 0;

    debug!("Generic clipboard watcher started");

    loop {
        std::thread::sleep(Duration::from_millis(250));

        let content = match clipboard.get_text() {
            Ok(text) if !text.is_empty() => text,
            _ => continue,
        };

        let content_hash = hash_content(&content);

        if content_hash == last_hash {
            continue;
        }
        last_hash = content_hash;

        // Echo suppression
        let suppressed = suppress_hash.load(Ordering::Acquire);
        if suppressed != 0 && suppressed == content_hash {
            suppress_hash.store(0, Ordering::Release);
            debug!("Clipboard change suppressed (echo from peer write)");
            continue;
        }

        debug!("Local clipboard changed ({} chars)", content.len());
        if tx.blocking_send(ClipboardChangeEvent { content }).is_err() {
            debug!("Clipboard watcher channel closed, stopping");
            return;
        }
    }
}
