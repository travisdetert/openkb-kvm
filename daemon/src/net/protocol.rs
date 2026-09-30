use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::input::translate::PeerOs;
use crate::input::types::InputEvent;

/// Largest clipboard payload we will send or accept, in bytes. Anything bigger
/// is skipped rather than truncated — a partial image on the peer's clipboard
/// would be worse than no update at all.
pub const MAX_CLIPBOARD_BYTES: usize = 32 * 1024 * 1024;

/// Payloads at or below this size travel inline in a single `ClipboardUpdate`.
/// Ordinary text copies (the overwhelmingly common case) never pay the
/// three-message cost of the chunked path.
pub const CLIPBOARD_INLINE_MAX: usize = 32 * 1024;

/// From this size up a copy is offered rather than sent, and transferred only
/// when it is pasted (ADR 0016). Below it, copies stream eagerly: they cost
/// little and paste instantly.
pub const LAZY_CLIPBOARD_MIN: usize = 2 * 1024 * 1024;

/// Wire chunk size for streamed clipboard payloads. The writer re-checks the
/// priority lane between frames, so this bounds how long a handoff or
/// keystroke can wait behind clipboard data: 16 KiB is ~1.3 ms at 100 Mbit/s
/// Wi-Fi (behind 64 KiB chunks a handoff was measured written 13 ms late). Per-frame overhead is
/// still noise. Receivers accept any chunk size, so this is not a wire change.
pub const CLIPBOARD_CHUNK_BYTES: usize = 16 * 1024;

/// Clipboard content that can be text or a PNG-compressed image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClipboardContent {
    Text(String),
    Image { png_data: Vec<u8>, width: u32, height: u32 },
}

/// The shape of a chunked clipboard payload, sent up-front in `ClipboardBegin`
/// so the receiver can reassemble raw bytes back into a `ClipboardContent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipboardKind {
    Text,
    Image { width: u32, height: u32 },
}

impl ClipboardContent {
    /// Size of the payload bytes (excluding the small metadata envelope).
    pub fn byte_len(&self) -> usize {
        match self {
            ClipboardContent::Text(t) => t.len(),
            ClipboardContent::Image { png_data, .. } => png_data.len(),
        }
    }

    pub fn kind(&self) -> ClipboardKind {
        match self {
            ClipboardContent::Text(_) => ClipboardKind::Text,
            ClipboardContent::Image { width, height, .. } => {
                ClipboardKind::Image { width: *width, height: *height }
            }
        }
    }

    /// The raw payload bytes: UTF-8 for text, PNG data for images.
    pub fn payload(&self) -> &[u8] {
        match self {
            ClipboardContent::Text(t) => t.as_bytes(),
            ClipboardContent::Image { png_data, .. } => png_data,
        }
    }

