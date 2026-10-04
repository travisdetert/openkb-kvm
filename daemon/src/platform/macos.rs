use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::clipboard::ClipboardSubsystem;
use crate::input::capture::InputCapture;
use crate::input::inject::InputInjector;
use crate::input::macos::{MacOSCapture, MacOSInjector};
use crate::input::types::InputEvent;
use crate::net::protocol::ClipboardContent;

use super::{PlatformAdapter, PlatformEvent};

pub struct MacOSAdapter {
    capture: MacOSCapture,
    injector: MacOSInjector,
    clipboard: Option<ClipboardSubsystem>,
    /// Top-left of the whole desktop (every display) in global coordinates. The
    /// arrangement pins this machine's screen at (0, 0), so positions handed to
    /// and from the coordinator are offset by it.
    origin_x: i32,
    origin_y: i32,
    /// Each display's rect, relative to the desktop's top-left.
    displays: Vec<(i32, i32, i32, i32)>,
    screen_width: u32,
    screen_height: u32,
    /// The user's own cursor scale (1.0 unless they enlarged the pointer in
    /// Accessibility); `set_cursor_scale` is relative to it.
    own_cursor_scale: f64,
}

impl MacOSAdapter {
    pub fn new() -> Self {
        let capture = MacOSCapture::new();
        let grab_state = capture.grab_state();
        let injector = MacOSInjector::with_grab_state(grab_state);

        // Every display, not just the main one: the KVM's edges are the desktop's
        // outer edges, and the seam between two local displays never crosses.
        let (origin_x, origin_y, screen_width, screen_height) = crate::input::macos::desktop_bounds();
        let displays = crate::input::macos::display_rects()
            .into_iter()
            .map(|(x, y, w, h)| (x as i32 - origin_x, y as i32 - origin_y, w as i32, h as i32))
            .collect();
        info!("Desktop: {}x{} at ({}, {}) across {} display(s)", screen_width, screen_height,
            origin_x, origin_y,
            core_graphics::display::CGDisplay::active_displays().map(|d| d.len()).unwrap_or(1));

        // A previous run that changed the cursor and never put it back.
        let own_cursor_scale = match crate::normalize::pending_restore() {
            Some(own) => {
                if cursor_scale::set(own).is_ok() {
                    info!("Cursor size restored to {} (left changed by an earlier run)", own);
                    crate::normalize::clear_restore();
                }
                own
            }
            None => cursor_scale::get().unwrap_or(1.0),
        };

        Self {
            capture,
            injector,
            clipboard: ClipboardSubsystem::new(),
            origin_x,
            origin_y,
            displays,
            screen_width,
            screen_height,
            own_cursor_scale,
        }
    }
}

