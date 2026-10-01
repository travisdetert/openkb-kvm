use openkb_core::{Key, Modifier, Shortcut, Translator, TranslationResult};
use openkb_core::config::{Platform, SourceModel};
use super::types::{InputEvent, Modifiers};

/// Convert a macOS virtual keycode to a semantic Key.
pub fn macos_keycode_to_key(keycode: u16) -> Option<Key> {
    match keycode {
        // Letters (macOS virtual keycodes)
        0 => Some(Key::A),
        11 => Some(Key::B),
        8 => Some(Key::C),
        2 => Some(Key::D),
        14 => Some(Key::E),
        3 => Some(Key::F),
        5 => Some(Key::G),
        4 => Some(Key::H),
        34 => Some(Key::I),
        38 => Some(Key::J),
        40 => Some(Key::K),
        37 => Some(Key::L),
        46 => Some(Key::M),
        45 => Some(Key::N),
        31 => Some(Key::O),
        35 => Some(Key::P),
        12 => Some(Key::Q),
        15 => Some(Key::R),
        1 => Some(Key::S),
        17 => Some(Key::T),
        32 => Some(Key::U),
        9 => Some(Key::V),
        13 => Some(Key::W),
        7 => Some(Key::X),
        16 => Some(Key::Y),
        6 => Some(Key::Z),

        // Numbers
        29 => Some(Key::Num0),
        18 => Some(Key::Num1),
        19 => Some(Key::Num2),
        20 => Some(Key::Num3),
        21 => Some(Key::Num4),
        23 => Some(Key::Num5),
        22 => Some(Key::Num6),
        26 => Some(Key::Num7),
        28 => Some(Key::Num8),
        25 => Some(Key::Num9),

        // Function keys
        122 => Some(Key::F1),
        120 => Some(Key::F2),
        99 => Some(Key::F3),
        118 => Some(Key::F4),
        96 => Some(Key::F5),
        97 => Some(Key::F6),
        98 => Some(Key::F7),
        100 => Some(Key::F8),
        101 => Some(Key::F9),
        109 => Some(Key::F10),
        103 => Some(Key::F11),
        111 => Some(Key::F12),

        // Arrow keys
        126 => Some(Key::Up),
        125 => Some(Key::Down),
        123 => Some(Key::Left),
        124 => Some(Key::Right),

        // Navigation
        115 => Some(Key::Home),
        119 => Some(Key::End),
        116 => Some(Key::PageUp),
        121 => Some(Key::PageDown),

        // Editing
        51 => Some(Key::Backspace),
        117 => Some(Key::Delete),
        48 => Some(Key::Tab),
        36 => Some(Key::Return),
        53 => Some(Key::Escape),
        49 => Some(Key::Space),

        // Symbols
        27 => Some(Key::Minus),
        24 => Some(Key::Equal),
        33 => Some(Key::LeftBracket),
        30 => Some(Key::RightBracket),
        42 => Some(Key::Backslash),
        41 => Some(Key::Semicolon),
        39 => Some(Key::Quote),
        50 => Some(Key::Grave),
        43 => Some(Key::Comma),
        47 => Some(Key::Period),
        44 => Some(Key::Slash),

        // Modifier keys
        57 => Some(Key::CapsLock),

        _ => None,
    }
}

/// Convert a semantic Key back to a macOS virtual keycode.
pub fn key_to_macos_keycode(key: &Key) -> Option<u16> {
    match key {
        Key::A => Some(0),
        Key::B => Some(11),
        Key::C => Some(8),
        Key::D => Some(2),
        Key::E => Some(14),
        Key::F => Some(3),
        Key::G => Some(5),
        Key::H => Some(4),
        Key::I => Some(34),
        Key::J => Some(38),
        Key::K => Some(40),
        Key::L => Some(37),
        Key::M => Some(46),
        Key::N => Some(45),
        Key::O => Some(31),
        Key::P => Some(35),
        Key::Q => Some(12),
        Key::R => Some(15),
        Key::S => Some(1),
        Key::T => Some(17),
        Key::U => Some(32),
        Key::V => Some(9),
        Key::W => Some(13),
        Key::X => Some(7),
        Key::Y => Some(16),
        Key::Z => Some(6),

        Key::Num0 => Some(29),
        Key::Num1 => Some(18),
        Key::Num2 => Some(19),
        Key::Num3 => Some(20),
        Key::Num4 => Some(21),
        Key::Num5 => Some(23),
        Key::Num6 => Some(22),
        Key::Num7 => Some(26),
        Key::Num8 => Some(28),
        Key::Num9 => Some(25),

        Key::F1 => Some(122),
        Key::F2 => Some(120),
        Key::F3 => Some(99),
        Key::F4 => Some(118),
        Key::F5 => Some(96),
        Key::F6 => Some(97),
        Key::F7 => Some(98),
        Key::F8 => Some(100),
        Key::F9 => Some(101),
        Key::F10 => Some(109),
        Key::F11 => Some(103),
        Key::F12 => Some(111),

        Key::Up => Some(126),
        Key::Down => Some(125),
        Key::Left => Some(123),
        Key::Right => Some(124),

        Key::Home => Some(115),
        Key::End => Some(119),
        Key::PageUp => Some(116),
        Key::PageDown => Some(121),

        Key::Backspace => Some(51),
        Key::Delete => Some(117),
        Key::Tab => Some(48),
        Key::Return => Some(36),
        Key::Escape => Some(53),
        Key::Space => Some(49),

        Key::Minus => Some(27),
        Key::Equal => Some(24),
        Key::LeftBracket => Some(33),
        Key::RightBracket => Some(30),
        Key::Backslash => Some(42),
        Key::Semicolon => Some(41),
        Key::Quote => Some(39),
        Key::Grave => Some(50),
        Key::Comma => Some(43),
        Key::Period => Some(47),
        Key::Slash => Some(44),

        Key::CapsLock => Some(57),

        // Modifier keys — not mapped to single keycodes here
        Key::ShiftLeft | Key::ShiftRight |
        Key::ControlLeft | Key::ControlRight |
        Key::AltLeft | Key::AltRight |
        Key::MetaLeft | Key::MetaRight => None,
    }
}

