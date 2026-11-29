//! Push-through resistance at screen edges (ADR 0018).
//!
//! Crossing to another machine hands this machine's own keyboard and mouse to
//! it — from the person's seat, their controls stop working. So a crossing has
//! to be meant. Touching an edge is not meant: on a Mac the top edge is where
//! the menu bar lives, and flicking up to it is routine. With a machine
//! arranged above, every slight overshoot used to send the keyboard away
//! (an older MacBook, 2026-09-30: 23 seconds of "nothing works" until another
//! machine was touched).
//!
//! Like Universal Control, the pointer has to be *pushed through*: after it
//! reaches the edge, it must keep moving outward — a real distance, over a
//! real moment, and still moving when it crosses. The OS pins the pointer at
//! the edge but keeps reporting the raw motion, which is what this counts.
//!
//! Platform-agnostic and side-effect free, so the feel can be tested.

use std::time::{Duration, Instant};

use super::edge::ScreenEdge;

/// Outward travel needed after reaching the edge, in points. 80 until
/// 2026-10-02, when the owner asked for crossings to feel more natural.
const PUSH_DISTANCE: i32 = 50;

/// The pointer must have been against the edge at least this long. A flick to
/// the menu bar decelerates into the edge for well under this. (150 ms until
/// 2026-10-02.)
const PUSH_DWELL: Duration = Duration::from_millis(100);

/// The push must still be going: outward motion within this long of the
/// crossing. Resting against the edge after a hard flick never crosses. Tighter
/// than the dwell's slack: a flick that stops at 56 ms must not still count as
/// pushing when the 100 ms dwell is up, while a real push reports motion every
/// ~8 ms. (60 ms until 2026-10-02, with a 150 ms dwell.)
const STILL_PUSHING: Duration = Duration::from_millis(30);

/// Through a side edge, a push this far crosses however it was timed. A quick
/// hard shove sideways covers hundreds of points in well under the dwell and
/// then stops, so the timing rules threw it away: 143–528 px pushes into a
/// studio Mac's left edge all failed (2026-11-28) while slow test pushes
/// crossed. The timing exists for the top edge (the menu bar) and the bottom
/// (the Dock), where a flick that size is routine, so they keep it.
const FIRM_SIDE_PUSH: i32 = 120;

/// A pause in outward motion this long starts the push over.
const PUSH_IDLE_RESET: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct EdgePush {
    /// The edge the pointer is against, and since when.
    at: Option<(ScreenEdge, Instant)>,
    pushed: i32,
    last_outward: Option<Instant>,
}

impl EdgePush {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one raw pointer motion. Only motion *into* the current edge counts,
    /// and only once the pointer is against it (see `at_edge`), so the move
    /// that carried it there is not part of the push.
    pub fn feed(&mut self, dx: i32, dy: i32, now: Instant) {
        let Some((edge, _)) = self.at else { return };
        let outward = match edge {
            ScreenEdge::Left => -dx,
            ScreenEdge::Right => dx,
            ScreenEdge::Top => -dy,
            ScreenEdge::Bottom => dy,
        };
        if outward <= 0 {
            return;
        }
        if self.last_outward.is_some_and(|t| now.duration_since(t) > PUSH_IDLE_RESET) {
            self.pushed = 0;
        }
        self.pushed += outward;
        self.last_outward = Some(now);
    }

