//! Cross-platform keyboard translation.
//!
//! The wire protocol carries *positional* keys: macOS keycodes plus a
//! `Modifiers` struct with `shift/control/alt/meta`. Injection then maps each
//! one back to the physical equivalent — `meta` becomes Command on macOS, the
//! Windows key on Windows, Super on Linux.
//!
//! Preserving position is the wrong thing to preserve. What the user means by a
//! shortcut is not "the key two left of the space bar"; it is *copy*, or *switch
//! app*. Those live on different modifiers per OS, so forwarding positions
//! faithfully produces gibberish on the other machine:
//!
//! | Pressed on | Forwarded as | Lands on the target as |
//! |---|---|---|
//! | macOS `Cmd+C` (copy) | meta+C | Windows `Win+C` — not copy |
//! | Windows `Ctrl+C` (copy) | control+C | macOS `Ctrl+C` — not copy |
//! | macOS `Cmd+Tab` (switch app) | meta+Tab | Windows `Win+Tab` — Task View |
//! | Windows `Alt+Tab` (switch app) | alt+Tab | macOS `Option+Tab` — nothing |
//!
//! This module translates by *intent* instead, in two layers:
//!
//! 1. **The accelerator swap.** macOS puts the primary shortcut modifier on
//!    Command; Windows and Linux put it on Control. Crossing between the two
//!    families swaps `meta` and `control`, so `Cmd+C` becomes `Ctrl+C` and back.
//!    This is what Synergy and Barrier do, and what makes ordinary shortcuts
//!    work at all.
//! 2. **Named gestures.** Window and application switching does *not* follow the
//!    accelerator: it is Command on macOS but **Alt** on Windows and Linux, so
//!    the swap alone still gets it wrong. These few combinations are recognised
//!    by meaning and re-emitted as the target's own native combination.
//!
//! Translation is a pure function of (keystroke, source OS, target OS), so all
//! six direction pairs are unit-tested without a second machine.

use serde::{Deserialize, Serialize};

use super::types::Modifiers;

static LOCAL_OS: std::sync::OnceLock<PeerOs> = std::sync::OnceLock::new();

/// Which OS a machine runs, exchanged during the handshake.
///
/// Without this the daemon cannot translate anything: the correct output for
/// the same keystroke differs per target, so the sender has to know what it is
/// sending to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeerOs {
    MacOs,
    Windows,
    Linux,
    /// A peer running a build that predates OS exchange, or an OS we don't know.
    /// Treated as "no translation" — passing keys through unchanged is wrong,
    /// but it is the same wrongness as before this module existed, whereas
    /// guessing could make a working setup worse.
    Unknown,
}

impl PeerOs {
    /// The OS this daemon presents as, and translates for.
    ///
    /// `OPENKB_FAKE_OS=macos|windows|linux` overrides it. That exists so a
    /// second daemon on the same machine can stand in for a platform you don't
    /// have booted: the assertion "Cmd+Tab reaches a Windows peer as Alt+Tab"
    /// is about bytes on the wire, not about Windows, so it does not need
    /// Windows to be true. It is not a security control — the OS is never a
    /// trust input, and a peer that misreports it only garbles its own keys.
    pub fn local() -> Self {
        *LOCAL_OS.get_or_init(|| match std::env::var("OPENKB_FAKE_OS") {
            Ok(v) => match v.to_ascii_lowercase().as_str() {
                "macos" | "mac" | "darwin" => PeerOs::MacOs,
                "windows" | "win" => PeerOs::Windows,
                "linux" => PeerOs::Linux,
                _ => Self::compiled(),
            },
            Err(_) => Self::compiled(),
        })
    }

    /// The OS this binary was actually built for, ignoring any override.
    pub const fn compiled() -> Self {
        #[cfg(target_os = "macos")]
        {
            PeerOs::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            PeerOs::Windows
        }
        #[cfg(target_os = "linux")]
        {
            PeerOs::Linux
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            PeerOs::Unknown
        }
    }

    /// Whether this OS puts the primary shortcut modifier on Command rather
    /// than Control. Only macOS does.
    fn uses_command_accelerator(self) -> bool {
        matches!(self, PeerOs::MacOs)
    }

    /// Whether translation between these two is meaningful at all.
    fn known(self) -> bool {
        !matches!(self, PeerOs::Unknown)
    }
}

