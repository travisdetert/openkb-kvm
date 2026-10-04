
use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::clipboard::ClipboardSubsystem;
use crate::input::capture::InputCapture;
use crate::input::inject::InputInjector;
use crate::input::linux::{LinuxCapture, LinuxInjector};
use crate::input::wayland::{self, WaylandPointer};
use crate::input::types::InputEvent;
use crate::net::protocol::ClipboardContent;

use super::{PlatformAdapter, PlatformEvent};

pub struct LinuxAdapter {
    capture: LinuxCapture,
    injector: LinuxInjector,
    clipboard: Option<ClipboardSubsystem>,
    /// Present on a Wayland session, where the pointer is found and returned
    /// through the InputCapture portal instead of X11 (ADR 0007).
    wayland: Option<WaylandPointer>,
    /// Where this machine's pointer is while a peer drives it, when the pointer
    /// can be placed absolutely. See `inject`.
    driven: std::sync::Mutex<Option<(i32, i32)>>,
    screen_width: u32,
    screen_height: u32,
    /// Monitors in the logical desktop (GNOME), empty when unknown (ADR 0043).
    monitors: Vec<crate::screen::monitors::MonitorRect>,
    /// Main display density, logical points per mm (GNOME + EDID).
    points_per_mm: Option<f32>,
    /// The user's own GNOME cursor-size; `set_cursor_scale` is relative to it.
    own_cursor_size: Option<u32>,
}

