//! Key repeat on the machine being driven (ADR 0047).
//!
//! A held key repeats at the *driven* machine's own repeat settings, whoever
//! is driving — as if the keyboard were plugged into it. Senders never forward
//! repeats; a receiver whose OS repeats held keys itself (Linux: the compositor
//! or X server repeats any held key) needs nothing, and one whose OS does not
//! repeat software-injected keys (macOS, Windows) repeats them here.
//!
//! Until 2026-10-04 repeats depended on who was driving: a Mac forwarded its
//! own, Linux dropped them expecting the target to repeat — and macOS does not
//! repeat injected keys, so holding Backspace on a Linux machine driving a Mac
//! deleted one character. Pure; tested.

use std::time::{Duration, Instant};

use super::types::Modifiers;

/// A repeat that runs longer than this stops: a lost key-up must not type forever.
pub const MAX_REPEAT: Duration = Duration::from_secs(60);

/// Modifier keys (macOS keycodes 54–63, Caps Lock and Fn included) never repeat.
pub fn is_modifier(keycode: u16) -> bool {
    (54..=63).contains(&keycode)
}

#[derive(Debug)]
struct Active {
    keycode: u16,
    modifiers: Modifiers,
    started: Instant,
    next: Instant,
}

#[derive(Debug)]
pub struct Repeater {
    delay: Duration,
    interval: Duration,
    active: Option<Active>,
}

impl Repeater {
    pub fn new(delay: Duration, interval: Duration) -> Self {
        Self { delay, interval: interval.max(Duration::from_millis(5)), active: None }
    }

    /// A key went down on this machine on a peer's behalf.
    pub fn key_down(&mut self, keycode: u16, modifiers: Modifiers, now: Instant) {
        if is_modifier(keycode) {
            // Shift pressed while holding a key: the repeats carry it (as on a Mac).
            if let Some(a) = self.active.as_mut() {
                a.modifiers = modifiers;
            }
            return;
        }
        // The newest key is the one that repeats.
        self.active = Some(Active { keycode, modifiers, started: now, next: now + self.delay });
    }

    pub fn key_up(&mut self, keycode: u16, modifiers: Modifiers) {
        if is_modifier(keycode) {
            if let Some(a) = self.active.as_mut() {
                a.modifiers = modifiers;
            }
            return;
        }
        if self.active.as_ref().is_some_and(|a| a.keycode == keycode) {
            self.active = None;
        }
    }

    /// Control ended, or the driven machine changed hands.
    pub fn stop(&mut self) {
        self.active = None;
    }

    /// The repeat due now, if any. Never a burst: after a stall the next repeat
    /// is one interval away, not every missed one at once.
    pub fn due(&mut self, now: Instant) -> Option<(u16, Modifiers)> {
        let a = self.active.as_mut()?;
        if now.saturating_duration_since(a.started) > MAX_REPEAT {
            self.active = None;
            return None;
        }
        if now < a.next {
            return None;
        }
        a.next = (a.next + self.interval).max(now + self.interval / 2);
        Some((a.keycode, a.modifiers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u16 = 0;
    const B: u16 = 11;
    const SHIFT: u16 = 56;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn repeater() -> Repeater {
        Repeater::new(ms(300), ms(50))
    }

    #[test]
    fn a_held_key_repeats_after_the_delay_then_at_the_interval() {
        let (mut r, t) = (repeater(), Instant::now());
        r.key_down(A, Modifiers::default(), t);
        assert_eq!(r.due(t + ms(299)), None, "not before the delay");
        assert_eq!(r.due(t + ms(300)).map(|k| k.0), Some(A));
        assert_eq!(r.due(t + ms(330)), None);
        assert_eq!(r.due(t + ms(350)).map(|k| k.0), Some(A));
    }

    #[test]
    fn releasing_the_key_stops_it() {
        let (mut r, t) = (repeater(), Instant::now());
        r.key_down(A, Modifiers::default(), t);
        r.key_up(A, Modifiers::default());
        assert_eq!(r.due(t + ms(400)), None);
    }

    #[test]
    fn the_newest_key_repeats_and_an_old_release_does_not_stop_it() {
        let (mut r, t) = (repeater(), Instant::now());
        r.key_down(A, Modifiers::default(), t);
        r.key_down(B, Modifiers::default(), t + ms(100));
        r.key_up(A, Modifiers::default());
        assert_eq!(r.due(t + ms(400)).map(|k| k.0), Some(B));
    }

    #[test]
    fn modifiers_never_repeat_but_change_the_repeats() {
        let (mut r, t) = (repeater(), Instant::now());
        r.key_down(SHIFT, Modifiers { shift: true, ..Default::default() }, t);
        assert_eq!(r.due(t + ms(1000)), None, "Shift alone does not repeat");
        r.key_down(A, Modifiers::default(), t);
        r.key_down(SHIFT, Modifiers { shift: true, ..Default::default() }, t + ms(10));
        assert_eq!(r.due(t + ms(300)), Some((A, Modifiers { shift: true, ..Default::default() })));
    }

    #[test]
    fn no_burst_after_a_stall_and_a_lost_release_stops_eventually() {
        let (mut r, t) = (repeater(), Instant::now());
        r.key_down(A, Modifiers::default(), t);
        assert!(r.due(t + ms(2000)).is_some());
        assert_eq!(r.due(t + ms(2001)), None, "one repeat per interval, not the missed ones");
        assert_eq!(r.due(t + MAX_REPEAT + ms(1)), None, "capped");
        assert_eq!(r.due(t + MAX_REPEAT + ms(500)), None);
    }

    #[test]
    fn stop_ends_it() {
        let (mut r, t) = (repeater(), Instant::now());
        r.key_down(A, Modifiers::default(), t);
        r.stop();
        assert_eq!(r.due(t + ms(400)), None);
    }
}
