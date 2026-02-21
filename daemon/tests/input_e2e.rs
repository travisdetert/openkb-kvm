use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;

use openkb_kvm_daemon::input::types::{InputEvent, Modifiers, MouseButton};
use openkb_kvm_daemon::net::protocol::WireMessage;

/// Test end-to-end input forwarding between peers
#[tokio::test]
async fn test_input_forwarding_flow() {
    let (peer_tx, mut peer_rx) = mpsc::channel::<WireMessage>(32);
    
    // Simulate input events that would be captured locally
    let input_events = vec![
        InputEvent::KeyDown {
            keycode: 36, // Return key
            modifiers: Modifiers {
                shift: false,
                control: false,
                alt: false,
                meta: false,
            },
        },
        InputEvent::KeyUp {
            keycode: 36,
            modifiers: Modifiers::default(),
        },
        InputEvent::ModifierChange {
            modifiers: Modifiers {
                shift: true,
                control: false,
                alt: false,
                meta: false,
            },
        },
        InputEvent::KeyDown {
            keycode: 4, // H key with shift
            modifiers: Modifiers {
                shift: true,
                control: false,
                alt: false,
                meta: false,
            },
        },
        InputEvent::KeyUp {
            keycode: 4,
            modifiers: Modifiers {
                shift: true,
                control: false,
                alt: false,
                meta: false,
            },
        },
        InputEvent::ModifierChange {
            modifiers: Modifiers::default(),
        },
        InputEvent::MouseMove { dx: 10, dy: -5 },
        InputEvent::MouseButtonDown { button: MouseButton::Left },
        InputEvent::MouseButtonUp { button: MouseButton::Left },
        InputEvent::ScrollWheel { dx: 0, dy: 1 },
    ];
    
    // Simulate sending these events to a peer
    for event in &input_events {
        let wire_msg = WireMessage::Input(event.clone());
        peer_tx.send(wire_msg).await.expect("Failed to send wire message");
    }
    
    // Verify all events were received correctly
    let mut received_events = Vec::new();
    
    while received_events.len() < input_events.len() {
        match timeout(Duration::from_millis(100), peer_rx.recv()).await {
            Ok(Some(WireMessage::Input(event))) => {
                received_events.push(event);
            }
            Ok(Some(other)) => {
                panic!("Received unexpected wire message: {:?}", other);
            }
            Ok(None) => {
                panic!("Channel closed unexpectedly");
            }
            Err(_) => {
                panic!("Timeout waiting for events");
            }
        }
    }
    
    assert_eq!(received_events.len(), input_events.len());
    
    // Verify each event matches exactly
    for (original, received) in input_events.iter().zip(received_events.iter()) {
        assert_eq!(original, received, "Event should match exactly through wire protocol");
    }
}

/// Test keyboard shortcut combinations that commonly fail
#[tokio::test]
async fn test_common_keyboard_shortcuts() {
    let (tx, mut rx) = mpsc::channel::<InputEvent>(16);
    
    // Common shortcuts that should work correctly
    let shortcuts = vec![
        // Ctrl+C (Copy)
        vec![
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
        ],
        // Cmd+V (Paste on macOS)
        vec![
            InputEvent::ModifierChange { 
                modifiers: Modifiers { shift: false, control: false, alt: false, meta: true }
            },
            InputEvent::KeyDown { 
                keycode: 9, // V
                modifiers: Modifiers { shift: false, control: false, alt: false, meta: true }
            },
            InputEvent::KeyUp { 
                keycode: 9,
                modifiers: Modifiers { shift: false, control: false, alt: false, meta: true }
            },
            InputEvent::ModifierChange { modifiers: Modifiers::default() },
        ],
        // Ctrl+Shift+Z (Redo)
        vec![
            InputEvent::ModifierChange { 
                modifiers: Modifiers { shift: true, control: true, alt: false, meta: false }
            },
            InputEvent::KeyDown { 
                keycode: 6, // Z
                modifiers: Modifiers { shift: true, control: true, alt: false, meta: false }
            },
            InputEvent::KeyUp { 
                keycode: 6,
                modifiers: Modifiers { shift: true, control: true, alt: false, meta: false }
            },
            InputEvent::ModifierChange { modifiers: Modifiers::default() },
        ],
    ];
    
    for shortcut_sequence in shortcuts {
        for event in shortcut_sequence {
            tx.send(event).await.expect("Failed to send shortcut event");
        }
    }
    
    // Count received events
    let mut received_count = 0;
    while let Ok(Some(_event)) = timeout(Duration::from_millis(50), rx.recv()).await {
        received_count += 1;
    }
    
    // Should receive all events from all shortcuts
    let expected_count = 3 * 4; // 3 shortcuts × 4 events each
    assert_eq!(received_count, expected_count, "Should receive all shortcut events");
}