/// GNOME's cursor size, in logical pixels (`gsettings`, the supported
/// interface to it; fixed arguments only).
fn gnome_cursor_size() -> Option<u32> {
    let out = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "cursor-size"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn set_gnome_cursor_size(size: u32) -> Result<()> {
    let status = std::process::Command::new("gsettings")
        .args(["set", "org.gnome.desktop.interface", "cursor-size", &size.to_string()])
        .status()?;
    anyhow::ensure!(status.success(), "gsettings set cursor-size failed");
    Ok(())
}

/// How far inside every edge a driven pointer is moved when control ends.
const PARK_INSET: i32 = 8;

/// `pos` moved at least `PARK_INSET` inside a `w`×`h` screen; unchanged if it
/// already is.
pub fn park_inside((x, y): (i32, i32), (w, h): (u32, u32)) -> (i32, i32) {
    let (w, h) = (w as i32, h as i32);
    (x.clamp(PARK_INSET, (w - 1 - PARK_INSET).max(PARK_INSET)), y.clamp(PARK_INSET, (h - 1 - PARK_INSET).max(PARK_INSET)))
}

/// Apply a forwarded move to the driven pointer, clamped to the screen.
pub fn step_driven((x, y): (i32, i32), (dx, dy): (i32, i32), (w, h): (u32, u32)) -> (i32, i32) {
    (
        (x + dx).clamp(0, w.saturating_sub(1) as i32),
        (y + dy).clamp(0, h.saturating_sub(1) as i32),
    )
}

impl LinuxAdapter {
    pub fn new() -> Self {
        let is_wayland = wayland::is_wayland_session();
        if is_wayland {
            info!("Wayland session: edges via the InputCapture portal (ADR 0007)");
        }
        let capture = LinuxCapture::new();
        // Under Wayland the desktop is measured in logical points, as GNOME
        // lays it out; XWayland's root is that scaled up (ADR 0023).
        let logical = if is_wayland { super::gnome_display::logical_layout() } else { None };
        let logical_size = logical.as_ref().map(|l| (l.width, l.height));
        let injector = LinuxInjector::new(is_wayland, logical_size);

        let (screen_width, screen_height) = logical_size
            .or_else(|| injector.screen_size().ok())
            .unwrap_or((1920, 1080));
        let monitors = logical
            .as_ref()
            .map(|l| {
                let rects: Vec<(i32, i32, u32, u32)> = l.monitors.iter().map(|m| (m.x, m.y, m.width, m.height)).collect();
                crate::screen::monitors::normalize(&rects)
            })
            .unwrap_or_default();
        let points_per_mm = logical.as_ref().and_then(|l| {
            let m = l.primary()?;
            let (mm_w, _) = super::gnome_display::edid_size_mm(&m.connector)?;
            Some(m.width as f32 / mm_w as f32)
        });
        // A previous run that changed the cursor and never put it back.
        let own_cursor_size = match crate::normalize::pending_restore() {
            Some(own) => {
                let own = own.round() as u32;
                if set_gnome_cursor_size(own).is_ok() {
                    info!("Cursor size restored to {} (left changed by an earlier run)", own);
                    crate::normalize::clear_restore();
                }
                Some(own)
            }
            None => gnome_cursor_size(),
        };
        info!(
            "Desktop: {}x{} ({})",
            screen_width,
            screen_height,
            if logical_size.is_some() { "logical points, from GNOME" } else { "X11 root" }
        );

        Self {
            capture,
            injector,
            clipboard: ClipboardSubsystem::new(),
            wayland: is_wayland.then(WaylandPointer::new),
            driven: std::sync::Mutex::new(None),
            screen_width,
            screen_height,
            monitors,
            points_per_mm,
            own_cursor_size,
        }
    }
}

impl PlatformAdapter for LinuxAdapter {
    fn start(&mut self) -> Result<mpsc::Receiver<PlatformEvent>> {
        let (platform_tx, platform_rx) = mpsc::channel(1024);

        let (input_tx, mut input_rx) = mpsc::channel::<InputEvent>(1024);
        if let Err(e) = self.capture.start(input_tx) {
            warn!("Failed to start input capture: {}. Input sharing will not work.", e);
        }
        if let Some(ref wayland) = self.wayland {
            wayland.start();
        }

        // Take reclaim_rx so physical input during remote control returns focus.
        let mut reclaim_rx = self.capture.take_reclaim_rx();

        let (clip_tx, mut clip_rx) = mpsc::channel(64);
        if let Some(ref clipboard) = self.clipboard {
            clipboard.start(clip_tx);
            info!("Clipboard watcher started (XFIXES selection notification)");
        }

        let tx = platform_tx;
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(input_event) = input_rx.recv() => {
                        if tx.send(PlatformEvent::InputCaptured(input_event)).await.is_err() {
                            return;
                        }
                    }
                    Some(()) = async {
                        match reclaim_rx.as_mut() {
                            Some(rx) => rx.recv().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        if tx.send(PlatformEvent::FocusReclaimed).await.is_err() {
                            return;
                        }
                    }
                    Some(event) = clip_rx.recv() => {
                        if tx.send(PlatformEvent::ClipboardChanged { content: event.content, hash: event.hash }).await.is_err() {
                            return;
                        }
                    }
                }
            }
        });

        Ok(platform_rx)
    }

    fn stop(&mut self) -> Result<()> {
        self.capture.stop()
    }

    fn screen_size(&self) -> (u32, u32) {
        (self.screen_width, self.screen_height)
    }

    fn monitors(&self) -> Vec<crate::screen::monitors::MonitorRect> {
        if self.monitors.is_empty() {
            return vec![crate::screen::monitors::MonitorRect { x: 0, y: 0, width: self.screen_width, height: self.screen_height }];
        }
        self.monitors.clone()
    }

    fn grab(&mut self) -> Result<()> {
        if let Some(ref wayland) = self.wayland {
            wayland.claim();
        }
        self.capture.grab()
    }

    fn release(&mut self) -> Result<()> {
        if let Some(ref wayland) = self.wayland {
            wayland.release();
        }
        self.capture.release()
    }

    fn is_grabbing(&self) -> bool {
        self.capture.is_grabbing()
    }

    fn set_receiving_remote(&self, receiving: bool) {
        // Control ending: a driven pointer left on an edge — where the
        // controller's cursor exited — sits on a barrier once they are re-armed,
        // and the next move captured it (framework's top-left corner,
        // 2026-10-02). Move it inside first.
        if !receiving && self.wayland.is_some() {
            if let Some(pos) = self.driven.lock().ok().and_then(|d| *d) {
                let inside = park_inside(pos, (self.screen_width, self.screen_height));
                if inside != pos && self.injector.warp_cursor(inside.0, inside.1).is_ok() {
                    if let Ok(mut d) = self.driven.lock() {
                        *d = Some(inside);
                    }
                }
            }
        }
        if let Some(ref wayland) = self.wayland {
            wayland.set_receiving_remote(receiving);
        }
        self.capture.set_receiving_remote(receiving);
    }

    fn inject(&self, event: &InputEvent) -> Result<()> {
        // A forwarded move is applied to our own copy of the pointer and placed
        // absolutely. Injected as relative motion, it went through the desktop's
        // pointer acceleration (GNOME's adaptive profile) a second time: the real
        // pointer ran ahead of or behind the controller's virtual cursor, so the
        // movement felt wrong and crossings fired with the pointer elsewhere.
        if let InputEvent::MouseMove { dx, dy } = event {
            if let Ok(mut driven) = self.driven.lock() {
                if let Some(pos) = *driven {
                    let next = step_driven(pos, (*dx, *dy), (self.screen_width, self.screen_height));
                    *driven = Some(next);
                    return self.injector.warp_cursor(next.0, next.1);
                }
            }
        }
        self.injector.inject(event)
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        // A captured pointer is placed by releasing it; only a free one moves.
        if let Some(ref wayland) = self.wayland {
            if wayland.place(x, y) {
                return Ok(());
            }
        }
        self.injector.warp_cursor(x, y)?;
        // Remember where the pointer now is, so a peer driving us from here moves
        // it 1:1 (see `inject`). Only when warps really place the pointer.
        if self.injector.places_absolutely() {
            if let Ok(mut driven) = self.driven.lock() {
                *driven = Some((x, y));
            }
        }
        Ok(())
    }

    fn pointer_hint(&self) -> Option<(i32, i32)> {
        // Being driven, the pointer is wherever we last put it.
        if let Some(pos) = self.driven.lock().ok().and_then(|d| *d) {
            return Some(pos);
        }
        self.cursor_position().ok()
    }

    fn capture_access(&self) -> crate::ipc::protocol::CaptureAccess {
        match self.wayland {
            Some(ref wayland) => wayland.access(),
            None => crate::ipc::protocol::CaptureAccess::Granted,
        }
    }

    fn set_crossing_edges(&self, edges: [bool; 4]) {
        if let Some(ref wayland) = self.wayland {
            wayland.set_crossing_edges(edges);
        }
    }

    fn request_capture_access(&self) {
        if let Some(ref wayland) = self.wayland {
            wayland.request_again();
        }
    }

    fn display_info(&self) -> crate::normalize::DisplayInfo {
        crate::normalize::DisplayInfo {
            points_per_mm: self.points_per_mm,
            cursor_points: self.own_cursor_size.map(|s| s as f32),
        }
    }

    fn set_cursor_scale(&self, scale: f64) -> Result<()> {
        let own = self.own_cursor_size.ok_or_else(|| anyhow::anyhow!("GNOME cursor size unknown"))?;
        if (scale - 1.0).abs() < 1e-3 {
            set_gnome_cursor_size(own)?;
            crate::normalize::clear_restore();
        } else {
            crate::normalize::remember_original(own as f64);
            set_gnome_cursor_size(((own as f64 * scale).round() as u32).clamp(8, 256))?;
        }
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        // Wayland reports the pointer only while it is pinned to a barrier —
        // which is exactly when the edge poll needs it.
        match self.wayland {
            Some(ref wayland) => wayland
                .position()
                .ok_or_else(|| anyhow::anyhow!("pointer position unknown on Wayland away from an edge")),
            None => self.injector.cursor_position(),
        }
    }

    fn clipboard_available(&self) -> bool {
        self.clipboard.is_some()
    }

    fn queue_clipboard_write(&self, content: ClipboardContent) {
        if let Some(ref clipboard) = self.clipboard {
            clipboard.queue_write(content);
        }
    }

    fn current_clipboard(&self) -> Option<ClipboardContent> {
        self.clipboard.as_ref().and_then(|c| c.current())
    }

    fn current_clipboard_hash(&self) -> Option<u64> {
        self.clipboard.as_ref().and_then(|c| c.current_hash())
    }

    fn expect_clipboard(&self, hash: u64) {
        if let Some(ref clipboard) = self.clipboard {
            clipboard.expect(hash);
        }
    }

    fn on_grab_tick(&self) {
        // No cursor re-hide needed on Linux.
    }

    fn modifier_release_keycodes(&self) -> Vec<u16> {
        // Same macOS keycodes — wire protocol uses macOS keycodes.
        vec![56, 60, 59, 62, 55, 54, 58, 61]
    }
}

#[cfg(test)]
mod tests {
    use super::step_driven;

    #[test]
    fn moves_by_exactly_the_forwarded_delta() {
        assert_eq!(step_driven((100, 200), (15, -40), (1920, 1200)), (115, 160));
    }

    #[test]
    fn clamps_to_the_screen() {
        assert_eq!(step_driven((1910, 5), (50, -30), (1920, 1200)), (1919, 0));
    }
}
