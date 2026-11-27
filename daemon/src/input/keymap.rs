/// Bidirectional mapping between macOS virtual keycodes and platform-specific keycodes.
///
/// The wire protocol uses macOS keycodes. Platform capture converts native→macOS before
/// sending, and platform injection converts macOS→native before injection.

/// Convert a macOS virtual keycode to a Linux evdev keycode.
/// Returns None for unknown keycodes.
pub fn macos_to_evdev(macos: u16) -> Option<u16> {
    if (macos as usize) < MACOS_TO_EVDEV.len() {
        let ev = MACOS_TO_EVDEV[macos as usize];
        if ev != 0 { Some(ev) } else { None }
    } else {
        None
    }
}

/// Convert a Linux evdev keycode to a macOS virtual keycode.
/// Returns None for unknown keycodes.
pub fn evdev_to_macos(evdev: u16) -> Option<u16> {
    if (evdev as usize) < EVDEV_TO_MACOS.len() {
        let mac = EVDEV_TO_MACOS[evdev as usize];
        if mac != 0xFFFF { Some(mac) } else { None }
    } else {
        None
    }
}

// macOS keycode → evdev keycode. Index = macOS keycode, value = evdev keycode.
// 0 means unmapped.
const MACOS_TO_EVDEV: [u16; 128] = {
    let mut t = [0u16; 128];
    // Letters
    t[0] = 30;   // A
    t[11] = 48;  // B
    t[8] = 46;   // C
    t[2] = 32;   // D
    t[14] = 18;  // E
    t[3] = 33;   // F
    t[5] = 34;   // G
    t[4] = 35;   // H
    t[34] = 23;  // I
    t[38] = 36;  // J
    t[40] = 37;  // K
    t[37] = 38;  // L
    t[46] = 50;  // M
    t[45] = 49;  // N
    t[31] = 24;  // O
    t[35] = 25;  // P
    t[12] = 16;  // Q
    t[15] = 19;  // R
    t[1] = 31;   // S
    t[17] = 20;  // T
    t[32] = 22;  // U
    t[9] = 47;   // V
    t[13] = 17;  // W
    t[7] = 45;   // X
    t[16] = 21;  // Y
    t[6] = 44;   // Z
    // Numbers
    t[29] = 11;  // 0
    t[18] = 2;   // 1
    t[19] = 3;   // 2
    t[20] = 4;   // 3
    t[21] = 5;   // 4
    t[23] = 6;   // 5
    t[22] = 7;   // 6
    t[26] = 8;   // 7
    t[28] = 9;   // 8
    t[25] = 10;  // 9
    // Punctuation / symbols
    t[27] = 12;  // Minus → KEY_MINUS (was 13, KEY_EQUAL, from the first commit)
    t[24] = 13;  // Equals → KEY_EQUAL
    t[33] = 26;  // LeftBracket
    t[30] = 27;  // RightBracket
    t[41] = 39;  // Semicolon
    t[39] = 40;  // Quote
    t[50] = 41;  // Grave/Backtick
    t[42] = 43;  // Backslash
    t[43] = 51;  // Comma
    t[47] = 52;  // Period
    t[44] = 53;  // Slash
    // Whitespace / editing
    t[36] = 28;  // Return
    t[48] = 15;  // Tab
    t[49] = 57;  // Space
    t[51] = 14;  // Delete (Backspace)
    t[53] = 1;   // Escape
    t[117] = 111; // ForwardDelete
    // Modifiers
    t[55] = 125; // Left Command → KEY_LEFTMETA
    t[56] = 42;  // Left Shift → KEY_LEFTSHIFT
    t[57] = 58;  // CapsLock
    t[58] = 56;  // Left Option → KEY_LEFTALT
    t[59] = 29;  // Left Control
    t[60] = 54;  // Right Shift
    t[61] = 100; // Right Option → KEY_RIGHTALT
    t[62] = 97;  // Right Control
    t[54] = 126; // Right Command → KEY_RIGHTMETA
    // Function keys
    t[122] = 59;  // F1
    t[120] = 60;  // F2
    t[99] = 61;   // F3
    t[118] = 62;  // F4
    t[96] = 63;   // F5
    t[97] = 64;   // F6
    t[98] = 65;   // F7
    t[100] = 66;  // F8
    t[101] = 67;  // F9
    t[109] = 68;  // F10
    t[103] = 87;  // F11
    t[111] = 88;  // F12
    // F13 is where a Mac keyboard puts a PC's Print Screen; Print ↔ F13 lets the
    // screenshot key cross (ADR 0046).
    t[105] = 99;  // F13 ↔ KEY_SYSRQ (Print)
    // Arrow keys
    t[123] = 105; // Left
    t[124] = 106; // Right
    t[125] = 108; // Down
    t[126] = 103; // Up
    // Navigation
    t[115] = 102; // Home
    t[119] = 107; // End
    t[116] = 104; // PageUp
    t[121] = 109; // PageDown
    t[114] = 110; // Help ↔ Insert (the key in that place on each keyboard)
    // Keypad. A Mac keypad has no NumLock: its digits are always digits. On
    // Linux they are digits only while NumLock is on; see `keypad_digit_as_top_row`
    // and `keypad_without_numlock` for the other state.
    t[82] = 82;   // Keypad 0
    t[83] = 79;   // Keypad 1
    t[84] = 80;   // Keypad 2
    t[85] = 81;   // Keypad 3
    t[86] = 75;   // Keypad 4
    t[87] = 76;   // Keypad 5
    t[88] = 77;   // Keypad 6
    t[89] = 71;   // Keypad 7
    t[91] = 72;   // Keypad 8
    t[92] = 73;   // Keypad 9
    t[65] = 83;   // Keypad Decimal
    t[67] = 55;   // Keypad Multiply
    t[69] = 78;   // Keypad Plus
    t[75] = 98;   // Keypad Divide
    t[76] = 96;   // Keypad Enter
    t[78] = 74;   // Keypad Minus
    t[81] = 117;  // Keypad Equals
    // A Mac keypad's Clear sits where a PC's NumLock is, and macOS reports a PC
    // keyboard's NumLock as Clear.
    t[71] = 69;   // Keypad Clear ↔ NumLock
    t
};