/// Convert bool modifier fields to semantic modifiers based on source model.
pub fn modifiers_to_semantic(mods: &Modifiers, source_model: SourceModel) -> Vec<Modifier> {
    let mut result = Vec::new();

    match source_model {
        SourceModel::MacOS => {
            // macOS: meta (Cmd) = Primary, alt (Option) = Secondary, control = Tertiary
            if mods.meta { result.push(Modifier::Primary); }
            if mods.alt { result.push(Modifier::Secondary); }
            if mods.control { result.push(Modifier::Tertiary); }
        }
        SourceModel::Windows => {
            // Windows/Linux: control = Primary, alt = Secondary, meta (Win) = Tertiary
            if mods.control { result.push(Modifier::Primary); }
            if mods.alt { result.push(Modifier::Secondary); }
            if mods.meta { result.push(Modifier::Tertiary); }
        }
    }

    if mods.shift { result.push(Modifier::Shift); }
    result
}

/// Convert semantic modifiers back to bool fields for the target platform.
pub fn semantic_to_modifiers(mods: &[Modifier], platform: Platform) -> Modifiers {
    let mut result = Modifiers::default();

    for m in mods {
        match (m, platform) {
            (Modifier::Primary, Platform::MacOS) => result.meta = true,
            (Modifier::Primary, Platform::Linux | Platform::Windows) => result.control = true,
            (Modifier::Secondary, _) => result.alt = true,
            (Modifier::Tertiary, Platform::MacOS) => result.control = true,
            (Modifier::Tertiary, Platform::Linux | Platform::Windows) => result.meta = true,
            (Modifier::Shift, _) => result.shift = true,
        }
    }

    result
}

