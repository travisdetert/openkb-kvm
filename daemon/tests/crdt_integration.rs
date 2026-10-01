use openkb_kvm_daemon::config::{Config, SavedScreen};
use openkb_kvm_daemon::screen::arrangement::{ScreenArrangement, ScreenPosition};

fn pos(id: &str, x: i32, y: i32, w: u32, h: u32, epoch: u64, writer: &str, ts: u64) -> ScreenPosition {
    ScreenPosition {
        machine_id: id.into(),
        x,
        y,
        width: w,
        height: h,
        edit_epoch: epoch,
        writer_id: writer.into(),
        timestamp: ts,
    }
}

/// Re-pin the local screen to (0,0) by translating all screens.
/// This mirrors what the coordinator does in main.rs after merging.
fn repin_local(arr: &mut ScreenArrangement, local_id: &str) {
    if let Some(local) = arr.screens.get(local_id) {
        let dx = -local.x;
        let dy = -local.y;
        if dx != 0 || dy != 0 {
            for screen in arr.screens.values_mut() {
                screen.x += dx;
                screen.y += dy;
            }
        }
    }
}

#[test]
fn test_two_peer_arrangement_converges() {
    // Peer A has local at (0,0) and knows about peer B.
    let mut arr_a = ScreenArrangement::new();
    arr_a.set_screen("A".into(), 0, 0, 1920, 1080, "A");
    arr_a.set_screen("B".into(), 1920, 0, 2560, 1440, "A");

    // Peer B has local at (0,0) and knows about peer A.
    let mut arr_b = ScreenArrangement::new();
    arr_b.set_screen("B".into(), 0, 0, 2560, 1440, "B");
    arr_b.set_screen("A".into(), 2560, 0, 1920, 1080, "B");

    // Exchange: A merges B's view, B merges A's view.
    let b_screens: Vec<_> = arr_b.screens.values().cloned().collect();
    let a_screens: Vec<_> = arr_a.screens.values().cloned().collect();

    arr_a.merge(&b_screens);
    arr_b.merge(&a_screens);

    // After merge, both should agree on each screen's position.
    // The winner for each key is determined by CRDT rules (timestamp/writer_id).
    assert_eq!(arr_a.screens["A"].x, arr_b.screens["A"].x);
    assert_eq!(arr_a.screens["A"].y, arr_b.screens["A"].y);
    assert_eq!(arr_a.screens["B"].x, arr_b.screens["B"].x);
    assert_eq!(arr_a.screens["B"].y, arr_b.screens["B"].y);
}

#[test]
fn test_coordinate_transform_repin_local() {
    let mut arr = ScreenArrangement::new();
    // After merging, local screen might not be at (0,0).
    arr.screens.insert("local".into(), pos("local", 500, 300, 1920, 1080, 0, "X", 100));
    arr.screens.insert("peer".into(), pos("peer", 2420, 300, 2560, 1440, 0, "X", 100));

    repin_local(&mut arr, "local");

    assert_eq!(arr.screens["local"].x, 0);
    assert_eq!(arr.screens["local"].y, 0);
    assert_eq!(arr.screens["peer"].x, 1920);
    assert_eq!(arr.screens["peer"].y, 0);
}

#[test]
fn test_user_edit_beats_auto_position() {
    let mut arr = ScreenArrangement::new();
    // User drags screen to a specific position (epoch > 0).
    arr.set_screen_from_ui("peer".into(), 500, 200, 2560, 1440, "local");

    // Remote sends auto-positioned (epoch = 0) with later timestamp.
    let remote = vec![pos("peer", 9999, 0, 2560, 1440, 0, "remote", u64::MAX)];
    let changed = arr.merge(&remote);

    // User edit (epoch 1) should win over auto-position (epoch 0).
    assert!(!changed);
    assert_eq!(arr.screens["peer"].x, 500);
    assert_eq!(arr.screens["peer"].y, 200);
}

#[test]
fn test_stale_screen_pruning() {
    let mut arr = ScreenArrangement::new();
    arr.set_screen("local".into(), 0, 0, 1920, 1080, "local");
    arr.set_screen("peer-a".into(), 1920, 0, 1920, 1080, "local");

    // Merge introduces a screen for an unknown machine.
    let remote = vec![pos("unknown-peer", 3840, 0, 1920, 1080, 0, "peer-a", 100)];
    arr.merge(&remote);
    assert!(arr.screens.contains_key("unknown-peer"));

    // Prune: remove screens not in the known set.
    let known: std::collections::HashSet<&str> =
        ["local", "peer-a"].iter().copied().collect();
    let to_remove: Vec<String> = arr
        .screens
        .keys()
        .filter(|k| !known.contains(k.as_str()))
        .cloned()
        .collect();
    for id in to_remove {
        arr.remove_screen(&id);
    }

    assert!(!arr.screens.contains_key("unknown-peer"));
    assert_eq!(arr.screens.len(), 2);
}

#[test]
fn test_arrangement_relay_gating() {
    let mut arr = ScreenArrangement::new();
    arr.screens.insert(
        "m1".into(),
        pos("m1", 0, 0, 1920, 1080, 1, "A", 100),
    );

    // Merge with the exact same data.
    let remote = vec![pos("m1", 0, 0, 1920, 1080, 1, "A", 100)];
    let changed = arr.merge(&remote);
    assert!(!changed, "Merging identical data should return false (no relay needed)");

    // Merge with strictly newer data.
    let remote2 = vec![pos("m1", 500, 0, 1920, 1080, 2, "B", 200)];
    let changed2 = arr.merge(&remote2);
    assert!(changed2, "Merging newer data should return true (relay needed)");
}