/// The top-row evdev key with the same meaning as a Mac keypad digit or
/// decimal point. A Linux machine with NumLock off would read the keypad key
/// as navigation (1 = End), so the injector types this instead (ADR 0057).
pub fn keypad_digit_as_top_row(macos: u16) -> Option<u16> {
    Some(match macos {
        82 => 11, // 0
        83 => 2,  // 1
        84 => 3,  // 2
        85 => 4,  // 3
        86 => 5,  // 4
        87 => 6,  // 5
        88 => 7,  // 6
        89 => 8,  // 7
        91 => 9,  // 8
        92 => 10, // 9
        65 => 52, // decimal point → period
        _ => return None,
    })
}

/// What a Linux keypad key means with NumLock off, as a macOS keycode: the
/// navigation key printed under the digit. `Some(None)` is a key that does
/// nothing then (keypad 5); `None` is a key NumLock does not affect.
pub fn keypad_without_numlock(macos: u16) -> Option<Option<u16>> {
    Some(match macos {
        82 => Some(114), // 0 → Insert (Help on a Mac keyboard)
        83 => Some(119), // 1 → End
        84 => Some(125), // 2 → Down
        85 => Some(121), // 3 → PageDown
        86 => Some(123), // 4 → Left
        87 => None,      // 5 → nothing
        88 => Some(124), // 6 → Right
        89 => Some(115), // 7 → Home
        91 => Some(126), // 8 → Up
        92 => Some(116), // 9 → PageUp
        65 => Some(117), // decimal → ForwardDelete
        _ => return None,
    })
}

