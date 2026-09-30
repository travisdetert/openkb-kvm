use anyhow::Result;
use tokio::sync::mpsc;

use crate::input::types::InputEvent;
use crate::net::protocol::ClipboardContent;
/// Unified event stream from platform-specific subsystems.
/// Merges input capture, focus reclaim, and clipboard changes into a single
/// channel so the coordinator has fewer select arms.
pub enum PlatformEvent {
    /// A local input event was captured (keyboard, mouse, scroll).
    InputCaptured(InputEvent),
    /// Physical input detected while a remote peer is controlling us.
    FocusReclaimed,
    /// Local clipboard content changed; `hash` is `clipboard::hash_content`.
    ClipboardChanged { content: ClipboardContent, hash: u64 },
    /// Something is pasting a promised clipboard (ADR 0016): fetch it from the
    /// peer that offered it and answer on `reply`.
    ClipboardWanted(ClipboardWanted),
}

/// A paste waiting on a peer's offered clipboard.
pub struct ClipboardWanted {
    pub peer: String,
    pub id: u64,
    /// Answered with the content, or `None` if it cannot be had. The asker
    /// waits on it (bounded), so answer or drop it promptly.
    pub reply: std::sync::mpsc::SyncSender<Option<ClipboardContent>>,
}

/// Single abstraction over all platform-specific behavior.
/// The coordinator calls only this trait — zero `#[cfg]` blocks in main.rs.
pub trait PlatformAdapter: Send {
    // -- Lifecycle --

    /// Start all platform subsystems (input capture, clipboard watcher, edge
    /// detection polling). Returns a unified event channel.
    fn start(&mut self) -> Result<mpsc::Receiver<PlatformEvent>>;

    /// Stop all platform subsystems.
    fn stop(&mut self) -> Result<()>;

    // -- Screen --

    /// Get the current screen size in points (not pixels).
    fn screen_size(&self) -> (u32, u32);

    // -- Focus / grab --

    /// Grab all input (hide cursor, freeze mouse, swallow events).
    fn grab(&mut self) -> Result<()>;

    /// Release grabbed input (show cursor, reconnect mouse).
    fn release(&mut self) -> Result<()>;

    /// Check if input is currently grabbed.
    fn is_grabbing(&self) -> bool;

    /// Mark whether a remote peer is forwarding input to us.
    /// When true, physical input triggers a `PlatformEvent::FocusReclaimed`.
    fn set_receiving_remote(&self, receiving: bool);

    // -- Input injection --

    /// Inject an input event into the local system (from a remote peer).
    fn inject(&self, event: &InputEvent) -> Result<()>;

    /// Move the cursor to an absolute position.
    fn warp_cursor(&self, x: i32, y: i32) -> Result<()>;

    /// Get the current cursor position.
    fn cursor_position(&self) -> Result<(i32, i32)>;

    // -- Visual feedback --

    /// Visual cue that focus has arrived (flash screen, enlarge cursor).
    /// No-op on platforms that don't support it.
    fn on_focus_arrived(&self);

    /// Timing only: log `cursor_visible` once the pointer is really shown at
    /// (x, y), from the window server's point of view. Returns immediately.
    fn watch_cursor_arrival(&self, _x: i32, _y: i32) {}

    /// Put a promise for a peer's offered clipboard on the system clipboard, so
    /// it is fetched only when something pastes it (ADR 0016). Returns false
    /// where the platform cannot, and the caller fetches it at once instead.
    fn promise_clipboard(
        &self,
        _peer: &str,
        _id: u64,
        _kind: crate::net::protocol::ClipboardKind,
        _total_bytes: u64,
    ) -> bool {
        false
    }

    /// Flash the whole screen (and enlarge the cursor where the platform
    /// supports it) so the user can find the pointer. Returns immediately; the
    /// flash runs on its own thread.
    fn locate_cursor(&self);

    // -- Clipboard --
    //
    // Every method here is non-blocking by contract. Clipboard payloads can be
    // tens of megabytes, and the coordinator loop that calls these is the same
    // loop that forwards keystrokes.

    /// Whether clipboard sharing is available.
    fn clipboard_available(&self) -> bool;

    /// Queue peer clipboard content to be written locally. Returns immediately;
    /// the decode and the system clipboard write happen on a dedicated thread,
    /// which also handles echo suppression.
    fn queue_clipboard_write(&self, content: ClipboardContent);

    /// The most recent local clipboard content, already encoded for the wire.
    /// Cached by the watcher, so this costs a clone and never touches the
    /// system clipboard. Used to bring a newly connected peer up to date.
    fn current_clipboard(&self) -> Option<ClipboardContent>;

    /// Hash of `current_clipboard()`, without cloning it.
    fn current_clipboard_hash(&self) -> Option<u64>;

    /// A peer offered content with this hash: if it reaches the local clipboard
    /// some other way, it is an echo, not a new copy (ADR 0016).
    fn expect_clipboard(&self, hash: u64);

    // -- Grab tick (called every 16ms while focus is remote) --

    /// Called every 16ms while grabbing. macOS uses this to re-hide the cursor
    /// (counteracts CGWarp and system events silently re-showing it). No-op on
    /// other platforms.
    fn on_grab_tick(&self);

    // -- Modifier release for stuck-key prevention --

    /// macOS keycodes for all modifier keys (Left/Right Shift, Control, Command, Option).
    /// Used to send KeyUp events when focus transitions to prevent stuck keys.
    fn modifier_release_keycodes(&self) -> Vec<u16>;
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

/// Factory: the only `#[cfg]` dispatch point in the codebase.
/// Run the daemon, `body`, on the thread this platform needs it on.
///
/// macOS only asks a clipboard promise's provider for data on the process's
/// main thread (ADR 0016), so there the main thread runs the system run loop
/// and `body` — the async runtime — gets its own thread; the process exits
/// when `body` returns. Elsewhere `body` simply runs here.
pub fn run_process<F>(body: F) -> Result<()>
where
    F: FnOnce() -> Result<()> + Send + 'static,
{
    #[cfg(target_os = "macos")]
    {
        std::thread::Builder::new()
            .name("coordinator".into())
            .spawn(move || {
                let code = match body() {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("Error: {:?}", e);
                        1
                    }
                };
                std::process::exit(code);
            })?;
        crate::clipboard::promise_macos::run_main_loop()
    }
    #[cfg(not(target_os = "macos"))]
    {
        body()
    }
}

pub fn create_adapter() -> Box<dyn PlatformAdapter> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOSAdapter::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxAdapter::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsAdapter::new())
    }
}
