//! macOS clipboard promises (ADR 0016).
//!
//! A peer's large clipboard is not copied here until something pastes it. We
//! put an `NSPasteboardItem` on the general pasteboard whose data comes from a
//! provider object; macOS asks that provider for the bytes the moment any app
//! reads the clipboard — menu, shortcut or drag — and the provider fetches them
//! from the peer and hands them over.
//!
//! Two things macOS insists on, both found by a spike before this was written:
//!
//! - **The main thread.** The provider is only ever asked on the main thread of
//!   the process that made the promise. Offered from any other thread it is
//!   never asked, and a paste hangs. So promises are made on the main dispatch
//!   queue, and the daemon's main thread runs the run loop that serves it
//!   (`run_main_loop`) while the async runtime lives on another thread.
//! - **Any read counts as a paste.** The daemon's own watcher reads the
//!   clipboard on every change, which would fetch each promise immediately; it
//!   skips changes that are its promises (`PromiseMarks`).

use std::cell::RefCell;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardType,
    NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSData, NSObject, NSObjectProtocol, NSString};
use tracing::warn;

use super::PromiseMarks;
use crate::net::protocol::{ClipboardContent, ClipboardKind};
use crate::platform::ClipboardWanted;

/// How long a paste waits for the peer before giving up (and pasting nothing).
/// A full 32 MB clipboard over slow Wi-Fi takes a few seconds; the app shows
/// itself busy meanwhile.
const PASTE_FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// How the provider asks the coordinator for the content.
pub type AskFn = Arc<dyn Fn(ClipboardWanted) + Send + Sync>;

struct ProviderIvars {
    peer: String,
    id: u64,
    ask: AskFn,
}

define_class!(
    // SAFETY:
    // - NSObject has no subclassing requirements.
    // - `Provider` does not implement `Drop`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "OpenKBClipboardPromise"]
    #[ivars = ProviderIvars]
    struct Provider;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Provider {}

    // SAFETY: the method signatures match the protocol.
    unsafe impl NSPasteboardItemDataProvider for Provider {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _pasteboard: Option<&NSPasteboard>, item: &NSPasteboardItem, ty: &NSPasteboardType) {
            let iv = self.ivars();
            crate::timing::mark("clipboard_paste_asked", format_args!("from={} id={}", iv.peer, iv.id));
            let (reply, answer) = std::sync::mpsc::sync_channel(1);
            (iv.ask)(ClipboardWanted { peer: iv.peer.clone(), id: iv.id, reply });
            // Blocks the main thread — and the pasting app, which shows itself
            // busy — until the content arrives. That is the promise's contract.
            match answer.recv_timeout(PASTE_FETCH_TIMEOUT) {
                Ok(Some(content)) => {
                    let ok = match &content {
                        ClipboardContent::Text(text) => item.setString_forType(&NSString::from_str(text), ty),
                        ClipboardContent::Image { png_data, .. } => {
                            item.setData_forType(&NSData::with_bytes(png_data), ty)
                        }
                    };
                    crate::timing::mark("clipboard_paste_served", format_args!(
                        "from={} bytes={} ok={}", iv.peer, content.byte_len(), ok,
                    ));
                }
                Ok(None) => warn!("Paste of {}'s clipboard failed: the peer could not provide it", iv.peer),
                Err(_) => warn!(
                    "Paste of {}'s clipboard timed out after {:?}; nothing was pasted",
                    iv.peer, PASTE_FETCH_TIMEOUT
                ),
            }
        }

        #[unsafe(method(pasteboardFinishedWithDataProvider:))]
        fn finished(&self, _pasteboard: &NSPasteboard) {
            // Something else now owns the clipboard; let this promise go.
            CURRENT.with(|c| {
                if c.borrow().as_deref().is_some_and(|p| std::ptr::eq(p, self)) {
                    *c.borrow_mut() = None;
                }
            });
        }
    }
);

impl Provider {
    fn new(mtm: MainThreadMarker, ivars: ProviderIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    /// The live promise's provider. The pasteboard item does not keep it
    /// alive, so it is held here (main thread only) until a newer promise
    /// replaces it or macOS says it is finished with it.
    static CURRENT: RefCell<Option<Retained<Provider>>> = const { RefCell::new(None) };
}

/// Makes promises for peers' offered clipboards.
pub struct Promises {
    marks: Arc<PromiseMarks>,
    ask: AskFn,
}

impl Promises {
    pub fn new(marks: Arc<PromiseMarks>, ask: AskFn) -> Self {
        Self { marks, ask }
    }

    /// Replace the system clipboard with a promise for `peer`'s clipboard.
    /// Returns at once; the work happens on the main queue.
    pub fn promise(&self, peer: &str, id: u64, kind: ClipboardKind, total_bytes: u64) {
        // Raised before the clipboard changes, so the watcher (its own thread)
        // can never read the promise before its change count is recorded.
        self.marks.writing.store(true, SeqCst);
        let marks = self.marks.clone();
        let ask = self.ask.clone();
        let peer = peer.to_string();
        DispatchQueue::main().exec_async(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                warn!("Main queue ran off the main thread; no clipboard promise");
                marks.writing.store(false, SeqCst);
                return;
            };
            // SAFETY: AppKit's pasteboard type constants are immutable statics.
            let ty: &NSPasteboardType = unsafe {
                match kind {
                    ClipboardKind::Text => NSPasteboardTypeString,
                    ClipboardKind::Image { .. } => NSPasteboardTypePNG,
                }
            };
            let provider = Provider::new(mtm, ProviderIvars { peer: peer.clone(), id, ask });
            let item = NSPasteboardItem::new();
            let offered = item.setDataProvider_forTypes(ProtocolObject::from_ref(&*provider), &NSArray::from_slice(&[ty]));
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.clearContents();
            let item: Retained<ProtocolObject<dyn NSPasteboardWriting>> = ProtocolObject::from_retained(item);
            let written = pasteboard.writeObjects(&NSArray::from_retained_slice(&[item]));
            marks.count.store(pasteboard.changeCount(), SeqCst);
            marks.writing.store(false, SeqCst);
            CURRENT.with(|c| *c.borrow_mut() = Some(provider));
            if offered && written {
                crate::timing::mark("clipboard_promised", format_args!("from={} id={} bytes={}", peer, id, total_bytes));
            } else {
                warn!("Could not put a promise for {}'s clipboard on the pasteboard", peer);
            }
        });
    }
}

/// Run the macOS main run loop on this (the main) thread, forever, serving the
/// main dispatch queue — clipboard promises and their paste requests. Call it
/// from `main` after moving the async runtime to another thread.
pub fn run_main_loop() -> ! {
    // No log line here: logging is set up by the coordinator thread, which may
    // not have got that far yet.
    loop {
        core_foundation::runloop::CFRunLoop::run_in_mode(
            // SAFETY: a CoreFoundation constant.
            unsafe { core_foundation::runloop::kCFRunLoopDefaultMode },
            Duration::from_secs(3600),
            false,
        );
    }
}
