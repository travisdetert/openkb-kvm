//! Cross-platform keyboard behaviour, asserted on the wire.
//!
//! These are the tests that replace "boot the Windows machine and try it".
//! The claim under test — *a Cmd+Tab pressed on a Mac reaches a Windows peer as
//! Alt+Tab* — is a claim about the bytes this daemon transmits, not about
//! Windows. So it can be settled here, against a real TLS connection carrying
//! real `WireMessage`s, with the peer's OS supplied rather than booted.
//!
//! What this deliberately does **not** cover: whether Windows, having received
//! `alt+Tab`, actually switches applications. That needs Windows, and lives in
//! §3.6 of `docs/manual-test-plan.md`.

#![cfg(unix)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;

use openkb_kvm_daemon::input::translate::{self, Gesture, PeerOs};
use openkb_kvm_daemon::input::types::{InputEvent, Modifiers};
use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::{PeerConnectionHandle, PeerEvent, PeerStream};
use openkb_kvm_daemon::net::protocol::WireMessage;
use openkb_kvm_daemon::net::server::PeerServer;

use common::{generate_test_certs, install_crypto};

const KEY_TAB: u16 = 48;
const KEY_C: u16 = 8;

/// A connected pair where the *peer* (as the local daemon sees it) runs
/// `peer_os`. Returns the client end, so a test can read exactly what the
/// daemon sent, and the handle the daemon would forward through.
async fn connected_pair_with_peer_os(
    peer_os: PeerOs,
) -> (Framed<PeerStream, MessageCodec>, PeerConnectionHandle) {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let (server_tx, mut server_rx) = mpsc::channel(64);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server = PeerServer::new(
        port,
        "local-daemon".to_string(),
        "local.local".to_string(),
        1920,
        1080,
        "AA:BB:CC".to_string(),
        cert.clone(),
        key.clone(),
    )
    .unwrap();

    tokio::spawn(async move {
        let _ = server.run(server_tx).await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    install_crypto();
    let config = openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap();
    let connector = TlsConnector::from(Arc::new(config));

    let stream = TcpStream::connect(format!("127.0.0.1:{}", port)).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let tls = connector
        .connect("localhost".try_into().unwrap(), stream)
        .await
        .unwrap();
    let mut client = Framed::new(PeerStream::ClientTls(tls), MessageCodec);

    // The peer announces the OS we want to stand in for.
    client
        .send(WireMessage::Hello {
            machine_id: "remote-peer".into(),
            hostname: "peer.local".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: "DD:EE:FF".into(),
            group_id: None,
            os: peer_os,
        })
        .await
        .unwrap();

    // Drain the HelloAck.
    let _ = tokio::time::timeout(Duration::from_secs(2), client.next()).await;

    let event = tokio::time::timeout(Duration::from_secs(2), server_rx.recv())
        .await
        .expect("handshake timed out")
        .expect("channel closed");

    let PeerEvent::HandshakeComplete {
        machine_id,
        hostname,
        address,
        screen_width,
        screen_height,
        peer_os: announced,
        framed,
        ..
    } = event
    else {
        panic!("expected HandshakeComplete, got {:?}", event);
    };

    assert_eq!(
        announced, peer_os,
        "the OS announced in Hello must survive the handshake — everything else depends on it"
    );

    let (coord_tx, _coord_rx) = mpsc::channel(64);
    let handle = PeerConnectionHandle::spawn(
        machine_id,
        hostname,
        address,
        screen_width,
        screen_height,
        announced,
        framed,
        coord_tx,
    );

    (client, handle)
}

/// Collect the next `n` Input events the daemon sends to this peer.
async fn recv_inputs(client: &mut Framed<PeerStream, MessageCodec>, n: usize) -> Vec<InputEvent> {
    let mut out = Vec::new();
    while out.len() < n {
        let msg = tokio::time::timeout(Duration::from_secs(2), client.next())
            .await
            .expect("timed out waiting for input")
            .expect("stream closed")
            .expect("decode failed");
        if let WireMessage::Input(event) = msg {
            out.push(event);
        }
    }
    out
}

fn mods(shift: bool, control: bool, alt: bool, meta: bool) -> Modifiers {
    Modifiers { shift, control, alt, meta }
}

/// The key event in a gesture burst — the one that isn't a modifier press.
fn gesture_key_event(events: &[InputEvent]) -> (u16, Modifiers) {
    let modifier_keycodes = [54u16, 55, 56, 58, 59, 62];
    events
        .iter()
        .find_map(|e| match e {
            InputEvent::KeyDown { keycode, modifiers } if !modifier_keycodes.contains(keycode) => {
                Some((*keycode, *modifiers))
            }
            _ => None,
        })
        .expect("burst contains a non-modifier KeyDown")
}

// ---------------------------------------------------------------------------
// The headline case: a Mac driving a Windows peer.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cmd_tab_reaches_a_windows_peer_as_alt_tab() {
    let (mut client, handle) = connected_pair_with_peer_os(PeerOs::Windows).await;

    // What a Mac controller produces when the user presses Cmd+Tab.
    let gesture = translate::recognize(KEY_TAB, mods(false, false, false, true), PeerOs::MacOs)
        .expect("Cmd+Tab is a switcher gesture on macOS");

    let plan = translate::gesture_plan(&[("remote-peer".into(), PeerOs::Windows)], gesture);
    let (_, events) = plan.into_iter().next().expect("Windows can switch apps");
    let sent = events.len();
    for event in events {
        handle.send(WireMessage::Input(event)).await.unwrap();
    }

    let received = recv_inputs(&mut client, sent).await;
    let (key, m) = gesture_key_event(&received);

    assert_eq!(key, KEY_TAB);
    assert!(m.alt, "Windows switches applications with Alt, not Command");
    assert!(!m.meta, "the Windows key must not be held — that is Task View");
    assert!(!m.control, "Ctrl+Tab would cycle tabs, not applications");
}

#[tokio::test]
async fn alt_tab_reaches_a_macos_peer_as_cmd_tab() {
    let (mut client, handle) = connected_pair_with_peer_os(PeerOs::MacOs).await;

    // A Windows controller pressing Alt+Tab.
    let gesture = translate::recognize(KEY_TAB, mods(false, false, true, false), PeerOs::Windows)
        .expect("Alt+Tab is a switcher gesture on Windows");

    let plan = translate::gesture_plan(&[("remote-peer".into(), PeerOs::MacOs)], gesture);
    let (_, events) = plan.into_iter().next().unwrap();
    let sent = events.len();
    for event in events {
        handle.send(WireMessage::Input(event)).await.unwrap();
    }

    let (key, m) = gesture_key_event(&recv_inputs(&mut client, sent).await);
    assert_eq!(key, KEY_TAB);
    assert!(m.meta, "macOS switches applications with Command");
    assert!(!m.alt, "Option+Tab does nothing on macOS — this was the old bug");
}

// ---------------------------------------------------------------------------
// Ordinary shortcuts — the breakage that was bigger than the switcher.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn copy_reaches_a_windows_peer_as_ctrl_c() {
    let (mut client, handle) = connected_pair_with_peer_os(PeerOs::Windows).await;

    let pressed = InputEvent::KeyDown {
        keycode: KEY_C,
        modifiers: mods(false, false, false, true), // Cmd+C on a Mac
    };
    let translated = translate::translate_event(pressed, PeerOs::MacOs, PeerOs::Windows);
    handle.send(WireMessage::Input(translated)).await.unwrap();

    let received = recv_inputs(&mut client, 1).await;
    match &received[0] {
        InputEvent::KeyDown { keycode, modifiers } => {
            assert_eq!(*keycode, KEY_C);
            assert!(modifiers.control, "Cmd+C must arrive as Ctrl+C");
            assert!(!modifiers.meta, "Win+C is not copy");
        }
        other => panic!("expected KeyDown, got {:?}", other),
    }
}

