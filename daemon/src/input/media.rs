//! Media keys across operating systems: which native code is which key.
//!
//! Pure tables, so the mapping is tested without any keyboard. Capture turns a
//! native code into an `InputEvent::MediaKey`; injection turns it back into
//! the target's native form.

use super::types::MediaKey;

// macOS: NX_KEYTYPE_* (IOKit/hidsystem/ev_keymap.h), carried in the data1 of
// a system-defined event (subtype 8, NX_SUBTYPE_AUX_CONTROL_BUTTONS).
const NX_SOUND_UP: i64 = 0;
const NX_SOUND_DOWN: i64 = 1;
const NX_BRIGHTNESS_UP: i64 = 2;
const NX_BRIGHTNESS_DOWN: i64 = 3;
const NX_MUTE: i64 = 7;
const NX_PLAY: i64 = 16;
const NX_NEXT: i64 = 17;
const NX_PREVIOUS: i64 = 18;
const NX_FAST: i64 = 19;
const NX_REWIND: i64 = 20;

impl MediaKey {
    /// From a macOS NX_KEYTYPE. Apple keyboards send FAST/REWIND for the
    /// next/previous keys; others send NEXT/PREVIOUS — both count.
    pub fn from_macos(nx: i64) -> Option<Self> {
        Some(match nx {
            NX_PLAY => Self::PlayPause,
            NX_NEXT | NX_FAST => Self::Next,
            NX_PREVIOUS | NX_REWIND => Self::Previous,
            NX_SOUND_UP => Self::VolumeUp,
            NX_SOUND_DOWN => Self::VolumeDown,
            NX_MUTE => Self::Mute,
            NX_BRIGHTNESS_UP => Self::BrightnessUp,
            NX_BRIGHTNESS_DOWN => Self::BrightnessDown,
            _ => return None,
        })
    }

    /// The NX_KEYTYPE to inject on macOS — what an Apple keyboard sends.
    pub fn macos(self) -> i64 {
        match self {
            Self::PlayPause => NX_PLAY,
            Self::Next => NX_FAST,
            Self::Previous => NX_REWIND,
            Self::VolumeUp => NX_SOUND_UP,
            Self::VolumeDown => NX_SOUND_DOWN,
            Self::Mute => NX_MUTE,
            Self::BrightnessUp => NX_BRIGHTNESS_UP,
            Self::BrightnessDown => NX_BRIGHTNESS_DOWN,
        }
    }

    /// From a Linux evdev key code (linux/input-event-codes.h).
    pub fn from_evdev(code: u16) -> Option<Self> {
        Some(match code {
            164 | 200 | 201 => Self::PlayPause, // KEY_PLAYPAUSE, KEY_PLAYCD, KEY_PAUSECD
            163 => Self::Next,                  // KEY_NEXTSONG
            165 => Self::Previous,              // KEY_PREVIOUSSONG
            115 => Self::VolumeUp,              // KEY_VOLUMEUP
            114 => Self::VolumeDown,            // KEY_VOLUMEDOWN
            113 => Self::Mute,                  // KEY_MUTE
            225 => Self::BrightnessUp,          // KEY_BRIGHTNESSUP
            224 => Self::BrightnessDown,        // KEY_BRIGHTNESSDOWN
            _ => return None,
        })
    }

    /// The evdev code to inject on Linux.
    pub fn evdev(self) -> u16 {
        match self {
            Self::PlayPause => 164,
            Self::Next => 163,
            Self::Previous => 165,
            Self::VolumeUp => 115,
            Self::VolumeDown => 114,
            Self::Mute => 113,
            Self::BrightnessUp => 225,
            Self::BrightnessDown => 224,
        }
    }

    /// From a Windows virtual-key code.
    pub fn from_windows_vk(vk: u16) -> Option<Self> {
        Some(match vk {
            0xB3 => Self::PlayPause,  // VK_MEDIA_PLAY_PAUSE
            0xB0 => Self::Next,       // VK_MEDIA_NEXT_TRACK
            0xB1 => Self::Previous,   // VK_MEDIA_PREV_TRACK
            0xAF => Self::VolumeUp,   // VK_VOLUME_UP
            0xAE => Self::VolumeDown, // VK_VOLUME_DOWN
            0xAD => Self::Mute,       // VK_VOLUME_MUTE
            _ => return None,
        })
    }

    /// The virtual key to inject on Windows. Windows has no brightness key.
    pub fn windows_vk(self) -> Option<u16> {
        Some(match self {
            Self::PlayPause => 0xB3,
            Self::Next => 0xB0,
            Self::Previous => 0xB1,
            Self::VolumeUp => 0xAF,
            Self::VolumeDown => 0xAE,
            Self::Mute => 0xAD,
            Self::BrightnessUp | Self::BrightnessDown => return None,
        })
    }
}

/// Decode a macOS system-defined event's `data1` for subtype 8: the media key
/// and whether it went down (state 0xA) or up (0xB).
pub fn decode_macos_aux(data1: i64) -> Option<(MediaKey, bool)> {
    let key = MediaKey::from_macos((data1 & 0xFFFF_0000) >> 16)?;
    match (data1 & 0xFF00) >> 8 {
        0xA => Some((key, true)),
        0xB => Some((key, false)),
        _ => None,
    }
}

/// The `data1` to post for a macOS media key press or release.
pub fn encode_macos_aux(key: MediaKey, down: bool) -> i64 {
    (key.macos() << 16) | (if down { 0xA } else { 0xB } << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [MediaKey; 8] = [
        MediaKey::PlayPause,
        MediaKey::Next,
        MediaKey::Previous,
        MediaKey::VolumeUp,
        MediaKey::VolumeDown,
        MediaKey::Mute,
        MediaKey::BrightnessUp,
        MediaKey::BrightnessDown,
    ];

    #[test]
    fn every_key_round_trips_through_each_os() {
        for k in ALL {
            assert_eq!(MediaKey::from_macos(k.macos()), Some(k));
            assert_eq!(MediaKey::from_evdev(k.evdev()), Some(k));
            if let Some(vk) = k.windows_vk() {
                assert_eq!(MediaKey::from_windows_vk(vk), Some(k));
            }
            for down in [true, false] {
                assert_eq!(decode_macos_aux(encode_macos_aux(k, down)), Some((k, down)));
            }
        }
    }

    #[test]
    fn apple_next_and_previous_keys_are_recognised() {
        // An Apple keyboard's F9/F7 send FAST/REWIND, not NEXT/PREVIOUS.
        assert_eq!(MediaKey::from_macos(NX_FAST), Some(MediaKey::Next));
        assert_eq!(MediaKey::from_macos(NX_REWIND), Some(MediaKey::Previous));
    }

    #[test]
    fn a_real_play_press_decodes() {
        // data1 of a play/pause key-down as macOS delivers it: type 16, state 0xA.
        assert_eq!(decode_macos_aux(0x0010_0A00), Some((MediaKey::PlayPause, true)));
        assert_eq!(decode_macos_aux(0x0010_0B00), Some((MediaKey::PlayPause, false)));
        assert_eq!(decode_macos_aux(0x0063_0A00), None, "unknown key type");
    }
}
