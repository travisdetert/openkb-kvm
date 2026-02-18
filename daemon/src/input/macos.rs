use anyhow::Result;
use tokio::sync::mpsc;
use tracing::{debug, error, info};

use super::capture::InputCapture;
use super::inject::InputInjector;
use super::types::InputEvent;

/// macOS input capture using CGEventTap.
pub struct MacOSCapture {
    running: bool,
}

impl MacOSCapture {
    pub fn new() -> Self {
        Self { running: false }
    }
}

impl InputCapture for MacOSCapture {
    fn start(&mut self, tx: mpsc::Sender<InputEvent>) -> Result<()> {
        if self.running {
            return Ok(());
        }
        self.running = true;
        info!("macOS input capture started (CGEventTap)");

        // CGEventTap implementation will be added when we integrate with
        // core-graphics in Phase 2. For now this is a stub that will be
        // replaced with the actual event tap loop.
        std::thread::spawn(move || {
            info!("CGEventTap thread started (stub - real implementation in Phase 2)");
            // The real implementation will:
            // 1. Create a CGEventTap for keyboard + mouse events
            // 2. Convert CGEvent types to our InputEvent types
            // 3. Send events through the mpsc channel
            // 4. Run CFRunLoop to process events
        });

        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running = false;
        info!("macOS input capture stopped");
        Ok(())
    }

    fn grab(&mut self) -> Result<()> {
        info!("macOS input grab enabled");
        Ok(())
    }

    fn release(&mut self) -> Result<()> {
        info!("macOS input grab released");
        Ok(())
    }
}

/// macOS input injection using CGEvent.
pub struct MacOSInjector;

impl MacOSInjector {
    pub fn new() -> Self {
        Self
    }
}

impl InputInjector for MacOSInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        debug!("Injecting event: {:?}", event);
        // Will use CGEvent::new_keyboard_event / CGEvent::new_mouse_event
        Ok(())
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        debug!("Warping cursor to ({}, {})", x, y);
        // Will use CGDisplay::warp_mouse_cursor_position
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        // Will use CGEvent::mouseLocation
        Ok((0, 0))
    }

    fn screen_size(&self) -> Result<(u32, u32)> {
        // Will use CGDisplay::main().pixels_wide/high
        Ok((1920, 1080))
    }
}

// Note: ModifierKeys is referenced but doesn't exist yet in types.
// The actual macOS keycode mapping table will be added in Phase 2.
