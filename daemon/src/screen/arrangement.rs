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
        let (width, height) = self.known_size(&machine_id, width, height);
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
            let (width, height) = self.known_size(machine_id, *width, *height);
            self.screens.insert(
                machine_id.clone(),
                ScreenPosition {
                    machine_id: machine_id.clone(),
                    x: *x,
                    y: *y,
                    width,
                    height,
                    edit_epoch: epoch,
                    writer_id: local_machine_id.to_string(),
                    timestamp: ts,
                },
            );
        }
    }

    /// The size to store for a screen being moved by a UI edit.
    ///
    /// The UI moves screens; it does not measure them. A size already known here
    /// came from the owning machine (its own measurement or its Hello), so it wins
    /// over whatever the UI sends — which, for a peer whose status hadn't arrived
    /// yet, was a 1920x1080 placeholder that then replaced a real 1680x1050.
    /// The UI's size is used only for a screen this arrangement has never held.
    fn known_size(&self, machine_id: &str, width: u32, height: u32) -> (u32, u32) {
        self.screens
            .get(machine_id)
            .map(|s| (s.width, s.height))
            .unwrap_or((width, height))
    }

    /// Translate every screen so this machine's screen sits at (0, 0).
    ///
    /// Cursor positions are relative to the local screen's top-left, so the
    /// arrangement must be too. A merge or a UI edit can move the local screen
    /// (dragging a connected group in the UI moves all of it); this puts it back
    /// while keeping every screen's position relative to the others.
    pub fn pin_local(&mut self, local_machine_id: &str) {
        if let Some((dx, dy)) = self.screens.get(local_machine_id).map(|l| (l.x, l.y)) {
            if (dx, dy) != (0, 0) {
                for screen in self.screens.values_mut() {
                    screen.x -= dx;
                    screen.y -= dy;
                }
            }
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
    ///
    /// Only the *placement* is merged. A screen's size is a measurement made by
    /// the machine that owns it — this daemon for its own screen, a peer's
    /// Hello for the peer's — so a copy relayed by someone else never
    /// overrides a size we already know. Letting it did: a size saved during a
    /// run that measured wrong (1920x1080 on a 1920x1200 panel) outranked the
    /// fresh measurement on every restart, because the stale copy carried a
    /// newer timestamp.
    pub fn merge(&mut self, remote_screens: &[ScreenPosition]) -> bool {
        let mut changed = false;
        for remote in remote_screens {
            let merged = match self.screens.get(&remote.machine_id) {
                Some(local) if remote_wins(local, remote) => Some(ScreenPosition {
                    width: local.width,
                    height: local.height,
                    ..remote.clone()
                }),
                Some(_) => None,
                None => Some(remote.clone()), // new screen we don't have
            };
            if let Some(pos) = merged {
                self.screens.insert(remote.machine_id.clone(), pos);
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

    // --- set_screens_from_ui tests ---

    #[test]
    fn set_screens_from_ui_atomic_epoch() {
        let mut arr = ScreenArrangement::new();
        arr.set_screens_from_ui(
            &[
                ("m1".into(), 0, 0, 1920, 1080),
                ("m2".into(), 1920, 0, 2560, 1440),
            ],
            "local",
        );
        assert_eq!(arr.edit_epoch_counter, 1);
        // Both screens share the same epoch and timestamp
        let s1 = &arr.screens["m1"];
        let s2 = &arr.screens["m2"];
        assert_eq!(s1.edit_epoch, 1);
        assert_eq!(s2.edit_epoch, 1);
        assert_eq!(s1.timestamp, s2.timestamp);
        assert_eq!(s1.writer_id, "local");
    }

    #[test]
    fn set_screens_from_ui_empty_list() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");
        arr.set_screens_from_ui(&[], "local");
        // Epoch still bumps even with empty list
        assert_eq!(arr.edit_epoch_counter, 1);
        // Existing screen unchanged
        assert!(arr.screens.contains_key("m1"));
    }

    #[test]
    fn set_screens_from_ui_overwrites_existing() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");
        arr.set_screens_from_ui(&[("m1".into(), 500, 300, 2560, 1440)], "local");
        assert_eq!(arr.screens["m1"].x, 500);
        assert_eq!(arr.screens["m1"].y, 300);
        assert_eq!(arr.screens["m1"].edit_epoch, 1);
    }

    // --- set_screen_from_saved tests ---

    #[test]
    fn set_screen_from_saved_preserves_metadata() {
        let mut arr = ScreenArrangement::new();
        let pos = ScreenPosition {
            machine_id: "peer".into(),
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            edit_epoch: 7,
            writer_id: "editor".into(),
            timestamp: 99999,
        };
        arr.set_screen_from_saved(pos);
        let s = &arr.screens["peer"];
        assert_eq!(s.edit_epoch, 7);
        assert_eq!(s.writer_id, "editor");
        assert_eq!(s.timestamp, 99999);
    }

    #[test]
    fn set_screen_from_saved_advances_counter() {
        let mut arr = ScreenArrangement::new();
        assert_eq!(arr.edit_epoch_counter, 0);
        arr.set_screen_from_saved(ScreenPosition {
            machine_id: "peer".into(),
            x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 42, writer_id: "w".into(), timestamp: 0,
        });
        assert_eq!(arr.edit_epoch_counter, 42);
    }

    #[test]
    fn set_screen_from_saved_does_not_lower_counter() {
        let mut arr = ScreenArrangement::new();
        arr.edit_epoch_counter = 10;
        arr.set_screen_from_saved(ScreenPosition {
            machine_id: "peer".into(),
            x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 3, writer_id: "w".into(), timestamp: 0,
        });
        assert_eq!(arr.edit_epoch_counter, 10);
    }

    // --- remote_wins dedicated tests ---

    #[test]
    fn remote_wins_higher_epoch() {
        let local = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "A".into(), timestamp: 999,
        };
        let remote = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 2, writer_id: "A".into(), timestamp: 1,
        };
        assert!(remote_wins(&local, &remote));
    }

    #[test]
    fn remote_wins_lower_epoch_loses() {
        let local = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 5, writer_id: "A".into(), timestamp: 1,
        };
        let remote = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 3, writer_id: "Z".into(), timestamp: 999,
        };
        assert!(!remote_wins(&local, &remote));
    }

    #[test]
    fn remote_wins_same_epoch_higher_timestamp() {
        let local = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "Z".into(), timestamp: 100,
        };
        let remote = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "A".into(), timestamp: 200,
        };
        assert!(remote_wins(&local, &remote));
    }

    #[test]
    fn remote_wins_same_epoch_lower_timestamp_loses() {
        let local = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "A".into(), timestamp: 200,
        };
        let remote = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "Z".into(), timestamp: 100,
        };
        assert!(!remote_wins(&local, &remote));
    }

    #[test]
    fn remote_wins_tie_higher_writer_id() {
        let local = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "aaa".into(), timestamp: 100,
        };
        let remote = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "zzz".into(), timestamp: 100,
        };
        assert!(remote_wins(&local, &remote));
    }

    #[test]
    fn remote_wins_tie_lower_writer_id_loses() {
        let local = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "zzz".into(), timestamp: 100,
        };
        let remote = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "aaa".into(), timestamp: 100,
        };
        assert!(!remote_wins(&local, &remote));
    }

    #[test]
    fn remote_wins_identical_is_false() {
        let pos = ScreenPosition {
            machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "same".into(), timestamp: 100,
        };
        // Same writer_id: "same" > "same" is false
        assert!(!remote_wins(&pos, &pos));
    }

    // --- merge edge cases ---

    #[test]
    fn dragging_the_whole_group_keeps_local_pinned_and_layout_intact() {
        let mut arr = ScreenArrangement::new();
        // The UI moved the whole connected row by (+11148, +34571).
        arr.set_screens_from_ui(&[
            ("left".into(), 9228, 34571, 1920, 1200),
            ("middle".into(), 11148, 34571, 2048, 1152),
            ("right".into(), 13196, 34571, 1680, 1050),
        ], "middle");
        arr.pin_local("middle");
        let at = |id: &str| (arr.screens[id].x, arr.screens[id].y);
        assert_eq!(at("middle"), (0, 0));
        assert_eq!(at("left"), (-1920, 0));
        assert_eq!(at("right"), (2048, 0));
    }

    #[test]
    fn ui_edit_moves_a_screen_but_keeps_its_measured_size() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("laptop".into(), 2048, 0, 1680, 1050, "desktop");
        arr.set_screens_from_ui(&[("laptop".into(), 0, 1152, 1920, 1080)], "desktop");
        let laptop = &arr.screens["laptop"];
        assert_eq!((laptop.x, laptop.y), (0, 1152), "the UI's placement is taken");
        assert_eq!((laptop.width, laptop.height), (1680, 1050), "the UI's placeholder size is not");
    }

    #[test]
    fn merge_takes_winning_position_but_keeps_measured_size() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen_from_saved(ScreenPosition {
            machine_id: "peer".into(), x: 0, y: 0, width: 1920, height: 1200,
            edit_epoch: 5, writer_id: "peer".into(), timestamp: 100,
        });
        // A peer relays a newer placement carrying a stale size.
        let changed = arr.merge(&[ScreenPosition {
            machine_id: "peer".into(), x: -1920, y: 40, width: 1920, height: 1080,
            edit_epoch: 5, writer_id: "desktop".into(), timestamp: 200,
        }]);
        assert!(changed);
        let peer = &arr.screens["peer"];
        assert_eq!((peer.x, peer.y), (-1920, 40), "placement merges");
        assert_eq!((peer.width, peer.height), (1920, 1200), "size is not overridden");
    }

    #[test]
    fn merge_takes_size_for_a_screen_we_have_never_seen() {
        let mut arr = ScreenArrangement::new();
        arr.merge(&[ScreenPosition {
            machine_id: "new".into(), x: 10, y: 0, width: 2560, height: 1440,
            edit_epoch: 1, writer_id: "w".into(), timestamp: 1,
        }]);
        assert_eq!((arr.screens["new"].width, arr.screens["new"].height), (2560, 1440));
    }

    #[test]
    fn merge_empty_remote_no_change() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");
        let changed = arr.merge(&[]);
        assert!(!changed);
        assert_eq!(arr.screens.len(), 1);
    }

    #[test]
    fn merge_is_idempotent() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080, "local");

        let remote = vec![ScreenPosition {
            machine_id: "m1".into(), x: 500, y: 0, width: 1920, height: 1080,
            edit_epoch: 1, writer_id: "B".into(), timestamp: 100,
        }];

        let changed1 = arr.merge(&remote);
        assert!(changed1);
        let changed2 = arr.merge(&remote);
        assert!(!changed2); // second merge changes nothing
    }

    #[test]
    fn merge_multiple_remote_screens() {
        let mut arr = ScreenArrangement::new();
        let remote = vec![
            ScreenPosition {
                machine_id: "m1".into(), x: 0, y: 0, width: 1920, height: 1080,
                edit_epoch: 1, writer_id: "B".into(), timestamp: 100,
            },
            ScreenPosition {
                machine_id: "m2".into(), x: 1920, y: 0, width: 2560, height: 1440,
                edit_epoch: 2, writer_id: "B".into(), timestamp: 100,
            },
        ];
        let changed = arr.merge(&remote);
        assert!(changed);
        assert_eq!(arr.screens.len(), 2);
        assert_eq!(arr.edit_epoch_counter, 2);
    }
}
