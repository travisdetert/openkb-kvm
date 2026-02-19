use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{debug, info};

use super::capture::InputCapture;
use super::inject::InputInjector;
use super::types::InputEvent;

/// Linux input capture using evdev/libinput.
pub struct LinuxCapture {
    running: bool,
}

impl LinuxCapture {
    pub fn new() -> Self {
        Self { running: false }
    }
}

impl InputCapture for LinuxCapture {
    fn start(&mut self, tx: mpsc::Sender<InputEvent>) -> Result<()> {
        if self.running {
            return Ok(());
        }
        self.running = true;
        info!("Linux input capture started (evdev)");

        std::thread::spawn(move || {
            info!("evdev capture thread started (stub - real implementation in Phase 2)");
            // The real implementation will:
            // 1. Open /dev/input/event* devices via evdev
            // 2. Convert evdev events to our InputEvent types
            // 3. Send events through the mpsc channel
            let _ = tx;
        });

        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running = false;
        info!("Linux input capture stopped");
        Ok(())
    }

    fn grab(&mut self) -> Result<()> {
        info!("Linux input grab enabled");
        Ok(())
    }

    fn release(&mut self) -> Result<()> {
        info!("Linux input grab released");
        Ok(())
    }

    fn is_grabbing(&self) -> bool {
        false
    }
}

/// Linux input injection using uinput.
pub struct LinuxInjector;

impl LinuxInjector {
    pub fn new() -> Self {
        Self
    }
}

impl InputInjector for LinuxInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        debug!("Injecting event: {:?}", event);
        // Will use uinput virtual device
        Ok(())
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        debug!("Warping cursor to ({}, {})", x, y);
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        Ok((0, 0))
    }

    fn screen_size(&self) -> Result<(u32, u32)> {
        Ok((1920, 1080))
    }
}
