use std::time::{Duration, Instant};

/// Tracks the state of a peer connection.
pub struct PeerConnection {
    pub machine_id: String,
    pub hostname: String,
    pub address: String,
    pub screen_width: u32,
    pub screen_height: u32,
    pub last_heartbeat: Instant,
    pub has_focus: bool,
}

impl PeerConnection {
    pub fn new(machine_id: String, hostname: String, address: String) -> Self {
        Self {
            machine_id,
            hostname,
            address,
            screen_width: 0,
            screen_height: 0,
            last_heartbeat: Instant::now(),
            has_focus: false,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.last_heartbeat.elapsed() < Duration::from_secs(6)
    }

    pub fn update_heartbeat(&mut self) {
        self.last_heartbeat = Instant::now();
    }
}
