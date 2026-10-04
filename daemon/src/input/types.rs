use serde::{Deserialize, Serialize};

/// Caps Lock (macOS keycode 57). A toggle, not a held key (ADR 0048): on the
/// wire a KeyDown means one press — toggle — and a KeyUp means nothing.
pub const CAPS_LOCK: u16 = 57;

/// Platform-agnostic input event using USB HID keycodes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum InputEvent {
    KeyDown { keycode: u16, modifiers: Modifiers },
    KeyUp { keycode: u16, modifiers: Modifiers },
    ModifierChange { modifiers: Modifiers },
    MouseMove { dx: i32, dy: i32 },
    MouseMoveAbsolute { x: i32, y: i32 },
    MouseButtonDown { button: MouseButton },
    MouseButtonUp { button: MouseButton },
    ScrollWheel { dx: i32, dy: i32 },
    /// A media key — play/pause, track, volume, mute, brightness — pressed
    /// (`down`) or released. Each OS delivers these outside its normal key
    /// events (macOS: a system-defined event; Linux: dedicated evdev codes;
    /// Windows: media virtual keys), so they travel as their own event and are
    /// injected in the target's native form (`input::media`). Appended last so
    /// every earlier variant keeps its wire index.
    MediaKey { key: MediaKey, down: bool },
    /// Continuous scrolling (trackpad, Magic Mouse) in points, same direction
    /// convention as `ScrollWheel`. `ScrollWheel` counts whole notches, which
    /// rounds a slow two-finger drag to nothing (`input::scroll`, ADR 0026).
    ScrollSmooth { dx: i32, dy: i32 },
}

/// The media keys a KVM forwards.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
    BrightnessUp,
    BrightnessDown,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_input_event_serialization() {
        let event = InputEvent::KeyDown {
            keycode: 36, // Return key
            modifiers: Modifiers {
                shift: false,
                control: true,
                alt: false,
                meta: false,
            },
        };

        let serialized = serde_json::to_string(&event).unwrap();
        let deserialized: InputEvent = serde_json::from_str(&serialized).unwrap();

        match deserialized {
            InputEvent::KeyDown { keycode, modifiers } => {
                assert_eq!(keycode, 36);
                assert!(!modifiers.shift);
                assert!(modifiers.control);
                assert!(!modifiers.alt);
                assert!(!modifiers.meta);
            }
            _ => panic!("Wrong event type after deserialization"),
        }
    }

    #[test]
    fn test_modifier_change_event() {
        let modifiers = Modifiers {
            shift: true,
            control: false,
            alt: true,
            meta: false,
        };

        let event = InputEvent::ModifierChange { modifiers };

        match event {
            InputEvent::ModifierChange { modifiers } => {
                assert!(modifiers.shift);
                assert!(!modifiers.control);
                assert!(modifiers.alt);
                assert!(!modifiers.meta);
            }
            _ => panic!("Wrong event type"),
        }
    }

    #[test]
    fn test_modifiers_default() {
        let mods = Modifiers::default();
        assert!(!mods.shift);
        assert!(!mods.control);
        assert!(!mods.alt);
        assert!(!mods.meta);
    }

    #[test]
    fn test_modifiers_equality() {
        let mods1 = Modifiers {
            shift: true,
            control: false,
            alt: true,
            meta: false,
        };

        let mods2 = Modifiers {
            shift: true,
            control: false,
            alt: true,
            meta: false,
        };

        let mods3 = Modifiers {
            shift: true,
            control: true,
            alt: true,
            meta: false,
        };

        assert_eq!(mods1, mods2);
        assert_ne!(mods1, mods3);
    }

    #[test]
    fn test_mouse_button_variants() {
        let buttons = [
            MouseButton::Left,
            MouseButton::Right,
            MouseButton::Middle,
            MouseButton::Back,
            MouseButton::Forward,
        ];

        for button in buttons {
            let event = InputEvent::MouseButtonDown { button };
            let serialized = serde_json::to_string(&event).unwrap();
            let _deserialized: InputEvent = serde_json::from_str(&serialized).unwrap();
        }
    }

    #[test]
    fn test_complex_key_combinations() {
        // Test Ctrl+Shift+C
        let event = InputEvent::KeyDown {
            keycode: 8, // C key
            modifiers: Modifiers {
                shift: true,
                control: true,
                alt: false,
                meta: false,
            },
        };

        let serialized = serde_json::to_string(&event).unwrap();
        let deserialized: InputEvent = serde_json::from_str(&serialized).unwrap();

        match deserialized {
            InputEvent::KeyDown { keycode, modifiers } => {
                assert_eq!(keycode, 8);
                assert!(modifiers.shift);
                assert!(modifiers.control);
                assert!(!modifiers.alt);
                assert!(!modifiers.meta);
            }
            _ => panic!("Wrong event type"),
        }
    }
}