impl PlatformAdapter for MacOSAdapter {
    fn start(&mut self) -> Result<mpsc::Receiver<PlatformEvent>> {
        let (platform_tx, platform_rx) = mpsc::channel(1024);

        // 1. Start input capture → internal channel.
        let (input_tx, mut input_rx) = mpsc::channel::<InputEvent>(1024);
        if let Err(e) = self.capture.start(input_tx) {
            warn!("Failed to start input capture: {}. Input sharing will not work.", e);
        }

        // 2. Take reclaim_rx from capture.
        let mut reclaim_rx = self.capture.take_reclaim_rx();

        // 3. Start clipboard watcher → internal channel.
        let (clip_tx, mut clip_rx) = mpsc::channel(64);
        if let Some(ref clipboard) = self.clipboard {
            clipboard.start(clip_tx);
            info!("Clipboard watcher started (NSPasteboard changeCount, 16ms)");
        }

        // 4. Spawn merge task: combines input, reclaim, clipboard into PlatformEvent stream.
        //    Edge detection + cursor re-hide run on the 16ms tick inside this task.
        let tx = platform_tx;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(16));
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
                    _ = interval.tick() => {
                        // Edge detection and cursor re-hide are handled by the coordinator
                        // reading PlatformEvent::EdgeHit. The tick here is a placeholder;
                        // edge detection is driven externally via the adapter's methods
                        // because it needs coordinator state (connections, controlled_by).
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

    fn grab(&mut self) -> Result<()> {
        self.capture.grab()
    }

    fn release(&mut self) -> Result<()> {
        self.capture.release()
    }

    fn is_grabbing(&self) -> bool {
        self.capture.is_grabbing()
    }

    fn set_receiving_remote(&self, receiving: bool) {
        self.capture.set_receiving_remote(receiving);
    }

    fn inject(&self, event: &InputEvent) -> Result<()> {
        self.injector.inject(event)
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        self.injector.warp_cursor(x + self.origin_x, y + self.origin_y)
    }

    fn capture_access(&self) -> crate::ipc::protocol::CaptureAccess {
        if crate::input::macos::tap_ready() {
            crate::ipc::protocol::CaptureAccess::Granted
        } else {
            crate::ipc::protocol::CaptureAccess::Waiting
        }
    }

    /// Open the System Settings pane for the first permission still missing
    /// (fixed URLs, no user input).
    fn request_capture_access(&self) {
        // Accessibility alone lets the event tap start (ADR 0037); Input
        // Monitoring only if Accessibility is already on and it still waits.
        let (post, _listen) = crate::input::macos::input_access();
        let pane = if post { "Privacy_ListenEvent" } else { "Privacy_Accessibility" };
        let _ = std::process::Command::new("open")
            .arg(format!("x-apple.systempreferences:com.apple.preference.security?{pane}"))
            .spawn();
    }

    /// The user's "Delay until repeat" and "Key repeat" settings
    /// (`NSEvent.keyRepeatDelay` / `keyRepeatInterval`). macOS repeats only
    /// hardware keys, never injected ones.
    fn key_repeat(&self) -> Option<(std::time::Duration, std::time::Duration)> {
        use std::ffi::c_void;
        extern "C" {
            fn objc_getClass(name: *const u8) -> *mut c_void;
            fn sel_registerName(name: *const u8) -> *mut c_void;
            // Declared as everywhere else in the crate; only its address is used.
            fn objc_msgSend(receiver: *mut c_void, sel: *mut c_void, ...) -> isize;
        }
        // A double-returning class method: called through its exact signature.
        type SendF64 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> f64;
        let seconds = |selector: &std::ffi::CStr| unsafe {
            let send: SendF64 = std::mem::transmute(objc_msgSend as *const ());
            send(objc_getClass(c"NSEvent".as_ptr().cast()), sel_registerName(selector.as_ptr().cast()))
        };
        let (delay, interval) = (seconds(c"keyRepeatDelay"), seconds(c"keyRepeatInterval"));
        let ok = |s: f64| s.is_finite() && s > 0.0 && s < 10.0;
        Some(if ok(delay) && ok(interval) {
            (std::time::Duration::from_secs_f64(delay), std::time::Duration::from_secs_f64(interval))
        } else {
            (std::time::Duration::from_millis(500), std::time::Duration::from_millis(83))
        })
    }

    fn monitors(&self) -> Vec<crate::screen::monitors::MonitorRect> {
        let rects: Vec<(i32, i32, u32, u32)> = crate::input::macos::display_rects()
            .into_iter()
            .map(|(x, y, w, h)| (x.round() as i32, y.round() as i32, w.round() as u32, h.round() as u32))
            .collect();
        let monitors = crate::screen::monitors::normalize(&rects);
        if monitors.is_empty() {
            let (width, height) = self.screen_size();
            return vec![crate::screen::monitors::MonitorRect { x: 0, y: 0, width, height }];
        }
        monitors
    }

    fn display_info(&self) -> crate::normalize::DisplayInfo {
        let main = core_graphics::display::CGDisplay::main();
        let mm = main.screen_size();
        let points = main.bounds().size.width;
        crate::normalize::DisplayInfo {
            points_per_mm: (mm.width > 0.0).then(|| (points / mm.width) as f32),
            // The arrow is drawn in a 24-point box at scale 1, like GNOME's
            // default cursor-size of 24.
            cursor_points: Some((24.0 * self.own_cursor_scale) as f32),
        }
    }

    fn set_cursor_scale(&self, scale: f64) -> Result<()> {
        if (scale - 1.0).abs() < 1e-3 {
            cursor_scale::set(self.own_cursor_scale)?;
            crate::normalize::clear_restore();
        } else {
            crate::normalize::remember_original(self.own_cursor_scale);
            cursor_scale::set((self.own_cursor_scale * scale).clamp(1.0, 4.0))?;
        }
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        let (x, y) = self.injector.cursor_position()?;
        // Against an outer edge of a display smaller than the desktop's bounding
        // box, report the box's edge, so the edge detector can see it.
        Ok(crate::input::macos::project_to_desktop_edge(
            &self.displays,
            (x - self.origin_x, y - self.origin_y),
            (self.screen_width as i32, self.screen_height as i32),
        ))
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
        if self.is_grabbing() {
            unsafe {
                crate::input::macos::rehide_cursor();
            }
        }
    }

    fn modifier_release_keycodes(&self) -> Vec<u16> {
        // macOS keycodes: Left/Right Shift, Control, Command, Option
        vec![56, 60, 59, 62, 55, 54, 58, 61]
    }
}

/// The system cursor's scale, through SkyLight — the same setting as
/// Accessibility → Pointer size, but for this session only: no preference is
/// written (ADR 0023). Looked up at run time so a macOS without it only loses
/// cursor matching.
mod cursor_scale {
    use std::ffi::c_void;

    extern "C" {
        fn dlopen(path: *const u8, mode: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
    }

    fn symbol(name: &std::ffi::CStr) -> Option<*mut c_void> {
        unsafe {
            let sky = dlopen(c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight".as_ptr().cast(), 0x1);
            if sky.is_null() {
                return None;
            }
            let f = dlsym(sky, name.as_ptr().cast());
            (!f.is_null()).then_some(f)
        }
    }

    fn connection() -> anyhow::Result<i32> {
        let f = symbol(c"CGSMainConnectionID").ok_or_else(|| anyhow::anyhow!("CGSMainConnectionID missing"))?;
        let f: extern "C" fn() -> i32 = unsafe { std::mem::transmute(f) };
        Ok(f())
    }

    pub fn get() -> anyhow::Result<f64> {
        let f = symbol(c"CGSGetCursorScale").ok_or_else(|| anyhow::anyhow!("CGSGetCursorScale missing"))?;
        let f: extern "C" fn(i32, *mut f32) -> i32 = unsafe { std::mem::transmute(f) };
        let mut scale = 0f32;
        match f(connection()?, &mut scale) {
            0 if scale > 0.0 => Ok(scale as f64),
            err => Err(anyhow::anyhow!("CGSGetCursorScale failed ({})", err)),
        }
    }

    pub fn set(scale: f64) -> anyhow::Result<()> {
        let f = symbol(c"CGSSetCursorScale").ok_or_else(|| anyhow::anyhow!("CGSSetCursorScale missing"))?;
        let f: extern "C" fn(i32, f32) -> i32 = unsafe { std::mem::transmute(f) };
        match f(connection()?, scale as f32) {
            0 => Ok(()),
            err => Err(anyhow::anyhow!("CGSSetCursorScale failed ({})", err)),
        }
    }
}
