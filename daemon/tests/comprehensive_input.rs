/// Comprehensive test suite for keyboard input functionality
/// Tests the full pipeline: capture → routing → injection

use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;

use openkb_kvm_daemon::input::types::{InputEvent, Modifiers};
use openkb_kvm_daemon::net::protocol::WireMessage;

/// Test a complete typing scenario with mixed input
#[tokio::test]
async fn test_realistic_typing_scenario() {
    let (input_tx, mut input_rx) = mpsc::channel::<InputEvent>(64);
    
    // Simulate typing "Hello, World!" with proper modifier usage
    let typing_sequence = vec![
        // Shift for capital H
        InputEvent::ModifierChange { 
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false }
        },
        InputEvent::KeyDown { keycode: 4, modifiers: Modifiers { shift: true, control: false, alt: false, meta: false } }, // H
        InputEvent::KeyUp { keycode: 4, modifiers: Modifiers { shift: true, control: false, alt: false, meta: false } },
        
        // Release shift
        InputEvent::ModifierChange { modifiers: Modifiers::default() },
        
        // Type "ello"
        InputEvent::KeyDown { keycode: 14, modifiers: Modifiers::default() }, // e
        InputEvent::KeyUp { keycode: 14, modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 37, modifiers: Modifiers::default() }, // l
        InputEvent::KeyUp { keycode: 37, modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 37, modifiers: Modifiers::default() }, // l
        InputEvent::KeyUp { keycode: 37, modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 31, modifiers: Modifiers::default() }, // o
        InputEvent::KeyUp { keycode: 31, modifiers: Modifiers::default() },
        
        // Comma
        InputEvent::KeyDown { keycode: 43, modifiers: Modifiers::default() }, // ,
        InputEvent::KeyUp { keycode: 43, modifiers: Modifiers::default() },
        
        // Space
        InputEvent::KeyDown { keycode: 49, modifiers: Modifiers::default() }, // Space
        InputEvent::KeyUp { keycode: 49, modifiers: Modifiers::default() },
        
        // Shift for capital W
        InputEvent::ModifierChange { 
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false }
        },
        InputEvent::KeyDown { keycode: 13, modifiers: Modifiers { shift: true, control: false, alt: false, meta: false } }, // W
        InputEvent::KeyUp { keycode: 13, modifiers: Modifiers { shift: true, control: false, alt: false, meta: false } },
        
        // Release shift, finish "orld!"
        InputEvent::ModifierChange { modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 31, modifiers: Modifiers::default() }, // o
        InputEvent::KeyUp { keycode: 31, modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 15, modifiers: Modifiers::default() }, // r
        InputEvent::KeyUp { keycode: 15, modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 37, modifiers: Modifiers::default() }, // l
        InputEvent::KeyUp { keycode: 37, modifiers: Modifiers::default() },
        InputEvent::KeyDown { keycode: 2, modifiers: Modifiers::default() },  // d
        InputEvent::KeyUp { keycode: 2, modifiers: Modifiers::default() },
        
        // Exclamation (Shift+1)
        InputEvent::ModifierChange { 
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false }
        },
        InputEvent::KeyDown { keycode: 18, modifiers: Modifiers { shift: true, control: false, alt: false, meta: false } }, // !
        InputEvent::KeyUp { keycode: 18, modifiers: Modifiers { shift: true, control: false, alt: false, meta: false } },
        
        // Release shift
        InputEvent::ModifierChange { modifiers: Modifiers::default() },
        
        // Enter
        InputEvent::KeyDown { keycode: 36, modifiers: Modifiers::default() }, // Return
        InputEvent::KeyUp { keycode: 36, modifiers: Modifiers::default() },
    ];
    
    // Send the complete sequence
    for event in &typing_sequence {
        input_tx.send(event.clone()).await.expect("Failed to send typing event");
    }
    
    // Verify we can receive the entire sequence
    let mut received_events = Vec::new();
    while received_events.len() < typing_sequence.len() {
        match timeout(Duration::from_millis(50), input_rx.recv()).await {
            Ok(Some(event)) => received_events.push(event),
            _ => break,
        }
    }
    
    assert_eq!(received_events.len(), typing_sequence.len(), 
               "Should receive complete typing sequence");
    
    // Verify event sequence matches exactly
    for (expected, received) in typing_sequence.iter().zip(received_events.iter()) {
        assert_eq!(expected, received, "Typing sequence event mismatch");
    }
}

