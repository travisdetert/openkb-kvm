use openkb_kvm_daemon::input::types::{InputEvent, Modifiers};

#[cfg(target_os = "windows")]
mod windows_tests {
    use super::*;
    use openkb_kvm_daemon::input::windows::{WindowsInjector, windows_vk_to_macos, macos_to_windows_vk};
    use openkb_kvm_daemon::input::inject::InputInjector;

    #[test]
    fn test_windows_vk_to_macos_mappings() {
        let test_cases = vec![
            // Letters
            (0x41, 0),   // VK_A → macOS A
            (0x42, 11),  // VK_B → macOS B  
            (0x43, 8),   // VK_C → macOS C
            (0x44, 2),   // VK_D → macOS D
            (0x45, 14),  // VK_E → macOS E
            
            // Numbers
            (0x30, 29),  // VK_0 → macOS 0
            (0x31, 18),  // VK_1 → macOS 1
            (0x32, 19),  // VK_2 → macOS 2
            
            // Special keys
            (0x0D, 36),  // VK_RETURN → macOS Return
            (0x1B, 53),  // VK_ESCAPE → macOS Escape
            (0x20, 49),  // VK_SPACE → macOS Space
            (0x08, 51),  // VK_BACK → macOS Backspace
            (0x09, 48),  // VK_TAB → macOS Tab
            (0x2E, 117), // VK_DELETE → macOS Delete
            
            // Arrow keys
            (0x25, 123), // VK_LEFT → macOS Left
            (0x27, 124), // VK_RIGHT → macOS Right
            (0x28, 125), // VK_DOWN → macOS Down
            (0x26, 126), // VK_UP → macOS Up
            
            // Function keys
            (0x70, 122), // VK_F1 → macOS F1
            (0x71, 120), // VK_F2 → macOS F2
            (0x7B, 111), // VK_F12 → macOS F12
        ];

        for (vk_code, expected_macos) in test_cases {
            assert_eq!(
                windows_vk_to_macos(vk_code), 
                Some(expected_macos),
                "Windows VK 0x{:02X} should map to macOS {}", 
                vk_code, 
                expected_macos
            );
        }
    }

    #[test]
    fn test_macos_to_windows_vk_mappings() {
        let test_cases = vec![
            // Letters
            (0, 0x41),   // macOS A → VK_A
            (8, 0x43),   // macOS C → VK_C
            (9, 0x56),   // macOS V → VK_V
            
            // Numbers
            (18, 0x31),  // macOS 1 → VK_1
            (29, 0x30),  // macOS 0 → VK_0
            
            // Critical keys
            (36, 0x0D),  // macOS Return → VK_RETURN
            (53, 0x1B),  // macOS Escape → VK_ESCAPE
            (49, 0x20),  // macOS Space → VK_SPACE
            (51, 0x08),  // macOS Backspace → VK_BACK
            (48, 0x09),  // macOS Tab → VK_TAB
        ];

        for (macos_code, expected_vk) in test_cases {
            assert_eq!(
                macos_to_windows_vk(macos_code), 
                Some(expected_vk),
                "macOS keycode {} should map to Windows VK 0x{:02X}", 
                macos_code, 
                expected_vk
            );
        }
    }

    #[test]
    fn test_windows_vk_roundtrip() {
        let test_keycodes = vec![
            0x41, 0x43, 0x56, // A, C, V
            0x0D, 0x1B, 0x20, // Return, Escape, Space
            0x31, 0x32, 0x30, // 1, 2, 0
        ];

        for vk in test_keycodes {
            if let Some(macos_code) = windows_vk_to_macos(vk) {
                let back_to_vk = macos_to_windows_vk(macos_code);
                assert_eq!(
                    back_to_vk, 
                    Some(vk),
                    "Roundtrip failed: VK 0x{:02X} → macOS {} → VK {:?}",
                    vk, macos_code, back_to_vk
                );
            }
        }
    }

    #[test]
    fn test_windows_injector_creation() {
        let injector = WindowsInjector::new();
        
        // Test that injector can be created without error
        let screen_result = injector.screen_size();
        
        // In CI/test environments without GUI, this might fail, but shouldn't panic
        match screen_result {
            Ok((width, height)) => {
                assert!(width > 0, "Screen width should be positive");
                assert!(height > 0, "Screen height should be positive");
                println!("Windows screen size: {}x{}", width, height);
            }
            Err(e) => {
                println!("Windows screen size failed (expected in headless env): {}", e);
            }
        }
    }