#[test]
fn test_overlap_detection_on_restore() {
    let mut arr = ScreenArrangement::new();
    arr.set_screen("local".into(), 0, 0, 1920, 1080, "local");

    // Saved position for peer overlaps local screen.
    let cfg = Config {
        machine_id: "local".into(),
        listen_port: 29800,
        ipc_socket_path: "/tmp/test.sock".into(),
        screen_width: 1920,
        screen_height: 1080,
        download_dir: "/tmp/downloads".into(),
        source_model: "macos".into(),
        saved_screens: vec![SavedScreen {
            machine_id: "peer".into(),
            x: 0, // Overlaps with local at (0,0)!
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 1,
            writer_id: "user".into(),
            timestamp: 100,
        }],
        ..Config::default()
    };

    // Add peer to arrangement first so apply_saved_screens can find it.
    arr.set_screen("peer".into(), 1920, 0, 1920, 1080, "local");

    // Apply saved (this will restore the overlapping position).
    cfg.apply_saved_screens(&mut arr);

    // Detect overlap: check if any two screens share the same origin.
    let local = &arr.screens["local"];
    let peer = &arr.screens["peer"];
    let overlaps = peer.x < local.x + local.width as i32
        && peer.x + peer.width as i32 > local.x
        && peer.y < local.y + local.height as i32
        && peer.y + peer.height as i32 > local.y;

    if overlaps {
        // Fallback to auto-position.
        let max_x = arr
            .screens
            .values()
            .filter(|s| s.machine_id != "peer")
            .map(|s| s.x + s.width as i32)
            .max()
            .unwrap_or(0);
        arr.set_screen("peer".into(), max_x, 0, 1920, 1080, "local");
    }

    // After correction, peer should be to the right of local.
    assert!(
        arr.screens["peer"].x >= arr.screens["local"].x + arr.screens["local"].width as i32,
        "Peer should not overlap with local after fallback"
    );
}

#[test]
fn test_three_peer_convergence() {
    // A, B, C each have their own arrangements.
    let mut arr_a = ScreenArrangement::new();
    arr_a.set_screen("A".into(), 0, 0, 1920, 1080, "A");
    arr_a.set_screen_from_ui("B".into(), 1920, 0, 2560, 1440, "A");
    arr_a.set_screen("C".into(), 4480, 0, 1920, 1080, "A");

    let mut arr_b = ScreenArrangement::new();
    arr_b.set_screen("B".into(), 0, 0, 2560, 1440, "B");
    arr_b.set_screen("A".into(), -1920, 0, 1920, 1080, "B");
    arr_b.set_screen("C".into(), 2560, 0, 1920, 1080, "B");

    let mut arr_c = ScreenArrangement::new();
    arr_c.set_screen("C".into(), 0, 0, 1920, 1080, "C");
    arr_c.set_screen("A".into(), -1920, 0, 1920, 1080, "C");
    arr_c.set_screen("B".into(), -4480, 0, 2560, 1440, "C");

    // Round 1: everyone exchanges with everyone.
    let a_screens: Vec<_> = arr_a.screens.values().cloned().collect();
    let b_screens: Vec<_> = arr_b.screens.values().cloned().collect();
    let c_screens: Vec<_> = arr_c.screens.values().cloned().collect();

    arr_a.merge(&b_screens);
    arr_a.merge(&c_screens);
    arr_b.merge(&a_screens);
    arr_b.merge(&c_screens);
    arr_c.merge(&a_screens);
    arr_c.merge(&b_screens);

    // Round 2: exchange again to propagate any transitive updates.
    let a_screens2: Vec<_> = arr_a.screens.values().cloned().collect();
    let b_screens2: Vec<_> = arr_b.screens.values().cloned().collect();
    let c_screens2: Vec<_> = arr_c.screens.values().cloned().collect();

    arr_a.merge(&b_screens2);
    arr_a.merge(&c_screens2);
    arr_b.merge(&a_screens2);
    arr_b.merge(&c_screens2);
    arr_c.merge(&a_screens2);
    arr_c.merge(&b_screens2);

    // All three should converge: same position for every screen.
    for key in ["A", "B", "C"] {
        assert_eq!(
            arr_a.screens[key].x,
            arr_b.screens[key].x,
            "A and B disagree on {}.x",
            key
        );
        assert_eq!(
            arr_b.screens[key].x,
            arr_c.screens[key].x,
            "B and C disagree on {}.x",
            key
        );
        assert_eq!(
            arr_a.screens[key].y,
            arr_b.screens[key].y,
            "A and B disagree on {}.y",
            key
        );
        assert_eq!(
            arr_b.screens[key].y,
            arr_c.screens[key].y,
            "B and C disagree on {}.y",
            key
        );
    }

    // The user edit from A (epoch 1 for B) should have won for B's position.
    assert_eq!(arr_a.screens["B"].edit_epoch, 1);
    assert_eq!(arr_b.screens["B"].edit_epoch, 1);
    assert_eq!(arr_c.screens["B"].edit_epoch, 1);
}