/// Translate an input event from source platform conventions to native conventions.
/// Mouse and scroll events pass through unchanged. Only KeyDown/KeyUp with modifiers
/// are candidates for translation.
pub fn translate_input_event(
    event: &InputEvent,
    translator: &Translator,
    source_model: SourceModel,
    target_platform: Platform,
) -> InputEvent {
    match event {
        InputEvent::KeyDown { keycode, modifiers } | InputEvent::KeyUp { keycode, modifiers } => {
            // No modifiers pressed — pass through
            if !modifiers.shift && !modifiers.control && !modifiers.alt && !modifiers.meta {
                return event.clone();
            }

            // Convert keycode to semantic key
            let key = match macos_keycode_to_key(*keycode) {
                Some(k) => k,
                None => return event.clone(),
            };

            // Build semantic shortcut
            let semantic_mods = modifiers_to_semantic(modifiers, source_model);
            let shortcut = Shortcut::new(key, semantic_mods);

            // Ask translator
            match translator.translate(&shortcut) {
                TranslationResult::Passthrough | TranslationResult::NotFound => {
                    event.clone()
                }
                TranslationResult::Translated(translated) => {
                    let new_keycode = key_to_macos_keycode(&translated.key)
                        .unwrap_or(*keycode);
                    let new_modifiers = semantic_to_modifiers(
                        &translated.modifiers,
                        target_platform,
                    );

                    match event {
                        InputEvent::KeyDown { .. } => InputEvent::KeyDown {
                            keycode: new_keycode,
                            modifiers: new_modifiers,
                        },
                        InputEvent::KeyUp { .. } => InputEvent::KeyUp {
                            keycode: new_keycode,
                            modifiers: new_modifiers,
                        },
                        _ => unreachable!(),
                    }
                }
            }
        }
        // All non-keyboard events pass through unchanged
        _ => event.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkb_core::mapping::embedded_mappings;

    #[test]
    fn media_keys_pass_through_translation_unchanged() {
        let config = openkb_core::Config::default_for_model(SourceModel::MacOS);
        let translator = Translator::for_current_platform(config, embedded_mappings());
        let event = InputEvent::MediaKey { key: crate::input::types::MediaKey::Mute, down: true };
        for target in [Platform::MacOS, Platform::Linux, Platform::Windows] {
            assert_eq!(translate_input_event(&event, &translator, SourceModel::MacOS, target), event);
        }
    }

    #[test]
    fn keycode_roundtrip_letters() {
        for (code, key) in [(0, Key::A), (1, Key::S), (8, Key::C)] {
            assert_eq!(macos_keycode_to_key(code), Some(key.clone()));
            assert_eq!(key_to_macos_keycode(&key), Some(code));
        }
    }

    #[test]
    fn keycode_roundtrip_numbers() {
        assert_eq!(macos_keycode_to_key(18), Some(Key::Num1));
        assert_eq!(key_to_macos_keycode(&Key::Num1), Some(18));
    }

    #[test]
    fn keycode_roundtrip_arrows() {
        assert_eq!(macos_keycode_to_key(123), Some(Key::Left));
        assert_eq!(key_to_macos_keycode(&Key::Left), Some(123));
    }

    #[test]
    fn keycode_roundtrip_fkeys() {
        assert_eq!(macos_keycode_to_key(122), Some(Key::F1));
        assert_eq!(key_to_macos_keycode(&Key::F1), Some(122));
    }

    #[test]
    fn keycode_roundtrip_symbols() {
        assert_eq!(macos_keycode_to_key(27), Some(Key::Minus));
        assert_eq!(key_to_macos_keycode(&Key::Minus), Some(27));
    }

    #[test]
    fn modifiers_macos_model() {
        let mods = Modifiers { shift: false, control: false, alt: false, meta: true };
        let semantic = modifiers_to_semantic(&mods, SourceModel::MacOS);
        assert_eq!(semantic, vec![Modifier::Primary]);

        let mods = Modifiers { shift: false, control: false, alt: true, meta: false };
        let semantic = modifiers_to_semantic(&mods, SourceModel::MacOS);
        assert_eq!(semantic, vec![Modifier::Secondary]);

        let mods = Modifiers { shift: false, control: true, alt: false, meta: false };
        let semantic = modifiers_to_semantic(&mods, SourceModel::MacOS);
        assert_eq!(semantic, vec![Modifier::Tertiary]);
    }

    #[test]
    fn translate_cmd_c_to_ctrl_c_on_linux() {
        let config = openkb_core::Config::default_for_model(SourceModel::MacOS);
        // Override target to Linux for testing
        let config = openkb_core::Config {
            target_platform: Platform::Linux,
            ..config
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let event = InputEvent::KeyDown {
            keycode: 8, // C
            modifiers: Modifiers { shift: false, control: false, alt: false, meta: true },
        };

        let translated = translate_input_event(
            &event,
            &translator,
            SourceModel::MacOS,
            Platform::Linux,
        );

        match translated {
            InputEvent::KeyDown { keycode, modifiers } => {
                assert_eq!(keycode, 8); // Still C
                assert!(modifiers.control); // Ctrl instead of Cmd
                assert!(!modifiers.meta);
            }
            _ => panic!("Expected KeyDown"),
        }
    }

    #[test]
    fn non_modifier_key_passes_through() {
        let config = openkb_core::Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::Linux,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let event = InputEvent::KeyDown {
            keycode: 8, // C with no modifiers
            modifiers: Modifiers::default(),
        };

        let translated = translate_input_event(
            &event,
            &translator,
            SourceModel::MacOS,
            Platform::Linux,
        );

        assert_eq!(translated, event);
    }

    #[test]
    fn mouse_event_passes_through() {
        let config = openkb_core::Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::Linux,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let event = InputEvent::MouseMove { dx: 10, dy: 20 };
        let translated = translate_input_event(
            &event,
            &translator,
            SourceModel::MacOS,
            Platform::Linux,
        );
        assert_eq!(translated, event);
    }

    #[test]
    fn same_platform_passthrough() {
        let config = openkb_core::Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::MacOS,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let event = InputEvent::KeyDown {
            keycode: 8,
            modifiers: Modifiers { shift: false, control: false, alt: false, meta: true },
        };

        let translated = translate_input_event(
            &event,
            &translator,
            SourceModel::MacOS,
            Platform::MacOS,
        );

        // Same platform → passthrough, event unchanged
        assert_eq!(translated, event);
    }
}
