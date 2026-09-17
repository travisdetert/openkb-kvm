//! Shake-to-locate detection.
//!
//! On a multi-machine desk the cursor is genuinely hard to find: it may not
//! even be on the display you are looking at. macOS has a built-in shake
//! gesture for this; Linux and Windows have nothing comparable. Since this
//! daemon already sees every mouse delta on the controlling machine — and
//! already knows which machine currently owns the cursor — it is the right
//! place to provide the gesture uniformly on all three.
//!
//! The detector is deliberately platform-agnostic and side-effect free: it
//! consumes deltas and answers one question, so the thresholds can be tested
//! without a mouse.
//!
//! **Tuning intent.** A false positive flashes the screen while someone is
//! working, which is worse than a missed shake they can simply repeat. So the
//! gesture must be clearly deliberate: several full direction reversals, each
//! covering real distance, all within one short window. Scrubbing a video
//! timeline, sketching, and adjusting a slider all fail at least one of those.

use std::time::{Duration, Instant};

/// All the reversals must land inside this window to count as one shake.
const SHAKE_WINDOW: Duration = Duration::from_millis(600);

/// How many direction reversals make a shake. Four means two full back-and-
/// forth cycles — enough that it cannot be mistaken for a correction or an
/// overshoot while aiming at a target.
const REQUIRED_REVERSALS: usize = 4;

/// Minimum travel in one direction before the reversal that ends it counts.
/// This is what rejects small jitter, tremor, and fine positioning work.
const MIN_LEG_TRAVEL: i32 = 50;

/// A pause longer than this means the movement stopped being one gesture.
const IDLE_RESET: Duration = Duration::from_millis(250);

/// How long to ignore further shakes after firing. A shake usually continues
/// for a moment after it is recognised, and flashing repeatedly would be worse
/// than not flashing at all.
const REFRACTORY: Duration = Duration::from_millis(2500);

/// Tracks direction reversals along one axis.
#[derive(Default)]
struct AxisTracker {
    /// Sign of the direction currently being travelled: -1, 0 or 1.
    direction: i32,
    /// Distance covered so far in that direction.
    leg_travel: i32,
}

impl AxisTracker {
    fn reset(&mut self) {
        self.direction = 0;
        self.leg_travel = 0;
    }

    /// Feed one delta. Returns true when this delta ended a substantial leg in
    /// the opposite direction — i.e. a real reversal, not a wobble.
    fn feed(&mut self, delta: i32) -> bool {
        if delta == 0 {
            return false;
        }

        let direction = delta.signum();

        if direction == self.direction {
            self.leg_travel += delta.abs();
            return false;
        }

        // Direction changed. It only counts if the leg we just finished was
        // long enough to have been intentional.
        let reversed = self.leg_travel >= MIN_LEG_TRAVEL;
        self.direction = direction;
        self.leg_travel = delta.abs();
        reversed
    }
}

/// Recognises a deliberate back-and-forth mouse shake.
///
/// Feed every mouse delta into [`feed`](Self::feed); it returns true exactly
/// once per gesture.
pub struct ShakeDetector {
    horizontal: AxisTracker,
    vertical: AxisTracker,
    /// Timestamps of recent reversals on either axis, oldest first.
    reversals: Vec<Instant>,
    last_event: Option<Instant>,
    last_fired: Option<Instant>,
}

impl Default for ShakeDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl ShakeDetector {
    pub fn new() -> Self {
        Self {
            horizontal: AxisTracker::default(),
            vertical: AxisTracker::default(),
            reversals: Vec::new(),
            last_event: None,
            last_fired: None,
        }
    }

    /// Feed one mouse delta. Returns true when a shake is recognised.
    pub fn feed(&mut self, dx: i32, dy: i32) -> bool {
        self.feed_at(dx, dy, Instant::now())
    }

