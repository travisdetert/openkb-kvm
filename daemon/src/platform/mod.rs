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
    /// Local clipboard content changed.
    ClipboardChanged(ClipboardContent),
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

    // -- Clipboard --

    /// Whether clipboard sharing is available.
    fn clipboard_available(&self) -> bool;

    /// Read the current clipboard content.
    fn read_clipboard(&self) -> Result<Option<ClipboardContent>>;

    /// Write clipboard content.
    fn write_clipboard(&self, content: &ClipboardContent) -> Result<()>;

    /// Suppress the next clipboard change event if it matches this content
    /// (echo suppression after writing peer clipboard locally).
    fn suppress_clipboard_echo(&self, content: &ClipboardContent);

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
