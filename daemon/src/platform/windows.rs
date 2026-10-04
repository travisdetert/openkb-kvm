
use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::clipboard::ClipboardSubsystem;
use crate::input::capture::InputCapture;
use crate::input::inject::InputInjector;
use crate::input::types::InputEvent;
use crate::input::windows::{WindowsCapture, WindowsInjector};
use crate::net::protocol::ClipboardContent;

use super::{PlatformAdapter, PlatformEvent};

pub struct WindowsAdapter {
    capture: WindowsCapture,
    injector: WindowsInjector,
    clipboard: Option<ClipboardSubsystem>,
    screen_width: u32,
    screen_height: u32,
}

impl WindowsAdapter {
    pub fn new() -> Self {
        let capture = WindowsCapture::new();
        let injector = WindowsInjector::new();

        let (screen_width, screen_height) = injector
            .screen_size()
            .unwrap_or((1920, 1080));

        Self {
            capture,
            injector,
            clipboard: ClipboardSubsystem::new(),
            screen_width,
            screen_height,
        }
    }
}

impl PlatformAdapter for WindowsAdapter {
    fn start(&mut self) -> Result<mpsc::Receiver<PlatformEvent>> {
        let (platform_tx, platform_rx) = mpsc::channel(1024);

        let (input_tx, mut input_rx) = mpsc::channel::<InputEvent>(1024);
        if let Err(e) = self.capture.start(input_tx) {
            warn!("Failed to start input capture: {}. Input sharing will not work.", e);
        }

        // Take reclaim_rx so physical input during remote control returns focus.
        let mut reclaim_rx = self.capture.take_reclaim_rx();

        let (clip_tx, mut clip_rx) = mpsc::channel(64);
        if let Some(ref clipboard) = self.clipboard {
            clipboard.start(clip_tx);
            info!("Clipboard watcher started (clipboard sequence number, 16ms)");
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

    /// The Keyboard control panel's repeat delay (0–3: 250–1000 ms) and speed
    /// (0–31: about 2.5–30 repeats a second). Windows repeats only hardware
    /// keys, never SendInput ones (ADR 0047).
    fn key_repeat(&self) -> Option<(std::time::Duration, std::time::Duration)> {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETKEYBOARDDELAY, SPI_GETKEYBOARDSPEED, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let read = |action| {
            let mut value: u32 = 0;
            let ok = unsafe {
                SystemParametersInfoW(action, 0, Some(&mut value as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
            };
            ok.is_ok().then_some(value)
        };
        let delay = read(SPI_GETKEYBOARDDELAY).unwrap_or(1).min(3);
        let speed = read(SPI_GETKEYBOARDSPEED).unwrap_or(31).min(31);
        let per_second = 2.5 + speed as f64 * (27.5 / 31.0);
        Some((
            std::time::Duration::from_millis(250 * (delay as u64 + 1)),
            std::time::Duration::from_secs_f64(1.0 / per_second),
        ))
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
        // No cursor re-hide needed on Windows.
    }

    fn modifier_release_keycodes(&self) -> Vec<u16> {
        // Same macOS keycodes — wire protocol uses macOS keycodes.
        vec![56, 60, 59, 62, 55, 54, 58, 61]
    }
}