    /// Rebuild content from a reassembled chunk stream. Fails on invalid UTF-8
    /// so a corrupt or hostile stream can't poison the local clipboard.
    pub fn from_parts(kind: ClipboardKind, bytes: Vec<u8>) -> anyhow::Result<Self> {
        match kind {
            ClipboardKind::Text => Ok(ClipboardContent::Text(String::from_utf8(bytes)?)),
            ClipboardKind::Image { width, height } => {
                Ok(ClipboardContent::Image { png_data: bytes, width, height })
            }
        }
    }
}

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
        /// The sender's OS. Keyboard shortcuts mean different things on
        /// different platforms, so the peer needs this to translate what it
        /// forwards — see `input::translate`.
        os: PeerOs,
    },
    HelloAck {
        machine_id: String,
        hostname: String,
        screen_width: u32,
        screen_height: u32,
        cert_fingerprint: String,
        os: PeerOs,
    },

    // -- Input --
    Input(InputEvent),

    // -- Focus --
    /// Transfer focus with entry coordinates. Deliberately carries no clipboard
    /// payload: the clipboard is already kept in sync continuously, so doing any
    /// clipboard work here would only add latency to the edge crossing.
    FocusEnter {
        x: i32,
        y: i32,
    },
    FocusLeave,
    /// The user shook the mouse to find the cursor. Sent to whichever machine
    /// currently owns the cursor so *that* machine flashes — the point of the
    /// gesture is to light up the screen the user is hunting across, which is
    /// usually not the one whose keyboard they are touching.
    LocateCursor,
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
    /// A small clipboard payload, delivered in one frame.
    ClipboardUpdate {
        content: ClipboardContent,
    },
    /// Start of a chunked clipboard payload. `total_bytes` lets the receiver
    /// reject an oversized stream before allocating for it.
    ClipboardBegin {
        id: u64,
        kind: ClipboardKind,
        total_bytes: u64,
    },
    /// One chunk of a streamed clipboard payload, in order from `seq` 0.
    ClipboardChunk {
        id: u64,
        seq: u32,
        data: Vec<u8>,
        last: bool,
    },

    // -- Screen --
    ScreenLayoutUpdate {
        screens: Vec<ScreenInfo>,
    },

    // -- Lifecycle --
    RestartRequest,

    // -- Debug --
    ShowDebugPanel,

    // -- Clipboard on demand (ADR 0016) --
    // Appended, so every earlier variant keeps its wire index.
    /// A clipboard too large to send eagerly is available from the sender;
    /// nothing is transferred until the receiver asks.
    ClipboardOffer {
        id: u64,
        kind: ClipboardKind,
        total_bytes: u64,
        /// `clipboard::hash_content` of the payload. A receiver that already
        /// holds this content ignores the offer, and one that later sees it
        /// arrive by another route (Universal Clipboard) treats it as an echo.
        hash: u64,
    },
    /// Send the offered clipboard now (someone is pasting it). Answered with the
    /// sender's current content as a `ClipboardBegin` stream.
    ClipboardRequest {
        id: u64,
    },
}

impl WireMessage {
    /// Whether this message must reach the peer with minimum delay.
    ///
    /// Input and focus control are what the user *feels*; clipboard and file
    /// payloads are bulk. The connection writer drains latency-critical
    /// messages first so a multi-megabyte clipboard image can never queue
    /// ahead of a keystroke.
    pub fn is_latency_critical(&self) -> bool {
        matches!(
            self,
            WireMessage::Input(_)
                | WireMessage::FocusEnter { .. }
                | WireMessage::FocusLeave
                | WireMessage::FocusReclaim
                | WireMessage::LocateCursor
                | WireMessage::Ping(_)
                | WireMessage::Pong(_)
                | WireMessage::Hello { .. }
                | WireMessage::HelloAck { .. }
                // Someone is waiting on a paste for this.
                | WireMessage::ClipboardRequest { .. }
        )
    }
}

/// Split clipboard content into the wire messages that carry it: one inline
/// `ClipboardUpdate` when it is small, otherwise a `ClipboardBegin` followed by
/// `ClipboardChunk`s. Returns `None` if the payload exceeds
/// `MAX_CLIPBOARD_BYTES`.
pub fn clipboard_messages(content: &ClipboardContent, id: u64) -> Option<Vec<WireMessage>> {
    if content.byte_len() > MAX_CLIPBOARD_BYTES {
        return None;
    }
    Some(ClipboardFrames::new(std::sync::Arc::new(content.clone()), id).collect())
}

/// The frames of one clipboard payload, produced lazily — so a sender can cut
/// them as it goes, stop between any two, and never hold a second copy of a
/// multi-megabyte payload in a queue.
pub struct ClipboardFrames {
    id: u64,
    content: std::sync::Arc<ClipboardContent>,
    offset: usize,
    seq: u32,
    begun: bool,
    done: bool,
}

impl ClipboardFrames {
    pub fn new(content: std::sync::Arc<ClipboardContent>, id: u64) -> Self {
        Self { id, content, offset: 0, seq: 0, begun: false, done: false }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn content(&self) -> &ClipboardContent {
        &self.content
    }

    /// Whether any frame has been produced yet.
    pub fn started(&self) -> bool {
        self.begun
    }

    /// Payload bytes not yet produced.
    pub fn remaining(&self) -> usize {
        if self.done { 0 } else { self.content.byte_len() - self.offset }
    }
}

impl Iterator for ClipboardFrames {
    type Item = WireMessage;