    #[test]
    fn test_windows_key_injection_api() {
        let injector = WindowsInjector::new();
        
        // Test that injection API calls don't panic (may fail without GUI)
        let test_events = vec![
            InputEvent::KeyDown {
                keycode: 49, // Space
                modifiers: Modifiers::default(),
            },
            InputEvent::KeyUp {
                keycode: 49,
                modifiers: Modifiers::default(),
            },
            InputEvent::KeyDown {
                keycode: 36, // Return
                modifiers: Modifiers {
                    shift: false,
                    control: true,
                    alt: false,
                    meta: false,
                },
            },
            InputEvent::ModifierChange {
                modifiers: Modifiers::default(),
            },
        ];
        
        for event in test_events {
            let result = injector.inject(&event);
            // May fail in test environment, but shouldn't panic
            match result {
                Ok(_) => {
                    println!("Windows injection succeeded for {:?}", event);
                }
                Err(e) => {
                    println!("Windows injection failed (expected in test env): {}", e);
                }
            }
        }
    }

    #[test]
    fn test_windows_special_key_mappings() {
        let special_keys = vec![
            (36, 0x0D),  // Return → VK_RETURN
            (53, 0x1B),  // Escape → VK_ESCAPE
            (49, 0x20),  // Space → VK_SPACE
            (48, 0x09),  // Tab → VK_TAB
            (51, 0x08),  // Backspace → VK_BACK
            (117, 0x2E), // Delete → VK_DELETE
            (123, 0x25), // Left → VK_LEFT
            (124, 0x27), // Right → VK_RIGHT
            (125, 0x28), // Down → VK_DOWN
            (126, 0x26), // Up → VK_UP
        ];

        for (macos_code, expected_vk) in special_keys {
            assert_eq!(
                macos_to_windows_vk(macos_code),
                Some(expected_vk),
                "macOS {} should map to Windows VK 0x{:02X}",
                macos_code,
                expected_vk
            );
            
            assert_eq!(
                windows_vk_to_macos(expected_vk),
                Some(macos_code),
                "Windows VK 0x{:02X} should map to macOS {}",
                expected_vk,
                macos_code
            );
        }
    }

    #[test]
    fn test_wheel_delta_parsing() {
        use openkb_kvm_daemon::input::windows::wheel_delta;
        // One notch up: high word = +120.
        assert_eq!(wheel_delta(120u32 << 16), 1);
        // One notch down: high word = -120 (0xFF88 as i16).
        assert_eq!(wheel_delta(((-120i16 as u16) as u32) << 16), -1);
        // Three notches up.
        assert_eq!(wheel_delta(360u32 << 16), 3);
        // No movement.
        assert_eq!(wheel_delta(0), 0);
    }

    #[test]
    fn test_relative_delta_computation() {
        use openkb_kvm_daemon::input::windows::relative_delta;
        // No prior sample → no event.
        assert_eq!(relative_delta(None, (100, 100)), None);
        // Movement → delta.
        assert_eq!(relative_delta(Some((100, 100)), (110, 90)), Some((10, -10)));
        // No movement → no event (avoids spamming zero-deltas).
        assert_eq!(relative_delta(Some((100, 100)), (100, 100)), None);
    }

    #[test]
    fn test_windows_modifier_combinations() {
        let injector = WindowsInjector::new();
        
        // Test various modifier combinations
        let modifier_tests = vec![
            Modifiers::default(),
            Modifiers { shift: true, control: false, alt: false, meta: false },
            Modifiers { shift: false, control: true, alt: false, meta: false },
            Modifiers { shift: false, control: false, alt: true, meta: false },
            Modifiers { shift: false, control: false, alt: false, meta: true },
            Modifiers { shift: true, control: true, alt: false, meta: false },
            Modifiers { shift: true, control: true, alt: true, meta: true },
        ];

        for modifiers in modifier_tests {
            let event = InputEvent::ModifierChange { modifiers };
            let result = injector.inject(&event);
            
            // Should not panic even if injection fails in test environment
            match result {
                Ok(_) => {
                    println!("Windows modifier injection OK: {:?}", modifiers);
                }
                Err(e) => {
                    println!("Windows modifier injection failed: {}", e);
                }
            }
        }
    }
}

// Conditional compilation tests that work on all platforms
#[test]
fn test_cross_platform_event_compatibility() {
    // Test that events can be created and serialized on any platform
    let events = vec![
        InputEvent::KeyDown { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::KeyUp { keycode: 36, modifiers: Modifiers::default() },
        InputEvent::ModifierChange { 
            modifiers: Modifiers { shift: true, control: false, alt: false, meta: false }
        },
    ];

    for event in events {
        let json = serde_json::to_string(&event).unwrap();
        let parsed: InputEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(event, parsed);
    }
}

#[test]
fn test_platform_agnostic_keycode_ranges() {
    // Test that common keycodes are in reasonable ranges
    let test_keycodes = vec![
        36,  // Return
        53,  // Escape 
        49,  // Space
        0,   // A
        8,   // C
        123, // Left arrow
    ];

    for keycode in test_keycodes {
        // All platforms should handle these common keycodes
        assert!(keycode < 256, "Keycode should be in reasonable range");
        
        let event = InputEvent::KeyDown { 
            keycode, 
            modifiers: Modifiers::default() 
        };
        
        // Should serialize without error
        let json = serde_json::to_string(&event).unwrap();
        let _parsed: InputEvent = serde_json::from_str(&json).unwrap();
    }
}