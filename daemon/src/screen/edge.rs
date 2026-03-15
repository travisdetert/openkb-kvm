use super::arrangement::{ScreenArrangement, ScreenPosition};

const DEADZONE_PX: i32 = 5;

/// The edge of a screen that the cursor hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenEdge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Result of checking if the cursor has hit a screen edge.
#[derive(Debug, Clone)]
pub struct EdgeHit {
    pub edge: ScreenEdge,
    pub target_machine_id: String,
    pub entry_x: i32,
    pub entry_y: i32,
}

/// Detects when the cursor hits the edge of a screen and determines
/// which adjacent machine (if any) should receive focus.
///
/// Uses fuzzy adjacency: finds the nearest screen in the edge direction
/// that has vertical/horizontal overlap with the cursor position, tolerating
/// gaps and overlaps from imprecise UI arrangements.
pub fn detect_edge_hit(
    arrangement: &ScreenArrangement,
    local_machine_id: &str,
    cursor_x: i32,
    cursor_y: i32,
) -> Option<EdgeHit> {
    let local = arrangement.screens.get(local_machine_id)?;

    // Only detect edges when cursor is within or very near the local screen.
    let margin = DEADZONE_PX + 50;
    if cursor_x < local.x - margin
        || cursor_x > local.x + local.width as i32 + margin
        || cursor_y < local.y - margin
        || cursor_y > local.y + local.height as i32 + margin
    {
        return None;
    }

    let edge = if cursor_x <= local.x + DEADZONE_PX {
        Some(ScreenEdge::Left)
    } else if cursor_x >= local.x + local.width as i32 - DEADZONE_PX {
        Some(ScreenEdge::Right)
    } else if cursor_y <= local.y + DEADZONE_PX {
        Some(ScreenEdge::Top)
    } else if cursor_y >= local.y + local.height as i32 - DEADZONE_PX {
        Some(ScreenEdge::Bottom)
    } else {
        None
    }?;

    // Find the nearest screen in the edge direction.
    // No pixel-perfect adjacency required — find any screen whose center
    // is past the local screen's edge in the correct direction. This prevents
    // a taller/wider screen positioned on a perpendicular side from falsely
    // matching (e.g., a screen to the LEFT shouldn't match a Bottom edge hit
    // just because it's taller).
    let mut best: Option<(&str, &ScreenPosition, i32)> = None;

    for (id, screen) in &arrangement.screens {
        if id == local_machine_id {
            continue;
        }

        let (in_direction, distance) = match edge {
            ScreenEdge::Right => {
                let local_right = local.x + local.width as i32;
                let screen_center_x = screen.x + screen.width as i32 / 2;
                let dist = (screen.x - local_right).abs();
                let in_dir = screen_center_x > local_right;
                (in_dir, dist)
            }
            ScreenEdge::Left => {
                let screen_center_x = screen.x + screen.width as i32 / 2;
                let dist = (screen.x + screen.width as i32 - local.x).abs();
                let in_dir = screen_center_x < local.x;
                (in_dir, dist)
            }
            ScreenEdge::Bottom => {
                let local_bottom = local.y + local.height as i32;
                let screen_center_y = screen.y + screen.height as i32 / 2;
                let dist = (screen.y - local_bottom).abs();
                let in_dir = screen_center_y > local_bottom;
                (in_dir, dist)
            }
            ScreenEdge::Top => {
                let screen_center_y = screen.y + screen.height as i32 / 2;
                let dist = (screen.y + screen.height as i32 - local.y).abs();
                let in_dir = screen_center_y < local.y;
                (in_dir, dist)
            }
        };

        if in_direction {
            if best.is_none() || distance < best.unwrap().2 {
                best = Some((id.as_str(), screen, distance));
            }
        }
    }

    if let Some((target_id, target, _)) = best {
        let (entry_x, entry_y) = compute_entry_point(target, edge, cursor_x, cursor_y, local);
        Some(EdgeHit {
            edge,
            target_machine_id: target_id.to_string(),
            entry_x,
            entry_y,
        })
    } else {
        None
    }
}

