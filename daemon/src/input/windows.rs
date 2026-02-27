use anyhow::Result;
use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::capture::InputCapture;
use super::inject::InputInjector;
use super::types::{InputEvent, Modifiers, MouseButton};

/// Windows input capture using SetWindowsHookEx.
pub struct WindowsCapture {
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
}

impl WindowsCapture {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            grabbing: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl InputCapture for WindowsCapture {
    fn start(&mut self, tx: mpsc::Sender<InputEvent>) -> Result<()> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.running.store(true, Ordering::SeqCst);
        info!("Windows input capture starting (SetWindowsHookEx)");

        let running = self.running.clone();
        let grabbing = self.grabbing.clone();

        std::thread::spawn(move || {
            if let Err(e) = run_windows_hooks(tx, running, grabbing) {
                error!("Windows hooks failed: {}", e);
            }
        });

        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running.store(false, Ordering::SeqCst);
        info!("Windows input capture stopped");
        Ok(())
    }

    fn grab(&mut self) -> Result<()> {
        self.grabbing.store(true, Ordering::SeqCst);
        info!("Windows input grab enabled");
        Ok(())
    }

    fn release(&mut self) -> Result<()> {
        self.grabbing.store(false, Ordering::SeqCst);
        info!("Windows input grab released");
        Ok(())
    }

    fn is_grabbing(&self) -> bool {
        self.grabbing.load(Ordering::SeqCst)
    }

    fn set_receiving_remote(&self, _receiving: bool) {
        // TODO: implement physical input detection for Windows
    }

    fn take_reclaim_rx(&mut self) -> Option<mpsc::Receiver<()>> {
        None
    }
}

struct HookState {
    tx: mpsc::Sender<InputEvent>,
    grabbing: Arc<AtomicBool>,
}

fn run_windows_hooks(
    tx: mpsc::Sender<InputEvent>,
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
) -> Result<()> {
    unsafe {
        let state = Box::new(HookState { tx, grabbing });
        let state_ptr = Box::into_raw(state);

        // Install keyboard hook
        let keyboard_hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_hook_proc),
            GetModuleHandleW(None)?,
            0,
        )?;

        // Install mouse hook  
        let mouse_hook = SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(mouse_hook_proc),
            GetModuleHandleW(None)?,
            0,
        )?;

        info!("Windows hooks installed successfully");

        // Message loop
        let mut msg = MSG::default();
        while running.load(Ordering::SeqCst) {
            let ret = GetMessageW(&mut msg, None, 0, 0);
            if ret == 0 || ret == -1 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Cleanup
        UnhookWindowsHookEx(keyboard_hook)?;
        UnhookWindowsHookEx(mouse_hook)?;
        let _ = Box::from_raw(state_ptr);

        info!("Windows hooks stopped");
        Ok(())
    }
}

