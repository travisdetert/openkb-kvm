/// Bidirectional mapping between macOS virtual keycodes and Linux evdev keycodes.
///
/// The wire protocol uses macOS keycodes. Linux capture converts evdev→macOS before
/// sending, and Linux injection converts macOS→evdev before writing to uinput.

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
    t[27] = 13;  // Minus
    t[24] = 12;  // Equals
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
    t
};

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
}
