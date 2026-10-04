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

    /// This machine's key-repeat settings (delay, interval), when its OS does
    /// NOT repeat software-injected keys on its own — the coordinator repeats
    /// held keys itself then (ADR 0047). `None`: the OS repeats them (Linux).
    fn key_repeat(&self) -> Option<(std::time::Duration, std::time::Duration)> {
        None
    }

    /// This machine's monitors within its screen (ADR 0043): one covering the
    /// whole screen unless the platform knows better.
    fn monitors(&self) -> Vec<crate::screen::monitors::MonitorRect> {
        let (width, height) = self.screen_size();
        vec![crate::screen::monitors::MonitorRect { x: 0, y: 0, width, height }]
    }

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

    /// Where the pointer is, as best this machine knows — for drawing a cue at
    /// it. Wayland reports the pointer only against a barrier, but a pointer
    /// this daemon placed and moved (being driven) is known exactly.
    fn pointer_hint(&self) -> Option<(i32, i32)> {
        self.cursor_position().ok()
    }

    // -- Input-capture access (ADR 0027) --

    /// Whether this machine may capture its own input. Only GNOME/Wayland ever
    /// answers anything but `Granted`.
    fn capture_access(&self) -> crate::ipc::protocol::CaptureAccess {
        crate::ipc::protocol::CaptureAccess::Granted
    }

    /// Ask again after the user dismissed the request (or it ended).
    fn request_capture_access(&self) {}

    /// Which edges lead to another machine, `[left, right, top, bottom]`.
    /// Wayland arms pointer barriers on these only (ADR 0031).
    fn set_crossing_edges(&self, _edges: [bool; 4]) {}

    // -- Normalization (ADR 0023) --

    /// The main display's density and the cursor's size, where measurable.
    fn display_info(&self) -> crate::normalize::DisplayInfo {
        crate::normalize::DisplayInfo::default()
    }

    /// Scale the cursor relative to the user's own size (1.0 puts it back).
    /// Implementations record the user's size with
    /// `normalize::remember_original` before changing it and clear it once
    /// restored, so a crash is undone at the next start.
    fn set_cursor_scale(&self, _scale: f64) -> Result<()> {
        Err(anyhow::anyhow!("cursor scaling is not supported on this platform"))
    }

    // Visual feedback (the arrival and locate flashes) is drawn by the UI app,
    // not here: the coordinator sends `DaemonEvent::Flash` (ADR 0020).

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
#[cfg(target_os = "linux")]
pub mod gnome_display;
#[cfg(target_os = "windows")]
mod windows;

/// Factory: the only `#[cfg]` dispatch point in the codebase.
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
