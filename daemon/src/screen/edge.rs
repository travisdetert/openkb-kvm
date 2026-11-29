use super::arrangement::{ScreenArrangement, ScreenPosition};

const DEADZONE_PX: i32 = 5;

/// How far past a neighbour's extent, along the edge, the cursor may be and still
/// cross into it. Tolerates a screen dragged a little out of line; beyond it, the
/// neighbour is not across this part of the edge at all.
const OVERLAP_TOLERANCE_PX: i32 = 32;

/// Where screens of different sizes meet, part of an edge has nothing across
/// it: a 1440-tall desktop with a 1050-tall laptop beside it, so pushing left below
/// y=1050 went nowhere and the cursor hung against the edge. A push there now
/// slides to the nearest point of a neighbour that really shares the edge —
/// within this gap of it...
const SLIDE_GAP_PX: i32 = 64;

/// ...and sharing at least this much of the edge (or half the neighbour's own
/// length, for a small screen). A screen that only touches a corner is not a
/// neighbour along the edge: crossing there landed in its corner and bounced.
const SLIDE_MIN_SHARED_PX: i32 = 200;

/// The edge of a screen that the cursor hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

    // Every edge the cursor is against — two at a corner. Each is tried in turn
    // and the first that leads somewhere wins: trying only the first (left/right
    // before top/bottom) sent a push into a laptop's top-left corner to its
    // left edge, which leads nowhere, though the desktop was above (2026-10-02).
    let mut edges = Vec::with_capacity(2);
    if cursor_x <= local.x + DEADZONE_PX {
        edges.push(ScreenEdge::Left);
    } else if cursor_x >= local.x + local.width as i32 - DEADZONE_PX {
        edges.push(ScreenEdge::Right);
    }
    if cursor_y <= local.y + DEADZONE_PX {
        edges.push(ScreenEdge::Top);
    } else if cursor_y >= local.y + local.height as i32 - DEADZONE_PX {
        edges.push(ScreenEdge::Bottom);
    }
    edges
        .into_iter()
        .find_map(|edge| hit_through(arrangement, local_machine_id, local, edge, cursor_x, cursor_y))
}

/// The crossing through `edge` at the cursor, if that edge leads anywhere there.
fn hit_through(
    arrangement: &ScreenArrangement,
    local_machine_id: &str,
    local: &ScreenPosition,
    edge: ScreenEdge,
    cursor_x: i32,
    cursor_y: i32,
) -> Option<EdgeHit> {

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

        // The neighbour must actually be across THIS part of the edge. Without this,
        // any screen in the edge's direction counted: a laptop's whole 1050 px
        // left edge led to a second laptop though they shared 48 px, and a crossing there
        // landed in that laptop's corner and ping-ponged straight back.
        let across = match edge {
            ScreenEdge::Left | ScreenEdge::Right => {
                cursor_y >= screen.y - OVERLAP_TOLERANCE_PX
                    && cursor_y < screen.y + screen.height as i32 + OVERLAP_TOLERANCE_PX
            }
            ScreenEdge::Top | ScreenEdge::Bottom => {
                cursor_x >= screen.x - OVERLAP_TOLERANCE_PX
                    && cursor_x < screen.x + screen.width as i32 + OVERLAP_TOLERANCE_PX
            }
        };

        if in_direction && across {
            if best.is_none() || distance < best.unwrap().2 {
                best = Some((id.as_str(), screen, distance));
            }
        }
    }

    // Nothing directly across: slide along the edge to the nearest neighbour
    // that shares it (see SLIDE_GAP_PX).
    if best.is_none() {
        best = slide_target(arrangement, local_machine_id, local, edge, cursor_x, cursor_y);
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

/// The neighbour a push through a dead part of `edge` slides to: in the edge's
/// direction, within `SLIDE_GAP_PX` of it, sharing enough of it, and nearest
/// to the cursor along the edge. Its entry point is then clamped onto it.
fn slide_target<'a>(
    arrangement: &'a ScreenArrangement,
    local_id: &str,
    local: &ScreenPosition,
    edge: ScreenEdge,
    cursor_x: i32,
    cursor_y: i32,
) -> Option<(&'a str, &'a ScreenPosition, i32)> {
    let (lx0, lx1) = (local.x, local.x + local.width as i32);
    let (ly0, ly1) = (local.y, local.y + local.height as i32);
    let mut best: Option<(&str, &ScreenPosition, i32)> = None;
    for (id, s) in &arrangement.screens {
        if id == local_id {
            continue;
        }
        let (sx0, sx1) = (s.x, s.x + s.width as i32);
        let (sy0, sy1) = (s.y, s.y + s.height as i32);
        // Gap across the edge, the span shared along it, and how far along the
        // edge the cursor is from that neighbour.
        let (gap, shared, span, along) = match edge {
            ScreenEdge::Left => (lx0 - sx1, ly1.min(sy1) - ly0.max(sy0), sy1 - sy0, dist_outside(cursor_y, sy0, sy1)),
            ScreenEdge::Right => (sx0 - lx1, ly1.min(sy1) - ly0.max(sy0), sy1 - sy0, dist_outside(cursor_y, sy0, sy1)),
            ScreenEdge::Top => (ly0 - sy1, lx1.min(sx1) - lx0.max(sx0), sx1 - sx0, dist_outside(cursor_x, sx0, sx1)),
            ScreenEdge::Bottom => (sy0 - ly1, lx1.min(sx1) - lx0.max(sx0), sx1 - sx0, dist_outside(cursor_x, sx0, sx1)),
        };
        if gap.abs() > SLIDE_GAP_PX || shared < SLIDE_MIN_SHARED_PX.min(span / 2) {
            continue;
        }
        if best.is_none_or(|(_, _, d)| along < d) {
            best = Some((id.as_str(), s, along));
        }
    }
    best
}

