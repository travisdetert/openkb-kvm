use serde::{Deserialize, Serialize};

/// Messages sent from the UI to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum UiRequest {
    /// Request current daemon status.
    GetStatus,
    /// Update screen arrangement.
    UpdateArrangement { screens: Vec<ScreenRect> },
    /// Connect to a specific peer.
    ConnectPeer { address: String },
    /// Disconnect from a peer.
    DisconnectPeer { machine_id: String },
    /// Accept a TOFU peer fingerprint.
    AcceptPeer { machine_id: String, fingerprint: String },
    /// Reject a TOFU peer fingerprint.
    RejectPeer { machine_id: String },
    /// Forget a paired device: remove its trust and drop it now. If it
    /// connects again it has to be accepted again (plan M7).
    ForgetPeer { machine_id: String },
    /// Start file transfer to a peer.
    SendFile { peer_id: String, path: String },
    /// Get discovered devices.
    GetDevices,
    /// Request diagnostics and health info.
    GetDiagnostics,
    /// Ping to check daemon is alive.
    Ping,
    /// [Test only] Simulate a peer appearing on the network. Debug builds
    /// only: a release daemon does not even parse it (ADR 0025).
    #[cfg(debug_assertions)]
    SimulatePeer {
        hostname: String,
        address: String,
        screen_width: u32,
        screen_height: u32,
    },
    /// [Test only] Simulate a peer disconnecting. Debug builds only.
    #[cfg(debug_assertions)]
    SimulatePeerDisconnect { machine_id: String },
    /// Broadcast restart to all peers and re-exec self.
    BroadcastRestart,
    /// Broadcast "show debug panel" to all peers.
    BroadcastShowDebugPanel,
    /// Report the normalization settings and measurements (ADR 0023).
    GetNormalization,
    /// Pointer speed for one peer, 0.5–2.0.
    SetPointerSpeed { machine_id: String, speed: f64 },
    SetNormalization { match_physical_size: bool, match_cursor_size: bool },
    /// Report input-capture access (answered with `CaptureAccess`).
    GetCaptureAccess,
    /// Ask the user for input-capture access again, after a dismissal.
    RequestCaptureAccess,
}

/// Which flash the UI should draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlashKind {
    /// Focus arrived here: one soft pulse.
    Arrive,
    /// "Where is my cursor?": two strong pulses.
    Locate,
}

/// Messages sent from the daemon to the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum DaemonEvent {
    /// Daemon status response.
    Status(DaemonStatus),
    /// A new peer was discovered via mDNS.
    PeerDiscovered(PeerInfo),
    /// A peer disappeared from mDNS.
    PeerLost { machine_id: String },
    /// A peer connected.
    PeerConnected(PeerInfo),
    /// A peer disconnected.
    PeerDisconnected { machine_id: String },
    /// TOFU: new peer needs fingerprint confirmation.
    PeerAuthRequest {
        machine_id: String,
        hostname: String,
        fingerprint: String,
        /// Six digits both machines show while pairing (plan H3).
        #[serde(default)]
        pairing_code: String,
        /// A machine we trusted presented a different key.
        #[serde(default)]
        key_changed: bool,
    },
    /// File transfer progress.
    FileTransferProgress {
        transfer_id: String,
        filename: String,
        bytes_sent: u64,
        bytes_total: u64,
    },
    /// File transfer completed.
    FileTransferComplete {
        transfer_id: String,
        filename: String,
    },
    /// Diagnostics response.
    Diagnostics(DiagnosticInfo),
    /// Error message.
    Error { message: String },
    /// Input event for debugging/display.
    InputEvent(InputEventInfo),
    /// Pong response.
    Pong,
    /// Device list response.
    DeviceList { devices: Vec<PeerInfo> },
    /// Screen arrangement was updated (from peer sync or local change).
    ArrangementUpdated { screens: Vec<ScreenRect> },
    /// Focus changed (local ↔ remote).
    FocusChanged { focus: String },
    /// Flash this machine's displays: the cursor just arrived here, or the
    /// user shook the mouse to find it. Drawn by the UI app (ADR 0020).
    ///
    /// `at`: where the cursor was just placed, in this machine's desktop
    /// coordinates, when the daemon placed it. The UI uses it only where it
    /// cannot read the pointer itself (Wayland), so the cue is drawn at the
    /// pointer there too.
    Flash { kind: FlashKind, at: Option<(i32, i32)> },
    /// Remote peer requested we show the debug/config panel.
    ShowDebugPanel,
    /// Normalization settings and measurements (ADR 0023).
    Normalization(NormalizationInfo),
    /// Input-capture access changed, or the UI asked (ADR 0027).
    CaptureAccess { state: CaptureAccess },
    /// Who is driving this machine now — `None` once nobody is (plan 1.4). The
    /// app shows it persistently: in the macOS menu bar, the tray tooltip and
    /// menu, so being controlled is never invisible.
    ControlledBy {
        machine_id: Option<String>,
        hostname: Option<String>,
    },
}

