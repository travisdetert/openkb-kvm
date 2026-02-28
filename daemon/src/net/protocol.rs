use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::input::types::InputEvent;

/// Wire protocol messages between peers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WireMessage {
    // -- Handshake --
    Hello {
        machine_id: String,
        hostname: String,
        screen_width: u32,
        screen_height: u32,
        cert_fingerprint: String,
        group_id: Option<Uuid>,
    },
    HelloAck {
        machine_id: String,
        hostname: String,
        screen_width: u32,
        screen_height: u32,
        cert_fingerprint: String,
    },

    // -- Input --
    Input(InputEvent),

    // -- Focus --
    FocusEnter {
        x: i32,
        y: i32,
        clipboard_text: Option<String>,
    },
    FocusLeave,
    /// Sent by the receiving machine when the local user physically
    /// reclaims input, telling the sender to release its grab.
    FocusReclaim,

    // -- Heartbeat --
    Ping(u64),
    Pong(u64),

    // -- File Transfer --
    FileOffer {
        transfer_id: String,
        filename: String,
        size: u64,
        sha256: String,
    },
    FileAccept {
        transfer_id: String,
    },
    FileReject {
        transfer_id: String,
    },
    FileChunk {
        transfer_id: String,
        offset: u64,
        data: Vec<u8>,
    },
    FileComplete {
        transfer_id: String,
    },

    // -- Group --
    GroupJoin {
        group_id: Uuid,
    },
    GroupLeave {
        group_id: Uuid,
    },
    GroupMemberList {
        group_id: Uuid,
        members: Vec<String>,
    },

    // -- Clipboard --
    ClipboardUpdate {
        content: String,
    },

    // -- Screen --
    ScreenLayoutUpdate {
        screens: Vec<ScreenInfo>,
    },

    // -- Lifecycle --
    RestartRequest,

    // -- Debug --
    ShowDebugPanel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenInfo {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub edit_epoch: u64,
    pub writer_id: String,
    pub timestamp: u64,
}