/// How far `v` lies outside `[lo, hi)`; 0 inside.
fn dist_outside(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo { lo - v } else if v >= hi { v - hi + 1 } else { 0 }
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

/// Where a controller's virtual cursor goes when it leaves the screen it is driving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteExit {
    /// Onto another screen — the controller's own or another peer's — at that
    /// screen's local coordinates.
    Enter { machine_id: String, x: i32, y: i32 },
    /// Nothing lies beyond that edge: the cursor stops against it, at these
    /// driven-screen coordinates.
    Wall { x: i32, y: i32 },
}

/// Resolve a virtual cursor at `(rx, ry)` — in the driven screen's local
/// coordinates — that has left that screen.
///
/// The machine that owns the physical mouse decides every crossing. This asks the
/// same question an edge hit on the driven screen would (`detect_edge_hit`, fuzzy
/// adjacency and all), so leaving a remote screen means exactly what hitting a local
/// edge means — including onto a third machine. Before this, any exit returned
/// control home whichever edge it left through, and hops to a third machine were
/// attempted by the driven machine's own edge poll, racing the controller.
pub fn resolve_remote_exit(
    arrangement: &ScreenArrangement,
    driven_id: &str,
    rx: i32,
    ry: i32,
) -> Option<RemoteExit> {
    let ts = arrangement.screens.get(driven_id)?;
    let (w, h) = (ts.width as i32, ts.height as i32);
    let out_x = rx < 0 || rx >= w;
    let out_y = ry < 0 || ry >= h;
    if !out_x && !out_y {
        return None;
    }
    // Put the probe ON the edge it left through, and keep the other axis clear of
    // the deadzone so a bottom exit near a corner is not read as a left one.
    let inner = |v: i32, len: i32| v.clamp(DEADZONE_PX + 1, (len - DEADZONE_PX - 2).max(DEADZONE_PX + 1));
    let px = if out_x { rx.clamp(0, w - 1) } else { inner(rx, w) };
    let py = if out_y { ry.clamp(0, h - 1) } else { inner(ry, h) };
    Some(match detect_edge_hit(arrangement, driven_id, ts.x + px, ts.y + py) {
        Some(hit) => RemoteExit::Enter { machine_id: hit.target_machine_id, x: hit.entry_x, y: hit.entry_y },
        None => RemoteExit::Wall { x: rx.clamp(0, w - 1), y: ry.clamp(0, h - 1) },
    })
}