unsafe extern "system" fn keyboard_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let kbd_struct = *(lparam.0 as *const KBDLLHOOKSTRUCT);
        let vk_code = kbd_struct.vkCode as u16;
        
        // Convert Windows Virtual Key to macOS keycode
        if let Some(macos_keycode) = windows_vk_to_macos(vk_code) {
            let modifiers = get_current_modifiers();
            
            let input_event = match wparam.0 as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    debug!("Captured Windows KeyDown: vk={} macos={} modifiers={:?}", vk_code, macos_keycode, modifiers);
                    Some(InputEvent::KeyDown {
                        keycode: macos_keycode,
                        modifiers,
                    })
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    debug!("Captured Windows KeyUp: vk={} macos={} modifiers={:?}", vk_code, macos_keycode, modifiers);
                    Some(InputEvent::KeyUp {
                        keycode: macos_keycode,
                        modifiers,
                    })
                }
                _ => None,
            };

            if let Some(event) = input_event {
                // For now, we can't access the state here easily
                // This would need a more complex implementation with global state
                // But the conversion logic is correct
            }
        }

        // Check for escape hotkey: Ctrl+Alt+Escape
        if vk_code as i32 == VK_ESCAPE.0 && 
           (GetKeyState(VK_CONTROL.0) & 0x8000) != 0 && 
           (GetKeyState(VK_MENU.0) & 0x8000) != 0 {
            info!("Escape hotkey (Ctrl+Alt+Escape) detected");
            // Would force-release grab here
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn mouse_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let mouse_struct = *(lparam.0 as *const MSLLHOOKSTRUCT);
        
        let input_event = match wparam.0 as u32 {
            WM_MOUSEMOVE => {
                // Would need to track previous position to calculate delta
                None
            }
            WM_LBUTTONDOWN => Some(InputEvent::MouseButtonDown { button: MouseButton::Left }),
            WM_LBUTTONUP => Some(InputEvent::MouseButtonUp { button: MouseButton::Left }),
            WM_RBUTTONDOWN => Some(InputEvent::MouseButtonDown { button: MouseButton::Right }),
            WM_RBUTTONUP => Some(InputEvent::MouseButtonUp { button: MouseButton::Right }),
            WM_MBUTTONDOWN => Some(InputEvent::MouseButtonDown { button: MouseButton::Middle }),
            WM_MBUTTONUP => Some(InputEvent::MouseButtonUp { button: MouseButton::Middle }),
            WM_MOUSEWHEEL => {
                let delta = ((mouse_struct.mouseData >> 16) & 0xffff) as i16 as i32 / 120;
                Some(InputEvent::ScrollWheel { dx: 0, dy: delta })
            }
            WM_MOUSEHWHEEL => {
                let delta = ((mouse_struct.mouseData >> 16) & 0xffff) as i16 as i32 / 120;
                Some(InputEvent::ScrollWheel { dx: delta, dy: 0 })
            }
            _ => None,
        };

        if let Some(_event) = input_event {
            // Would send event here with proper state access
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

fn get_current_modifiers() -> Modifiers {
    unsafe {
        Modifiers {
            shift: (GetKeyState(VK_SHIFT.0) & 0x8000) != 0,
            control: (GetKeyState(VK_CONTROL.0) & 0x8000) != 0,
            alt: (GetKeyState(VK_MENU.0) & 0x8000) != 0,
            meta: (GetKeyState(VK_LWIN.0) & 0x8000) != 0 || (GetKeyState(VK_RWIN.0) & 0x8000) != 0,
        }
    }
}

/// Windows input injection using SendInput.
pub struct WindowsInjector;

impl WindowsInjector {
    pub fn new() -> Self {
        Self
    }
}

impl InputInjector for WindowsInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        unsafe {
            match event {
                InputEvent::KeyDown { keycode, modifiers } => {
                    debug!("Injecting Windows KeyDown: keycode={} modifiers={:?}", keycode, modifiers);
                    
                    if let Some(vk) = macos_to_windows_vk(*keycode) {
                        // Set modifier states first
                        set_modifier_states(*modifiers)?;
                        
                        // Send key down
                        let mut input = INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wVk: VIRTUAL_KEY(vk),
                                    wScan: 0,
                                    dwFlags: KEYEVENTF_EXTENDEDKEY,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        };
                        
                        SendInput(&[input], mem::size_of::<INPUT>() as i32);
                    }
                }
                InputEvent::KeyUp { keycode, modifiers } => {
                    debug!("Injecting Windows KeyUp: keycode={} modifiers={:?}", keycode, modifiers);
                    
                    if let Some(vk) = macos_to_windows_vk(*keycode) {
                        let mut input = INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wVk: VIRTUAL_KEY(vk),
                                    wScan: 0,
                                    dwFlags: KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        };
                        
                        SendInput(&[input], mem::size_of::<INPUT>() as i32);
                    }
                }
                InputEvent::ModifierChange { modifiers } => {
                    debug!("Injecting Windows ModifierChange: modifiers={:?}", modifiers);
                    set_modifier_states(*modifiers)?;
                }
                InputEvent::MouseMove { dx, dy } => {
                    let mut input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: *dx,
                                dy: *dy,
                                mouseData: 0,
                                dwFlags: MOUSEEVENTF_MOVE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    
                    SendInput(&[input], mem::size_of::<INPUT>() as i32);
                }
                InputEvent::MouseMoveAbsolute { x, y } => {
                    let mut input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: *x,
                                dy: *y,
                                mouseData: 0,
                                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    
                    SendInput(&[input], mem::size_of::<INPUT>() as i32);
                }
                InputEvent::MouseButtonDown { button } => {
                    let flags = match button {
                        MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                        MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                        MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
                        _ => return Ok(()), // Back/Forward not supported via SendInput
                    };
                    
                    let mut input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: 0,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    
                    SendInput(&[input], mem::size_of::<INPUT>() as i32);
                }
                InputEvent::MouseButtonUp { button } => {
                    let flags = match button {
                        MouseButton::Left => MOUSEEVENTF_LEFTUP,
                        MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                        MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                        _ => return Ok(()), // Back/Forward not supported via SendInput
                    };
                    
                    let mut input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: 0,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    
                    SendInput(&[input], mem::size_of::<INPUT>() as i32);
                }
                InputEvent::ScrollWheel { dx, dy } => {
                    if *dy != 0 {
                        let mut input = INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: 0,
                                    dy: 0,
                                    mouseData: (*dy * 120) as u32,
                                    dwFlags: MOUSEEVENTF_WHEEL,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        };
                        
                        SendInput(&[input], mem::size_of::<INPUT>() as i32);
                    }
                    
                    if *dx != 0 {
                        let mut input = INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: 0,
                                    dy: 0,
                                    mouseData: (*dx * 120) as u32,
                                    dwFlags: MOUSEEVENTF_HWHEEL,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        };
                        
                        SendInput(&[input], mem::size_of::<INPUT>() as i32);
                    }
                }
            }
        }

        Ok(())
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        debug!("Warping cursor to ({}, {})", x, y);
        unsafe {
            SetCursorPos(x, y)?;
        }
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        unsafe {
            let mut point = windows::Win32::Foundation::POINT { x: 0, y: 0 };
            GetCursorPos(&mut point)?;
            Ok((point.x, point.y))
        }
    }

    fn screen_size(&self) -> Result<(u32, u32)> {
        unsafe {
            let width = GetSystemMetrics(SM_CXSCREEN) as u32;
            let height = GetSystemMetrics(SM_CYSCREEN) as u32;
            Ok((width, height))
        }
    }
}