// macOS virtual keycodes used by the gestures below. The wire protocol speaks
// macOS keycodes regardless of which machine produced the event.
const KEY_TAB: u16 = 48;
const KEY_GRAVE: u16 = 50;
const KEY_UP: u16 = 126;

// macOS modifier keycodes, needed because holding a modifier also arrives as an
// ordinary KeyDown/KeyUp carrying the modifier's own keycode.
const KEY_COMMAND_LEFT: u16 = 55;
const KEY_COMMAND_RIGHT: u16 = 54;
const KEY_CONTROL_LEFT: u16 = 59;
const KEY_CONTROL_RIGHT: u16 = 62;

/// A keyboard action whose *meaning* is stable across platforms even though its
/// key combination is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    /// Cycle between applications — macOS Cmd+Tab, Windows/Linux Alt+Tab.
    SwitchApp { reverse: bool },
    /// Cycle between windows of the current application — macOS Cmd+`.
    CycleWindow { reverse: bool },
    /// Show every window at once — Mission Control, Task View.
    Overview,
    /// Cycle tabs inside an application. Ctrl+Tab everywhere, so this one needs
    /// no translation; it is named only so it can be broadcast like the others.
    SwitchTab { reverse: bool },
}

/// Recognise a switcher gesture in a keystroke produced on `source`.
///
/// Only the key that *completes* the gesture is recognised (Tab, grave, arrow);
/// holding the modifier by itself is not a gesture.
pub fn recognize(keycode: u16, mods: Modifiers, source: PeerOs) -> Option<Gesture> {
    let reverse = mods.shift;

    match source {
        PeerOs::MacOs => match keycode {
            // Cmd+Tab, and Ctrl+Tab for in-app tabs.
            KEY_TAB if mods.meta && !mods.control && !mods.alt => {
                Some(Gesture::SwitchApp { reverse })
            }
            KEY_TAB if mods.control && !mods.meta && !mods.alt => {
                Some(Gesture::SwitchTab { reverse })
            }
            KEY_GRAVE if mods.meta && !mods.control && !mods.alt => {
                Some(Gesture::CycleWindow { reverse })
            }
            // Mission Control.
            KEY_UP if mods.control && !mods.meta && !mods.alt => Some(Gesture::Overview),
            _ => None,
        },
        PeerOs::Windows | PeerOs::Linux => match keycode {
            KEY_TAB if mods.alt && !mods.control && !mods.meta => {
                Some(Gesture::SwitchApp { reverse })
            }
            KEY_TAB if mods.control && !mods.alt && !mods.meta => {
                Some(Gesture::SwitchTab { reverse })
            }
            KEY_GRAVE if mods.alt && !mods.control && !mods.meta => {
                Some(Gesture::CycleWindow { reverse })
            }
            // Win+Tab / Super+Tab: Task View, GNOME overview.
            KEY_TAB if mods.meta && !mods.control && !mods.alt => Some(Gesture::Overview),
            _ => None,
        },
        PeerOs::Unknown => None,
    }
}

/// The native keystroke for `gesture` on `target`, as a wire-format
/// (macOS keycode, positional modifiers) pair.
///
/// Returns `None` when the target has no equivalent, so the caller can skip
/// that peer rather than inject something that means nothing there.
pub fn keystroke_for(gesture: Gesture, target: PeerOs) -> Option<(u16, Modifiers)> {
    let mut mods = Modifiers::default();

    match (gesture, target) {
        (Gesture::SwitchApp { reverse }, PeerOs::MacOs) => {
            mods.meta = true;
            mods.shift = reverse;
            Some((KEY_TAB, mods))
        }
        (Gesture::SwitchApp { reverse }, PeerOs::Windows | PeerOs::Linux) => {
            mods.alt = true;
            mods.shift = reverse;
            Some((KEY_TAB, mods))
        }

        (Gesture::CycleWindow { reverse }, PeerOs::MacOs) => {
            mods.meta = true;
            mods.shift = reverse;
            Some((KEY_GRAVE, mods))
        }
        (Gesture::CycleWindow { reverse }, PeerOs::Linux) => {
            mods.alt = true;
            mods.shift = reverse;
            Some((KEY_GRAVE, mods))
        }
        // Windows has no built-in same-application window cycling; Alt+Tab is
        // the only switcher it ships. Emitting nothing is honest — see the ADR.
        (Gesture::CycleWindow { .. }, PeerOs::Windows) => None,

        (Gesture::Overview, PeerOs::MacOs) => {
            mods.control = true;
            Some((KEY_UP, mods))
        }
        (Gesture::Overview, PeerOs::Windows) => {
            mods.meta = true;
            Some((KEY_TAB, mods))
        }
        // X11 has no desktop-agnostic overview binding — GNOME opens it on a
        // bare Super press, KDE uses a configurable key. Rather than guess at
        // the desktop environment, emit nothing.
        (Gesture::Overview, PeerOs::Linux) => None,

        // Ctrl+Tab is Ctrl+Tab on every platform, macOS included.
        (Gesture::SwitchTab { reverse }, PeerOs::MacOs | PeerOs::Windows | PeerOs::Linux) => {
            mods.control = true;
            mods.shift = reverse;
            Some((KEY_TAB, mods))
        }

        (_, PeerOs::Unknown) => None,
    }
}