    /// The pointer is against `edge` (or no edge, `None`) right now. Returns
    /// true when it has been pushed through and the crossing should happen.
    pub fn at_edge(&mut self, edge: Option<ScreenEdge>, now: Instant) -> bool {
        let Some(edge) = edge else {
            self.reset();
            return false;
        };
        match self.at {
            Some((current, _)) if current == edge => {}
            _ => {
                self.reset();
                self.at = Some((edge, now));
                return false;
            }
        }
        let (_, since) = self.at.expect("set above");
        let side = matches!(edge, ScreenEdge::Left | ScreenEdge::Right);
        let ready = (side && self.pushed >= FIRM_SIDE_PUSH)
            || (self.pushed >= PUSH_DISTANCE
                && now.duration_since(since) >= PUSH_DWELL
                && self.last_outward.is_some_and(|t| now.duration_since(t) <= STILL_PUSHING));
        if ready {
            self.reset();
        }
        ready
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Push at `speed` px per 8 ms frame for `frames` frames, polling the edge
    /// every frame; returns the frame index that crossed, if any.
    fn push(p: &mut EdgePush, edge: ScreenEdge, start: Instant, frames: u64, speed: i32) -> Option<u64> {
        let (dx, dy) = match edge {
            ScreenEdge::Top => (0, -speed),
            ScreenEdge::Bottom => (0, speed),
            ScreenEdge::Left => (-speed, 0),
            ScreenEdge::Right => (speed, 0),
        };
        for f in 0..frames {
            let now = start + ms(8 * f);
            p.feed(dx, dy, now);
            if p.at_edge(Some(edge), now) {
                return Some(f);
            }
        }
        None
    }

    #[test]
    fn a_deliberate_push_crosses() {
        let mut p = EdgePush::new();
        let crossed = push(&mut p, ScreenEdge::Top, Instant::now(), 60, 10);
        // 100 ms of dwell at 8 ms a frame (frame 13), and 50 px at 10 px a frame.
        assert!(matches!(crossed, Some(f) if (12..=14).contains(&f)), "{crossed:?}");
    }

    #[test]
    fn a_flick_to_the_menu_bar_does_not_cross() {
        // Arrive fast, decelerate into the edge for 64 ms, then rest there.
        let mut p = EdgePush::new();
        let t0 = Instant::now();
        assert!(!p.at_edge(Some(ScreenEdge::Top), t0));
        for (i, dy) in [-60, -40, -25, -15, -8, -4, -2, -1].iter().enumerate() {
            let now = t0 + ms(8 * i as u64);
            p.feed(0, *dy, now);
            assert!(!p.at_edge(Some(ScreenEdge::Top), now));
        }
        // 155 px pushed, but it stopped: resting for a second never crosses.
        for f in 8..130 {
            assert!(!p.at_edge(Some(ScreenEdge::Top), t0 + ms(8 * f)), "crossed at frame {f}");
        }
    }

    #[test]
    fn sliding_along_the_edge_does_not_cross() {
        let mut p = EdgePush::new();
        let t0 = Instant::now();
        for f in 0..200 {
            let now = t0 + ms(8 * f);
            p.feed(12, 0, now); // along the top edge, not into it
            assert!(!p.at_edge(Some(ScreenEdge::Top), now));
        }
    }

    #[test]
    fn leaving_the_edge_starts_over() {
        let mut p = EdgePush::new();
        let t0 = Instant::now();
        assert_eq!(push(&mut p, ScreenEdge::Top, t0, 10, 10), None); // 80 ms, not yet
        assert!(!p.at_edge(None, t0 + ms(90)));
        // Back at the edge: the earlier push no longer counts.
        let again = push(&mut p, ScreenEdge::Top, t0 + ms(100), 60, 10);
        assert!(matches!(again, Some(f) if f >= 12), "{again:?}");
    }

    #[test]
    fn a_flick_that_stops_just_before_the_dwell_does_not_cross() {
        // The menu-bar case at the new timings: the flick's last outward motion
        // is 44 ms before the dwell completes — longer than STILL_PUSHING.
        let mut p = EdgePush::new();
        let t0 = Instant::now();
        assert!(!p.at_edge(Some(ScreenEdge::Top), t0));
        for (i, dy) in [-60, -40, -25, -15, -8, -4, -2, -1].iter().enumerate() {
            let now = t0 + ms(8 * i as u64);
            p.feed(0, *dy, now);
        }
        for f in 8..40 {
            assert!(!p.at_edge(Some(ScreenEdge::Top), t0 + ms(8 * f)), "crossed at {} ms", 8 * f);
        }
    }

    /// A quick hard shove: 150 px in 40 ms, then the hand stops.
    fn shove(p: &mut EdgePush, edge: ScreenEdge, t0: Instant) -> bool {
        let (sx, sy) = match edge {
            ScreenEdge::Left => (-1, 0),
            ScreenEdge::Right => (1, 0),
            ScreenEdge::Top => (0, -1),
            ScreenEdge::Bottom => (0, 1),
        };
        let mut crossed = p.at_edge(Some(edge), t0);
        for (i, d) in [50, 45, 30, 15, 10].iter().enumerate() {
            let now = t0 + ms(8 * i as u64);
            p.feed(sx * d, sy * d, now);
            crossed |= p.at_edge(Some(edge), now);
        }
        for f in 5..60 {
            crossed |= p.at_edge(Some(edge), t0 + ms(8 * f));
        }
        crossed
    }

    #[test]
    fn a_hard_shove_through_a_side_edge_crosses() {
        assert!(shove(&mut EdgePush::new(), ScreenEdge::Left, Instant::now()));
        assert!(shove(&mut EdgePush::new(), ScreenEdge::Right, Instant::now()));
    }

    #[test]
    fn the_same_shove_into_the_menu_bar_or_dock_does_not_cross() {
        assert!(!shove(&mut EdgePush::new(), ScreenEdge::Top, Instant::now()));
        assert!(!shove(&mut EdgePush::new(), ScreenEdge::Bottom, Instant::now()));
    }

    #[test]
    fn a_short_bump_into_a_side_edge_does_not_cross() {
        // 60 px and stop: past the push distance, short of a firm push.
        let mut p = EdgePush::new();
        let t0 = Instant::now();
        let mut crossed = p.at_edge(Some(ScreenEdge::Left), t0);
        for (i, d) in [30, 20, 10].iter().enumerate() {
            let now = t0 + ms(8 * i as u64);
            p.feed(-d, 0, now);
            crossed |= p.at_edge(Some(ScreenEdge::Left), now);
        }
        for f in 3..60 {
            crossed |= p.at_edge(Some(ScreenEdge::Left), t0 + ms(8 * f));
        }
        assert!(!crossed);
    }

    #[test]
    fn a_slow_push_crosses_once_it_covers_the_distance() {
        let mut p = EdgePush::new();
        let crossed = push(&mut p, ScreenEdge::Right, Instant::now(), 100, 2);
        // 2 px a frame: 50 px takes 25 frames.
        assert!(matches!(crossed, Some(f) if (25..=27).contains(&f)), "{crossed:?}");
    }
}

/// Which edge of a `w`×`h` screen the point (x, y) has gone past, if any —
/// for a virtual cursor that, unlike a real one, is not pinned by the OS.
pub fn outside_edge(w: u32, h: u32, x: i32, y: i32) -> Option<ScreenEdge> {
    let over = [
        (ScreenEdge::Left, -x),
        (ScreenEdge::Right, x - (w as i32 - 1)),
        (ScreenEdge::Top, -y),
        (ScreenEdge::Bottom, y - (h as i32 - 1)),
    ];
    over.into_iter().filter(|(_, d)| *d > 0).max_by_key(|(_, d)| *d).map(|(e, _)| e)
}

/// Is a mouse button held right now? While one is — a screenshot selection
/// (⌘⇧4), a window or file drag, a text selection — the pointer never crosses
/// to another machine, however hard it is pushed: the drag belongs to this
/// screen. Pushing a screenshot selection to the edge used to cross.
///
/// A button-up that never arrives must not block crossing for good, so a held
/// button is trusted for `HELD_STALE` without any button event at most.
#[derive(Default)]
pub struct DragGuard {
    held: Vec<crate::input::types::MouseButton>,
    last_change: Option<Instant>,
}

const HELD_STALE: Duration = Duration::from_secs(30);

impl DragGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed every captured input event; only button events matter.
    pub fn feed(&mut self, event: &crate::input::types::InputEvent, now: Instant) {
        use crate::input::types::InputEvent;
        match event {
            InputEvent::MouseButtonDown { button } => {
                if !self.held.contains(button) {
                    self.held.push(*button);
                }
                self.last_change = Some(now);
            }
            InputEvent::MouseButtonUp { button } => {
                self.held.retain(|b| b != button);
                self.last_change = Some(now);
            }
            _ => {}
        }
    }