/// Which of this machine's edges lead to another machine anywhere along them:
/// `[left, right, top, bottom]`. Probed every 16 px along each edge with the
/// same rule a crossing uses. On Wayland only these get pointer barriers — a
/// barrier on an edge that leads nowhere can only capture the pointer, and a
/// push into a dead corner re-captured it every 400 ms (ADR 0031).
pub fn active_edges(arrangement: &ScreenArrangement, local_id: &str) -> [bool; 4] {
    let Some(local) = arrangement.screens.get(local_id) else { return [false; 4] };
    let (x0, y0) = (local.x, local.y);
    let (w, h) = (local.width as i32, local.height as i32);
    let probe = |edge: ScreenEdge, x: i32, y: i32| {
        hit_through(arrangement, local_id, local, edge, x, y).is_some()
    };
    let along = |len: i32| (DEADZONE_PX + 1..len - DEADZONE_PX - 1).step_by(16);
    [
        along(h).clone().any(|y| probe(ScreenEdge::Left, x0, y0 + y)),
        along(h).clone().any(|y| probe(ScreenEdge::Right, x0 + w - 1, y0 + y)),
        along(w).clone().any(|x| probe(ScreenEdge::Top, x0 + x, y0)),
        along(w).any(|x| probe(ScreenEdge::Bottom, x0 + x, y0 + h - 1)),
    ]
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

        // Just past the target's bottom, inside the overlap slack: enters, clamped.
        let hit = detect_edge_hit(&arr, "left", 1916, 560).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Right);
        assert!(hit.entry_y <= 540 - DEADZONE_PX - 1);
        assert!(hit.entry_y >= DEADZONE_PX + 1);

        // Well below it, nothing is across — but the neighbour shares the edge,
        // so the push slides onto its nearest point (ADR 0029, superseding the
        // stop of ADR 0010).
        let slid = detect_edge_hit(&arr, "left", 1916, 1000).unwrap();
        assert_eq!(slid.target_machine_id, "right");
        assert_eq!(slid.entry_y, 540 - DEADZONE_PX - 1);
    }

    #[test]
    fn entry_point_clamps_x_to_target_bounds() {
        // Bottom screen is narrower (960px vs 1920px)
        let mut arr = ScreenArrangement::new();
        arr.set_screen("top".into(), 0, 0, 1920, 1080, "top");
        arr.set_screen("bottom".into(), 0, 1080, 960, 1080, "top");

        // Just past the target's right side, inside the overlap slack: enters, clamped.
        let hit = detect_edge_hit(&arr, "top", 980, 1076).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Bottom);
        assert!(hit.entry_x <= 960 - DEADZONE_PX - 1);
        assert!(hit.entry_x >= DEADZONE_PX + 1);

        // Well past it: slides onto the bottom screen's nearest point (ADR 0029).
        let slid = detect_edge_hit(&arr, "top", 1800, 1076).unwrap();
        assert_eq!(slid.target_machine_id, "bottom");
        assert_eq!(slid.entry_x, 960 - DEADZONE_PX - 1);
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

    // --- resolve_remote_exit: the controller decides every crossing ---

    /// A laptop below the desktop, a Linux laptop left of it.
    fn stacked() -> ScreenArrangement {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("desktop".into(), 0, 0, 2048, 1152, "desktop");
        arr.set_screen("linux".into(), -1920, 0, 1920, 1200, "desktop");
        arr.set_screen("laptop".into(), 0, 1152, 1680, 1050, "desktop");
        arr
    }

    #[test]
    fn remote_exit_inside_is_none() {
        assert_eq!(resolve_remote_exit(&stacked(), "desktop", 100, 100), None);
    }

    #[test]
    fn remote_exit_back_to_the_controller() {
        // Driving the desktop from the laptop: leaving the desktop's bottom lands on the laptop's top.
        match resolve_remote_exit(&stacked(), "desktop", 700, 1160) {
            Some(RemoteExit::Enter { machine_id, x, y }) => {
                assert_eq!(machine_id, "laptop");
                assert_eq!(x, 700);
                assert!(y <= DEADZONE_PX + 1);
            }
            other => panic!("expected Enter laptop, got {:?}", other),
        }
    }

    #[test]
    fn remote_exit_hops_to_a_third_machine() {
        // Driving the desktop from the laptop: leaving its left edge goes to the Linux laptop,
        // not back to the laptop.
        match resolve_remote_exit(&stacked(), "desktop", -3, 400) {
            Some(RemoteExit::Enter { machine_id, x, y }) => {
                assert_eq!(machine_id, "linux");
                assert_eq!(y, 400);
                assert!(x >= 1920 - DEADZONE_PX - 1);
            }
            other => panic!("expected Enter linux, got {:?}", other),
        }
    }

    #[test]
    fn remote_exit_with_nothing_beyond_is_a_wall() {
        // The desktop's top has no neighbour: the cursor stops there instead of teleporting home.
        assert_eq!(
            resolve_remote_exit(&stacked(), "desktop", 900, -40),
            Some(RemoteExit::Wall { x: 900, y: 0 })
        );
    }

    #[test]
    fn remote_exit_near_a_corner_uses_the_edge_it_left() {
        // Leaving the desktop's bottom 2 px from its left edge must still go down to the laptop,
        // not left to the Linux laptop.
        match resolve_remote_exit(&stacked(), "desktop", 2, 1170) {
            Some(RemoteExit::Enter { machine_id, .. }) => assert_eq!(machine_id, "laptop"),
            other => panic!("expected Enter laptop, got {:?}", other),
        }
    }

    #[test]
    fn a_neighbour_counts_only_where_it_is_across_the_edge() {
        // The laptop overlaps the Linux laptop by 48 px along its left edge.
        let arr = stacked();
        // In the shared strip (the laptop's top), leaving left goes to linux...
        assert!(matches!(
            resolve_remote_exit(&arr, "laptop", -3, 20),
            Some(RemoteExit::Enter { ref machine_id, .. }) if machine_id == "linux"
        ));
        // ...but halfway down, linux is not across that edge: a wall.
        assert!(matches!(resolve_remote_exit(&arr, "laptop", -3, 500), Some(RemoteExit::Wall { .. })));
    }

    /// A desktop with two monitors, a laptop left, a Linux laptop below-right (2026-10-02).
    fn desk() -> ScreenArrangement {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("desktop".into(), 0, 0, 4480, 1440, "desktop");
        arr.set_screen("laptop".into(), -1680, 0, 1680, 1050, "desktop");
        arr.set_screen("linux".into(), 1600, 1440, 1440, 900, "desktop");
        arr
    }

    #[test]
    fn pushing_through_the_dead_part_of_an_edge_slides_onto_the_neighbour() {
        // Below the laptop's 1050 px, the desktop's left edge used to lead nowhere.
        let hit = detect_edge_hit(&desk(), "desktop", 2, 1300).unwrap();
        assert_eq!(hit.edge, ScreenEdge::Left);
        assert_eq!(hit.target_machine_id, "laptop");
        // Entered at the laptop's bottom, the nearest point of it.
        assert_eq!(hit.entry_y, 1050 - DEADZONE_PX - 1);
        // Where it is directly across, nothing changes.
        assert_eq!(detect_edge_hit(&desk(), "desktop", 2, 500).unwrap().entry_y, 500);
    }

    #[test]
    fn the_bottom_edge_slides_onto_the_linux_laptop_from_either_side() {
        let hit = detect_edge_hit(&desk(), "desktop", 300, 1438).unwrap();
        assert_eq!((hit.target_machine_id.as_str(), hit.entry_x), ("linux", DEADZONE_PX + 1));
    }

    #[test]
    fn a_screen_touching_only_a_corner_is_not_slid_to() {
        // 48 px of shared edge, as two laptops once had.
        let mut arr = ScreenArrangement::new();
        arr.set_screen("a".into(), 0, 0, 1680, 1050, "a");
        arr.set_screen("b".into(), -1440, 1002, 1440, 900, "a");
        assert!(detect_edge_hit(&arr, "a", 2, 300).is_none());
    }

    #[test]
    fn a_screen_well_beyond_the_edge_is_not_slid_to() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("a".into(), 0, 0, 1920, 1080, "a");
        arr.set_screen("b".into(), -1920 - 400, 0, 1920, 500, "a"); // 400 px gap
        assert!(detect_edge_hit(&arr, "a", 2, 900).is_none());
    }

    #[test]
    fn leaving_the_driven_screen_through_a_dead_part_also_slides() {
        // Driving the Linux laptop: its top edge right of the desktop's main display is
        // still under the desktop's screen, but its far left part has nothing above.
        let arr = desk();
        match resolve_remote_exit(&arr, "linux", 1000, -1) {
            Some(RemoteExit::Enter { machine_id, .. }) => assert_eq!(machine_id, "desktop"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_corner_crosses_through_whichever_edge_leads_somewhere() {
        // The Linux laptop's top-left corner: nothing to the left, the desktop above.
        let mut arr = ScreenArrangement::new();
        arr.set_screen("linux".into(), 0, 0, 1440, 900, "linux");
        arr.set_screen("desktop".into(), -1600, -1440, 4480, 1440, "linux");
        let hit = detect_edge_hit(&arr, "linux", 1, 1).unwrap();
        assert_eq!((hit.edge, hit.target_machine_id.as_str()), (ScreenEdge::Top, "desktop"));
    }

    #[test]
    fn active_edges_are_the_ones_that_lead_somewhere() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("linux".into(), 0, 0, 1440, 900, "linux");
        arr.set_screen("desktop".into(), -1600, -1440, 4480, 1440, "linux");
        // [left, right, top, bottom]
        assert_eq!(active_edges(&arr, "linux"), [false, false, true, false]);
        let mut desk = ScreenArrangement::new();
        desk.set_screen("desktop".into(), 0, 0, 4480, 1440, "desktop");
        desk.set_screen("laptop".into(), -1680, 0, 1680, 1050, "desktop");
        desk.set_screen("linux".into(), 1600, 1440, 1440, 900, "desktop");
        assert_eq!(active_edges(&desk, "desktop"), [true, false, false, true]);
    }
}

