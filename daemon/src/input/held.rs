//! Keys and buttons a peer is holding down on this machine
//! (docs/security/pre-production-plan.md, M3).
//!
//! Injected key-downs and button-downs stay down until their ups arrive. If
//! control ends first — the connection drops, the local user takes over, the
//! peer leaves — the ups never come, and Cmd or the left button stays held on
//! this machine. Until 2026-10-03 only the *driving* side released keys. Now the
//! driven side remembers what it injected and lets go of it the moment the
//! peer is no longer the one in control. Pure; tested.

use super::types::{InputEvent, Modifiers, MouseButton};

#[derive(Debug, Default)]
pub struct HeldInput {
    owner: Option<String>,
    keys: Vec<u16>,
    buttons: Vec<MouseButton>,
}

impl HeldInput {
    /// Record an event injected on behalf of `peer`.
    pub fn note(&mut self, peer: &str, event: &InputEvent) {
        // Caps Lock is a toggle, never held: releasing it at the end of control
        // would undo the user's Caps Lock (ADR 0048).
        if matches!(event, InputEvent::KeyDown { keycode, .. } | InputEvent::KeyUp { keycode, .. } if *keycode == super::types::CAPS_LOCK) {
            return;
        }
        if self.owner.as_deref() != Some(peer) {
            self.owner = Some(peer.to_string());
        }
        match event {
            InputEvent::KeyDown { keycode, .. } if !self.keys.contains(keycode) => self.keys.push(*keycode),
            InputEvent::KeyUp { keycode, .. } => self.keys.retain(|k| k != keycode),
            InputEvent::MouseButtonDown { button } if !self.buttons.contains(button) => self.buttons.push(*button),
            InputEvent::MouseButtonUp { button } => self.buttons.retain(|b| b != button),
            _ => {}
        }
    }

    /// The peer the held input was injected for, while anything is held.
    pub fn owner(&self) -> Option<&str> {
        if self.keys.is_empty() && self.buttons.is_empty() {
            None
        } else {
            self.owner.as_deref()
        }
    }

    /// Ups for everything still down (buttons first, then keys in reverse
    /// press order, so modifiers go last), and forget it all.
    pub fn release_all(&mut self) -> Vec<InputEvent> {
        let mut ups: Vec<InputEvent> =
            self.buttons.drain(..).map(|button| InputEvent::MouseButtonUp { button }).collect();
        ups.extend(
            self.keys.drain(..).rev().map(|keycode| InputEvent::KeyUp { keycode, modifiers: Modifiers::default() }),
        );
        self.owner = None;
        ups
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(k: u16) -> InputEvent {
        InputEvent::KeyDown { keycode: k, modifiers: Modifiers::default() }
    }
    fn up(k: u16) -> InputEvent {
        InputEvent::KeyUp { keycode: k, modifiers: Modifiers::default() }
    }

    /// The scenario: Cmd held and a drag in progress when control ends.
    #[test]
    fn everything_still_down_is_released() {
        let mut held = HeldInput::default();
        held.note("peer", &down(55)); // Cmd
        held.note("peer", &InputEvent::MouseButtonDown { button: MouseButton::Left });
        held.note("peer", &down(0));
        held.note("peer", &up(0));
        assert_eq!(held.owner(), Some("peer"));
        assert_eq!(
            held.release_all(),
            vec![InputEvent::MouseButtonUp { button: MouseButton::Left }, up(55)]
        );
        assert_eq!(held.owner(), None);
        assert!(held.release_all().is_empty());
    }

    /// The bug (ADR 0048): Caps Lock looked held, and leaving the machine
    /// "released" it — undoing the user's Caps Lock.
    #[test]
    fn caps_lock_is_never_held() {
        let mut held = HeldInput::default();
        held.note("peer", &down(crate::input::types::CAPS_LOCK));
        assert_eq!(held.owner(), None);
        assert!(held.release_all().is_empty(), "nothing to release when control ends");
    }

    #[test]
    fn nothing_held_means_no_owner() {
        let mut held = HeldInput::default();
        held.note("peer", &down(1));
        held.note("peer", &up(1));
        assert_eq!(held.owner(), None);
    }

    #[test]
    fn a_repeated_down_is_held_once() {
        let mut held = HeldInput::default();
        held.note("peer", &down(1));
        held.note("peer", &down(1));
        assert_eq!(held.release_all(), vec![up(1)]);
    }
}