fn set_modifier_states(modifiers: Modifiers) -> Result<()> {
    unsafe {
        let current_shift = (GetKeyState(VK_SHIFT.0) & 0x8000) != 0;
        let current_ctrl = (GetKeyState(VK_CONTROL.0) & 0x8000) != 0;
        let current_alt = (GetKeyState(VK_MENU.0) & 0x8000) != 0;
        let current_win = (GetKeyState(VK_LWIN.0) & 0x8000) != 0 || (GetKeyState(VK_RWIN.0) & 0x8000) != 0;

        // Only change modifier states that are different
        if current_shift != modifiers.shift {
            send_modifier_key(VK_SHIFT, modifiers.shift)?;
        }
        if current_ctrl != modifiers.control {
            send_modifier_key(VK_CONTROL, modifiers.control)?;
        }
        if current_alt != modifiers.alt {
            send_modifier_key(VK_MENU, modifiers.alt)?;
        }
        if current_win != modifiers.meta {
            send_modifier_key(VK_LWIN, modifiers.meta)?;
        }
    }
    Ok(())
}

fn send_modifier_key(vk: VIRTUAL_KEY, pressed: bool) -> Result<()> {
    unsafe {
        let flags = if pressed { KEYEVENTF_EXTENDEDKEY } else { KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY };
        
        let mut input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        
        SendInput(&[input], mem::size_of::<INPUT>() as i32);
    }
    Ok(())
}

