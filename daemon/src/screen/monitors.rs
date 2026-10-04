//! The monitors inside one machine's screen (ADR 0043).
//!
//! A machine is one rectangle in the arrangement — the bounding box of its
//! displays. A Mac's two monitors showed as a single 4480×1440 screen, which
//! hid that it has two, and hid the corner no monitor covers (below its shorter
//! second display). Each machine now reports its monitors, relative to that
//! bounding box, so every UI can draw them.

use serde::{Deserialize, Serialize};

/// A monitor's rect within its machine's screen: (0, 0) is the screen's
/// top-left, the same origin the arrangement uses for that machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Global display rects → monitors relative to their bounding box, left to
/// right then top to bottom. Empty in, empty out. Pure; tested.
pub fn normalize(rects: &[(i32, i32, u32, u32)]) -> Vec<MonitorRect> {
    let Some(min_x) = rects.iter().map(|r| r.0).min() else { return Vec::new() };
    let min_y = rects.iter().map(|r| r.1).min().unwrap_or(0);
    let mut out: Vec<MonitorRect> = rects
        .iter()
        .map(|&(x, y, width, height)| MonitorRect { x: x - min_x, y: y - min_y, width, height })
        .collect();
    out.sort_by_key(|m| (m.x, m.y));
    out
}

/// Most monitors accepted from a peer, and the largest coordinate — what it
/// sends only ever gets drawn, but it is still network input.
pub const MAX_MONITORS: usize = 16;
const MAX_COORD: i32 = 1 << 20;

/// A peer's monitors, if they are plausible: a few, with sane coordinates,
/// inside the screen size it announced. Anything else is ignored (the UI then
/// draws the machine as one screen, as before).
pub fn accept_from_peer(monitors: Vec<MonitorRect>, screen: (u32, u32)) -> Option<Vec<MonitorRect>> {
    if monitors.is_empty() || monitors.len() > MAX_MONITORS {
        return None;
    }
    let fits = monitors.iter().all(|m| {
        m.x >= 0
            && m.y >= 0
            && m.x < MAX_COORD
            && m.y < MAX_COORD
            && m.width > 0
            && m.height > 0
            && m.x as u64 + m.width as u64 <= screen.0 as u64
            && m.y as u64 + m.height as u64 <= screen.1 as u64
    });
    fits.then_some(monitors)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2560×1440 main display and a 1920×1080 one to its right.
    #[test]
    fn a_main_display_and_a_monitor_beside_it_are_two_monitors() {
        let m = normalize(&[(2560, 0, 1920, 1080), (0, 0, 2560, 1440)]);
        assert_eq!(
            m,
            vec![
                MonitorRect { x: 0, y: 0, width: 2560, height: 1440 },
                MonitorRect { x: 2560, y: 0, width: 1920, height: 1080 },
            ]
        );
    }

    /// A display left of the main one has negative global coordinates.
    #[test]
    fn negative_origins_are_shifted_to_the_bounding_box() {
        let m = normalize(&[(0, 0, 1920, 1080), (-1280, -200, 1280, 1024)]);
        assert_eq!(m[0], MonitorRect { x: 0, y: 0, width: 1280, height: 1024 });
        assert_eq!(m[1], MonitorRect { x: 1280, y: 200, width: 1920, height: 1080 });
    }

    #[test]
    fn nothing_in_nothing_out() {
        assert!(normalize(&[]).is_empty());
    }

    #[test]
    fn implausible_monitors_from_a_peer_are_ignored() {
        let ok = vec![MonitorRect { x: 0, y: 0, width: 1440, height: 900 }];
        assert!(accept_from_peer(ok.clone(), (1440, 900)).is_some());
        assert!(accept_from_peer(ok, (1000, 900)).is_none(), "wider than the screen it announced");
        assert!(accept_from_peer(vec![], (1, 1)).is_none());
        let many = vec![MonitorRect { x: 0, y: 0, width: 1, height: 1 }; MAX_MONITORS + 1];
        assert!(accept_from_peer(many, (10, 10)).is_none());
        assert!(accept_from_peer(vec![MonitorRect { x: -1, y: 0, width: 1, height: 1 }], (10, 10)).is_none());
    }
}