fn compute_entry_point(
    target: &ScreenPosition,
    edge: ScreenEdge,
    cursor_x: i32,
    cursor_y: i32,
    _local: &ScreenPosition,
) -> (i32, i32) {
    // All coordinates are target-local (relative to target screen's top-left).
    // Each peer re-pins itself at (0,0), so arrangement coords can't be used.
    // Clamp to target bounds so mismatched screen sizes still produce valid entry points.
    let clamp_x = |x: i32| x.max(DEADZONE_PX + 1).min(target.width as i32 - DEADZONE_PX - 1);
    let clamp_y = |y: i32| y.max(DEADZONE_PX + 1).min(target.height as i32 - DEADZONE_PX - 1);

    match edge {
        ScreenEdge::Right => (DEADZONE_PX + 1, clamp_y(cursor_y - target.y)),
        ScreenEdge::Left => (target.width as i32 - DEADZONE_PX - 1, clamp_y(cursor_y - target.y)),
        ScreenEdge::Bottom => (clamp_x(cursor_x - target.x), DEADZONE_PX + 1),
        ScreenEdge::Top => (clamp_x(cursor_x - target.x), target.height as i32 - DEADZONE_PX - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_screen_arrangement() -> ScreenArrangement {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("left".into(), 0, 0, 1920, 1080, "left");
        arr.set_screen("right".into(), 1920, 0, 1920, 1080, "left");
        arr
    }

    #[test]
    fn center_cursor_returns_none() {
        let arr = two_screen_arrangement();
        assert!(detect_edge_hit(&arr, "left", 960, 540).is_none());
    }

    #[test]
    fn right_edge_hits_adjacent() {
        let arr = two_screen_arrangement();
        let hit = detect_edge_hit(&arr, "left", 1916, 500).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Right);
        assert_eq!(hit.target_machine_id, "right");
    }

    #[test]
    fn left_edge_hits_adjacent() {
        let arr = two_screen_arrangement();
        let hit = detect_edge_hit(&arr, "right", 1920 + 4, 500).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Left);
        assert_eq!(hit.target_machine_id, "left");
    }

    #[test]
    fn top_edge_no_adjacent_returns_none() {
        let arr = two_screen_arrangement();
        assert!(detect_edge_hit(&arr, "left", 960, 0).is_none());
    }

    #[test]
    fn bottom_edge_no_adjacent_returns_none() {
        let arr = two_screen_arrangement();
        assert!(detect_edge_hit(&arr, "left", 960, 1076).is_none());
    }

    #[test]
    fn bottom_edge_with_adjacent() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("top".into(), 0, 0, 1920, 1080, "top");
        arr.set_screen("bottom".into(), 0, 1080, 1920, 1080, "top");

        let hit = detect_edge_hit(&arr, "top", 960, 1076).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Bottom);
        assert_eq!(hit.target_machine_id, "bottom");
    }

    #[test]
    fn top_edge_with_adjacent() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("top".into(), 0, 0, 1920, 1080, "top");
        arr.set_screen("bottom".into(), 0, 1080, 1920, 1080, "top");

        let hit = detect_edge_hit(&arr, "bottom", 960, 1080 + 4).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Top);
        assert_eq!(hit.target_machine_id, "top");
    }

    #[test]
    fn unknown_machine_returns_none() {
        let arr = two_screen_arrangement();
        assert!(detect_edge_hit(&arr, "nonexistent", 0, 0).is_none());
    }

    #[test]
    fn entry_point_right_edge() {
        let arr = two_screen_arrangement();
        let hit = detect_edge_hit(&arr, "left", 1916, 500).unwrap();
        assert_eq!(hit.entry_x, DEADZONE_PX + 1); // target-local x
        assert_eq!(hit.entry_y, 500); // same y since both at y=0
    }

    #[test]
    fn overlapping_screens_still_detect() {
        // Screens overlap by 660px horizontally — fuzzy adjacency should work
        let mut arr = ScreenArrangement::new();
        arr.set_screen("a".into(), 0, 0, 1920, 1080, "a");
        arr.set_screen("b".into(), -1260, 0, 1920, 1200, "a");

        let hit = detect_edge_hit(&arr, "a", 4, 500).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Left);
        assert_eq!(hit.target_machine_id, "b");
    }

    #[test]
    fn gap_between_screens_still_detect() {
        // 100px gap between screens — fuzzy adjacency should work
        let mut arr = ScreenArrangement::new();
        arr.set_screen("a".into(), 0, 0, 1920, 1080, "a");
        arr.set_screen("b".into(), 2020, 0, 1920, 1080, "a");

        let hit = detect_edge_hit(&arr, "a", 1916, 500).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Right);
        assert_eq!(hit.target_machine_id, "b");
    }

    // --- compute_entry_point tests ---

    #[test]
    fn entry_point_left_edge() {
        let arr = two_screen_arrangement();
        let hit = detect_edge_hit(&arr, "right", 1920 + 4, 500).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Left);
        // Entry on left screen: should be near right edge of target
        assert_eq!(hit.entry_x, 1920 - DEADZONE_PX - 1);
    }

    #[test]
    fn entry_point_bottom_edge() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("top".into(), 0, 0, 1920, 1080, "top");
        arr.set_screen("bottom".into(), 0, 1080, 1920, 1080, "top");

        let hit = detect_edge_hit(&arr, "top", 960, 1076).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Bottom);
        assert_eq!(hit.entry_y, DEADZONE_PX + 1);
    }

    #[test]
    fn entry_point_top_edge() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("top".into(), 0, 0, 1920, 1080, "top");
        arr.set_screen("bottom".into(), 0, 1080, 1920, 1080, "top");

        let hit = detect_edge_hit(&arr, "bottom", 960, 1080 + 4).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Top);
        assert_eq!(hit.entry_y, 1080 - DEADZONE_PX - 1);
    }

    #[test]
    fn entry_point_clamps_y_to_target_bounds() {
        // Right screen is smaller vertically (540px vs 1080px)
        let mut arr = ScreenArrangement::new();
        arr.set_screen("left".into(), 0, 0, 1920, 1080, "left");
        arr.set_screen("right".into(), 1920, 0, 1920, 540, "left");

        // Cursor at y=1000, but target only 540px tall — should clamp
        let hit = detect_edge_hit(&arr, "left", 1916, 1000).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Right);
        assert!(hit.entry_y <= 540 - DEADZONE_PX - 1);
        assert!(hit.entry_y >= DEADZONE_PX + 1);
    }

    #[test]
    fn entry_point_clamps_x_to_target_bounds() {
        // Bottom screen is narrower (960px vs 1920px)
        let mut arr = ScreenArrangement::new();
        arr.set_screen("top".into(), 0, 0, 1920, 1080, "top");
        arr.set_screen("bottom".into(), 0, 1080, 960, 1080, "top");

        // Cursor at x=1800, but target only 960px wide — should clamp
        let hit = detect_edge_hit(&arr, "top", 1800, 1076).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Bottom);
        assert!(hit.entry_x <= 960 - DEADZONE_PX - 1);
        assert!(hit.entry_x >= DEADZONE_PX + 1);
    }

    #[test]
    fn single_screen_no_edge_hit() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("only".into(), 0, 0, 1920, 1080, "only");
        // All edges should return None (no adjacent screen)
        assert!(detect_edge_hit(&arr, "only", 0, 540).is_none());
        assert!(detect_edge_hit(&arr, "only", 1916, 540).is_none());
        assert!(detect_edge_hit(&arr, "only", 960, 0).is_none());
        assert!(detect_edge_hit(&arr, "only", 960, 1076).is_none());
    }

    #[test]
    fn three_screens_nearest_wins() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("center".into(), 0, 0, 1920, 1080, "center");
        arr.set_screen("near".into(), 1920, 0, 1920, 1080, "center");
        arr.set_screen("far".into(), 5000, 0, 1920, 1080, "center");

        let hit = detect_edge_hit(&arr, "center", 1916, 540).unwrap();
        assert_eq!(hit.target_machine_id, "near");
    }

    #[test]
    fn cursor_far_outside_returns_none() {
        let arr = two_screen_arrangement();
        // Cursor way outside the screen bounds (margin check)
        assert!(detect_edge_hit(&arr, "left", -500, 540).is_none());
        assert!(detect_edge_hit(&arr, "left", 960, -500).is_none());
    }

    #[test]
    fn taller_screen_to_left_does_not_match_bottom_edge() {
        // Regression: a taller screen positioned to the LEFT was falsely
        // matching a Bottom edge hit because its center Y was below the
        // local screen's center Y.
        let mut arr = ScreenArrangement::new();
        arr.set_screen("local".into(), 0, 0, 1920, 1080, "local");
        arr.set_screen("left".into(), -1920, 0, 1920, 1200, "local");

        // Bottom edge of local — should NOT match the left screen
        assert!(detect_edge_hit(&arr, "local", 960, 1076).is_none());
        // Left edge of local — SHOULD match the left screen
        let hit = detect_edge_hit(&arr, "local", 4, 500).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Left);
        assert_eq!(hit.target_machine_id, "left");
    }
}