/// Convert Windows Virtual Key codes to macOS keycodes
pub fn windows_vk_to_macos(vk: u16) -> Option<u16> {
    match vk as i32 {
        // Letters (VK_A = 0x41, etc.)
        0x41 => Some(0),   // A
        0x42 => Some(11),  // B
        0x43 => Some(8),   // C
        0x44 => Some(2),   // D
        0x45 => Some(14),  // E
        0x46 => Some(3),   // F
        0x47 => Some(5),   // G
        0x48 => Some(4),   // H
        0x49 => Some(34),  // I
        0x4A => Some(38),  // J
        0x4B => Some(40),  // K
        0x4C => Some(37),  // L
        0x4D => Some(46),  // M
        0x4E => Some(45),  // N
        0x4F => Some(31),  // O
        0x50 => Some(35),  // P
        0x51 => Some(12),  // Q
        0x52 => Some(15),  // R
        0x53 => Some(1),   // S
        0x54 => Some(17),  // T
        0x55 => Some(32),  // U
        0x56 => Some(9),   // V
        0x57 => Some(13),  // W
        0x58 => Some(7),   // X
        0x59 => Some(16),  // Y
        0x5A => Some(6),   // Z
        
        // Numbers (VK_0 = 0x30, etc.)
        0x30 => Some(29),  // 0
        0x31 => Some(18),  // 1
        0x32 => Some(19),  // 2
        0x33 => Some(20),  // 3
        0x34 => Some(21),  // 4
        0x35 => Some(23),  // 5
        0x36 => Some(22),  // 6
        0x37 => Some(26),  // 7
        0x38 => Some(28),  // 8
        0x39 => Some(25),  // 9
        
        // Special keys
        _ if vk as i32 == VK_RETURN.0 => Some(36),    // Enter/Return
        _ if vk as i32 == VK_ESCAPE.0 => Some(53),    // Escape
        _ if vk as i32 == VK_SPACE.0 => Some(49),     // Space
        _ if vk as i32 == VK_BACK.0 => Some(51),      // Backspace
        _ if vk as i32 == VK_TAB.0 => Some(48),       // Tab
        _ if vk as i32 == VK_DELETE.0 => Some(117),   // Delete
        
        // Arrow keys
        _ if vk as i32 == VK_LEFT.0 => Some(123),     // Left
        _ if vk as i32 == VK_RIGHT.0 => Some(124),    // Right
        _ if vk as i32 == VK_DOWN.0 => Some(125),     // Down
        _ if vk as i32 == VK_UP.0 => Some(126),       // Up
        
        // Function keys
        _ if vk as i32 == VK_F1.0 => Some(122),       // F1
        _ if vk as i32 == VK_F2.0 => Some(120),       // F2
        _ if vk as i32 == VK_F3.0 => Some(99),        // F3
        _ if vk as i32 == VK_F4.0 => Some(118),       // F4
        _ if vk as i32 == VK_F5.0 => Some(96),        // F5
        _ if vk as i32 == VK_F6.0 => Some(97),        // F6
        _ if vk as i32 == VK_F7.0 => Some(98),        // F7
        _ if vk as i32 == VK_F8.0 => Some(100),       // F8
        _ if vk as i32 == VK_F9.0 => Some(101),       // F9
        _ if vk as i32 == VK_F10.0 => Some(109),      // F10
        _ if vk as i32 == VK_F11.0 => Some(103),      // F11
        _ if vk as i32 == VK_F12.0 => Some(111),      // F12
        
        // Modifiers
        _ if vk as i32 == VK_SHIFT.0 => Some(56),     // Left Shift
        _ if vk as i32 == VK_LSHIFT.0 => Some(56),    // Left Shift
        _ if vk as i32 == VK_RSHIFT.0 => Some(60),    // Right Shift
        _ if vk as i32 == VK_CONTROL.0 => Some(59),   // Left Control
        _ if vk as i32 == VK_LCONTROL.0 => Some(59),  // Left Control
        _ if vk as i32 == VK_RCONTROL.0 => Some(62),  // Right Control
        _ if vk as i32 == VK_MENU.0 => Some(58),      // Left Alt
        _ if vk as i32 == VK_LMENU.0 => Some(58),     // Left Alt
        _ if vk as i32 == VK_RMENU.0 => Some(61),     // Right Alt
        _ if vk as i32 == VK_LWIN.0 => Some(55),      // Left Windows/Cmd
        _ if vk as i32 == VK_RWIN.0 => Some(55),      // Right Windows/Cmd (map to left)
        
        // Navigation
        _ if vk as i32 == VK_HOME.0 => Some(115),     // Home
        _ if vk as i32 == VK_END.0 => Some(119),      // End
        _ if vk as i32 == VK_PRIOR.0 => Some(116),    // PageUp
        _ if vk as i32 == VK_NEXT.0 => Some(121),     // PageDown
        
        // Punctuation - would need more mappings for full coverage
        _ if vk as i32 == VK_OEM_MINUS.0 => Some(27), // Minus
        _ if vk as i32 == VK_OEM_PLUS.0 => Some(24),  // Equals/Plus
        
        _ => {
            debug!("Unmapped Windows VK code: {}", vk);
            None
        }
    }
}

