use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Messages sent from the UI to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum UiRequest {
    /// Request current daemon status.
    GetStatus,
    /// Create or join a group.
    CreateGroup { name: String },
    /// Join an existing group by ID.
    JoinGroup { group_id: Uuid },
    /// Leave the current group.
    LeaveGroup { group_id: Uuid },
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
    /// Start file transfer to a peer.
    SendFile { peer_id: String, path: String },
    /// Get discovered devices.
    GetDevices,
    /// Ping to check daemon is alive.
    Ping,
    /// [Test only] Simulate a peer appearing on the network.
    SimulatePeer {
        hostname: String,
        address: String,
        screen_width: u32,
        screen_height: u32,
    },
    /// [Test only] Simulate a peer disconnecting.
    SimulatePeerDisconnect { machine_id: String },
    /// Broadcast restart to all peers and re-exec self.
    BroadcastRestart,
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
    },
    /// Group membership changed.
    GroupUpdated(GroupInfo),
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
    /// Error message.
    Error { message: String },
    /// Input event for debugging/display.
    InputEvent(InputEventInfo),
    /// Pong response.
    Pong,
    /// Device list response.
    DeviceList { devices: Vec<PeerInfo> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub running: bool,
    pub machine_id: String,
    pub hostname: String,
    pub groups: Vec<GroupInfo>,
    pub connected_peers: Vec<PeerInfo>,
    pub screen_width: u32,
    pub screen_height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub machine_id: String,
    pub hostname: String,
    pub address: String,
    pub connected: bool,
    pub group_id: Option<Uuid>,
    pub screen_width: u32,
    pub screen_height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupInfo {
    pub id: Uuid,
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenRect {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputEventInfo {
    pub event_type: String,
    pub detail: String,
}
