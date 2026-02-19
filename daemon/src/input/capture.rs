use super::types::InputEvent;
use tokio::sync::mpsc;

/// Trait for platform-specific input capture.
pub trait InputCapture: Send {
    /// Start capturing input events. Sends events to the provided channel.
    /// Returns a handle that can be used to stop capture.
    fn start(&mut self, tx: mpsc::Sender<InputEvent>) -> anyhow::Result<()>;

    /// Stop capturing input events.
    fn stop(&mut self) -> anyhow::Result<()>;

    /// Grab all input (prevent local processing). Used when controlling a remote machine.
    fn grab(&mut self) -> anyhow::Result<()>;

    /// Release grabbed input (resume local processing).
    fn release(&mut self) -> anyhow::Result<()>;

    /// Check if input is currently grabbed.
    fn is_grabbing(&self) -> bool;
}