/// Translate ordinary (non-gesture) modifiers from `source` to `target`.
///
/// Swaps Command and Control when crossing between macOS and a
/// Windows/Linux machine, so the primary accelerator keeps its meaning:
/// `Cmd+C` ⇄ `Ctrl+C`. Within the same family, or when either side is unknown,
/// modifiers pass through untouched.
pub fn translate_modifiers(mods: Modifiers, source: PeerOs, target: PeerOs) -> Modifiers {
    if !needs_accelerator_swap(source, target) {
        return mods;
    }
    Modifiers {
        shift: mods.shift,
        alt: mods.alt,
        control: mods.meta,
        meta: mods.control,
    }
}

/// Translate a keycode that is itself a modifier key.
///
/// Holding Command produces a KeyDown carrying Command's own keycode, so the
/// swap has to be applied to the keycode too — otherwise the target sees the
/// Windows key go down while the translated `Modifiers` claim Control.
pub fn translate_keycode(keycode: u16, source: PeerOs, target: PeerOs) -> u16 {
    if !needs_accelerator_swap(source, target) {
        return keycode;
    }
    match keycode {
        KEY_COMMAND_LEFT => KEY_CONTROL_LEFT,
        KEY_COMMAND_RIGHT => KEY_CONTROL_RIGHT,
        KEY_CONTROL_LEFT => KEY_COMMAND_LEFT,
        KEY_CONTROL_RIGHT => KEY_COMMAND_RIGHT,
        other => other,
    }
}

fn needs_accelerator_swap(source: PeerOs, target: PeerOs) -> bool {
    source.known()
        && target.known()
        && source.uses_command_accelerator() != target.uses_command_accelerator()
}

/// macOS keycodes for the modifier keys themselves, in the order they should be
/// pressed. Linux injection presses modifiers as ordinary keys (it ignores the
/// `Modifiers` struct), so a synthesised combination has to include them.
pub fn modifier_keycodes(mods: Modifiers) -> Vec<u16> {
    let mut keys = Vec::new();
    if mods.control {
        keys.push(KEY_CONTROL_LEFT);
    }
    if mods.alt {
        keys.push(KEY_OPTION_LEFT);
    }
    if mods.meta {
        keys.push(KEY_COMMAND_LEFT);
    }
    if mods.shift {
        keys.push(KEY_SHIFT_LEFT);
    }
    keys
}

const KEY_OPTION_LEFT: u16 = 58;
const KEY_SHIFT_LEFT: u16 = 56;

const KEY_OPTION_RIGHT: u16 = 61;
const KEY_SHIFT_RIGHT: u16 = 60;

/// Every keycode that carries a modifier we may need to release, both sides.
fn modifier_keys_both_sides(mods: Modifiers) -> Vec<u16> {
    let mut keys = Vec::new();
    if mods.control {
        keys.extend([KEY_CONTROL_LEFT, KEY_CONTROL_RIGHT]);
    }
    if mods.alt {
        keys.extend([KEY_OPTION_LEFT, KEY_OPTION_RIGHT]);
    }
    if mods.meta {
        keys.extend([KEY_COMMAND_LEFT, KEY_COMMAND_RIGHT]);
    }
    keys
}

/// Keycodes of the modifiers a switcher is held open with (Shift excluded — it
/// only picks the direction, and is forwarded as it is).
pub fn is_switcher_modifier(keycode: u16) -> bool {
    matches!(
        keycode,
        KEY_COMMAND_LEFT | KEY_COMMAND_RIGHT | KEY_CONTROL_LEFT | KEY_CONTROL_RIGHT | KEY_OPTION_LEFT | KEY_OPTION_RIGHT
    )
}

