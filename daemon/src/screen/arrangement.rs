use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Represents the spatial arrangement of screens across machines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenArrangement {
    pub screens: HashMap<String, ScreenPosition>,
    /// Counter for UI edits only; auto-positioning does not bump this.
    pub edit_epoch_counter: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenPosition {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 0 = auto-positioned, >0 = user-edited (higher wins in merge).
    pub edit_epoch: u64,
    /// Machine ID of the writer who set this position.
    pub writer_id: String,
    /// Wall-clock millis, tie-breaker within same epoch.
    pub timestamp: u64,
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl ScreenArrangement {
    pub fn new() -> Self {
        Self {
            screens: HashMap::new(),
            edit_epoch_counter: 0,
        }
    }

    /// Auto-positioning: epoch=0, does not bump edit_epoch_counter.
    pub fn set_screen(
        &mut self,
        machine_id: String,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        local_machine_id: &str,
    ) {
        self.screens.insert(
            machine_id.clone(),
            ScreenPosition {
                machine_id,
                x,
                y,
                width,
                height,
                edit_epoch: 0,
                writer_id: local_machine_id.to_string(),
                timestamp: now_millis(),
            },
        );
    }

    /// User edit from UI: bumps edit_epoch_counter, sets epoch > 0.
    pub fn set_screen_from_ui(
        &mut self,
        machine_id: String,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        local_machine_id: &str,
    ) {
        self.edit_epoch_counter += 1;
        self.screens.insert(
            machine_id.clone(),
            ScreenPosition {
                machine_id,
                x,
                y,
                width,
                height,
                edit_epoch: self.edit_epoch_counter,
                writer_id: local_machine_id.to_string(),
                timestamp: now_millis(),
            },
        );
    }

    /// Batch UI edit: bumps epoch ONCE and applies the same epoch to all
    /// screens. This ensures the entire arrangement is treated as a single
    /// atomic edit in the CRDT, so it wins or loses as a unit.
    pub fn set_screens_from_ui(
        &mut self,
        screens: &[(String, i32, i32, u32, u32)],
        local_machine_id: &str,
    ) {
        self.edit_epoch_counter += 1;
        let epoch = self.edit_epoch_counter;
        let ts = now_millis();
        for (machine_id, x, y, width, height) in screens {
            self.screens.insert(
                machine_id.clone(),
                ScreenPosition {
                    machine_id: machine_id.clone(),
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                    edit_epoch: epoch,
                    writer_id: local_machine_id.to_string(),
                    timestamp: ts,
                },
            );
        }
    }

    /// Restore from saved config, preserving CRDT metadata.
    pub fn set_screen_from_saved(&mut self, pos: ScreenPosition) {
        if pos.edit_epoch > self.edit_epoch_counter {
            self.edit_epoch_counter = pos.edit_epoch;
        }
        self.screens.insert(pos.machine_id.clone(), pos);
    }

    pub fn remove_screen(&mut self, machine_id: &str) {
        self.screens.remove(machine_id);
    }

    /// Per-screen LWW merge. For each remote screen, accept if it wins.
    /// Returns true if any local screen was updated.
    pub fn merge(&mut self, remote_screens: &[ScreenPosition]) -> bool {
        let mut changed = false;
        for remote in remote_screens {
            let dominated = match self.screens.get(&remote.machine_id) {
                Some(local) => remote_wins(local, remote),
                None => true, // new screen we don't have
            };
            if dominated {
                self.screens
                    .insert(remote.machine_id.clone(), remote.clone());
                changed = true;
            }
            if remote.edit_epoch > self.edit_epoch_counter {
                self.edit_epoch_counter = remote.edit_epoch;
            }
        }
        changed
    }
}

/// Returns true if `remote` should overwrite `local`.
fn remote_wins(local: &ScreenPosition, remote: &ScreenPosition) -> bool {
    if remote.edit_epoch != local.edit_epoch {
        return remote.edit_epoch > local.edit_epoch;
    }
    if remote.timestamp != local.timestamp {
        return remote.timestamp > local.timestamp;
    }
    remote.writer_id > local.writer_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_creates_empty_arrangement() {
        let arr = ScreenArrangement::new();
        assert!(arr.screens.is_empty());
        assert_eq!(arr.edit_epoch_counter, 0);
    }

    #[test]
    fn set_screen_adds_with_epoch_zero() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");
        assert_eq!(arr.screens.len(), 1);
        assert_eq!(arr.edit_epoch_counter, 0); // auto-position doesn't bump

        let s = &arr.screens["m1"];
        assert_eq!(s.x, 0);
        assert_eq!(s.width, 1920);
        assert_eq!(s.edit_epoch, 0);
    }

    #[test]
    fn set_screen_from_ui_bumps_epoch() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen_from_ui("m1".into(), 0, 0, 1920, 1080, "local");
        assert_eq!(arr.edit_epoch_counter, 1);
        assert_eq!(arr.screens["m1"].edit_epoch, 1);

        arr.set_screen_from_ui("m1".into(), 100, 200, 2560, 1440, "local");
        assert_eq!(arr.edit_epoch_counter, 2);
        assert_eq!(arr.screens["m1"].edit_epoch, 2);
        assert_eq!(arr.screens["m1"].x, 100);
    }

    #[test]
    fn set_screen_updates_existing() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");
        arr.set_screen("m1".into(), 100, 200, 2560, 1440, "local");
        assert_eq!(arr.screens.len(), 1);
        assert_eq!(arr.screens["m1"].x, 100);
    }

    #[test]
    fn remove_screen_removes() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");
        arr.remove_screen("m1");
        assert!(arr.screens.is_empty());
    }

    #[test]
    fn merge_higher_epoch_wins() {
        let mut local = ScreenArrangement::new();
        local.set_screen("m1".into(), 0, 0, 1920, 1080, "A");

        // Remote has a user-edited position for m1 (epoch 1 > 0).
        let remote = vec![ScreenPosition {
            machine_id: "m1".into(),
            x: 500,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 1,
            writer_id: "B".into(),
            timestamp: 100,
        }];

        let changed = local.merge(&remote);
        assert!(changed);
        assert_eq!(local.screens["m1"].x, 500);
        assert_eq!(local.screens["m1"].edit_epoch, 1);
    }

    #[test]
    fn merge_lower_epoch_ignored() {
        let mut local = ScreenArrangement::new();
        local.set_screen_from_ui("m1".into(), 0, 0, 1920, 1080, "A");

        // Remote has auto-positioned (epoch 0), local has epoch 1.
        let remote = vec![ScreenPosition {
            machine_id: "m1".into(),
            x: 999,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 0,
            writer_id: "B".into(),
            timestamp: now_millis() + 10000,
        }];

        let changed = local.merge(&remote);
        assert!(!changed);
        assert_eq!(local.screens["m1"].x, 0);
    }

    #[test]
    fn merge_same_epoch_higher_timestamp_wins() {
        let mut local = ScreenArrangement::new();
        local.screens.insert(
            "m1".into(),
            ScreenPosition {
                machine_id: "m1".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                edit_epoch: 1,
                writer_id: "A".into(),
                timestamp: 100,
            },
        );

        let remote = vec![ScreenPosition {
            machine_id: "m1".into(),
            x: 500,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 1,
            writer_id: "A".into(),
            timestamp: 200,
        }];

        let changed = local.merge(&remote);
        assert!(changed);
        assert_eq!(local.screens["m1"].x, 500);
    }

    #[test]
    fn merge_same_epoch_same_timestamp_writer_id_breaks_tie() {
        let mut local = ScreenArrangement::new();
        local.screens.insert(
            "m1".into(),
            ScreenPosition {
                machine_id: "m1".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                edit_epoch: 1,
                writer_id: "A".into(),
                timestamp: 100,
            },
        );

        let remote = vec![ScreenPosition {
            machine_id: "m1".into(),
            x: 500,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 1,
            writer_id: "B".into(),
            timestamp: 100,
        }];

        let changed = local.merge(&remote);
        assert!(changed);
        assert_eq!(local.screens["m1"].x, 500);
        assert_eq!(local.screens["m1"].writer_id, "B");
    }

    #[test]
    fn merge_preserves_unmentioned_local_screens() {
        let mut local = ScreenArrangement::new();
        local.set_screen("m1".into(), 0, 0, 1920, 1080, "A");
        local.set_screen("m2".into(), 1920, 0, 1920, 1080, "A");

        // Remote only updates m2.
        let remote = vec![ScreenPosition {
            machine_id: "m2".into(),
            x: 2000,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 1,
            writer_id: "B".into(),
            timestamp: now_millis(),
        }];

        local.merge(&remote);
        // m1 should still be there unchanged.
        assert!(local.screens.contains_key("m1"));
        assert_eq!(local.screens["m1"].x, 0);
        // m2 was updated.
        assert_eq!(local.screens["m2"].x, 2000);
    }

    #[test]
    fn merge_adds_new_screens() {
        let mut local = ScreenArrangement::new();
        local.set_screen("m1".into(), 0, 0, 1920, 1080, "A");

        let remote = vec![ScreenPosition {
            machine_id: "m3".into(),
            x: 3840,
            y: 0,
            width: 2560,
            height: 1440,
            edit_epoch: 0,
            writer_id: "B".into(),
            timestamp: 100,
        }];

        let changed = local.merge(&remote);
        assert!(changed);
        assert!(local.screens.contains_key("m3"));
    }

    #[test]
    fn merge_tracks_max_epoch() {
        let mut local = ScreenArrangement::new();
        assert_eq!(local.edit_epoch_counter, 0);

        let remote = vec![ScreenPosition {
            machine_id: "m1".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 5,
            writer_id: "B".into(),
            timestamp: 100,
        }];

        local.merge(&remote);
        assert_eq!(local.edit_epoch_counter, 5);
    }
}
