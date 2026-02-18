use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Represents the spatial arrangement of screens across machines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenArrangement {
    pub screens: HashMap<String, ScreenPosition>,
    pub lamport_clock: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenPosition {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl ScreenArrangement {
    pub fn new() -> Self {
        Self {
            screens: HashMap::new(),
            lamport_clock: 0,
        }
    }

    pub fn set_screen(&mut self, machine_id: String, x: i32, y: i32, width: u32, height: u32) {
        self.lamport_clock += 1;
        self.screens.insert(
            machine_id.clone(),
            ScreenPosition {
                machine_id,
                x,
                y,
                width,
                height,
            },
        );
    }

    pub fn remove_screen(&mut self, machine_id: &str) {
        self.screens.remove(machine_id);
    }

    /// Merge with a remote arrangement, using last-write-wins with Lamport clock.
    pub fn merge(&mut self, remote: &ScreenArrangement) {
        if remote.lamport_clock > self.lamport_clock {
            self.screens = remote.screens.clone();
            self.lamport_clock = remote.lamport_clock;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_creates_empty_arrangement() {
        let arr = ScreenArrangement::new();
        assert!(arr.screens.is_empty());
        assert_eq!(arr.lamport_clock, 0);
    }

    #[test]
    fn set_screen_adds_and_increments_clock() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080);
        assert_eq!(arr.screens.len(), 1);
        assert_eq!(arr.lamport_clock, 1);

        let s = &arr.screens["m1"];
        assert_eq!(s.x, 0);
        assert_eq!(s.width, 1920);
    }

    #[test]
    fn set_screen_updates_existing() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080);
        arr.set_screen("m1".into(), 100, 200, 2560, 1440);
        assert_eq!(arr.screens.len(), 1);
        assert_eq!(arr.lamport_clock, 2);
        assert_eq!(arr.screens["m1"].x, 100);
    }

    #[test]
    fn remove_screen_removes() {
        let mut arr = ScreenArrangement::new();
        arr.set_screen("m1".into(), 0, 0, 1920, 1080);
        arr.remove_screen("m1");
        assert!(arr.screens.is_empty());
    }

    #[test]
    fn merge_higher_clock_wins() {
        let mut local = ScreenArrangement::new();
        local.set_screen("m1".into(), 0, 0, 1920, 1080);

        let mut remote = ScreenArrangement::new();
        remote.set_screen("m2".into(), 1920, 0, 2560, 1440);
        remote.set_screen("m3".into(), 0, 0, 1920, 1080);

        local.merge(&remote);
        assert_eq!(local.lamport_clock, 2);
        assert!(local.screens.contains_key("m2"));
        assert!(!local.screens.contains_key("m1"));
    }

    #[test]
    fn merge_lower_clock_ignored() {
        let mut local = ScreenArrangement::new();
        local.set_screen("m1".into(), 0, 0, 1920, 1080);
        local.set_screen("m2".into(), 1920, 0, 1920, 1080);

        let mut remote = ScreenArrangement::new();
        remote.set_screen("m3".into(), 0, 0, 1920, 1080);

        local.merge(&remote);
        assert_eq!(local.lamport_clock, 2);
        assert!(local.screens.contains_key("m1"));
        assert!(!local.screens.contains_key("m3"));
    }
}
