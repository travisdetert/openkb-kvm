/// Semantic modifier that abstracts platform differences.
///
/// - **Primary**: The main shortcut modifier (Cmd on macOS, Ctrl on Linux/Windows)
/// - **Secondary**: The alternate modifier (Option/Alt on macOS, Alt on Linux/Windows)
/// - **Tertiary**: The third modifier (Control on macOS, Win/Super on Linux/Windows)
/// - **Shift**: Shift on all platforms
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Modifier {
    Primary,
    Secondary,
    Tertiary,
    Shift,
}