/// What to do with a keystroke on the machine being driven, if it is a gesture.
#[derive(Debug, Clone, PartialEq)]
pub enum GestureRoute {
    /// Forward the keys as they are: the target's own combination is what it
    /// will already receive (Mac driving a Mac — Command is held, Tab arrives).
    Forward,
    /// The target needs a different modifier held: open a held gesture.
    Open(HeldGesture),
    /// The target has no equivalent — send nothing rather than a near miss.
    Drop,
}

/// A switcher held open on the machine being driven, for as long as the user
/// holds the gesture's modifier (ADR 0011).
///
/// A switcher is a held interaction: hold Command, tap Tab to walk the list,
/// release to pick. Sending each Tab as a self-contained press-and-release of
/// the whole combination (the old burst) opened and committed the switcher on
/// every tap, so it flashed and closed — it looked suppressed, and only the
/// most recent app was ever reachable.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldGesture {
    /// The controller's key whose presses step the switcher (Tab, `).
    pub source_key: u16,
    native_key: u16,
    native_mods: Modifiers,
    /// Modifiers the target holds from ordinary forwarding that the native
    /// combination does not want (Command arrives on Linux as Control).
    release_first: Vec<u16>,
    /// The native modifier to press and hold (Alt on Linux and Windows).
    hold: Vec<u16>,
}

impl HeldGesture {
    /// Open the switcher: swap to the native modifier, then take the first step.
    pub fn open(&self, reverse: bool) -> Vec<super::types::InputEvent> {
        use super::types::InputEvent;
        let none = Modifiers::default();
        let mut events: Vec<InputEvent> = self
            .release_first
            .iter()
            .map(|&k| InputEvent::KeyUp { keycode: k, modifiers: none })
            .collect();
        events.extend(self.hold.iter().map(|&k| InputEvent::KeyDown { keycode: k, modifiers: self.native_mods }));
        events.extend(self.step(reverse));
        events
    }

    /// One step through the switcher, with the modifier still held.
    pub fn step(&self, reverse: bool) -> Vec<super::types::InputEvent> {
        use super::types::InputEvent;
        let mods = Modifiers { shift: reverse, ..self.native_mods };
        vec![
            InputEvent::KeyDown { keycode: self.native_key, modifiers: mods },
            InputEvent::KeyUp { keycode: self.native_key, modifiers: mods },
        ]
    }

    /// Commit: release the native modifier.
    pub fn close(&self) -> Vec<super::types::InputEvent> {
        use super::types::InputEvent;
        let none = Modifiers::default();
        self.hold.iter().rev().map(|&k| InputEvent::KeyUp { keycode: k, modifiers: none }).collect()
    }
}

/// Route a keystroke on the machine being driven. `None` when it is not a
/// gesture at all — forward it like any other key.
pub fn route_gesture(keycode: u16, mods: Modifiers, source: PeerOs, target: PeerOs) -> Option<GestureRoute> {
    let gesture = recognize(keycode, mods, source)?;
    let Some((native_key, native)) = keystroke_for(gesture, target) else {
        return Some(GestureRoute::Drop);
    };
    let unshifted = |m: Modifiers| Modifiers { shift: false, ..m };
    let held = unshifted(translate_modifiers(mods, source, target));
    let native = unshifted(native);
    if native_key == translate_keycode(keycode, source, target) && held == native {
        return Some(GestureRoute::Forward);
    }
    let not = |m: Modifiers, n: Modifiers| Modifiers {
        control: m.control && !n.control,
        alt: m.alt && !n.alt,
        meta: m.meta && !n.meta,
        shift: false,
    };
    Some(GestureRoute::Open(HeldGesture {
        source_key: keycode,
        native_key,
        native_mods: native,
        release_first: modifier_keys_both_sides(not(held, native)),
        hold: modifier_keycodes(not(native, held)),
    }))
}

// -- Text navigation and system actions (ADR 0046) --------------------------

