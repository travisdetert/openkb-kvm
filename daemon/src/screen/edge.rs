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
    match edge {
        ScreenEdge::Right => (target.x + DEADZONE_PX + 1, cursor_y - target.y),
        ScreenEdge::Left => (target.x + target.width as i32 - DEADZONE_PX - 1, cursor_y - target.y),
        ScreenEdge::Bottom => (cursor_x - target.x, target.y + DEADZONE_PX + 1),
        ScreenEdge::Top => (cursor_x - target.x, target.y + target.height as i32 - DEADZONE_PX - 1),
    }
}