#[tokio::test]
async fn copy_reaches_a_macos_peer_as_cmd_c() {
    let (mut client, handle) = connected_pair_with_peer_os(PeerOs::MacOs).await;

    let pressed = InputEvent::KeyDown {
        keycode: KEY_C,
        modifiers: mods(false, true, false, false), // Ctrl+C on a PC
    };
    let translated = translate::translate_event(pressed, PeerOs::Windows, PeerOs::MacOs);
    handle.send(WireMessage::Input(translated)).await.unwrap();

    match &recv_inputs(&mut client, 1).await[0] {
        InputEvent::KeyDown { keycode, modifiers } => {
            assert_eq!(*keycode, KEY_C);
            assert!(modifiers.meta, "Ctrl+C must arrive as Cmd+C");
            assert!(!modifiers.control);
        }
        other => panic!("expected KeyDown, got {:?}", other),
    }
}

#[tokio::test]
async fn a_held_command_key_is_itself_rewritten() {
    // Holding Command arrives as an ordinary KeyDown for Command's keycode. If
    // only the Modifiers struct were swapped, the target would see the Windows
    // key physically go down while the flags claimed Control.
    let (mut client, handle) = connected_pair_with_peer_os(PeerOs::Linux).await;

    let pressed = InputEvent::KeyDown {
        keycode: 55, // left Command
        modifiers: mods(false, false, false, true),
    };
    let translated = translate::translate_event(pressed, PeerOs::MacOs, PeerOs::Linux);
    handle.send(WireMessage::Input(translated)).await.unwrap();

    match &recv_inputs(&mut client, 1).await[0] {
        InputEvent::KeyDown { keycode, modifiers } => {
            assert_eq!(*keycode, 59, "Command's keycode must become Control's");
            assert!(modifiers.control);
            assert!(!modifiers.meta);
        }
        other => panic!("expected KeyDown, got {:?}", other),
    }
}

