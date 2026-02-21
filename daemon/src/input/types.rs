use serde::{Deserialize, Serialize};

/// Platform-agnostic input event using USB HID keycodes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InputEvent {
    KeyDown { keycode: u16, modifiers: Modifiers },
    KeyUp { keycode: u16, modifiers: Modifiers },
    ModifierChange { modifiers: Modifiers },
    MouseMove { dx: i32, dy: i32 },
    MouseMoveAbsolute { x: i32, y: i32 },
    MouseButtonDown { button: MouseButton },
    MouseButtonUp { button: MouseButton },
    ScrollWheel { dx: i32, dy: i32 },
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}