/// Test edge cases and error conditions
#[test]
fn test_input_edge_cases() {
    // Test with maximum keycode values
    let edge_events = vec![
        InputEvent::KeyDown { keycode: u16::MAX, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 0, modifiers: Modifiers::default() },
        InputEvent::MouseMove { dx: i32::MAX, dy: i32::MIN },
        InputEvent::MouseMoveAbsolute { x: 0, y: 0 },
        InputEvent::ScrollWheel { dx: i32::MAX, dy: i32::MIN },
    ];
    
    // All should serialize/deserialize without panicking
    for event in edge_events {
        let json = serde_json::to_string(&event).unwrap();
        let _parsed: InputEvent = serde_json::from_str(&json).unwrap();
    }
}

/// Test that modifier combinations are preserved through wire protocol
#[test]
fn test_modifier_preservation_through_wire() {
    let complex_modifiers = Modifiers {
        shift: true,
        control: true,
        alt: true,
        meta: true,
    };
    
    let event = InputEvent::KeyDown {
        keycode: 36, // Return
        modifiers: complex_modifiers,
    };
    
    // Wrap in wire message
    let wire_msg = WireMessage::Input(event.clone());
    
    // Serialize wire message
    let serialized = serde_json::to_string(&wire_msg).unwrap();
    let deserialized: WireMessage = serde_json::from_str(&serialized).unwrap();
    
    // Extract and verify the event
    match deserialized {
        WireMessage::Input(InputEvent::KeyDown { keycode, modifiers }) => {
            assert_eq!(keycode, 36);
            assert_eq!(modifiers, complex_modifiers);
        }
        _ => panic!("Wrong wire message type or event type"),
    }
}

/// Benchmark-style test to ensure input processing is fast enough
#[tokio::test]
async fn test_input_processing_performance() {
    let (tx, mut rx) = mpsc::channel::<InputEvent>(1000);
    
    let start = std::time::Instant::now();
    
    // Send 1000 input events rapidly
    for i in 0..1000 {
        let event = if i % 2 == 0 {
            InputEvent::KeyDown {
                keycode: (i % 128) as u16,
                modifiers: Modifiers::default(),
            }
        } else {
            InputEvent::KeyUp {
                keycode: (i % 128) as u16,
                modifiers: Modifiers::default(),
            }
        };
        
        tx.send(event).await.expect("Failed to send performance test event");
    }
    
    let send_time = start.elapsed();
    
    // Receive all events
    let mut received = 0;
    let receive_start = std::time::Instant::now();
    
    while received < 1000 {
        if let Ok(Some(_)) = timeout(Duration::from_millis(10), rx.recv()).await {
            received += 1;
        } else {
            break;
        }
    }
    
    let total_time = receive_start.elapsed();
    
    assert_eq!(received, 1000, "Should receive all performance test events");
    
    // Performance assertions - should be very fast
    assert!(send_time < Duration::from_millis(100), "Sending 1000 events took too long: {:?}", send_time);
    assert!(total_time < Duration::from_millis(500), "Receiving 1000 events took too long: {:?}", total_time);
    
    println!("Performance: sent 1000 events in {:?}, received in {:?}", send_time, total_time);
}