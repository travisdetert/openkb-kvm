//! Making the machines feel alike (ADR 0023): pointer speed per machine,
//! physical-size matching, and cursor-size matching.
//!
//! Platform-agnostic and side-effect free except for the restore file, so the
//! arithmetic can be tested.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The pointer-speed slider's range.
pub const SPEED_MIN: f64 = 0.5;
pub const SPEED_MAX: f64 = 2.0;

/// Physical matching never scales motion beyond this, whatever a display
/// claims its size is (TVs and projectors misreport).
const RATIO_MIN: f64 = 0.25;
const RATIO_MAX: f64 = 4.0;

/// Cursor scales an OS will take (macOS allows 1–4; GNOME sizes are
/// clamped by the theme).
const CURSOR_SCALE_MIN: f64 = 0.5;
const CURSOR_SCALE_MAX: f64 = 4.0;

pub fn clamp_speed(speed: f64) -> f64 {
    if speed.is_finite() { speed.clamp(SPEED_MIN, SPEED_MAX) } else { 1.0 }
}

/// What this machine's main display and cursor measure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// Logical points per millimetre on the main display.
    pub points_per_mm: Option<f32>,
    /// The cursor's nominal size in logical points, at the user's own setting.
    pub cursor_points: Option<f32>,
}

impl DisplayInfo {
    /// The cursor's physical size in millimetres.
    pub fn cursor_mm(&self) -> Option<f32> {
        Some(self.cursor_points? / self.points_per_mm?)
    }

    /// On the wire, 0 stands for "unknown".
    pub fn to_wire(self) -> (f32, f32) {
        (self.points_per_mm.unwrap_or(0.0), self.cursor_points.unwrap_or(0.0))
    }

    pub fn from_wire(points_per_mm: f32, cursor_points: f32) -> Self {
        let known = |v: f32| (v.is_finite() && v > 0.0).then_some(v);
        Self { points_per_mm: known(points_per_mm), cursor_points: known(cursor_points) }
    }
}

/// How much to scale motion forwarded from a display of `own` density to one
/// of `peer` density so a hand movement covers the same distance on both.
/// 1 when either is unknown.
pub fn physical_ratio(own: Option<f32>, peer: Option<f32>) -> f64 {
    match (own, peer) {
        (Some(o), Some(p)) if o > 0.0 && p > 0.0 => (p as f64 / o as f64).clamp(RATIO_MIN, RATIO_MAX),
        _ => 1.0,
    }
}

/// The scale this machine's cursor should take so it is the controller's
/// physical size here. `None` when either side is not measured.
pub fn cursor_scale_for(own: DisplayInfo, controller: DisplayInfo) -> Option<f64> {
    let target_points = controller.cursor_mm()? as f64 * own.points_per_mm? as f64;
    let scale = target_points / own.cursor_points? as f64;
    Some(scale.clamp(CURSOR_SCALE_MIN, CURSOR_SCALE_MAX))
}

/// Scales motion by a factor, carrying the fraction over to the next event so
/// slow movement is not lost to rounding (at 0.5×, single-point moves would
/// otherwise all round to the same value).
#[derive(Debug, Default)]
pub struct MotionScaler {
    carry_x: f64,
    carry_y: f64,
}

impl MotionScaler {
    pub fn scale(&mut self, dx: i32, dy: i32, factor: f64) -> (i32, i32) {
        if (factor - 1.0).abs() < 1e-6 {
            self.carry_x = 0.0;
            self.carry_y = 0.0;
            return (dx, dy);
        }
        let x = dx as f64 * factor + self.carry_x;
        let y = dy as f64 * factor + self.carry_y;
        let (rx, ry) = (x.trunc(), y.trunc());
        self.carry_x = x - rx;
        self.carry_y = y - ry;
        (rx as i32, ry as i32)
    }
}

// ── Restore file ────────────────────────────────────────────────────────────
//
// A changed cursor size must not outlive the daemon. The user's own value is
// written here before the first change and removed once it is put back, so a
// crash mid-change is undone at the next start.

fn restore_path() -> PathBuf {
    crate::config::config_dir().join("cursor-size-restore")
}

/// The user's own cursor setting, if a previous run changed it and never put
/// it back.
pub fn pending_restore() -> Option<f64> {
    std::fs::read_to_string(restore_path()).ok()?.trim().parse().ok()
}

pub fn remember_original(value: f64) {
    if pending_restore().is_none() {
        let _ = crate::config::write_private(&restore_path(), value.to_string().as_bytes());
    }
}

pub fn clear_restore() {
    let _ = std::fs::remove_file(restore_path());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_speed_passes_motion_through() {
        let mut m = MotionScaler::default();
        assert_eq!(m.scale(7, -3, 1.0), (7, -3));
    }

    #[test]
    fn half_speed_keeps_slow_motion() {
        // Twenty one-point moves at 0.5× add up to ten points, not zero.
        let mut m = MotionScaler::default();
        let total: i32 = (0..20).map(|_| m.scale(1, 0, 0.5).0).sum();
        assert_eq!(total, 10);
    }

    #[test]
    fn scaling_is_symmetric_for_negative_motion() {
        let mut m = MotionScaler::default();
        let total: i32 = (0..20).map(|_| m.scale(-1, 0, 0.5).0).sum();
        assert_eq!(total, -10);
    }

    #[test]
    fn physical_ratio_from_measured_displays() {
        // A desktop display (4.25 pt/mm) driving a laptop panel (5.47 pt/mm):
        // the same hand movement needs about 29 % more points there.
        let r = physical_ratio(Some(4.25), Some(5.47));
        assert!((r - 1.287).abs() < 0.01, "{r}");
        assert_eq!(physical_ratio(None, Some(5.0)), 1.0);
        assert_eq!(physical_ratio(Some(1.0), Some(100.0)), RATIO_MAX);
    }

    #[test]
    fn cursor_scale_matches_physical_size() {
        let dense_driver = DisplayInfo { points_per_mm: Some(4.25), cursor_points: Some(24.0) };
        let laptop = DisplayInfo { points_per_mm: Some(5.47), cursor_points: Some(24.0) };
        // The driver's cursor is 5.6 mm; at the laptop's density that is 30.9 points.
        let s = cursor_scale_for(laptop, dense_driver).unwrap();
        assert!((s - 1.287).abs() < 0.01, "{s}");
        assert_eq!(cursor_scale_for(laptop, DisplayInfo::default()), None);
    }

    #[test]
    fn wire_zero_means_unknown() {
        let info = DisplayInfo::from_wire(0.0, 24.0);
        assert_eq!(info, DisplayInfo { points_per_mm: None, cursor_points: Some(24.0) });
        assert_eq!(info.to_wire(), (0.0, 24.0));
    }

    #[test]
    fn speed_is_clamped_to_the_slider() {
        assert_eq!(clamp_speed(5.0), SPEED_MAX);
        assert_eq!(clamp_speed(0.1), SPEED_MIN);
        assert_eq!(clamp_speed(f64::NAN), 1.0);
    }
}
