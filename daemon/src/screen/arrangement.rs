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
