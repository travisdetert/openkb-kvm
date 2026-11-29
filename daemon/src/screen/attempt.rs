//! Name an edge push that did not cross.
//!
//! A crossing can fail for several reasons: no screen is arranged beside that
//! part of the edge, a button is held (drag guard), the machine there is not
//! connected or not paired, or the push was too short (ADR 0018). Every one of
//! them used to be silent, so "it won't switch" left nothing in the log to read.
//! This tracks one push against one edge and, when the pointer leaves the edge
//! without crossing after pushing for real, says why.
//!
//! Platform-agnostic and side-effect free, so it can be tested.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::edge::ScreenEdge;

/// Outward motion that makes a touch a real attempt, in points. Matches the
/// push-through distance, so only pushes that would have crossed are reported.
const REAL_PUSH: i32 = 50;

/// At most one report per edge this often.
const REPORT_EVERY: Duration = Duration::from_secs(5);

struct Attempt {
    edge: ScreenEdge,
    at: (i32, i32),
    outward: i32,
    why_not: Option<String>,
}

#[derive(Default)]
pub struct EdgeAttempts {
    current: Option<Attempt>,
    last_report: HashMap<ScreenEdge, Instant>,
}

impl EdgeAttempts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one raw pointer motion. Counts motion into the edge the pointer is
    /// against, whether or not a screen is arranged there.
    pub fn feed(&mut self, dx: i32, dy: i32) {
        let Some(a) = self.current.as_mut() else { return };
        let outward = match a.edge {
            ScreenEdge::Left => -dx,
            ScreenEdge::Right => dx,
            ScreenEdge::Top => -dy,
            ScreenEdge::Bottom => dy,
        };
        if outward > 0 {
            a.outward += outward;
        }
    }

    /// One poll. `edge` is the desktop edge the pointer is against (`None`
    /// when it is not at one), `at` its position, and `why_not` the reason a
    /// crossing would not happen right now. Returns a line to log when a real
    /// push has just ended without crossing.
    pub fn observe(
        &mut self,
        edge: Option<ScreenEdge>,
        at: (i32, i32),
        why_not: Option<String>,
        now: Instant,
    ) -> Option<String> {
        if let (Some(a), Some(e)) = (self.current.as_mut(), edge) {
            if a.edge == e {
                a.at = at;
                a.why_not = why_not;
                return None;
            }
        }
        let report = self.current.take().and_then(|a| self.report(a, now));
        self.current = edge.map(|edge| Attempt { edge, at, outward: 0, why_not });
        report
    }

    /// The pointer crossed: whatever was being tracked succeeded.
    pub fn crossed(&mut self) {
        self.current = None;
    }

    fn report(&mut self, a: Attempt, now: Instant) -> Option<String> {
        let why = a.why_not?;
        if a.outward < REAL_PUSH {
            return None;
        }
        if self.last_report.get(&a.edge).is_some_and(|t| now.duration_since(*t) < REPORT_EVERY) {
            return None;
        }
        self.last_report.insert(a.edge, now);
        Some(format!(
            "Pushed {} px into the {:?} edge at ({}, {}) without crossing: {}",
            a.outward, a.edge, a.at.0, a.at.1, why
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_SCREEN: &str = "no screen is arranged beside this part of the edge";

    fn push_left(t: &mut EdgeAttempts, why: Option<&str>, px: i32, now: Instant) -> Option<String> {
        t.observe(Some(ScreenEdge::Left), (0, 600), why.map(String::from), now);
        for _ in 0..px / 10 {
            t.feed(-10, 0);
            t.observe(Some(ScreenEdge::Left), (0, 600), why.map(String::from), now);
        }
        t.observe(None, (80, 600), None, now)
    }

    #[test]
    fn a_real_push_that_does_not_cross_says_why() {
        let mut t = EdgeAttempts::new();
        let line = push_left(&mut t, Some(NO_SCREEN), 120, Instant::now()).expect("reported");
        assert!(line.contains("Left edge at (0, 600)"), "{line}");
        assert!(line.contains(NO_SCREEN), "{line}");
        assert!(line.contains("120 px"), "{line}");
    }

    #[test]
    fn brushing_an_edge_is_not_reported() {
        let mut t = EdgeAttempts::new();
        assert!(push_left(&mut t, Some(NO_SCREEN), 20, Instant::now()).is_none());
    }

    #[test]
    fn motion_along_the_edge_is_not_a_push() {
        let mut t = EdgeAttempts::new();
        let now = Instant::now();
        t.observe(Some(ScreenEdge::Left), (0, 100), Some(NO_SCREEN.into()), now);
        for _ in 0..30 {
            t.feed(0, 10);
        }
        assert!(t.observe(None, (80, 400), None, now).is_none());
    }

    #[test]
    fn a_crossing_is_not_reported() {
        let mut t = EdgeAttempts::new();
        let now = Instant::now();
        t.observe(Some(ScreenEdge::Left), (0, 600), Some("push too short".into()), now);
        for _ in 0..10 {
            t.feed(-10, 0);
        }
        t.crossed();
        assert!(t.observe(None, (80, 600), None, now).is_none());
    }

    #[test]
    fn reports_are_rate_limited_per_edge() {
        let mut t = EdgeAttempts::new();
        let now = Instant::now();
        assert!(push_left(&mut t, Some(NO_SCREEN), 100, now).is_some());
        assert!(push_left(&mut t, Some(NO_SCREEN), 100, now + Duration::from_secs(1)).is_none());
        assert!(push_left(&mut t, Some(NO_SCREEN), 100, now + Duration::from_secs(6)).is_some());
    }

    #[test]
    fn moving_to_another_edge_ends_the_first_attempt() {
        let mut t = EdgeAttempts::new();
        let now = Instant::now();
        t.observe(Some(ScreenEdge::Left), (0, 0), Some(NO_SCREEN.into()), now);
        for _ in 0..10 {
            t.feed(-10, 0);
        }
        let line = t.observe(Some(ScreenEdge::Top), (0, 0), Some(NO_SCREEN.into()), now);
        assert!(line.is_some_and(|l| l.contains("Left edge")));
    }
}
