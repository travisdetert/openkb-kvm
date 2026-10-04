//! What a person presses on one machine must land as what they meant on the
//! machine they are driving (ADR 0046).
//!
//! These tests replay a real key sequence through the sender's translation —
//! modifier keys forwarded as they go down, then the key (routed as a gesture,
//! a native tap, or translated) — into a model of the target's keyboard, and
//! check the chord that is actually held when the key lands. That catches a
//! wrong key *and* a modifier left held from ordinary forwarding (Ctrl leaking
//! into Home makes Ctrl+Home).

use std::collections::BTreeSet;

use openkb_kvm_daemon::input::translate::{route_gesture, route_tap, translate_event, PeerOs, TapRoute};
use openkb_kvm_daemon::input::types::{InputEvent, Modifiers};

// macOS keycodes (the wire format).
const CMD: u16 = 55;
const CTRL: u16 = 59;
const OPT: u16 = 58;
const SHIFT: u16 = 56;
const C: u16 = 8;
const V: u16 = 9;
const LEFT: u16 = 123;
const RIGHT: u16 = 124;
const UP: u16 = 126;
const DOWN: u16 = 125;
const HOME: u16 = 115;
const END: u16 = 119;
const BACKSPACE: u16 = 51;
const SPACE: u16 = 49;
const F4: u16 = 118;
const W: u16 = 13;
const M: u16 = 46;
const THREE: u16 = 20;
const FOUR: u16 = 21;
const PRINT: u16 = 105;

/// The chord the target sees for its first non-modifier key: (key, held modifiers).
#[derive(Debug, PartialEq, Eq)]
struct Landed {
    key: u16,
    held: BTreeSet<&'static str>,
}

fn name(k: u16) -> Option<&'static str> {
    match k {
        55 | 54 => Some("meta"),
        59 | 62 => Some("ctrl"),
        58 | 61 => Some("alt"),
        56 | 60 => Some("shift"),
        _ => None,
    }
}

fn mods_of(keys: &[u16]) -> Modifiers {
    Modifiers {
        meta: keys.contains(&CMD),
        control: keys.contains(&CTRL),
        alt: keys.contains(&OPT),
        shift: keys.contains(&SHIFT),
    }
}

/// Press `modifiers` then `key` on `source`, driving `target`. Returns what
/// lands, or None when nothing non-modifier reaches the target.
fn press(modifiers: &[u16], key: u16, source: PeerOs, target: PeerOs) -> Option<Landed> {
    let mut wire: Vec<InputEvent> = Vec::new();
    // Modifier keys are forwarded as they go down (translated).
    let mut down: Vec<u16> = Vec::new();
    for &m in modifiers {
        down.push(m);
        wire.push(translate_event(InputEvent::KeyDown { keycode: m, modifiers: mods_of(&down) }, source, target));
    }
    let mods = mods_of(&down);
    // The key: a switcher gesture or a native tap first, as main.rs routes it.
    if route_gesture(key, mods, source, target).is_some() {
        panic!("not a test for switcher gestures");
    }
    match route_tap(key, mods, source, target) {
        Some(TapRoute::Send(events)) => wire.extend(events),
        Some(TapRoute::Drop) => return None,
        _ => wire.push(translate_event(InputEvent::KeyDown { keycode: key, modifiers: mods }, source, target)),
    }
    // The target's keyboard.
    let mut held: BTreeSet<u16> = BTreeSet::new();
    for ev in wire {
        match ev {
            InputEvent::KeyDown { keycode, .. } if name(keycode).is_some() && !is_tap_of_modifier(keycode, key, target) => {
                held.insert(keycode);
            }
            InputEvent::KeyUp { keycode, .. } if name(keycode).is_some() => {
                held.remove(&keycode);
            }
            InputEvent::KeyDown { keycode, .. } => {
                return Some(Landed { key: keycode, held: held.iter().filter_map(|&k| name(k)).collect() });
            }
            _ => {}
        }
    }
    None
}

/// A bare Super/Win tap (search on Linux/Windows) lands as the modifier key itself.
fn is_tap_of_modifier(keycode: u16, pressed: u16, target: PeerOs) -> bool {
    pressed == SPACE && keycode == CMD && target != PeerOs::MacOs
}

