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

use openkb_kvm_daemon::input::translate::{self, PeerOs};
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

    let _ = gesture;
    let Some(translate::GestureRoute::Open(held)) =
        translate::route_gesture(KEY_TAB, mods(false, false, false, true), PeerOs::MacOs, PeerOs::Windows)
    else {
        panic!("a Mac driving Windows must open a held switcher");
    };
    let events = held.open(false);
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

    let _ = gesture;
    let Some(translate::GestureRoute::Open(held)) =
        translate::route_gesture(KEY_TAB, mods(false, false, true, false), PeerOs::Windows, PeerOs::MacOs)
    else {
        panic!("Windows driving a Mac must open a held switcher");
    };
    let events = held.open(false);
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
// The switcher belongs to the machine being driven, and stays open while held
// (ADR 0011 — it used to be fired as a burst at every machine).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn mac_driving_mac_forwards_the_real_keys() {
    // Command is already held on the target; forwarding Tab as-is keeps the
    // native switcher open for as long as the user holds Command.
    assert_eq!(
        translate::route_gesture(KEY_TAB, mods(false, false, false, true), PeerOs::MacOs, PeerOs::MacOs),
        Some(translate::GestureRoute::Forward)
    );
}

#[tokio::test]
async fn a_held_switcher_opens_once_steps_on_each_tab_and_commits_on_release() {
    let Some(translate::GestureRoute::Open(held)) =
        translate::route_gesture(KEY_TAB, mods(false, false, false, true), PeerOs::MacOs, PeerOs::Linux)
    else {
        panic!("a Mac driving Linux opens a held switcher");
    };

    // Opening: Command (arriving on Linux as Control) is let go, Alt goes DOWN
    // and stays down, then the first Tab.
    let open = held.open(false);
    let alt_down = open.iter().any(|e| matches!(e, InputEvent::KeyDown { keycode: 58, .. }));
    let alt_up = open.iter().any(|e| matches!(e, InputEvent::KeyUp { keycode: 58, .. }));
    assert!(alt_down && !alt_up, "Alt must stay held so the switcher stays open");
    assert!(open.iter().any(|e| matches!(e, InputEvent::KeyUp { keycode: 59, .. })),
        "the translated Control must be released, or it would be Ctrl+Alt+Tab");

    // Each further Tab is only a step — no modifier churn, so the switcher walks.
    let step = held.step(false);
    assert_eq!(step.len(), 2);
    assert!(step.iter().all(|e| matches!(e,
        InputEvent::KeyDown { keycode: KEY_TAB, .. } | InputEvent::KeyUp { keycode: KEY_TAB, .. })));

    // Releasing Command commits: Alt comes up.
    assert!(held.close().iter().any(|e| matches!(e, InputEvent::KeyUp { keycode: 58, .. })));
}

#[tokio::test]
async fn a_target_with_no_equivalent_gets_nothing() {
    // Windows has no same-application window cycling.
    assert_eq!(
        translate::route_gesture(50, mods(false, false, false, true), PeerOs::MacOs, PeerOs::Windows),
        Some(translate::GestureRoute::Drop)
    );
}

#[tokio::test]
async fn an_unknown_peer_is_never_guessed_at() {
    assert_eq!(
        translate::route_gesture(KEY_TAB, mods(false, false, false, true), PeerOs::MacOs, PeerOs::Unknown),
        Some(translate::GestureRoute::Drop),
        "a peer that did not announce its OS gets nothing rather than a guess"
    );

    // And ordinary keys pass through untouched.
    let pressed = InputEvent::KeyDown { keycode: KEY_C, modifiers: mods(false, false, false, true) };
    let out = translate::translate_event(pressed.clone(), PeerOs::MacOs, PeerOs::Unknown);
    assert_eq!(out, pressed);
}

// ---------------------------------------------------------------------------
// Every controller -> target pair, simulated end to end. There is no Windows
// machine in the fleet, so this is what stands in for one.
// ---------------------------------------------------------------------------

/// What a target has physically held after applying `events` to `held`.
fn apply(held: &mut Vec<u16>, events: &[InputEvent]) {
    for e in events {
        match e {
            InputEvent::KeyDown { keycode, .. } if is_modifier(*keycode) => {
                if !held.contains(keycode) {
                    held.push(*keycode);
                }
            }
            InputEvent::KeyUp { keycode, .. } => held.retain(|k| k != keycode),
            _ => {}
        }
    }
}

fn is_modifier(k: u16) -> bool {
    matches!(k, 55 | 54 | 59 | 62 | 58 | 61 | 56 | 60)
}

#[tokio::test]
async fn every_pair_holds_the_native_switcher_open_and_leaves_nothing_stuck() {
    use PeerOs::*;
    let oses = [MacOs, Windows, Linux];
    for source in oses {
        for target in oses {
            // The switcher modifier the user physically holds on the controller.
            let (src_mod_key, src_mods) = match source {
                MacOs => (55u16, mods(false, false, false, true)),     // Command
                _ => (58u16, mods(false, false, true, false)),         // Alt
            };
            // What the target must hold while Tab arrives.
            let native_mod = match target { MacOs => 55u16, _ => 58u16 };

            // 1. The modifier goes down and is forwarded like any key.
            let mut held = Vec::new();
            let down = translate::translate_event(
                InputEvent::KeyDown { keycode: src_mod_key, modifiers: src_mods }, source, target);
            apply(&mut held, &[down]);

            // 2. Tab, three times — the switcher must stay open across all of them.
            let route = translate::route_gesture(KEY_TAB, src_mods, source, target)
                .unwrap_or_else(|| panic!("{:?}->{:?}: Tab with the switcher modifier is a gesture", source, target));
            let tabs_at: Vec<Vec<u16>> = match &route {
                translate::GestureRoute::Forward => (0..3).map(|_| held.clone()).collect(),
                translate::GestureRoute::Open(h) => {
                    let mut snapshots = Vec::new();
                    let open = h.open(false);
                    let tab = open.iter().position(|e| matches!(e, InputEvent::KeyDown { keycode: KEY_TAB, .. })).unwrap();
                    apply(&mut held, &open[..tab]);
                    snapshots.push(held.clone());
                    apply(&mut held, &open[tab..]);
                    for _ in 0..2 {
                        snapshots.push(held.clone());
                        apply(&mut held, &h.step(false));
                    }
                    snapshots
                }
                translate::GestureRoute::Drop => panic!("{:?}->{:?}: every OS has an app switcher", source, target),
            };
            for (i, at) in tabs_at.iter().enumerate() {
                assert_eq!(at, &vec![native_mod],
                    "{:?}->{:?}: at Tab #{} the target must hold exactly its switcher modifier ({}), held {:?}",
                    source, target, i + 1, native_mod, at);
            }

            // 3. Letting go commits and leaves nothing down.
            let up = translate::translate_event(
                InputEvent::KeyUp { keycode: src_mod_key, modifiers: Modifiers::default() }, source, target);
            apply(&mut held, &[up]);
            if let translate::GestureRoute::Open(h) = &route {
                apply(&mut held, &h.close());
            }
            assert!(held.is_empty(), "{:?}->{:?}: keys left down after the switch: {:?}", source, target, held);
        }
    }
}