const KEY_LEFT: u16 = 123;
const KEY_RIGHT: u16 = 124;
const KEY_DOWN: u16 = 125;
const KEY_HOME: u16 = 115;
const KEY_END: u16 = 119;
const KEY_BACKSPACE: u16 = 51;
const KEY_FORWARD_DELETE: u16 = 117;
const KEY_SPACE: u16 = 49;
const KEY_M: u16 = 46;
const KEY_W: u16 = 13;
const KEY_F4: u16 = 118;
const KEY_3: u16 = 20;
const KEY_4: u16 = 21;
/// F13 on a Mac keyboard; Print Screen on a PC (input::keymap).
const KEY_PRINT: u16 = 105;
const KEY_S: u16 = 1;

/// Editing and system actions whose keys differ by platform. The accelerator
/// swap gets them wrong: Cmd+Left (line start on a Mac) became Ctrl+Left (word
/// left on Linux); Ctrl+Backspace (delete a word on Linux) became Cmd+Backspace
/// (delete the whole line on a Mac).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    DeleteWordBack,
    DeleteWordForward,
    /// Spotlight; the GNOME/Windows search on a bare Super/Win press.
    Search,
    Minimize,
    CloseWindow,
    Screenshot { area: bool },
}

impl Action {
    /// Whether Shift extends a selection (and so passes through).
    fn selects(self) -> bool {
        !matches!(self, Action::Search | Action::Minimize | Action::CloseWindow | Action::Screenshot { .. })
    }
}

/// Which action, if any, a keystroke on `source` means. Shift is ignored for
/// selection actions (it passes through) and part of the gesture otherwise.
pub fn recognize_action(keycode: u16, mods: Modifiers, source: PeerOs) -> Option<Action> {
    let (c, a, m, s) = (mods.control, mods.alt, mods.meta, mods.shift);
    let only = |ctrl: bool, alt: bool, meta: bool| c == ctrl && a == alt && m == meta;
    match source {
        PeerOs::MacOs => match keycode {
            KEY_LEFT if only(false, true, false) => Some(Action::WordLeft),
            KEY_RIGHT if only(false, true, false) => Some(Action::WordRight),
            KEY_LEFT if only(false, false, true) => Some(Action::LineStart),
            KEY_RIGHT if only(false, false, true) => Some(Action::LineEnd),
            KEY_UP if only(false, false, true) => Some(Action::DocStart),
            KEY_DOWN if only(false, false, true) => Some(Action::DocEnd),
            KEY_BACKSPACE if only(false, true, false) => Some(Action::DeleteWordBack),
            KEY_FORWARD_DELETE if only(false, true, false) => Some(Action::DeleteWordForward),
            KEY_SPACE if only(false, false, true) && !s => Some(Action::Search),
            KEY_M if only(false, false, true) && !s => Some(Action::Minimize),
            KEY_3 if only(false, false, true) && s => Some(Action::Screenshot { area: false }),
            KEY_4 if only(false, false, true) && s => Some(Action::Screenshot { area: true }),
            _ => None,
        },
        PeerOs::Linux | PeerOs::Windows => match keycode {
            KEY_LEFT if only(true, false, false) => Some(Action::WordLeft),
            KEY_RIGHT if only(true, false, false) => Some(Action::WordRight),
            KEY_HOME if only(false, false, false) => Some(Action::LineStart),
            KEY_END if only(false, false, false) => Some(Action::LineEnd),
            KEY_HOME if only(true, false, false) => Some(Action::DocStart),
            KEY_END if only(true, false, false) => Some(Action::DocEnd),
            KEY_BACKSPACE if only(true, false, false) => Some(Action::DeleteWordBack),
            KEY_FORWARD_DELETE if only(true, false, false) => Some(Action::DeleteWordForward),
            KEY_F4 if only(false, true, false) && !s => Some(Action::CloseWindow),
            KEY_PRINT if only(false, false, false) => Some(Action::Screenshot { area: s }),
            _ => None,
        },
        PeerOs::Unknown => None,
    }
}

