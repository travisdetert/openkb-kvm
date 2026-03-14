use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::clipboard::{ClipboardManager, ClipboardWatcher};
use crate::input::capture::InputCapture;
use crate::input::inject::InputInjector;
use crate::input::macos::{MacOSCapture, MacOSInjector};
use crate::input::types::InputEvent;
use crate::net::protocol::ClipboardContent;

use super::{PlatformAdapter, PlatformEvent};

pub struct MacOSAdapter {
    capture: MacOSCapture,
    injector: MacOSInjector,
    clipboard_manager: Option<Arc<ClipboardManager>>,
    clipboard_watcher: Option<ClipboardWatcher>,
    screen_width: u32,
    screen_height: u32,
}

impl MacOSAdapter {
    pub fn new() -> Self {
        let capture = MacOSCapture::new();
        let grab_state = capture.grab_state();
        let injector = MacOSInjector::with_grab_state(grab_state);

        let (screen_width, screen_height) = injector
            .screen_size()
            .unwrap_or((1920, 1080));

        let clipboard_manager = match ClipboardManager::new() {
            Ok(cm) => {
                info!("Clipboard manager initialized");
                Some(Arc::new(cm))
            }
            Err(e) => {
                warn!("Failed to initialize clipboard: {}. Clipboard sharing disabled.", e);
                None
            }
        };

        let clipboard_watcher = if clipboard_manager.is_some() {
            Some(ClipboardWatcher::new())
        } else {
            None
        };

        Self {
            capture,
            injector,
            clipboard_manager,
            clipboard_watcher,
            screen_width,
            screen_height,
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
        if let Some(ref watcher) = self.clipboard_watcher {
            watcher.start(clip_tx);
            info!("Clipboard watcher started (250ms polling)");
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
                        if tx.send(PlatformEvent::ClipboardChanged(event.content)).await.is_err() {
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
        self.injector.warp_cursor(x, y)
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        self.injector.cursor_position()
    }

    fn on_focus_arrived(&self) {
        crate::input::visual::flash_screen();
        crate::input::visual::enlarge_cursor_briefly();
    }

    fn clipboard_available(&self) -> bool {
        self.clipboard_manager.is_some()
    }

    fn read_clipboard(&self) -> Result<Option<ClipboardContent>> {
        match &self.clipboard_manager {
            Some(cm) => cm.read_content(),
            None => Ok(None),
        }
    }

    fn write_clipboard(&self, content: &ClipboardContent) -> Result<()> {
        match &self.clipboard_manager {
            Some(cm) => cm.write_content(content),
            None => Ok(()),
        }
    }

    fn suppress_clipboard_echo(&self, content: &ClipboardContent) {
        if let Some(ref watcher) = self.clipboard_watcher {
            watcher.suppress_next(content);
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
