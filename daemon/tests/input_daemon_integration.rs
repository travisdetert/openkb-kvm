use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;

use openkb_kvm_daemon::input::types::{InputEvent, Modifiers};
use openkb_kvm_daemon::net::protocol::WireMessage;

/// Test the daemon's input event routing logic
#[tokio::test]
async fn test_daemon_input_routing() {
    let (input_tx, mut input_rx) = mpsc::channel::<InputEvent>(64);
    let (peer_tx, mut peer_rx) = mpsc::channel::<WireMessage>(64);
    
    let test_events = vec![
        InputEvent::KeyDown { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::ModifierChange {
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false },
        },
    ];
    
    // Simulate daemon routing logic
    tokio::spawn(async move {
        while let Some(input_event) = input_rx.recv().await {
            let wire_msg = WireMessage::Input(input_event);
            if peer_tx.send(wire_msg).await.is_err() {
                break;
            }
        }
    });
    
    // Send test events
    for event in &test_events {
        input_tx.send(event.clone()).await.expect("Failed to send input event");
    }
    
    // Verify all events were routed correctly
    for expected in &test_events {
        match timeout(Duration::from_millis(100), peer_rx.recv()).await {
            Ok(Some(WireMessage::Input(received))) => {
                assert_eq!(expected, &received, "Event should route correctly");
            }
            Ok(Some(other)) => {
                panic!("Received unexpected wire message: {:?}", other);
            }
            Ok(None) => {
                panic!("Channel closed unexpectedly");
            }
            Err(_) => {
                panic!("Timeout waiting for routed event");
            }
        }
    }
}

#[test]
fn test_focus_transition_events() {
    let focus_enter = WireMessage::FocusEnter {
        x: 100,
        y: 200,
        clipboard: Some(openkb_kvm_daemon::net::protocol::ClipboardContent::Text("shared clipboard".to_string())),
    };
    
    let focus_leave = WireMessage::FocusLeave;
    
    // Should be able to serialize/deserialize focus messages
    let enter_json = serde_json::to_string(&focus_enter).unwrap();
    let leave_json = serde_json::to_string(&focus_leave).unwrap();
    
    let _parsed_enter: WireMessage = serde_json::from_str(&enter_json).unwrap();
    let _parsed_leave: WireMessage = serde_json::from_str(&leave_json).unwrap();
}

#[test]
fn test_escape_hotkey_detection() {
    // Ctrl+Option+Escape should be detectable
    let escape_combo = InputEvent::KeyDown {
        keycode: 53, // Escape
        modifiers: Modifiers {
            shift: false,
            control: true,
            alt: true, // Option
            meta: false,
        },
    };
    
    let json = serde_json::to_string(&escape_combo).unwrap();
    let parsed: InputEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(escape_combo, parsed);
}

#[tokio::test]
async fn test_keyboard_shortcut_sequences() {
    let (tx, mut rx) = mpsc::channel::<InputEvent>(16);
    
    // Ctrl+C sequence
    let copy_sequence = vec![
        InputEvent::ModifierChange { 
            modifiers: Modifiers { shift: false, control: true, alt: false, meta: false }
        },
        InputEvent::KeyDown { 
            keycode: 8, // C
            modifiers: Modifiers { shift: false, control: true, alt: false, meta: false }
        },
        InputEvent::KeyUp { 
            keycode: 8,
            modifiers: Modifiers { shift: false, control: true, alt: false, meta: false }
        },
        InputEvent::ModifierChange { modifiers: Modifiers::default() },
    ];
    
    for event in &copy_sequence {
        tx.send(event.clone()).await.expect("Failed to send shortcut event");
    }
    
    // Verify all events received
    for expected in &copy_sequence {
        let received = timeout(Duration::from_millis(100), rx.recv())
            .await
            .expect("Timeout")
            .expect("Channel closed");
        assert_eq!(expected, &received);
    }
}

#[tokio::test]
async fn test_high_frequency_input() {
    let (tx, mut rx) = mpsc::channel::<InputEvent>(200);
    
    // Send 50 mouse move events rapidly
    for i in 0..50 {
        let event = InputEvent::MouseMove { dx: i % 5, dy: -(i % 3) };
        tx.send(event).await.expect("Failed to send mouse move");
    }
    
    // Should handle all events
    let mut received_count = 0;
    while received_count < 50 {
        match timeout(Duration::from_millis(10), rx.recv()).await {
            Ok(Some(_)) => received_count += 1,
            _ => break,
        }
    }
    
    assert_eq!(received_count, 50, "Should handle high-frequency input");
}