/// The native keystroke for `action` on `target`; `None` when the target has
/// no desktop-agnostic equivalent (then nothing is sent rather than a near miss).
pub fn action_keystroke(action: Action, shift: bool, target: PeerOs) -> Option<(u16, Modifiers)> {
    let sel = if action.selects() { shift } else { false };
    let m = |control: bool, alt: bool, meta: bool, shift: bool| Modifiers { control, alt, meta, shift };
    use Action::*;
    match target {
        PeerOs::MacOs => Some(match action {
            WordLeft => (KEY_LEFT, m(false, true, false, sel)),
            WordRight => (KEY_RIGHT, m(false, true, false, sel)),
            LineStart => (KEY_LEFT, m(false, false, true, sel)),
            LineEnd => (KEY_RIGHT, m(false, false, true, sel)),
            DocStart => (KEY_UP, m(false, false, true, sel)),
            DocEnd => (KEY_DOWN, m(false, false, true, sel)),
            DeleteWordBack => (KEY_BACKSPACE, m(false, true, false, false)),
            DeleteWordForward => (KEY_FORWARD_DELETE, m(false, true, false, false)),
            Search => (KEY_SPACE, m(false, false, true, false)),
            Minimize => (KEY_M, m(false, false, true, false)),
            CloseWindow => (KEY_W, m(false, false, true, false)),
            Screenshot { area } => (if area { KEY_4 } else { KEY_3 }, m(false, false, true, true)),
        }),
        PeerOs::Linux | PeerOs::Windows => {
            let windows = target == PeerOs::Windows;
            match action {
                WordLeft => Some((KEY_LEFT, m(true, false, false, sel))),
                WordRight => Some((KEY_RIGHT, m(true, false, false, sel))),
                LineStart => Some((KEY_HOME, m(false, false, false, sel))),
                LineEnd => Some((KEY_END, m(false, false, false, sel))),
                DocStart => Some((KEY_HOME, m(true, false, false, sel))),
                DocEnd => Some((KEY_END, m(true, false, false, sel))),
                DeleteWordBack => Some((KEY_BACKSPACE, m(true, false, false, false))),
                DeleteWordForward => Some((KEY_FORWARD_DELETE, m(true, false, false, false))),
                // A bare Super/Win press opens search on GNOME and Windows.
                Search => Some((KEY_COMMAND_LEFT, m(false, false, false, false))),
                // Win+Down on Windows; Linux desktops disagree (GNOME Super+H, KDE
                // Meta+PgDn) — nothing, rather than Ctrl+M, which is Enter in a terminal.
                Minimize if windows => Some((KEY_DOWN, m(false, false, true, false))),
                Minimize => None,
                CloseWindow => Some((KEY_F4, m(false, true, false, false))),
                Screenshot { area: true } if windows => Some((KEY_S, m(false, false, true, true))),
                Screenshot { area } => Some((KEY_PRINT, m(false, false, false, area))),
            }
        }
        PeerOs::Unknown => None,
    }
}

/// How to send an action to the machine being driven.
#[derive(Debug, Clone, PartialEq)]
pub enum TapRoute {
    /// The keys the target receives anyway already mean this action.
    Forward,
    /// Send these events instead (and swallow the key's release).
    Send(Vec<super::types::InputEvent>),
    /// The target has no equivalent: send nothing.
    Drop,
}

/// Route a key press that may be a navigation or system action. `None` when it
/// is not one. The target is already holding the *translated* modifiers (each
/// modifier key is forwarded as it goes down), so the tap releases the ones the
/// native combination does not want, presses the ones it does, taps the key,
/// and puts the held modifiers back — the user is still holding them.
pub fn route_tap(keycode: u16, mods: Modifiers, source: PeerOs, target: PeerOs) -> Option<TapRoute> {
    use super::types::InputEvent;
    let action = recognize_action(keycode, mods, source)?;
    let Some((native_key, native)) = action_keystroke(action, mods.shift, target) else {
        return Some(TapRoute::Drop);
    };
    let held = translate_modifiers(mods, source, target);
    if native_key == translate_keycode(keycode, source, target) && held == native {
        return Some(TapRoute::Forward);
    }
    let not = |a: Modifiers, b: Modifiers| Modifiers {
        control: a.control && !b.control,
        alt: a.alt && !b.alt,
        meta: a.meta && !b.meta,
        shift: a.shift && !b.shift,
    };
    let none = Modifiers::default();
    // Shift too (unlike a switcher): Cmd+Shift+3 is plain Print on Linux, and
    // Shift+Print there means "area".
    let unwanted = not(held, native);
    let mut release = modifier_keys_both_sides(unwanted);
    if unwanted.shift {
        release.extend([KEY_SHIFT_LEFT, KEY_SHIFT_RIGHT]);
    }
    let restore = modifier_keycodes(unwanted);
    let press = modifier_keycodes(not(native, held));
    let mut events: Vec<InputEvent> = release.iter().map(|&k| InputEvent::KeyUp { keycode: k, modifiers: none }).collect();
    events.extend(press.iter().map(|&k| InputEvent::KeyDown { keycode: k, modifiers: native }));
    events.push(InputEvent::KeyDown { keycode: native_key, modifiers: native });
    events.push(InputEvent::KeyUp { keycode: native_key, modifiers: native });
    events.extend(press.iter().rev().map(|&k| InputEvent::KeyUp { keycode: k, modifiers: none }));
    events.extend(restore.iter().map(|&k| InputEvent::KeyDown { keycode: k, modifiers: held }));
    Some(TapRoute::Send(events))
}