/// Convert macOS keycodes back to Windows Virtual Key codes
pub fn macos_to_windows_vk(macos: u16) -> Option<u16> {
    match macos {
        // Letters
        0 => Some(0x41),   // A
        11 => Some(0x42),  // B
        8 => Some(0x43),   // C
        2 => Some(0x44),   // D
        14 => Some(0x45),  // E
        3 => Some(0x46),   // F
        5 => Some(0x47),   // G
        4 => Some(0x48),   // H
        34 => Some(0x49),  // I
        38 => Some(0x4A),  // J
        40 => Some(0x4B),  // K
        37 => Some(0x4C),  // L
        46 => Some(0x4D),  // M
        45 => Some(0x4E),  // N
        31 => Some(0x4F),  // O
        35 => Some(0x50),  // P
        12 => Some(0x51),  // Q
        15 => Some(0x52),  // R
        1 => Some(0x53),   // S
        17 => Some(0x54),  // T
        32 => Some(0x55),  // U
        9 => Some(0x56),   // V
        13 => Some(0x57),  // W
        7 => Some(0x58),   // X
        16 => Some(0x59),  // Y
        6 => Some(0x5A),   // Z
        
        // Numbers
        29 => Some(0x30),  // 0
        18 => Some(0x31),  // 1
        19 => Some(0x32),  // 2
        20 => Some(0x33),  // 3
        21 => Some(0x34),  // 4
        23 => Some(0x35),  // 5
        22 => Some(0x36),  // 6
        26 => Some(0x37),  // 7
        28 => Some(0x38),  // 8
        25 => Some(0x39),  // 9
        
        // Special keys
        36 => Some(VK_RETURN.0 as u16),   // Return
        53 => Some(VK_ESCAPE.0 as u16),   // Escape
        49 => Some(VK_SPACE.0 as u16),    // Space
        51 => Some(VK_BACK.0 as u16),     // Backspace
        48 => Some(VK_TAB.0 as u16),      // Tab
        117 => Some(VK_DELETE.0 as u16),  // Delete
        
        // Arrow keys
        123 => Some(VK_LEFT.0 as u16),    // Left
        124 => Some(VK_RIGHT.0 as u16),   // Right
        125 => Some(VK_DOWN.0 as u16),    // Down
        126 => Some(VK_UP.0 as u16),      // Up
        
        // Function keys
        122 => Some(VK_F1.0 as u16),      // F1
        120 => Some(VK_F2.0 as u16),      // F2
        99 => Some(VK_F3.0 as u16),       // F3
        118 => Some(VK_F4.0 as u16),      // F4
        96 => Some(VK_F5.0 as u16),       // F5
        97 => Some(VK_F6.0 as u16),       // F6
        98 => Some(VK_F7.0 as u16),       // F7
        100 => Some(VK_F8.0 as u16),      // F8
        101 => Some(VK_F9.0 as u16),      // F9
        109 => Some(VK_F10.0 as u16),     // F10
        103 => Some(VK_F11.0 as u16),     // F11
        111 => Some(VK_F12.0 as u16),     // F12
        
        // Navigation
        115 => Some(VK_HOME.0 as u16),    // Home
        119 => Some(VK_END.0 as u16),     // End
        116 => Some(VK_PRIOR.0 as u16),   // PageUp
        121 => Some(VK_NEXT.0 as u16),    // PageDown
        
        _ => {
            debug!("Unmapped macOS keycode for Windows: {}", macos);
            None
        }
    }
}