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
    /// Clipboard promises for peers' offered clipboards (ADR 0016). Set up in
    /// `start`, which is when the event channel they ask through exists.
    promises: Option<crate::clipboard::promise_macos::Promises>,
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

        Self {
            capture,
            injector,
            clipboard: ClipboardSubsystem::new(),
            origin_x,
            origin_y,
            displays,
            screen_width,
            screen_height,
            promises: None,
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

        // Clipboard promises ask for their content through the event channel.
        // The provider runs on the main thread, outside the runtime, so a
        // blocking send is right there.
        if let Some(ref clipboard) = self.clipboard {
            let ask_tx = platform_tx.clone();
            self.promises = Some(crate::clipboard::promise_macos::Promises::new(
                clipboard.promise_marks(),
                std::sync::Arc::new(move |wanted| {
                    let _ = ask_tx.blocking_send(PlatformEvent::ClipboardWanted(wanted));
                }),
            ));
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

    fn promise_clipboard(
        &self,
        peer: &str,
        id: u64,
        kind: crate::net::protocol::ClipboardKind,
        total_bytes: u64,
    ) -> bool {
        match self.promises {
            Some(ref promises) => {
                promises.promise(peer, id, kind, total_bytes);
                true
            }
            None => false,
        }
    }

    fn watch_cursor_arrival(&self, x: i32, y: i32) {
        crate::input::visual::watch_cursor_arrival(x + self.origin_x, y + self.origin_y);
    }

    fn on_focus_arrived(&self) {
        crate::input::visual::flash_screen();
        crate::input::visual::enlarge_cursor_briefly();
    }

    fn locate_cursor(&self) {
        crate::input::visual::locate_flash();
        crate::input::visual::enlarge_cursor_briefly();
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