// ---------------------------------------------------------------------------
// Fan-out: one gesture, every machine, each in its own dialect.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn one_gesture_reaches_every_peer_in_its_own_combo() {
    let peers = vec![
        ("mac".to_string(), PeerOs::MacOs),
        ("win".to_string(), PeerOs::Windows),
        ("lin".to_string(), PeerOs::Linux),
    ];
    let plan = translate::gesture_plan(&peers, Gesture::SwitchApp { reverse: false });

    assert_eq!(plan.len(), 3, "every machine switches apps");
    for (id, events) in plan {
        let (key, m) = gesture_key_event(&events);
        assert_eq!(key, KEY_TAB);
        match id.as_str() {
            "mac" => assert!(m.meta && !m.alt, "mac uses Command"),
            _ => assert!(m.alt && !m.meta, "{} uses Alt", id),
        }
    }
}

#[tokio::test]
async fn a_peer_with_no_equivalent_is_skipped_not_approximated() {
    let peers = vec![
        ("mac".to_string(), PeerOs::MacOs),
        ("win".to_string(), PeerOs::Windows),
    ];

    // Windows has no same-application window cycling.
    let plan = translate::gesture_plan(&peers, Gesture::CycleWindow { reverse: false });
    let ids: Vec<&str> = plan.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, vec!["mac"], "Windows must be skipped, not sent a near-miss");

    // X11 has no desktop-agnostic overview binding.
    let linux_only = vec![("lin".to_string(), PeerOs::Linux)];
    assert!(
        translate::gesture_plan(&linux_only, Gesture::Overview).is_empty(),
        "Linux overview must be skipped"
    );
}

#[tokio::test]
async fn an_unknown_peer_is_never_guessed_at() {
    let peers = vec![("mystery".to_string(), PeerOs::Unknown)];
    assert!(
        translate::gesture_plan(&peers, Gesture::SwitchApp { reverse: false }).is_empty(),
        "a peer that did not announce its OS gets nothing rather than a guess"
    );

    // And ordinary keys pass through untouched.
    let pressed = InputEvent::KeyDown { keycode: KEY_C, modifiers: mods(false, false, false, true) };
    let out = translate::translate_event(pressed.clone(), PeerOs::MacOs, PeerOs::Unknown);
    assert_eq!(out, pressed);
}

// ---------------------------------------------------------------------------
// The burst shape — why it is a burst at all.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_burst_releases_a_held_accelerator_before_switching() {
    // The controller's Command was already forwarded before Tab arrived. Left
    // held, a Windows peer would see Ctrl+Alt+Tab instead of Alt+Tab.
    let events = translate::gesture_burst(Gesture::SwitchApp { reverse: false }, PeerOs::Windows)
        .expect("Windows switches apps");

    let first_key_down = events
        .iter()
        .position(|e| matches!(e, InputEvent::KeyDown { .. }))
        .expect("burst presses something");

    let released_first: Vec<u16> = events[..first_key_down]
        .iter()
        .filter_map(|e| match e {
            InputEvent::KeyUp { keycode, .. } => Some(*keycode),
            _ => None,
        })
        .collect();

    for accelerator in [55u16, 59, 58] {
        assert!(
            released_first.contains(&accelerator),
            "accelerator {} must be released before the gesture",
            accelerator
        );
    }
}

#[tokio::test]
async fn the_burst_is_balanced_so_no_modifier_is_left_down() {
    for target in [PeerOs::MacOs, PeerOs::Windows, PeerOs::Linux] {
        let Some(events) = translate::gesture_burst(Gesture::SwitchApp { reverse: true }, target)
        else {
            continue;
        };

        let mut held: Vec<u16> = Vec::new();
        for event in &events {
            match event {
                InputEvent::KeyDown { keycode, .. } => held.push(*keycode),
                InputEvent::KeyUp { keycode, .. } => held.retain(|k| k != keycode),
                _ => {}
            }
        }
        assert!(
            held.is_empty(),
            "{:?} left keys down after the burst: {:?} — a stuck modifier is worse \
             than a missed switch",
            target,
            held
        );
    }
}
