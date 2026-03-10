use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{debug, error, warn};

use crate::net::protocol::ClipboardContent;

/// Event emitted when the local clipboard content changes.
pub struct ClipboardChangeEvent {
    pub content: ClipboardContent,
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

    /// Read the current clipboard content, trying image first then text.
    pub fn read_content(&self) -> Result<Option<ClipboardContent>> {
        let mut cb = self.clipboard.lock().unwrap();
        // Try image first
        match cb.get_image() {
            Ok(img) => {
                match encode_rgba_to_png(img.width, img.height, &img.bytes) {
                    Ok(png_data) => {
                        return Ok(Some(ClipboardContent::Image {
                            png_data,
                            width: img.width as u32,
                            height: img.height as u32,
                        }));
                    }
                    Err(e) => {
                        warn!("Failed to encode clipboard image as PNG: {}", e);
                        // Fall through to text
                    }
                }
            }
            Err(arboard::Error::ContentNotAvailable) => {} // No image, try text
            Err(_) => {} // Other errors, try text
        }
        // Fall back to text
        match cb.get_text() {
            Ok(text) if text.is_empty() => Ok(None),
            Ok(text) => Ok(Some(ClipboardContent::Text(text))),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Clipboard read error: {}", e)),
        }
    }

    /// Write clipboard content (text or image).
    pub fn write_content(&self, content: &ClipboardContent) -> Result<()> {
        let mut cb = self.clipboard.lock().unwrap();
        match content {
            ClipboardContent::Text(text) => {
                cb.set_text(text.to_owned())
                    .map_err(|e| anyhow::anyhow!("Clipboard write error: {}", e))
            }
            ClipboardContent::Image { png_data, .. } => {
                let (width, height, rgba) = decode_png_to_rgba(png_data)?;
                let img = arboard::ImageData {
                    width,
                    height,
                    bytes: std::borrow::Cow::Owned(rgba),
                };
                cb.set_image(img)
                    .map_err(|e| anyhow::anyhow!("Clipboard image write error: {}", e))
            }
        }
    }
}

