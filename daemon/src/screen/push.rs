//! Push-through resistance at screen edges (ADR 0018).
//!
//! Crossing to another machine hands this machine's own keyboard and mouse to
//! it — from the person's seat, their controls stop working. So a crossing has
//! to be meant. Touching an edge is not meant: on a Mac the top edge is where
//! the menu bar lives, and flicking up to it is routine. With a machine
//! arranged above, every slight overshoot used to send the keyboard away
//! (macbook2019, 2026-09-30: 23 seconds of "nothing works" until another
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

/// Outward travel needed after reaching the edge, in points.
const PUSH_DISTANCE: i32 = 80;

/// The pointer must have been against the edge at least this long. A flick to
/// the menu bar decelerates into the edge for well under this.
const PUSH_DWELL: Duration = Duration::from_millis(150);

/// The push must still be going: outward motion within this long of the
/// crossing. Resting against the edge after a hard flick never crosses.
const STILL_PUSHING: Duration = Duration::from_millis(60);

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
        let ready = self.pushed >= PUSH_DISTANCE
            && now.duration_since(since) >= PUSH_DWELL
            && self.last_outward.is_some_and(|t| now.duration_since(t) <= STILL_PUSHING);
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
        // 150 ms of dwell at 8 ms a frame, and 80 px at 10 px a frame.
        assert!(matches!(crossed, Some(f) if (18..=20).contains(&f)), "{crossed:?}");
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
        assert!(matches!(again, Some(f) if f >= 18), "{again:?}");
    }

    #[test]
    fn a_slow_push_crosses_once_it_covers_the_distance() {
        let mut p = EdgePush::new();
        let crossed = push(&mut p, ScreenEdge::Right, Instant::now(), 100, 2);
        // 2 px a frame: 80 px takes 40 frames.
        assert!(matches!(crossed, Some(f) if (40..=42).contains(&f)), "{crossed:?}");
    }
}