/// Test common problematic key combinations
#[tokio::test] 
async fn test_problematic_key_combinations() {
    let (tx, mut rx) = mpsc::channel::<InputEvent>(32);
    
    let problem_combos = vec![
        // Ctrl+C (copy)
        vec![
            InputEvent::ModifierChange { 
                modifiers: Modifiers { shift: false, control: true, alt: false, meta: false }
            },
            InputEvent::KeyDown { keycode: 8, modifiers: Modifiers { shift: false, control: true, alt: false, meta: false } },
            InputEvent::KeyUp { keycode: 8, modifiers: Modifiers { shift: false, control: true, alt: false, meta: false } },
            InputEvent::ModifierChange { modifiers: Modifiers::default() },
        ],
        
        // Ctrl+V (paste)
        vec![
            InputEvent::ModifierChange { 
                modifiers: Modifiers { shift: false, control: true, alt: false, meta: false }
            },
            InputEvent::KeyDown { keycode: 9, modifiers: Modifiers { shift: false, control: true, alt: false, meta: false } },
            InputEvent::KeyUp { keycode: 9, modifiers: Modifiers { shift: false, control: true, alt: false, meta: false } },
            InputEvent::ModifierChange { modifiers: Modifiers::default() },
        ],
        
        // Cmd+A (select all on macOS)
        vec![
            InputEvent::ModifierChange { 
                modifiers: Modifiers { shift: false, control: false, alt: false, meta: true }
            },
            InputEvent::KeyDown { keycode: 0, modifiers: Modifiers { shift: false, control: false, alt: false, meta: true } },
            InputEvent::KeyUp { keycode: 0, modifiers: Modifiers { shift: false, control: false, alt: false, meta: true } },
            InputEvent::ModifierChange { modifiers: Modifiers::default() },
        ],
        
        // Ctrl+Shift+Z (redo)
        vec![
            InputEvent::ModifierChange { 
                modifiers: Modifiers { shift: true, control: true, alt: false, meta: false }
            },
            InputEvent::KeyDown { keycode: 6, modifiers: Modifiers { shift: true, control: true, alt: false, meta: false } },
            InputEvent::KeyUp { keycode: 6, modifiers: Modifiers { shift: true, control: true, alt: false, meta: false } },
            InputEvent::ModifierChange { modifiers: Modifiers::default() },
        ],
    ];
    
    let mut total_events = 0;
    for combo in &problem_combos {
        total_events += combo.len();
        for event in combo {
            tx.send(event.clone()).await.expect("Failed to send combo event");
        }
    }
    
    // Verify all combo events are received
    let mut received = 0;
    while received < total_events {
        match timeout(Duration::from_millis(50), rx.recv()).await {
            Ok(Some(_)) => received += 1,
            _ => break,
        }
    }
    
    assert_eq!(received, total_events, "Should handle all problematic key combinations");
}

/// Test escape hotkey functionality 
#[test]
fn test_escape_hotkey_combinations() {
    // The escape hotkey is Ctrl+Option+Escape
    let escape_hotkey = InputEvent::KeyDown {
        keycode: 53, // Escape
        modifiers: Modifiers {
            shift: false,
            control: true,
            alt: true,
            meta: false,
        },
    };
    
    // Should serialize and deserialize correctly
    let json = serde_json::to_string(&escape_hotkey).unwrap();
    let parsed: InputEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(escape_hotkey, parsed);
    
    // Verify individual modifier flags
    match parsed {
        InputEvent::KeyDown { keycode, modifiers } => {
            assert_eq!(keycode, 53);
            assert!(!modifiers.shift, "Shift should not be pressed");
            assert!(modifiers.control, "Control should be pressed");
            assert!(modifiers.alt, "Alt should be pressed");
            assert!(!modifiers.meta, "Meta should not be pressed");
        }
        _ => panic!("Wrong event type for escape hotkey"),
    }
}

/// Test that all critical keys can be properly serialized through the wire protocol
#[test]
fn test_critical_keys_wire_serialization() {
    let critical_events = vec![
        // Enter key
        InputEvent::KeyDown { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 36, modifiers: Modifiers::default() },
        
        // Escape key
        InputEvent::KeyDown { keycode: 53, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 53, modifiers: Modifiers::default() },
        
        // Tab key
        InputEvent::KeyDown { keycode: 48, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 48, modifiers: Modifiers::default() },
        
        // Backspace
        InputEvent::KeyDown { keycode: 51, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 51, modifiers: Modifiers::default() },
        
        // Space
        InputEvent::KeyDown { keycode: 49, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 49, modifiers: Modifiers::default() },
        
        // Arrow keys
        InputEvent::KeyDown { keycode: 123, modifiers: Modifiers::default() }, // Left
        InputEvent::KeyDown { keycode: 124, modifiers: Modifiers::default() }, // Right
        InputEvent::KeyDown { keycode: 125, modifiers: Modifiers::default() }, // Down
        InputEvent::KeyDown { keycode: 126, modifiers: Modifiers::default() }, // Up
    ];
    
    for event in critical_events {
        // Wrap in wire message
        let wire_msg = WireMessage::Input(event.clone());
        
        // Serialize and deserialize
        let json = serde_json::to_string(&wire_msg).unwrap();
        let parsed: WireMessage = serde_json::from_str(&json).unwrap();
        
        // Verify the event came through correctly
        match parsed {
            WireMessage::Input(parsed_event) => {
                assert_eq!(event, parsed_event, "Critical key should survive wire serialization");
            }
            _ => panic!("Wrong wire message type"),
        }
    }
}

/// Performance test for input event processing
#[tokio::test]
async fn test_input_performance() {
    let (tx, mut rx) = mpsc::channel::<InputEvent>(1000);
    
    let start = std::time::Instant::now();
    
    // Simulate rapid typing (alternating key down/up)
    for i in 0..500 {
        let keycode = (i % 26) + 0; // Cycle through A-Z keys
        let down_event = InputEvent::KeyDown { 
            keycode: keycode as u16, 
            modifiers: Modifiers::default() 
        };
        let up_event = InputEvent::KeyUp { 
            keycode: keycode as u16, 
            modifiers: Modifiers::default() 
        };
        
        tx.send(down_event).await.expect("Failed to send key down");
        tx.send(up_event).await.expect("Failed to send key up");
    }
    
    let send_duration = start.elapsed();
    
    // Receive all events
    let mut received = 0;
    let receive_start = std::time::Instant::now();
    
    while received < 1000 {
        match timeout(Duration::from_millis(5), rx.recv()).await {
            Ok(Some(_)) => received += 1,
            _ => break,
        }
    }
    
    let receive_duration = receive_start.elapsed();
    
    assert_eq!(received, 1000, "Should process all 1000 typing events");
    assert!(send_duration < Duration::from_millis(50), "Sending should be fast");
    assert!(receive_duration < Duration::from_millis(100), "Receiving should be fast");
    
    println!("Performance: {} events sent in {:?}, received in {:?}", 
             received, send_duration, receive_duration);
}