/// Encode raw RGBA pixel data to PNG.
fn encode_rgba_to_png(width: usize, height: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let mut buf = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut buf);
    encoder.write_image(rgba, width as u32, height as u32, image::ColorType::Rgba8.into())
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
    pub fn suppress_next(&self, content: &ClipboardContent) {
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

        // changeCount changed — read the actual content (try image first, then text)
        let content = match clipboard.get_image() {
            Ok(img) => {
                match encode_rgba_to_png(img.width, img.height, &img.bytes) {
                    Ok(png_data) => ClipboardContent::Image {
                        png_data,
                        width: img.width as u32,
                        height: img.height as u32,
                    },
                    Err(_) => match clipboard.get_text() {
                        Ok(text) if !text.is_empty() => ClipboardContent::Text(text),
                        _ => continue,
                    },
                }
            }
            Err(_) => match clipboard.get_text() {
                Ok(text) if !text.is_empty() => ClipboardContent::Text(text),
                _ => continue,
            },
        };

        let content_hash = hash_content(&content);

        // Skip if content hasn't actually changed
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

        let desc = match &content {
            ClipboardContent::Text(t) => format!("{} chars text", t.len()),
            ClipboardContent::Image { png_data, width, height } => {
                format!("{}x{} image ({} bytes PNG)", width, height, png_data.len())
            }
        };
        debug!("Local clipboard changed ({})", desc);
        if tx.blocking_send(ClipboardChangeEvent { content }).is_err() {
            debug!("Clipboard watcher channel closed, stopping");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn text(s: &str) -> ClipboardContent {
        ClipboardContent::Text(s.into())
    }

    #[test]
    fn test_hash_content_deterministic() {
        let h1 = hash_content(&text("hello world"));
        let h2 = hash_content(&text("hello world"));
        assert_eq!(h1, h2);
    }

    #[test]
    fn test_hash_content_different_inputs_differ() {
        let h1 = hash_content(&text("hello"));
        let h2 = hash_content(&text("world"));
        assert_ne!(h1, h2);
    }

    #[test]
    fn test_hash_content_empty_string() {
        let h = hash_content(&text(""));
        // Should produce a valid u64, not panic
        assert!(h > 0 || h == 0);
    }

    #[test]
    fn test_hash_content_unicode() {
        let h1 = hash_content(&text("こんにちは"));
        let h2 = hash_content(&text("こんにちは"));
        assert_eq!(h1, h2);
        assert_ne!(h1, hash_content(&text("さようなら")));
    }

    #[test]
    fn test_hash_content_text_vs_image_differ() {
        let t = hash_content(&text("data"));
        let i = hash_content(&ClipboardContent::Image {
            png_data: b"data".to_vec(),
            width: 1,
            height: 1,
        });
        assert_ne!(t, i);
    }

    #[test]
    fn test_hash_content_image_deterministic() {
        let img = || ClipboardContent::Image {
            png_data: vec![1, 2, 3],
            width: 10,
            height: 20,
        };
        assert_eq!(hash_content(&img()), hash_content(&img()));
    }

    #[test]
    fn test_clipboard_watcher_suppress_next_sets_hash() {
        let watcher = ClipboardWatcher::new();
        assert_eq!(watcher.suppress_hash.load(Ordering::Acquire), 0);

        let content = text("test content");
        watcher.suppress_next(&content);
        let stored = watcher.suppress_hash.load(Ordering::Acquire);
        assert_eq!(stored, hash_content(&content));
    }

    #[test]
    fn test_clipboard_watcher_suppress_hash_overwrites() {
        let watcher = ClipboardWatcher::new();
        watcher.suppress_next(&text("first"));
        let h1 = watcher.suppress_hash.load(Ordering::Acquire);

        watcher.suppress_next(&text("second"));
        let h2 = watcher.suppress_hash.load(Ordering::Acquire);

        assert_ne!(h1, h2);
        assert_eq!(h2, hash_content(&text("second")));
    }

    #[test]
    fn test_clipboard_watcher_initial_suppress_is_zero() {
        let watcher = ClipboardWatcher::new();
        assert_eq!(watcher.suppress_hash.load(Ordering::Acquire), 0);
    }

    #[test]
    fn test_hash_content_whitespace_sensitive() {
        assert_ne!(hash_content(&text("hello")), hash_content(&text("hello ")));
        assert_ne!(hash_content(&text("hello")), hash_content(&text(" hello")));
    }

    #[test]
    fn test_png_roundtrip() {
        // Create a tiny 2x2 RGBA image
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255,   // red
            0, 255, 0, 255,   // green
            0, 0, 255, 255,   // blue
            255, 255, 0, 255, // yellow
        ];
        let png = encode_rgba_to_png(2, 2, &rgba).unwrap();
        let (w, h, decoded) = decode_png_to_rgba(&png).unwrap();
        assert_eq!(w, 2);
        assert_eq!(h, 2);
        assert_eq!(decoded, rgba);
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

        // Try image first, then text
        let content = match clipboard.get_image() {
            Ok(img) => {
                match encode_rgba_to_png(img.width, img.height, &img.bytes) {
                    Ok(png_data) => ClipboardContent::Image {
                        png_data,
                        width: img.width as u32,
                        height: img.height as u32,
                    },
                    Err(_) => match clipboard.get_text() {
                        Ok(text) if !text.is_empty() => ClipboardContent::Text(text),
                        _ => continue,
                    },
                }
            }
            Err(_) => match clipboard.get_text() {
                Ok(text) if !text.is_empty() => ClipboardContent::Text(text),
                _ => continue,
            },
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

        let desc = match &content {
            ClipboardContent::Text(t) => format!("{} chars text", t.len()),
            ClipboardContent::Image { png_data, width, height } => {
                format!("{}x{} image ({} bytes PNG)", width, height, png_data.len())
            }
        };
        debug!("Local clipboard changed ({})", desc);
        if tx.blocking_send(ClipboardChangeEvent { content }).is_err() {
            debug!("Clipboard watcher channel closed, stopping");
            return;
        }
    }
}
