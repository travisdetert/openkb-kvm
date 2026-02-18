use super::types::InputEvent;

/// Trait for platform-specific input injection.
pub trait InputInjector: Send {
    /// Inject an input event into the local system.
    fn inject(&self, event: &InputEvent) -> anyhow::Result<()>;

    /// Move the cursor to an absolute position.
    fn warp_cursor(&self, x: i32, y: i32) -> anyhow::Result<()>;

    /// Get the current cursor position.
    fn cursor_position(&self) -> anyhow::Result<(i32, i32)>;

    /// Get the screen dimensions.
    fn screen_size(&self) -> anyhow::Result<(u32, u32)>;
}
