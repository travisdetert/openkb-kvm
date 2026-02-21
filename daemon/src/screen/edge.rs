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
pub fn detect_edge_hit(
    arrangement: &ScreenArrangement,
    local_machine_id: &str,
    cursor_x: i32,
    cursor_y: i32,
) -> Option<EdgeHit> {
    let local = arrangement.screens.get(local_machine_id)?;

    // Only detect edges when cursor is within or very near the local screen.
    // If cursor is far outside (e.g. X11 virtual desktop extends beyond physical
    // monitor), ignore it to avoid false edge hits.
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

    // Find the adjacent screen.
    for (id, screen) in &arrangement.screens {
        if id == local_machine_id {
            continue;
        }

        if is_adjacent(local, screen, edge, cursor_y, cursor_x) {
            let (entry_x, entry_y) = compute_entry_point(screen, edge, cursor_x, cursor_y, local);
            return Some(EdgeHit {
                edge,
                target_machine_id: id.clone(),
                entry_x,
                entry_y,
            });
        }
    }

    None
}

fn is_adjacent(
    local: &ScreenPosition,
    other: &ScreenPosition,
    edge: ScreenEdge,
    cursor_y: i32,
    cursor_x: i32,
) -> bool {
    match edge {
        ScreenEdge::Right => {
            other.x == local.x + local.width as i32
                && cursor_y >= other.y
                && cursor_y < other.y + other.height as i32
        }
        ScreenEdge::Left => {
            other.x + other.width as i32 == local.x
                && cursor_y >= other.y
                && cursor_y < other.y + other.height as i32
        }
        ScreenEdge::Bottom => {
            other.y == local.y + local.height as i32
                && cursor_x >= other.x
                && cursor_x < other.x + other.width as i32
        }
        ScreenEdge::Top => {
            other.y + other.height as i32 == local.y
                && cursor_x >= other.x
                && cursor_x < other.x + other.width as i32
        }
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
    match edge {
        ScreenEdge::Right => (DEADZONE_PX + 1, cursor_y - target.y),
        ScreenEdge::Left => (target.width as i32 - DEADZONE_PX - 1, cursor_y - target.y),
        ScreenEdge::Bottom => (cursor_x - target.x, DEADZONE_PX + 1),
        ScreenEdge::Top => (cursor_x - target.x, target.height as i32 - DEADZONE_PX - 1),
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
}