fn chord(key: u16, held: &[&'static str]) -> Option<Landed> {
    Some(Landed { key, held: held.iter().copied().collect() })
}

use PeerOs::{Linux, MacOs, Windows};

// -- The everyday accelerators (the double-translation bug) --

#[test]
fn copy_and_paste_cross_both_ways() {
    assert_eq!(press(&[CMD], C, MacOs, Linux), chord(C, &["ctrl"]), "Cmd+C on a Mac → Ctrl+C on Linux");
    assert_eq!(press(&[CMD], V, MacOs, Windows), chord(V, &["ctrl"]));
    assert_eq!(press(&[CTRL], C, Linux, MacOs), chord(C, &["meta"]), "Ctrl+C on Linux → Cmd+C on a Mac");
    assert_eq!(press(&[CMD], C, MacOs, MacOs), chord(C, &["meta"]));
}

// -- Text navigation, Mac → Linux/Windows --

#[test]
fn mac_word_moves_are_ctrl_arrows() {
    for target in [Linux, Windows] {
        assert_eq!(press(&[OPT], LEFT, MacOs, target), chord(LEFT, &["ctrl"]), "Option+Left is not Alt+Left (browser Back)");
        assert_eq!(press(&[OPT, SHIFT], RIGHT, MacOs, target), chord(RIGHT, &["ctrl", "shift"]), "selection kept");
    }
}

#[test]
fn mac_line_moves_are_home_and_end() {
    assert_eq!(press(&[CMD], LEFT, MacOs, Linux), chord(HOME, &[]), "Cmd+Left is Home, with no Ctrl left held");
    assert_eq!(press(&[CMD, SHIFT], RIGHT, MacOs, Linux), chord(END, &["shift"]));
}

#[test]
fn mac_document_moves_are_ctrl_home_and_end() {
    assert_eq!(press(&[CMD], UP, MacOs, Linux), chord(HOME, &["ctrl"]));
    assert_eq!(press(&[CMD], DOWN, MacOs, Windows), chord(END, &["ctrl"]));
}

#[test]
fn mac_delete_word_is_ctrl_backspace() {
    assert_eq!(press(&[OPT], BACKSPACE, MacOs, Linux), chord(BACKSPACE, &["ctrl"]));
}

// -- Text navigation, Linux/Windows → Mac --

#[test]
fn pc_word_moves_are_option_arrows() {
    assert_eq!(press(&[CTRL], LEFT, Linux, MacOs), chord(LEFT, &["alt"]), "Ctrl+Left is not Cmd+Left (line start)");
    assert_eq!(press(&[CTRL, SHIFT], RIGHT, Windows, MacOs), chord(RIGHT, &["alt", "shift"]));
}

#[test]
fn pc_home_and_end_are_line_moves_on_a_mac() {
    assert_eq!(press(&[], HOME, Linux, MacOs), chord(LEFT, &["meta"]), "Home must not scroll to the top of the document");
    assert_eq!(press(&[SHIFT], END, Linux, MacOs), chord(RIGHT, &["meta", "shift"]));
    assert_eq!(press(&[CTRL], HOME, Linux, MacOs), chord(UP, &["meta"]));
}

#[test]
fn pc_delete_word_never_deletes_the_whole_line_on_a_mac() {
    assert_eq!(press(&[CTRL], BACKSPACE, Linux, MacOs), chord(BACKSPACE, &["alt"]), "Ctrl+Backspace is not Cmd+Backspace");
}

// -- System actions --

#[test]
fn search_is_spotlight_or_a_bare_super_press() {
    assert_eq!(press(&[CMD], SPACE, MacOs, Linux), chord(CMD, &[]), "Cmd+Space is not Ctrl+Space (input method switch)");
}

#[test]
fn close_window_and_minimize() {
    assert_eq!(press(&[OPT], F4, Linux, MacOs), chord(W, &["meta"]), "Alt+F4 closes the window: Cmd+W");
    assert_eq!(press(&[CMD], M, MacOs, Linux), None, "no desktop-agnostic minimize on Linux — and never Ctrl+M (Enter in a terminal)");
    assert_eq!(press(&[CMD], M, MacOs, Windows), chord(DOWN, &["meta"]));
}

#[test]
fn screenshots_cross() {
    assert_eq!(press(&[CMD, SHIFT], THREE, MacOs, Linux), chord(PRINT, &[]), "full screen: Print, Shift released");
    assert_eq!(press(&[CMD, SHIFT], FOUR, MacOs, Linux), chord(PRINT, &["shift"]), "area: Shift+Print");
    assert_eq!(press(&[], PRINT, Linux, MacOs), chord(THREE, &["meta", "shift"]));
    assert_eq!(press(&[SHIFT], PRINT, Linux, MacOs), chord(FOUR, &["meta", "shift"]));
}

// -- Same family: untouched --

#[test]
fn same_platform_keys_pass_through() {
    assert_eq!(press(&[OPT], LEFT, MacOs, MacOs), chord(LEFT, &["alt"]));
    assert_eq!(press(&[], HOME, Linux, Linux), chord(HOME, &[]));
    assert_eq!(press(&[CTRL], BACKSPACE, Linux, Windows), chord(BACKSPACE, &["ctrl"]));
}
