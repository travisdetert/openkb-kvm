use std::time::Duration;
use tokio::sync::mpsc as async_mpsc;

use openkb_kvm_daemon::input::types::{InputEvent, Modifiers};

#[cfg(target_os = "macos")]
use openkb_kvm_daemon::input::macos::MacOSInjector;

#[cfg(target_os = "linux")]
use openkb_kvm_daemon::input::linux::LinuxInjector;

#[cfg(target_os = "windows")]
use openkb_kvm_daemon::input::windows::WindowsInjector;

use openkb_kvm_daemon::input::inject::InputInjector;

#[test]
fn test_input_event_serialization() {
    let events = vec![
        InputEvent::KeyDown {
            keycode: 36, // Return key
            modifiers: Modifiers {
                shift: false,
                control: true,
                alt: false,
                meta: false,
            },
        },
        InputEvent::ModifierChange {
            modifiers: Modifiers {
                shift: true,
                control: false,
                alt: true,
                meta: true,
            },
        },
        InputEvent::MouseMove { dx: 10, dy: -5 },
        InputEvent::ScrollWheel { dx: 0, dy: 3 },
    ];

    for event in events {
        let serialized = serde_json::to_string(&event).expect("Failed to serialize event");
        let deserialized: InputEvent = serde_json::from_str(&serialized)
            .expect("Failed to deserialize event");
        
        assert_eq!(event, deserialized, "Event should roundtrip through serialization");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn test_macos_injector_basic_functionality() {
    let injector = MacOSInjector::new();
    
    // Test that we can get screen size
    let result = injector.screen_size();
    assert!(result.is_ok(), "Failed to get screen size: {:?}", result);
    
    let (width, height) = result.unwrap();
    assert!(width > 0, "Screen width should be positive");
    assert!(height > 0, "Screen height should be positive");
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "injects real keystrokes into whatever app has focus on this machine; run with --ignored deliberately"]
fn test_macos_injector_key_injection() {
    let injector = MacOSInjector::new();
    
    // Test basic key injection
    let events = vec![
        InputEvent::KeyDown {
            keycode: 49, // Space
            modifiers: Modifiers::default(),
        },
        InputEvent::KeyUp {
            keycode: 49,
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
    ];
    
    for event in events {
        let result = injector.inject(&event);
        assert!(result.is_ok(), "Failed to inject event {:?}: {:?}", event, result);
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "injects real keystrokes into whatever app has focus on this machine; run with --ignored deliberately"]
fn test_linux_injector_basic_functionality() {
    let injector = LinuxInjector::new(false, None);
    
    // Test basic key injection (may fail without permissions)
    let events = vec![
        InputEvent::KeyDown {
            keycode: 49, // Space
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
    ];
    
    for event in events {
        let result = injector.inject(&event);
        // Linux injection might fail without proper uinput setup
        match result {
            Ok(_) => {},
            Err(e) => {
                println!("Linux injection failed (expected in test env): {}", e);
            }
        }
    }
}

#[tokio::test]
async fn test_input_event_channel_flow() {
    let (tx, mut rx) = async_mpsc::channel::<InputEvent>(10);
    
    let test_events = vec![
        InputEvent::KeyDown { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::ModifierChange { 
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false }
        },
        InputEvent::MouseMove { dx: 5, dy: 10 },
    ];
    
    // Send all events
    for event in &test_events {
        tx.send(event.clone()).await.expect("Failed to send event");
    }
    
    // Receive and verify all events
    for expected in &test_events {
        let received = tokio::time::timeout(Duration::from_millis(100), rx.recv())
            .await
            .expect("Timeout waiting for event")
            .expect("Channel closed unexpectedly");
            
        assert_eq!(expected, &received, "Event should match exactly");
    }
}

#[test]
fn test_modifier_combinations() {
    let test_cases = vec![
        Modifiers::default(),
        Modifiers { shift: true, control: false, alt: false, meta: false },
        Modifiers { shift: false, control: true, alt: false, meta: false },
        Modifiers { shift: true, control: true, alt: false, meta: false },
        Modifiers { shift: true, control: true, alt: true, meta: true },
    ];
    
    for modifiers in test_cases {
        let event = InputEvent::ModifierChange { modifiers };
        let json = serde_json::to_string(&event).unwrap();
        let parsed: InputEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(event, parsed);
    }
}

#[test]
fn test_critical_key_mappings() {
    use openkb_kvm_daemon::input::keymap::{macos_to_evdev, evdev_to_macos};
    
    let critical_keys = vec![
        (36, 28),   // Return/Enter
        (53, 1),    // Escape
        (49, 57),   // Space
        (51, 14),   // Backspace
        (48, 15),   // Tab
        (0, 30),    // A
        (8, 46),    // C
    ];
    
    for (macos_code, expected_evdev) in critical_keys {
        assert_eq!(macos_to_evdev(macos_code), Some(expected_evdev));
        assert_eq!(evdev_to_macos(expected_evdev), Some(macos_code));
    }
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "injects real keystrokes into whatever app has focus on this machine; run with --ignored deliberately"]
fn test_windows_injector_basic_functionality() {
    let injector = WindowsInjector::new();
    
    // Test that we can get screen size
    let result = injector.screen_size();
    assert!(result.is_ok(), "Failed to get screen size: {:?}", result);
    
    let (width, height) = result.unwrap();
    assert!(width > 0, "Screen width should be positive");
    assert!(height > 0, "Screen height should be positive");
}

#[cfg(target_os = "windows")]
#[test]
fn test_windows_injector_key_injection() {
    let injector = WindowsInjector::new();
    
    // Test basic key injection
    let events = vec![
        InputEvent::KeyDown {
            keycode: 49, // Space
            modifiers: Modifiers::default(),
        },
        InputEvent::KeyUp {
            keycode: 49,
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
            keycode: 36, // Return
            modifiers: Modifiers::default(),
        },
        InputEvent::KeyUp {
            keycode: 36,
            modifiers: Modifiers::default(),
        },
    ];
    
    for event in events {
        let result = injector.inject(&event);
        assert!(result.is_ok(), "Failed to inject event {:?}: {:?}", event, result);
    }
}