/// Rewrite a forwarded key event so it means on `target` what it meant under
/// the user's fingers on `source`.
pub fn translate_event(
    event: super::types::InputEvent,
    source: PeerOs,
    target: PeerOs,
) -> super::types::InputEvent {
    use super::types::InputEvent;
    match event {
        InputEvent::KeyDown { keycode, modifiers } => InputEvent::KeyDown {
            keycode: translate_keycode(keycode, source, target),
            modifiers: translate_modifiers(modifiers, source, target),
        },
        InputEvent::KeyUp { keycode, modifiers } => InputEvent::KeyUp {
            keycode: translate_keycode(keycode, source, target),
            modifiers: translate_modifiers(modifiers, source, target),
        },
        InputEvent::ModifierChange { modifiers } => InputEvent::ModifierChange {
            modifiers: translate_modifiers(modifiers, source, target),
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(shift: bool, control: bool, alt: bool, meta: bool) -> Modifiers {
        Modifiers { shift, control, alt, meta }
    }

    // -- The accelerator swap: the fix for everyday shortcuts --

    #[test]
    fn copy_survives_macos_to_windows() {
        // Cmd+C on a Mac must arrive as Ctrl+C on Windows.
        let out = translate_modifiers(mods(false, false, false, true), PeerOs::MacOs, PeerOs::Windows);
        assert!(out.control, "Cmd must become Ctrl");
        assert!(!out.meta, "the Windows key must not be held");
    }

    #[test]
    fn copy_survives_windows_to_macos() {
        let out = translate_modifiers(mods(false, true, false, false), PeerOs::Windows, PeerOs::MacOs);
        assert!(out.meta, "Ctrl must become Cmd");
        assert!(!out.control);
    }

    #[test]
    fn same_family_is_untouched() {
        let original = mods(true, true, true, false);
        assert_eq!(
            translate_modifiers(original, PeerOs::Windows, PeerOs::Linux),
            original,
            "Windows and Linux share an accelerator; nothing should change"
        );
    }

    #[test]
    fn unknown_peer_passes_through_unchanged() {
        let original = mods(false, false, false, true);
        assert_eq!(
            translate_modifiers(original, PeerOs::MacOs, PeerOs::Unknown),
            original,
            "an unknown peer must not be guessed at"
        );
    }

    #[test]
    fn modifier_keycodes_swap_with_their_flags() {
        assert_eq!(
            translate_keycode(KEY_COMMAND_LEFT, PeerOs::MacOs, PeerOs::Linux),
            KEY_CONTROL_LEFT
        );
        assert_eq!(
            translate_keycode(KEY_CONTROL_LEFT, PeerOs::Linux, PeerOs::MacOs),
            KEY_COMMAND_LEFT
        );
        // An ordinary key is never rewritten.
        assert_eq!(translate_keycode(8, PeerOs::MacOs, PeerOs::Linux), 8);
    }

    #[test]
    fn alt_is_never_swapped() {
        // Option/Alt means the same thing on both families and must survive.
        let out = translate_modifiers(mods(false, false, true, false), PeerOs::MacOs, PeerOs::Windows);
        assert!(out.alt);
    }

    // -- Named gestures: the fix the accelerator swap alone cannot make --

    #[test]
    fn cmd_tab_is_recognised_on_macos() {
        assert_eq!(
            recognize(KEY_TAB, mods(false, false, false, true), PeerOs::MacOs),
            Some(Gesture::SwitchApp { reverse: false })
        );
        assert_eq!(
            recognize(KEY_TAB, mods(true, false, false, true), PeerOs::MacOs),
            Some(Gesture::SwitchApp { reverse: true })
        );
    }

    #[test]
    fn alt_tab_is_recognised_on_windows_and_linux() {
        for os in [PeerOs::Windows, PeerOs::Linux] {
            assert_eq!(
                recognize(KEY_TAB, mods(false, false, true, false), os),
                Some(Gesture::SwitchApp { reverse: false })
            );
        }
    }

    #[test]
    fn switch_app_crosses_to_the_right_native_combo() {
        // The whole point: Cmd+Tab on a Mac must become Alt+Tab on Windows,
        // which the accelerator swap alone would have turned into Ctrl+Tab.
        let (key, m) = keystroke_for(Gesture::SwitchApp { reverse: false }, PeerOs::Windows).unwrap();
        assert_eq!(key, KEY_TAB);
        assert!(m.alt, "Windows switches apps with Alt");
        assert!(!m.control && !m.meta);

        let (key, m) = keystroke_for(Gesture::SwitchApp { reverse: false }, PeerOs::MacOs).unwrap();
        assert_eq!(key, KEY_TAB);
        assert!(m.meta, "macOS switches apps with Command");
        assert!(!m.control && !m.alt);
    }

    #[test]
    fn reverse_cycling_is_preserved_across_platforms() {
        let (_, m) = keystroke_for(Gesture::SwitchApp { reverse: true }, PeerOs::Linux).unwrap();
        assert!(m.shift && m.alt);
    }

    #[test]
    fn overview_maps_to_each_platforms_own_thing() {
        let (key, m) = keystroke_for(Gesture::Overview, PeerOs::MacOs).unwrap();
        assert_eq!(key, KEY_UP);
        assert!(m.control, "Mission Control is Ctrl+Up");

        let (key, m) = keystroke_for(Gesture::Overview, PeerOs::Windows).unwrap();
        assert_eq!(key, KEY_TAB);
        assert!(m.meta, "Task View is Win+Tab");

        assert_eq!(
            keystroke_for(Gesture::Overview, PeerOs::Linux),
            None,
            "X11 has no desktop-agnostic overview binding"
        );
    }

    #[test]
    fn windows_has_no_same_app_window_cycling() {
        assert_eq!(
            keystroke_for(Gesture::CycleWindow { reverse: false }, PeerOs::Windows),
            None
        );
    }

    #[test]
    fn ctrl_tab_is_identity_everywhere() {
        for os in [PeerOs::MacOs, PeerOs::Windows, PeerOs::Linux] {
            let (key, m) = keystroke_for(Gesture::SwitchTab { reverse: false }, os).unwrap();
            assert_eq!(key, KEY_TAB);
            assert!(m.control, "in-app tab cycling is Ctrl+Tab on every platform");
            assert!(!m.alt && !m.meta);
        }
    }

    #[test]
    fn win_tab_from_windows_becomes_mission_control_on_macos() {
        let gesture = recognize(KEY_TAB, mods(false, false, false, true), PeerOs::Windows).unwrap();
        assert_eq!(gesture, Gesture::Overview);
        let (key, m) = keystroke_for(gesture, PeerOs::MacOs).unwrap();
        assert_eq!(key, KEY_UP);
        assert!(m.control);
    }

    #[test]
    fn every_direction_pair_round_trips_switch_app() {
        // All six controller→target combinations produce that target's native
        // app switcher, which is the behaviour the manual test matrix checks.
        for source in [PeerOs::MacOs, PeerOs::Windows, PeerOs::Linux] {
            let pressed = match source {
                PeerOs::MacOs => mods(false, false, false, true),
                _ => mods(false, false, true, false),
            };
            let gesture = recognize(KEY_TAB, pressed, source).expect("switcher recognised");
            assert_eq!(gesture, Gesture::SwitchApp { reverse: false });

            for target in [PeerOs::MacOs, PeerOs::Windows, PeerOs::Linux] {
                let (key, m) = keystroke_for(gesture, target).expect("every OS switches apps");
                assert_eq!(key, KEY_TAB);
                match target {
                    PeerOs::MacOs => assert!(m.meta && !m.alt),
                    _ => assert!(m.alt && !m.meta),
                }
            }
        }
    }

    #[test]
    fn a_plain_key_is_not_a_gesture() {
        assert_eq!(recognize(8, mods(false, false, false, true), PeerOs::MacOs), None);
        assert_eq!(recognize(KEY_TAB, Modifiers::default(), PeerOs::MacOs), None);
    }
}