// evdev keycode → macOS keycode. Index = evdev keycode, value = macOS keycode.
// 0xFFFF means unmapped.
const EVDEV_TO_MACOS: [u16; 256] = {
    let mut t = [0xFFFFu16; 256];
    // Build reverse mapping from MACOS_TO_EVDEV
    let src = MACOS_TO_EVDEV;
    let mut i = 0;
    while i < 128 {
        let ev = src[i] as usize;
        if ev != 0 && ev < 256 {
            t[ev] = i as u16;
        }
        i += 1;
    }
    t
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_a_key() {
        // macOS 'A' = 0, evdev KEY_A = 30
        assert_eq!(macos_to_evdev(0), Some(30));
        assert_eq!(evdev_to_macos(30), Some(0));
    }

    #[test]
    fn roundtrip_escape() {
        // macOS Escape = 53, evdev KEY_ESC = 1
        assert_eq!(macos_to_evdev(53), Some(1));
        assert_eq!(evdev_to_macos(1), Some(53));
    }

    #[test]
    fn unknown_returns_none() {
        assert_eq!(macos_to_evdev(200), None);
        assert_eq!(evdev_to_macos(250), None);
    }

    #[test]
    fn all_mapped_keys_roundtrip() {
        for mac in 0u16..128 {
            if let Some(ev) = macos_to_evdev(mac) {
                assert_eq!(evdev_to_macos(ev), Some(mac), "roundtrip failed for macOS={} evdev={}", mac, ev);
            }
        }
    }

    #[test]
    fn test_enter_key_mapping() {
        // Enter/Return key should map correctly
        assert_eq!(macos_to_evdev(36), Some(28)); // macOS Return → evdev KEY_ENTER
        assert_eq!(evdev_to_macos(28), Some(36));
    }

    #[test]
    fn test_modifier_key_mappings() {
        // Test all modifier keys
        assert_eq!(macos_to_evdev(55), Some(125)); // Left Command → KEY_LEFTMETA
        assert_eq!(macos_to_evdev(56), Some(42));  // Left Shift → KEY_LEFTSHIFT
        assert_eq!(macos_to_evdev(58), Some(56));  // Left Option → KEY_LEFTALT
        assert_eq!(macos_to_evdev(59), Some(29));  // Left Control → KEY_LEFTCTRL
        assert_eq!(macos_to_evdev(60), Some(54));  // Right Shift → KEY_RIGHTSHIFT
        assert_eq!(macos_to_evdev(61), Some(100)); // Right Option → KEY_RIGHTALT
        assert_eq!(macos_to_evdev(62), Some(97));  // Right Control → KEY_RIGHTCTRL
    }

    #[test]
    fn test_function_key_mappings() {
        // Test F1-F12 keys
        assert_eq!(macos_to_evdev(122), Some(59)); // F1
        assert_eq!(macos_to_evdev(120), Some(60)); // F2
        assert_eq!(macos_to_evdev(111), Some(88)); // F12
    }

    #[test]
    fn test_arrow_key_mappings() {
        assert_eq!(macos_to_evdev(123), Some(105)); // Left arrow
        assert_eq!(macos_to_evdev(124), Some(106)); // Right arrow
        assert_eq!(macos_to_evdev(125), Some(108)); // Down arrow
        assert_eq!(macos_to_evdev(126), Some(103)); // Up arrow
    }

    #[test]
    fn test_navigation_key_mappings() {
        assert_eq!(macos_to_evdev(115), Some(102)); // Home
        assert_eq!(macos_to_evdev(119), Some(107)); // End
        assert_eq!(macos_to_evdev(116), Some(104)); // PageUp
        assert_eq!(macos_to_evdev(121), Some(109)); // PageDown
    }

    #[test]
    fn test_special_key_mappings() {
        assert_eq!(macos_to_evdev(48), Some(15));  // Tab
        assert_eq!(macos_to_evdev(49), Some(57));  // Space
        assert_eq!(macos_to_evdev(51), Some(14));  // Backspace
        assert_eq!(macos_to_evdev(53), Some(1));   // Escape
        assert_eq!(macos_to_evdev(117), Some(111)); // Delete
    }

    #[test]
    fn test_common_letter_mappings() {
        // Test some common letters
        assert_eq!(macos_to_evdev(0), Some(30));   // A
        assert_eq!(macos_to_evdev(1), Some(31));   // S
        assert_eq!(macos_to_evdev(2), Some(32));   // D
        assert_eq!(macos_to_evdev(3), Some(33));   // F
        assert_eq!(macos_to_evdev(13), Some(17));  // W
    }

    #[test]
    fn test_number_key_mappings() {
        // Test number row
        assert_eq!(macos_to_evdev(18), Some(2));   // 1
        assert_eq!(macos_to_evdev(19), Some(3));   // 2
        assert_eq!(macos_to_evdev(20), Some(4));   // 3
        assert_eq!(macos_to_evdev(29), Some(11));  // 0
    }

    #[test]
    fn test_punctuation_mappings() {
        // evdev: KEY_MINUS = 12, KEY_EQUAL = 13 (linux/input-event-codes.h).
        // These were swapped, and this test asserted the swap (2026-11-26).
        assert_eq!(macos_to_evdev(27), Some(12));  // Minus
        assert_eq!(macos_to_evdev(24), Some(13));  // Equals
        assert_eq!(evdev_to_macos(12), Some(27));
        assert_eq!(macos_to_evdev(54), Some(126)); // Right Command
        assert_eq!(macos_to_evdev(33), Some(26));  // LeftBracket
        assert_eq!(macos_to_evdev(30), Some(27));  // RightBracket
        assert_eq!(macos_to_evdev(41), Some(39));  // Semicolon
        assert_eq!(macos_to_evdev(39), Some(40));  // Quote
    }

    #[test]
    fn keypad_keys_cross_to_linux_keypad_keys() {
        assert_eq!(macos_to_evdev(83), Some(79)); // keypad 1 → KEY_KP1
        assert_eq!(macos_to_evdev(92), Some(73)); // keypad 9 → KEY_KP9
        assert_eq!(macos_to_evdev(76), Some(96)); // keypad Enter → KEY_KPENTER
        assert_eq!(macos_to_evdev(69), Some(78)); // keypad + → KEY_KPPLUS
        assert_eq!(evdev_to_macos(82), Some(82)); // KEY_KP0 → keypad 0
        assert_eq!(evdev_to_macos(69), Some(71)); // NumLock → Clear
    }

    #[test]
    fn every_keypad_digit_has_a_top_row_meaning_and_a_numlock_off_meaning() {
        for mac in [82u16, 83, 84, 85, 86, 87, 88, 89, 91, 92, 65] {
            assert!(keypad_digit_as_top_row(mac).is_some(), "{mac}");
            assert!(keypad_without_numlock(mac).is_some(), "{mac}");
            assert!(macos_to_evdev(mac).is_some(), "{mac}");
        }
        assert_eq!(keypad_digit_as_top_row(83), macos_to_evdev(18)); // keypad 1 types 1
        assert_eq!(keypad_digit_as_top_row(82), macos_to_evdev(29)); // keypad 0 types 0
        // Operators mean the same in either NumLock state.
        for mac in [67u16, 69, 75, 76, 78, 81] {
            assert_eq!(keypad_digit_as_top_row(mac), None);
            assert_eq!(keypad_without_numlock(mac), None);
        }
        assert_eq!(keypad_without_numlock(83), Some(Some(119))); // 1 → End
        assert_eq!(keypad_without_numlock(87), Some(None));      // 5 → nothing
    }

    #[test]
    fn test_windows_vk_mappings() {
        // Test some critical Windows VK mappings via the windows module
        // These would be tested if building on Windows
        #[cfg(target_os = "windows")]
        {
            use crate::input::windows::{windows_vk_to_macos, macos_to_windows_vk};
            
            // Test Enter key
            assert_eq!(windows_vk_to_macos(0x0D), Some(36)); // VK_RETURN → macOS Return
            assert_eq!(macos_to_windows_vk(36), Some(0x0D));
            
            // Test Escape
            assert_eq!(windows_vk_to_macos(0x1B), Some(53)); // VK_ESCAPE → macOS Escape
            assert_eq!(macos_to_windows_vk(53), Some(0x1B));
            
            // Test Space
            assert_eq!(windows_vk_to_macos(0x20), Some(49)); // VK_SPACE → macOS Space
            assert_eq!(macos_to_windows_vk(49), Some(0x20));
            
            // Test letters
            assert_eq!(windows_vk_to_macos(0x41), Some(0));  // VK_A → macOS A
            assert_eq!(macos_to_windows_vk(0), Some(0x41));
            
            assert_eq!(windows_vk_to_macos(0x43), Some(8));  // VK_C → macOS C
            assert_eq!(macos_to_windows_vk(8), Some(0x43));
        }
    }
}
