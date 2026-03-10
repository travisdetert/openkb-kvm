use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::input::types::InputEvent;

/// Clipboard content that can be text or a PNG-compressed image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClipboardContent {
    Text(String),
    Image { png_data: Vec<u8>, width: u32, height: u32 },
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
        clipboard: Option<ClipboardContent>,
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
        content: ClipboardContent,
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

    // -- Focus --

    #[test]
    fn focus_enter_with_text_clipboard() {
        let msg = WireMessage::FocusEnter {
            x: 100,
            y: 200,
            clipboard: Some(ClipboardContent::Text("hello".into())),
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FocusEnter { x, y, clipboard } => {
                assert_eq!(x, 100);
                assert_eq!(y, 200);
                match clipboard.unwrap() {
                    ClipboardContent::Text(t) => assert_eq!(t, "hello"),
                    _ => panic!("expected Text"),
                }
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn focus_enter_with_image_clipboard() {
        let msg = WireMessage::FocusEnter {
            x: 50,
            y: 75,
            clipboard: Some(ClipboardContent::Image {
                png_data: vec![0x89, 0x50, 0x4E, 0x47],
                width: 100,
                height: 200,
            }),
        };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FocusEnter { clipboard, .. } => match clipboard.unwrap() {
                ClipboardContent::Image { png_data, width, height } => {
                    assert_eq!(png_data, vec![0x89, 0x50, 0x4E, 0x47]);
                    assert_eq!(width, 100);
                    assert_eq!(height, 200);
                }
                _ => panic!("expected Image"),
            },
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn focus_enter_without_clipboard() {
        let msg = WireMessage::FocusEnter { x: 0, y: 0, clipboard: None };
        let rt = bincode_roundtrip(&msg);
        match rt {
            WireMessage::FocusEnter { clipboard, .. } => assert!(clipboard.is_none()),
            _ => panic!("wrong variant"),
        }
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