    fn next(&mut self) -> Option<WireMessage> {
        if self.done {
            return None;
        }
        let payload = self.content.payload();
        if payload.len() <= CLIPBOARD_INLINE_MAX {
            self.begun = true;
            self.done = true;
            return Some(WireMessage::ClipboardUpdate { content: (*self.content).clone() });
        }
        if !self.begun {
            self.begun = true;
            return Some(WireMessage::ClipboardBegin {
                id: self.id,
                kind: self.content.kind(),
                total_bytes: payload.len() as u64,
            });
        }
        let end = (self.offset + CLIPBOARD_CHUNK_BYTES).min(payload.len());
        let last = end == payload.len();
        let frame = WireMessage::ClipboardChunk {
            id: self.id,
            seq: self.seq,
            data: payload[self.offset..end].to_vec(),
            last,
        };
        self.offset = end;
        self.seq += 1;
        self.done = last;
        Some(frame)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::types::{InputEvent, Modifiers, MouseButton};

    fn bincode_roundtrip(msg: &WireMessage) -> WireMessage {
        let bytes = bincode::serialize(msg).unwrap();
        bincode::deserialize(&bytes).unwrap()
    }

    // -- Handshake --

    #[test]
    fn hello_with_group() {
        let gid = Uuid::new_v4();
        let msg = WireMessage::Hello {
            os: PeerOs::MacOs,
            machine_id: "m1".into(),
            hostname: "host1".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: "AA:BB".into(),
            group_id: Some(gid),
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::Hello { machine_id, group_id, .. } => {
                assert_eq!(machine_id, "m1");
                assert_eq!(group_id, Some(gid));
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn hello_without_group() {
        let msg = WireMessage::Hello {
            os: PeerOs::MacOs,
            machine_id: "m1".into(),
            hostname: "host1".into(),
            screen_width: 2560,
            screen_height: 1440,
            cert_fingerprint: "CC:DD".into(),
            group_id: None,
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::Hello { group_id, screen_width, .. } => {
                assert_eq!(group_id, None);
                assert_eq!(screen_width, 2560);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn hello_ack_roundtrip() {
        let msg = WireMessage::HelloAck {
            os: PeerOs::MacOs,
            machine_id: "m2".into(),
            hostname: "host2".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: "EE:FF".into(),
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::HelloAck { machine_id, .. } => assert_eq!(machine_id, "m2"),
            _ => panic!("wrong variant"),
        }
    }

    // -- Input --

    #[test]
    fn input_key_down() {
        let msg = WireMessage::Input(InputEvent::KeyDown {
            keycode: 42,
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false },
        });
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::Input(InputEvent::KeyDown { keycode, modifiers }) => {
                assert_eq!(keycode, 42);
                assert!(modifiers.shift);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn input_mouse_move_absolute() {
        let msg = WireMessage::Input(InputEvent::MouseMoveAbsolute { x: 500, y: 300 });
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::Input(InputEvent::MouseMoveAbsolute { x, y }) => {
                assert_eq!(x, 500);
                assert_eq!(y, 300);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn input_scroll_wheel() {
        let msg = WireMessage::Input(InputEvent::ScrollWheel { dx: 0, dy: -3 });
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::Input(InputEvent::ScrollWheel { dx, dy }) => {
                assert_eq!(dx, 0);
                assert_eq!(dy, -3);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn input_mouse_button() {
        let msg = WireMessage::Input(InputEvent::MouseButtonDown { button: MouseButton::Right });
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::Input(InputEvent::MouseButtonDown { button }) => {
                assert_eq!(button, MouseButton::Right);
            }
            _ => panic!("wrong variant"),
        }
    }

    // -- Clipboard on demand --

    #[test]
    fn clipboard_offer_and_request_roundtrip() {
        let offer = WireMessage::ClipboardOffer {
            id: 9,
            kind: ClipboardKind::Image { width: 5120, height: 2880 },
            total_bytes: 26_559_327,
            hash: 0xe41c_26dd_8a4d_bdec,
        };
        match bincode_roundtrip(&offer) {
            WireMessage::ClipboardOffer {
                id: 9,
                kind: ClipboardKind::Image { width: 5120, height: 2880 },
                total_bytes: 26_559_327,
                hash: 0xe41c_26dd_8a4d_bdec,
            } => {}
            other => panic!("wrong round trip: {other:?}"),
        }
        assert!(matches!(bincode_roundtrip(&WireMessage::ClipboardRequest { id: 9 }), WireMessage::ClipboardRequest { id: 9 }));
    }

    #[test]
    fn a_paste_request_jumps_the_queue_but_an_offer_does_not() {
        assert!(WireMessage::ClipboardRequest { id: 1 }.is_latency_critical());
        assert!(!WireMessage::ClipboardOffer { id: 1, kind: ClipboardKind::Text, total_bytes: 1, hash: 0 }.is_latency_critical());
    }

    #[test]
    fn new_messages_do_not_renumber_old_ones() {
        // Appending keeps every older variant's bincode index, so an older
        // peer still reads everything it knew about.
        let bytes = bincode::serialize(&WireMessage::ShowDebugPanel).unwrap();
        let offer = bincode::serialize(&WireMessage::ClipboardRequest { id: 0 }).unwrap();
        assert!(u32::from_le_bytes(offer[..4].try_into().unwrap()) > u32::from_le_bytes(bytes[..4].try_into().unwrap()));
    }

    // -- Focus --

    #[test]
    fn focus_enter_roundtrip() {
        let msg = WireMessage::FocusEnter { x: 100, y: 200 };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FocusEnter { x, y } => {
                assert_eq!(x, 100);
                assert_eq!(y, 200);
            }
            _ => panic!("wrong variant"),
        }
    }

    /// The edge-crossing message must stay tiny — it is on the critical path of
    /// every screen switch, so anything that grows it is a latency regression.
    #[test]
    fn focus_enter_is_small() {
        let bytes = bincode::serialize(&WireMessage::FocusEnter { x: -1920, y: 1080 }).unwrap();
        assert!(bytes.len() <= 16, "FocusEnter grew to {} bytes", bytes.len());
    }

    #[test]
    fn focus_leave_roundtrip() {
        let rt = bincode_roundtrip(&WireMessage::FocusLeave);
        assert!(matches!(rt, WireMessage::FocusLeave));
    }

    #[test]
    fn focus_reclaim_roundtrip() {
        let rt = bincode_roundtrip(&WireMessage::FocusReclaim);
        assert!(matches!(rt, WireMessage::FocusReclaim));
    }

    // -- Heartbeat --

    #[test]
    fn ping_roundtrip() {
        let rt = bincode_roundtrip(&WireMessage::Ping(12345));
        match rt {
            WireMessage::Ping(ts) => assert_eq!(ts, 12345),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn pong_roundtrip() {
        let rt = bincode_roundtrip(&WireMessage::Pong(67890));
        match rt {
            WireMessage::Pong(ts) => assert_eq!(ts, 67890),
            _ => panic!("wrong variant"),
        }
    }

    // -- File Transfer --

    #[test]
    fn file_offer_roundtrip() {
        let msg = WireMessage::FileOffer {
            transfer_id: "t1".into(),
            filename: "photo.png".into(),
            size: 1048576,
            sha256: "abcdef".into(),
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FileOffer { filename, size, .. } => {
                assert_eq!(filename, "photo.png");
                assert_eq!(size, 1048576);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn file_chunk_roundtrip() {
        let msg = WireMessage::FileChunk {
            transfer_id: "t1".into(),
            offset: 4096,
            data: vec![0xDE, 0xAD, 0xBE, 0xEF],
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FileChunk { offset, data, .. } => {
                assert_eq!(offset, 4096);
                assert_eq!(data, vec![0xDE, 0xAD, 0xBE, 0xEF]);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn file_accept_roundtrip() {
        let msg = WireMessage::FileAccept { transfer_id: "t1".into() };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FileAccept { transfer_id } => assert_eq!(transfer_id, "t1"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn file_reject_roundtrip() {
        let msg = WireMessage::FileReject { transfer_id: "t2".into() };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FileReject { transfer_id } => assert_eq!(transfer_id, "t2"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn file_complete_roundtrip() {
        let msg = WireMessage::FileComplete { transfer_id: "t3".into() };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FileComplete { transfer_id } => assert_eq!(transfer_id, "t3"),
            _ => panic!("wrong variant"),
        }
    }

    // -- Group --

    #[test]
    fn group_join_roundtrip() {
        let gid = Uuid::new_v4();
        let rt = bincode_roundtrip(&WireMessage::GroupJoin { group_id: gid });
        match rt {
            WireMessage::GroupJoin { group_id } => assert_eq!(group_id, gid),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn group_leave_roundtrip() {
        let gid = Uuid::new_v4();
        let rt = bincode_roundtrip(&WireMessage::GroupLeave { group_id: gid });
        match rt {
            WireMessage::GroupLeave { group_id } => assert_eq!(group_id, gid),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn group_member_list_roundtrip() {
        let gid = Uuid::new_v4();
        let msg = WireMessage::GroupMemberList {
            group_id: gid,
            members: vec!["a".into(), "b".into()],
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::GroupMemberList { group_id, members } => {
                assert_eq!(group_id, gid);
                assert_eq!(members, vec!["a", "b"]);
            }
            _ => panic!("wrong variant"),
        }
    }

    // -- Clipboard --

    #[test]
    fn clipboard_plain_text() {
        let msg = WireMessage::ClipboardUpdate { content: ClipboardContent::Text("hello world".into()) };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::ClipboardUpdate { content: ClipboardContent::Text(t) } => assert_eq!(t, "hello world"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn clipboard_unicode() {
        let msg = WireMessage::ClipboardUpdate { content: ClipboardContent::Text("日本語テスト 🎉".into()) };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::ClipboardUpdate { content: ClipboardContent::Text(t) } => assert_eq!(t, "日本語テスト 🎉"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn clipboard_image_roundtrip() {
        let msg = WireMessage::ClipboardUpdate {
            content: ClipboardContent::Image {
                png_data: vec![1, 2, 3, 4, 5],
                width: 640,
                height: 480,
            },
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::ClipboardUpdate { content: ClipboardContent::Image { png_data, width, height } } => {
                assert_eq!(png_data, vec![1, 2, 3, 4, 5]);
                assert_eq!(width, 640);
                assert_eq!(height, 480);
            }
            _ => panic!("wrong variant"),
        }
    }

    // -- Clipboard chunking --

    #[test]
    fn small_text_goes_inline() {
        let msgs = clipboard_messages(&ClipboardContent::Text("hi".into()), 1).unwrap();
        assert_eq!(msgs.len(), 1);
        assert!(matches!(msgs[0], WireMessage::ClipboardUpdate { .. }));
    }

    #[test]
    fn large_payload_is_chunked_and_reassembles() {
        let png: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let content = ClipboardContent::Image { png_data: png.clone(), width: 640, height: 480 };
        let msgs = clipboard_messages(&content, 7).unwrap();

        // Begin + one message per chunk.
        assert_eq!(msgs.len(), 1 + png.len().div_ceil(CLIPBOARD_CHUNK_BYTES));
        let kind = match &msgs[0] {
            WireMessage::ClipboardBegin { id, kind, total_bytes } => {
                assert_eq!(*id, 7);
                assert_eq!(*total_bytes, png.len() as u64);
                *kind
            }
            _ => panic!("expected ClipboardBegin first"),
        };

        let mut reassembled = Vec::new();
        let mut saw_last = false;
        for (expected_seq, msg) in msgs[1..].iter().enumerate() {
            match msg {
                WireMessage::ClipboardChunk { id, seq, data, last } => {
                    assert_eq!(*id, 7);
                    assert_eq!(*seq as usize, expected_seq);
                    assert!(data.len() <= CLIPBOARD_CHUNK_BYTES);
                    reassembled.extend_from_slice(data);
                    saw_last = *last;
                }
                _ => panic!("expected ClipboardChunk"),
            }
        }
        assert!(saw_last, "final chunk must be flagged");
        assert_eq!(reassembled, png);

        match ClipboardContent::from_parts(kind, reassembled).unwrap() {
            ClipboardContent::Image { png_data, width, height } => {
                assert_eq!(png_data, png);
                assert_eq!((width, height), (640, 480));
            }
            _ => panic!("expected Image"),
        }
    }

    #[test]
    fn oversized_payload_is_refused() {
        let content = ClipboardContent::Image {
            png_data: vec![0u8; MAX_CLIPBOARD_BYTES + 1],
            width: 1,
            height: 1,
        };
        assert!(clipboard_messages(&content, 1).is_none());
    }

    #[test]
    fn no_chunk_exceeds_the_frame_budget() {
        let content = ClipboardContent::Text("x".repeat(500_000));
        for msg in clipboard_messages(&content, 2).unwrap() {
            let encoded = bincode::serialize(&msg).unwrap();
            assert!(encoded.len() < CLIPBOARD_CHUNK_BYTES + 1024);
        }
    }

    #[test]
    fn from_parts_rejects_invalid_utf8() {
        assert!(ClipboardContent::from_parts(ClipboardKind::Text, vec![0xFF, 0xFE]).is_err());
    }

    // -- Priority classification --

    #[test]
    fn input_and_focus_are_latency_critical() {
        assert!(WireMessage::Input(InputEvent::MouseMoveAbsolute { x: 1, y: 2 })
            .is_latency_critical());
        assert!(WireMessage::FocusEnter { x: 0, y: 0 }.is_latency_critical());
        assert!(WireMessage::FocusReclaim.is_latency_critical());
        assert!(WireMessage::Ping(0).is_latency_critical());
    }

    #[test]
    fn bulk_payloads_are_not_latency_critical() {
        assert!(!WireMessage::ClipboardUpdate {
            content: ClipboardContent::Text("t".into())
        }
        .is_latency_critical());
        assert!(!WireMessage::ClipboardChunk { id: 1, seq: 0, data: vec![], last: true }
            .is_latency_critical());
        assert!(!WireMessage::FileChunk {
            transfer_id: "t".into(),
            offset: 0,
            data: vec![],
        }
        .is_latency_critical());
    }

    // -- Screen --

    #[test]
    fn screen_layout_update_roundtrip() {
        let msg = WireMessage::ScreenLayoutUpdate {
            screens: vec![
                ScreenInfo {
                    machine_id: "s1".into(),
                    x: 0, y: 0, width: 1920, height: 1080,
                    edit_epoch: 1, writer_id: "w1".into(), timestamp: 100,
                },
                ScreenInfo {
                    machine_id: "s2".into(),
                    x: 1920, y: 0, width: 2560, height: 1440,
                    edit_epoch: 2, writer_id: "w2".into(), timestamp: 200,
                },
            ],
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::ScreenLayoutUpdate { screens } => {
                assert_eq!(screens.len(), 2);
                assert_eq!(screens[0].machine_id, "s1");
                assert_eq!(screens[1].width, 2560);
            }
            _ => panic!("wrong variant"),
        }
    }

    // -- Lifecycle / Debug --

    #[test]
    fn restart_request_roundtrip() {
        let rt = bincode_roundtrip(&WireMessage::RestartRequest);
        assert!(matches!(rt, WireMessage::RestartRequest));
    }

    #[test]
    fn show_debug_panel_roundtrip() {
        let rt = bincode_roundtrip(&WireMessage::ShowDebugPanel);
        assert!(matches!(rt, WireMessage::ShowDebugPanel));
    }
}