/// Whether this machine may capture its own keyboard and mouse — which it needs
/// to hand the cursor to a peer. On GNOME (Wayland) the user grants it in a
/// portal dialog at every start; everywhere else it is simply granted here
/// (macOS asks through System Settings, handled at install).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureAccess {
    Granted,
    /// The dialog is up; nobody has answered it yet.
    Waiting,
    /// The user dismissed the dialog.
    Declined,
    /// No portal, or the session ended.
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizationInfo {
    pub match_physical_size: bool,
    pub match_cursor_size: bool,
    /// This machine's main display, logical points per mm.
    pub points_per_mm: Option<f32>,
    pub cursor_mm: Option<f32>,
    pub peers: Vec<PeerNormalization>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerNormalization {
    pub machine_id: String,
    pub pointer_speed: f64,
    pub points_per_mm: Option<f32>,
    pub cursor_mm: Option<f32>,
    /// What motion to this peer is multiplied by, all settings applied.
    pub motion_factor: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub running: bool,
    pub machine_id: String,
    pub hostname: String,
    pub connected_peers: Vec<PeerInfo>,
    pub screen_width: u32,
    pub screen_height: u32,
    pub focus_state: String,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticInfo {
    pub warnings: Vec<String>,
    pub peer_health: Vec<PeerHealthInfo>,
    pub uptime_secs: u64,
    pub focus_state: String,
    pub clipboard_active: bool,
    pub discovery_active: bool,
    pub listen_port: u16,
    pub tls_fingerprint: String,
    #[serde(default)]
    pub onboarding_milestones: Vec<OnboardingMilestoneInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnboardingMilestoneInfo {
    pub kind: String,
    pub elapsed_ms: u64,
    pub timestamp_ms: u64,
    pub details: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerHealthInfo {
    pub machine_id: String,
    pub hostname: String,
    pub address: String,
    pub connected: bool,
    pub rtt_ms: Option<u64>,
    pub last_seen_secs_ago: u64,
    pub failed_handshakes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub machine_id: String,
    pub hostname: String,
    pub address: String,
    pub connected: bool,
    pub screen_width: u32,
    pub screen_height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenRect {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Its monitors, relative to this rect (ADR 0043). One covering it all
    /// when unknown.
    #[serde(default)]
    pub monitors: Vec<crate::screen::monitors::MonitorRect>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputEventInfo {
    pub event_type: String,
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip_request(req: &UiRequest) -> UiRequest {
        let json = serde_json::to_string(req).unwrap();
        serde_json::from_str(&json).unwrap()
    }

    fn roundtrip_event(evt: &DaemonEvent) -> DaemonEvent {
        let json = serde_json::to_string(evt).unwrap();
        serde_json::from_str(&json).unwrap()
    }

    // -- UiRequest tests --

    #[test]
    fn get_status_shape() {
        let json = serde_json::to_string(&UiRequest::GetStatus).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "GetStatus");
        assert!(v.get("payload").is_none());
    }

    #[test]
    fn update_arrangement_roundtrip() {
        let req = UiRequest::UpdateArrangement {
            screens: vec![ScreenRect {
                machine_id: "m1".to_string(),
                x: 100, y: 200, width: 1920, height: 1080, monitors: vec![],
            }],
        };
        let rt = roundtrip_request(&req);
        match rt {
            UiRequest::UpdateArrangement { screens } => {
                assert_eq!(screens.len(), 1);
                assert_eq!(screens[0].x, 100);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn connect_peer_roundtrip() {
        let req = UiRequest::ConnectPeer { address: "192.168.1.1:29800".to_string() };
        let rt = roundtrip_request(&req);
        match rt {
            UiRequest::ConnectPeer { address } => assert_eq!(address, "192.168.1.1:29800"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn ping_roundtrip() {
        let rt = roundtrip_request(&UiRequest::Ping);
        assert!(matches!(rt, UiRequest::Ping));
    }

    #[test]
    fn simulate_peer_roundtrip() {
        let req = UiRequest::SimulatePeer {
            hostname: "test-host".to_string(),
            address: "10.0.0.1:29800".to_string(),
            screen_width: 2560,
            screen_height: 1440,
        };
        let rt = roundtrip_request(&req);
        match rt {
            UiRequest::SimulatePeer { hostname, screen_width, .. } => {
                assert_eq!(hostname, "test-host");
                assert_eq!(screen_width, 2560);
            }
            _ => panic!("wrong variant"),
        }
    }

    // -- DaemonEvent tests --

    #[test]
    fn pong_shape() {
        let json = serde_json::to_string(&DaemonEvent::Pong).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "Pong");
    }

    #[test]
    fn peer_lost_shape() {
        let evt = DaemonEvent::PeerLost { machine_id: "abc".to_string() };
        let json = serde_json::to_string(&evt).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "PeerLost");
        assert_eq!(v["payload"]["machine_id"], "abc");
    }

    #[test]
    fn peer_discovered_roundtrip() {
        let evt = DaemonEvent::PeerDiscovered(PeerInfo {
            machine_id: "p1".to_string(),
            hostname: "host".to_string(),
            address: "1.2.3.4:29800".to_string(),
            connected: false,
            screen_width: 1920,
            screen_height: 1080,
        });
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::PeerDiscovered(info) => assert_eq!(info.machine_id, "p1"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn status_roundtrip() {
        let evt = DaemonEvent::Status(DaemonStatus {
            running: true,
            machine_id: "m1".to_string(),
            hostname: "myhost".to_string(),
            connected_peers: vec![],
            screen_width: 1920,
            screen_height: 1080,
            focus_state: "Local".to_string(),
            uptime_secs: 42,
        });
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::Status(s) => {
                assert!(s.running);
                assert_eq!(s.uptime_secs, 42);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn arrangement_updated_roundtrip() {
        let evt = DaemonEvent::ArrangementUpdated {
            screens: vec![ScreenRect {
                machine_id: "s1".to_string(),
                x: 0, y: 0, width: 1920, height: 1080, monitors: vec![],
            }],
        };
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::ArrangementUpdated { screens } => assert_eq!(screens.len(), 1),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn error_roundtrip() {
        let evt = DaemonEvent::Error { message: "oops".to_string() };
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::Error { message } => assert_eq!(message, "oops"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn focus_changed_roundtrip() {
        let evt = DaemonEvent::FocusChanged { focus: "Remote(peer-1)".to_string() };
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::FocusChanged { focus } => assert_eq!(focus, "Remote(peer-1)"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn file_transfer_progress_roundtrip() {
        let evt = DaemonEvent::FileTransferProgress {
            transfer_id: "t1".to_string(),
            filename: "file.txt".to_string(),
            bytes_sent: 512,
            bytes_total: 1024,
        };
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::FileTransferProgress { bytes_sent, bytes_total, .. } => {
                assert_eq!(bytes_sent, 512);
                assert_eq!(bytes_total, 1024);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn show_debug_panel_roundtrip() {
        let rt = roundtrip_event(&DaemonEvent::ShowDebugPanel);
        assert!(matches!(rt, DaemonEvent::ShowDebugPanel));
    }

    #[test]
    fn peer_auth_request_roundtrip() {
        let evt = DaemonEvent::PeerAuthRequest {
            machine_id: "p1".to_string(),
            hostname: "peer-host".to_string(),
            fingerprint: "AA:BB:CC".to_string(),
            pairing_code: "123 456".to_string(),
            key_changed: true,
        };
        let rt = roundtrip_event(&evt);
        match rt {
            DaemonEvent::PeerAuthRequest { machine_id, fingerprint, .. } => {
                assert_eq!(machine_id, "p1");
                assert_eq!(fingerprint, "AA:BB:CC");
            }
            _ => panic!("wrong variant"),
        }
    }
}
