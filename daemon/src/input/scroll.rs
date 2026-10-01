//! Scrolling between machines (ADR 0026).
//!
//! Two kinds travel on the wire:
//! - `ScrollWheel`: whole wheel notches, from a wheel mouse — what Linux
//!   (`REL_WHEEL`) and Windows (`WHEEL_DELTA` = 120) count in natively.
//! - `ScrollSmooth`: points, from a continuous device (trackpad, Magic Mouse).
//!   A slow two-finger drag moves a fraction of a notch per event, which a
//!   notch count rounds to nothing.
//!
//! Where the target counts in notches, smooth scrolling becomes high-resolution
//! wheel units (120 per notch, as Linux `REL_WHEEL_HI_RES` and Windows wheel
//! data both use), with the fraction carried so slow scrolling still adds up.

/// Points of smooth scrolling that make one wheel notch on a notch-counting
/// target. A notch scrolls about three lines in GNOME and Windows apps.
pub const POINTS_PER_NOTCH: i32 = 50;

/// High-resolution wheel units in one notch.
pub const HI_RES_PER_NOTCH: i32 = 120;

/// One scroll axis on a notch-counting target: turns points into
/// high-resolution units, and those into legacy whole notches, carrying the
/// remainders between events.
#[derive(Debug, Default)]
pub struct WheelAxis {
    /// Remainder in 1/POINTS_PER_NOTCH units — exact integers, because a
    /// floating-point carry lost a unit every few dozen events.
    points_carry: i32,
    hi_res_carry: i32,
}

impl WheelAxis {
    /// Points in; `(high-resolution units, whole notches)` out.
    pub fn smooth(&mut self, points: i32) -> (i32, i32) {
        let scaled = points * HI_RES_PER_NOTCH + self.points_carry;
        let hi_res = scaled / POINTS_PER_NOTCH;
        self.points_carry = scaled - hi_res * POINTS_PER_NOTCH;
        (hi_res, self.notches(hi_res))
    }

    /// Whole notches in (a wheel mouse); `(high-resolution units, notches)` out.
    pub fn wheel(&mut self, notches: i32) -> (i32, i32) {
        let hi_res = notches * HI_RES_PER_NOTCH;
        (hi_res, self.notches(hi_res))
    }

    /// The legacy notch count that goes with these high-resolution units: one
    /// whenever a whole notch has accumulated, as the kernel's own drivers do.
    fn notches(&mut self, hi_res: i32) -> i32 {
        self.hi_res_carry += hi_res;
        let whole = self.hi_res_carry / HI_RES_PER_NOTCH;
        self.hi_res_carry -= whole * HI_RES_PER_NOTCH;
        whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheel_notch_is_one_notch() {
        let mut a = WheelAxis::default();
        assert_eq!(a.wheel(1), (120, 1));
        assert_eq!(a.wheel(-3), (-360, -3));
    }

    #[test]
    fn slow_smooth_scrolling_adds_up() {
        // 2 points per event, as a slow two-finger drag: no event is a notch,
        // but 100 points of them are two.
        let mut a = WheelAxis::default();
        let (mut hi, mut notches) = (0, 0);
        for _ in 0..50 {
            let (h, n) = a.smooth(2);
            hi += h;
            notches += n;
        }
        assert_eq!(hi, 240);
        assert_eq!(notches, 2);
    }

    #[test]
    fn direction_is_kept_both_ways() {
        let mut a = WheelAxis::default();
        let (hi, _) = a.smooth(-25);
        assert_eq!(hi, -60);
        let (_, n) = a.smooth(-25);
        assert_eq!(n, -1);
    }
}