    /// Feed a delta with an explicit timestamp, so the thresholds can be tested
    /// without sleeping.
    pub fn feed_at(&mut self, dx: i32, dy: i32, now: Instant) -> bool {
        // A gap in movement ends the gesture: an unrelated reversal minutes
        // later must not combine with this one.
        if let Some(last) = self.last_event {
            if now.duration_since(last) > IDLE_RESET {
                self.horizontal.reset();
                self.vertical.reset();
                self.reversals.clear();
            }
        }
        self.last_event = Some(now);

        // A shake can be horizontal, vertical, or scribbled at an angle, so
        // both axes count toward the same total.
        let reversed = self.horizontal.feed(dx) | self.vertical.feed(dy);
        if !reversed {
            return false;
        }
        self.reversals.push(now);

        // Keep only the reversals still inside the window.
        let cutoff = now - SHAKE_WINDOW;
        self.reversals.retain(|t| *t >= cutoff);

        if self.reversals.len() < REQUIRED_REVERSALS {
            return false;
        }

        if let Some(fired) = self.last_fired {
            if now.duration_since(fired) < REFRACTORY {
                return false;
            }
        }

        self.last_fired = Some(now);
        self.reversals.clear();
        self.horizontal.reset();
        self.vertical.reset();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One full back-and-forth sweep: out `travel` px and back, in `step` px
    /// increments, the way a real mouse reports it.
    fn sweep(detector: &mut ShakeDetector, travel: i32, step: i32, now: &mut Instant) -> bool {
        let mut fired = false;
        for direction in [1, -1] {
            let mut moved = 0;
            while moved < travel {
                let delta = step.min(travel - moved) * direction;
                *now += Duration::from_millis(8);
                fired |= detector.feed_at(delta, 0, *now);
                moved += step;
            }
        }
        fired
    }

    #[test]
    fn deliberate_shake_fires() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        let mut fired = false;
        // Two and a bit full cycles produces the four required reversals.
        for _ in 0..3 {
            fired |= sweep(&mut d, 120, 20, &mut now);
        }
        assert!(fired, "a fast back-and-forth shake should be recognised");
    }

    #[test]
    fn straight_movement_never_fires() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        for _ in 0..200 {
            now += Duration::from_millis(8);
            assert!(!d.feed_at(15, 3, now), "steady travel is not a shake");
        }
    }

    #[test]
    fn small_jitter_never_fires() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        // Rapid direction changes, but each leg is far below MIN_LEG_TRAVEL —
        // hand tremor, or fine positioning on a small target.
        for i in 0..400 {
            now += Duration::from_millis(4);
            let delta = if i % 2 == 0 { 6 } else { -6 };
            assert!(!d.feed_at(delta, 0, now), "jitter is not a shake");
        }
    }

    #[test]
    fn slow_reversals_never_fire() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        // Long legs, but spread out — someone moving deliberately between two
        // windows, not shaking.
        for _ in 0..10 {
            now += Duration::from_millis(400);
            assert!(!d.feed_at(200, 0, now), "slow movement is not a shake");
            now += Duration::from_millis(400);
            assert!(!d.feed_at(-200, 0, now), "slow movement is not a shake");
        }
    }

    #[test]
    fn vertical_shake_fires() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        let mut fired = false;
        for _ in 0..3 {
            for direction in [1, -1] {
                for _ in 0..6 {
                    now += Duration::from_millis(8);
                    fired |= d.feed_at(0, 20 * direction, now);
                }
            }
        }
        assert!(fired, "a vertical shake should count too");
    }

    #[test]
    fn refractory_period_suppresses_repeat() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        let mut first = false;
        for _ in 0..3 {
            first |= sweep(&mut d, 120, 20, &mut now);
        }
        assert!(first);

        // Continuing to shake immediately must not fire again.
        let mut again = false;
        for _ in 0..3 {
            again |= sweep(&mut d, 120, 20, &mut now);
        }
        assert!(!again, "a continuing shake should flash only once");

        // After the refractory period, a fresh shake is recognised again.
        now += REFRACTORY + Duration::from_millis(100);
        let mut later = false;
        for _ in 0..3 {
            later |= sweep(&mut d, 120, 20, &mut now);
        }
        assert!(later, "a new shake after the refractory period should fire");
    }

    #[test]
    fn reversals_outside_the_window_do_not_accumulate() {
        let mut d = ShakeDetector::new();
        let mut now = Instant::now();
        // One reversal every 300ms, with movement continuous enough that the
        // 250ms idle reset never fires: at most three land inside a 600ms
        // window, so the window is what rejects this, not the idle gap.
        for _ in 0..20 {
            for direction in [1, -1] {
                for _ in 0..6 {
                    now += Duration::from_millis(50);
                    assert!(
                        !d.feed_at(25 * direction, 0, now),
                        "reversals spaced beyond the window are not a shake"
                    );
                }
            }
        }
    }
}