    pub fn dragging(&self, now: Instant) -> bool {
        !self.held.is_empty() && self.last_change.is_some_and(|t| now.duration_since(t) < HELD_STALE)
    }
}

#[cfg(test)]
mod drag_tests {
    use super::*;
    use crate::input::types::{InputEvent, MouseButton};

    #[test]
    fn a_held_button_blocks_crossing_until_released() {
        let mut g = DragGuard::new();
        let t0 = Instant::now();
        assert!(!g.dragging(t0));
        g.feed(&InputEvent::MouseButtonDown { button: MouseButton::Left }, t0);
        assert!(g.dragging(t0 + Duration::from_secs(5)));
        g.feed(&InputEvent::MouseButtonUp { button: MouseButton::Left }, t0 + Duration::from_secs(6));
        assert!(!g.dragging(t0 + Duration::from_secs(6)));
    }

    #[test]
    fn two_buttons_both_have_to_be_released() {
        let mut g = DragGuard::new();
        let t0 = Instant::now();
        g.feed(&InputEvent::MouseButtonDown { button: MouseButton::Left }, t0);
        g.feed(&InputEvent::MouseButtonDown { button: MouseButton::Right }, t0);
        g.feed(&InputEvent::MouseButtonUp { button: MouseButton::Left }, t0);
        assert!(g.dragging(t0));
        g.feed(&InputEvent::MouseButtonUp { button: MouseButton::Right }, t0);
        assert!(!g.dragging(t0));
    }

    #[test]
    fn outside_edge_names_the_edge_crossed() {
        assert_eq!(outside_edge(100, 50, 50, 25), None);
        assert_eq!(outside_edge(100, 50, -3, 25), Some(ScreenEdge::Left));
        assert_eq!(outside_edge(100, 50, 100, 25), Some(ScreenEdge::Right));
        assert_eq!(outside_edge(100, 50, 50, -1), Some(ScreenEdge::Top));
        assert_eq!(outside_edge(100, 50, 50, 50), Some(ScreenEdge::Bottom));
        // Past a corner: the edge passed by more wins.
        assert_eq!(outside_edge(100, 50, -2, -9), Some(ScreenEdge::Top));
    }

    #[test]
    fn a_lost_button_up_does_not_block_crossing_forever() {
        let mut g = DragGuard::new();
        let t0 = Instant::now();
        g.feed(&InputEvent::MouseButtonDown { button: MouseButton::Left }, t0);
        assert!(!g.dragging(t0 + HELD_STALE + Duration::from_millis(1)));
    }
}
