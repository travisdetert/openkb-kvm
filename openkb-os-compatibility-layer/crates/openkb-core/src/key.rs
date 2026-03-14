/// Platform-agnostic key representation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    // Letters
    A, B, C, D, E, F, G, H, I, J, K, L, M,
    N, O, P, Q, R, S, T, U, V, W, X, Y, Z,

    // Numbers
    Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9,

    // Function keys
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,

    // Arrow keys
    Up, Down, Left, Right,

    // Navigation
    Home, End, PageUp, PageDown,

    // Editing
    Backspace, Delete, Tab, Return, Escape, Space,

    // Symbols
    Minus, Equal, LeftBracket, RightBracket, Backslash,
    Semicolon, Quote, Grave, Comma, Period, Slash,

    // Modifier keys (as keys, not as modifiers)
    ShiftLeft, ShiftRight, ControlLeft, ControlRight,
    AltLeft, AltRight, MetaLeft, MetaRight,
    CapsLock,
}
