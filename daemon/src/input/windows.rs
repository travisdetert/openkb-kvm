use anyhow::Result;
use std::mem;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;
use tracing::{debug, error, info};

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::capture::InputCapture;
use super::inject::InputInjector;
use super::types::{InputEvent, Modifiers, MouseButton};

/// Global state shared with the low-level hook callbacks.
///
/// The `extern "system"` hook procedures are plain C callbacks and cannot carry
/// Rust state, so the installer publishes everything they need here. The hooks
/// run on the dedicated capture thread that installed them, so the only
/// cross-thread access is `grabbing` / `receiving_remote` (flipped by the
/// coordinator) — both atomics.
struct HookGlobals {
    /// Captured physical input is sent here; the coordinator gates forwarding.
    tx: mpsc::Sender<InputEvent>,
    /// True while we are controlling a remote machine (swallow local input).
    grabbing: Arc<AtomicBool>,
    /// True while a remote peer is controlling us (physical input → reclaim).
    receiving_remote: Arc<AtomicBool>,
    /// Fires once when physical input arrives while `receiving_remote`.
    reclaim_tx: mpsc::Sender<()>,
    /// Last absolute cursor position, for computing relative mouse deltas.
    last_x: AtomicI32,
    last_y: AtomicI32,
    has_last: AtomicBool,
}

static HOOK_GLOBALS: OnceLock<HookGlobals> = OnceLock::new();

/// Windows input capture using low-level keyboard/mouse hooks (SetWindowsHookEx).
pub struct WindowsCapture {
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
    receiving_remote: Arc<AtomicBool>,
    reclaim_tx: mpsc::Sender<()>,
    reclaim_rx: Option<mpsc::Receiver<()>>,
}

impl WindowsCapture {
    pub fn new() -> Self {
        let (reclaim_tx, reclaim_rx) = mpsc::channel(4);
        Self {
            running: Arc::new(AtomicBool::new(false)),
            grabbing: Arc::new(AtomicBool::new(false)),
            receiving_remote: Arc::new(AtomicBool::new(false)),
            reclaim_tx,
            reclaim_rx: Some(reclaim_rx),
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

        // Publish hook state. Capture is started once per daemon lifetime; if it
        // were ever restarted, the original channel would remain in use.
        let _ = HOOK_GLOBALS.set(HookGlobals {
            tx,
            grabbing: self.grabbing.clone(),
            receiving_remote: self.receiving_remote.clone(),
            reclaim_tx: self.reclaim_tx.clone(),
            last_x: AtomicI32::new(0),
            last_y: AtomicI32::new(0),
            has_last: AtomicBool::new(false),
        });

        let running = self.running.clone();
        std::thread::spawn(move || {
            if let Err(e) = run_windows_hooks(running) {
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

    fn set_receiving_remote(&self, receiving: bool) {
        self.receiving_remote.store(receiving, Ordering::SeqCst);
    }

    fn take_reclaim_rx(&mut self) -> Option<mpsc::Receiver<()>> {
        self.reclaim_rx.take()
    }
}

fn run_windows_hooks(running: Arc<AtomicBool>) -> Result<()> {
    unsafe {
        let hmodule = GetModuleHandleW(None)?;
        let hinstance = HINSTANCE(hmodule.0);

        // Install low-level keyboard and mouse hooks.
        let keyboard_hook =
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), hinstance, 0)?;
        let mouse_hook =
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), hinstance, 0)?;

        info!("Windows hooks installed successfully");

        // Pump messages so the hooks fire. GetMessageW returns 0 on WM_QUIT and
        // -1 on error; otherwise dispatch normally.
        let mut msg = MSG::default();
        while running.load(Ordering::SeqCst) {
            let ret = GetMessageW(&mut msg, None, 0, 0);
            if ret.0 == 0 || ret.0 == -1 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(keyboard_hook);
        let _ = UnhookWindowsHookEx(mouse_hook);
        info!("Windows hooks stopped");
        Ok(())
    }
}

/// Convert a `MSLLHOOKSTRUCT.mouseData` value into a wheel-notch delta. The
/// high word is a signed count of WHEEL_DELTA (120) units.
pub fn wheel_delta(mouse_data: u32) -> i32 {
    (((mouse_data >> 16) & 0xffff) as i16 as i32) / 120
}

/// Compute a relative mouse delta from the previous absolute position. Returns
/// `None` when there is no prior sample or the cursor did not move.
pub fn relative_delta(last: Option<(i32, i32)>, cur: (i32, i32)) -> Option<(i32, i32)> {
    match last {
        Some((lx, ly)) if (cur.0 - lx, cur.1 - ly) != (0, 0) => Some((cur.0 - lx, cur.1 - ly)),
        _ => None,
    }
}

/// Signal a focus reclaim if a remote peer is currently controlling us. Called
/// for any physical (non-injected) input. Fires once, then clears the flag so
/// the coordinator isn't spammed.
unsafe fn maybe_reclaim(g: &HookGlobals) {
    if g.receiving_remote.load(Ordering::SeqCst) {
        g.receiving_remote.store(false, Ordering::SeqCst);
        let _ = g.reclaim_tx.try_send(());
    }
}

/// Which virtual keys are down, to tell Windows' auto-repeat from a press.
static KEY_IS_DOWN: [std::sync::atomic::AtomicBool; 256] = [const { std::sync::atomic::AtomicBool::new(false) }; 256];

unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(g) = HOOK_GLOBALS.get() {
            let kbd = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let injected = (kbd.flags.0 & LLKHF_INJECTED.0) != 0;

            // Injected events (our own SendInput on the controlled machine) pass
            // straight through — never capture or swallow them.
            if !injected {
                let vk = kbd.vkCode as u16;
                let msg = wparam.0 as u32;
                let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;

                maybe_reclaim(g);

                // Escape hotkey: Ctrl+Alt+Esc force-releases the grab. The 1s
                // watchdog in the coordinator reconciles focus state. Swallow the
                // key and do not forward it to the peer.
                if is_down && vk == VK_ESCAPE.0 && modifier_down(VK_CONTROL) && modifier_down(VK_MENU)
                {
                    info!("Escape hotkey (Ctrl+Alt+Escape) — force releasing grab");
                    g.grabbing.store(false, Ordering::SeqCst);
                    return LRESULT(1);
                }

                if let Some(key) = crate::input::types::MediaKey::from_windows_vk(vk) {
                    // Media keys travel as their own event (input::media).
                    let down = is_down;
                    if down || msg == WM_KEYUP || msg == WM_SYSKEYUP {
                        let _ = g.tx.try_send(InputEvent::MediaKey { key, down });
                    }
                } else if let Some(keycode) = windows_vk_to_macos(vk) {
                    let modifiers = current_modifiers();
                    // A key-down for a key already down is Windows' auto-repeat:
                    // never forwarded — the driven machine repeats held keys at
                    // its own settings (ADR 0047). Still swallowed below.
                    let slot = &KEY_IS_DOWN[(vk as usize) & 0xFF];
                    let repeat = if is_down { slot.swap(true, Ordering::Relaxed) } else { slot.store(false, Ordering::Relaxed); false };
                    let event = if is_down && repeat {
                        None
                    } else if is_down {
                        Some(InputEvent::KeyDown { keycode, modifiers })
                    } else if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                        Some(InputEvent::KeyUp { keycode, modifiers })
                    } else {
                        None
                    };
                    if let Some(event) = event {
                        let _ = g.tx.try_send(event);
                    }
                }

                // While grabbing, swallow the event so it doesn't reach local apps.
                if g.grabbing.load(Ordering::SeqCst) {
                    return LRESULT(1);
                }
            }
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(g) = HOOK_GLOBALS.get() {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let injected = (ms.flags & LLMHF_INJECTED) != 0;

            if !injected {
                maybe_reclaim(g);

                let event = match wparam.0 as u32 {
                    WM_MOUSEMOVE => {
                        // Compute a relative delta from the previous absolute position.
                        let (x, y) = (ms.pt.x, ms.pt.y);
                        let had_last = g.has_last.swap(true, Ordering::SeqCst);
                        let last_x = g.last_x.swap(x, Ordering::SeqCst);
                        let last_y = g.last_y.swap(y, Ordering::SeqCst);
                        let last = if had_last { Some((last_x, last_y)) } else { None };
                        relative_delta(last, (x, y)).map(|(dx, dy)| InputEvent::MouseMove { dx, dy })
                    }
                    WM_LBUTTONDOWN => Some(InputEvent::MouseButtonDown { button: MouseButton::Left }),
                    WM_LBUTTONUP => Some(InputEvent::MouseButtonUp { button: MouseButton::Left }),
                    WM_RBUTTONDOWN => Some(InputEvent::MouseButtonDown { button: MouseButton::Right }),
                    WM_RBUTTONUP => Some(InputEvent::MouseButtonUp { button: MouseButton::Right }),
                    WM_MBUTTONDOWN => Some(InputEvent::MouseButtonDown { button: MouseButton::Middle }),
                    WM_MBUTTONUP => Some(InputEvent::MouseButtonUp { button: MouseButton::Middle }),
                    WM_MOUSEWHEEL => Some(InputEvent::ScrollWheel {
                        dx: 0,
                        dy: wheel_delta(ms.mouseData),
                    }),
                    WM_MOUSEHWHEEL => Some(InputEvent::ScrollWheel {
                        dx: wheel_delta(ms.mouseData),
                        dy: 0,
                    }),
                    _ => None,
                };

                if let Some(event) = event {
                    let _ = g.tx.try_send(event);
                }

                if g.grabbing.load(Ordering::SeqCst) {
                    return LRESULT(1);
                }
            }
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

/// Whether a modifier virtual key is currently held down.
unsafe fn modifier_down(vk: VIRTUAL_KEY) -> bool {
    (GetKeyState(vk.0 as i32) as i32 & 0x8000) != 0
}

fn current_modifiers() -> Modifiers {
    unsafe {
        Modifiers {
            shift: modifier_down(VK_SHIFT),
            control: modifier_down(VK_CONTROL),
            alt: modifier_down(VK_MENU),
            meta: modifier_down(VK_LWIN) || modifier_down(VK_RWIN),
        }
    }
}

/// Windows input injection using SendInput.
pub struct WindowsInjector {
    /// Smooth-scroll remainders, vertical and horizontal (`input::scroll`).
    scroll: std::sync::Mutex<(crate::input::scroll::WheelAxis, crate::input::scroll::WheelAxis)>,
}

impl WindowsInjector {
    pub fn new() -> Self {
        Self { scroll: Default::default() }
    }
}

impl InputInjector for WindowsInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        unsafe {
            match event {
                InputEvent::MediaKey { key, down } => {
                    // Windows has no brightness virtual key; those are dropped.
                    if let Some(vk) = key.windows_vk() {
                        let flags = if *down { KEYEVENTF_EXTENDEDKEY } else { KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY };
                        let input = INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wVk: VIRTUAL_KEY(vk),
                                    wScan: 0,
                                    dwFlags: flags,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        };
                        SendInput(&[input], mem::size_of::<INPUT>() as i32);
                    }
                }
                InputEvent::KeyDown { keycode, modifiers } => {
                    debug!(target: "openkb_keys", "Injecting Windows KeyDown: keycode={} modifiers={:?}", keycode, modifiers);
                    
                    if let Some(vk) = macos_to_windows_vk(*keycode) {
                        // Set modifier states first
                        set_modifier_states(*modifiers)?;
                        
                        // Send key down
                        let input = INPUT {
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
                    debug!(target: "openkb_keys", "Injecting Windows KeyUp: keycode={} modifiers={:?}", keycode, modifiers);
                    
                    if let Some(vk) = macos_to_windows_vk(*keycode) {
                        let input = INPUT {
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
                    debug!(target: "openkb_keys", "Injecting Windows ModifierChange: modifiers={:?}", modifiers);
                    set_modifier_states(*modifiers)?;
                }
                InputEvent::MouseMove { dx, dy } => {
                    let input = INPUT {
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
                    let input = INPUT {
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
                    
                    let input = INPUT {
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
                    
                    let input = INPUT {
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
                InputEvent::ScrollWheel { dx, dy } | InputEvent::ScrollSmooth { dx, dy } => {
                    // Wheel data is in 1/120 notch, so a trackpad's points go out
                    // at full resolution (ADR 0026).
                    let smooth = matches!(event, InputEvent::ScrollSmooth { .. });
                    let ((vy, _), (vx, _)) = {
                        let mut axes = self.scroll.lock().map_err(|_| anyhow::anyhow!("scroll state poisoned"))?;
                        let (v, h) = &mut *axes;
                        if smooth { (v.smooth(*dy), h.smooth(*dx)) } else { (v.wheel(*dy), h.wheel(*dx)) }
                    };
                    for (amount, flag) in [(vy, MOUSEEVENTF_WHEEL), (vx, MOUSEEVENTF_HWHEEL)] {
                        if amount == 0 {
                            continue;
                        }
                        let input = INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: 0,
                                    dy: 0,
                                    mouseData: amount as u32,
                                    dwFlags: flag,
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
        let current_shift = modifier_down(VK_SHIFT);
        let current_ctrl = modifier_down(VK_CONTROL);
        let current_alt = modifier_down(VK_MENU);
        let current_win = modifier_down(VK_LWIN) || modifier_down(VK_RWIN);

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
        
        let input = INPUT {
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
    match vk {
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
        _ if vk == VK_RETURN.0 => Some(36),    // Enter/Return
        _ if vk == VK_ESCAPE.0 => Some(53),    // Escape
        _ if vk == VK_SPACE.0 => Some(49),     // Space
        _ if vk == VK_BACK.0 => Some(51),      // Backspace
        _ if vk == VK_TAB.0 => Some(48),       // Tab
        _ if vk == VK_DELETE.0 => Some(117),   // Delete
        
        // Arrow keys
        _ if vk == VK_LEFT.0 => Some(123),     // Left
        _ if vk == VK_RIGHT.0 => Some(124),    // Right
        _ if vk == VK_DOWN.0 => Some(125),     // Down
        _ if vk == VK_UP.0 => Some(126),       // Up
        
        // Function keys
        _ if vk == VK_F1.0 => Some(122),       // F1
        _ if vk == VK_F2.0 => Some(120),       // F2
        _ if vk == VK_F3.0 => Some(99),        // F3
        _ if vk == VK_F4.0 => Some(118),       // F4
        _ if vk == VK_F5.0 => Some(96),        // F5
        _ if vk == VK_F6.0 => Some(97),        // F6
        _ if vk == VK_F7.0 => Some(98),        // F7
        _ if vk == VK_F8.0 => Some(100),       // F8
        _ if vk == VK_F9.0 => Some(101),       // F9
        _ if vk == VK_F10.0 => Some(109),      // F10
        _ if vk == VK_F11.0 => Some(103),      // F11
        _ if vk == VK_F12.0 => Some(111),      // F12
        _ if vk == VK_SNAPSHOT.0 => Some(105), // Print Screen ↔ F13 (ADR 0046)
        
        // Modifiers
        _ if vk == VK_SHIFT.0 => Some(56),     // Left Shift
        _ if vk == VK_LSHIFT.0 => Some(56),    // Left Shift
        _ if vk == VK_RSHIFT.0 => Some(60),    // Right Shift
        _ if vk == VK_CONTROL.0 => Some(59),   // Left Control
        _ if vk == VK_LCONTROL.0 => Some(59),  // Left Control
        _ if vk == VK_RCONTROL.0 => Some(62),  // Right Control
        _ if vk == VK_MENU.0 => Some(58),      // Left Alt
        _ if vk == VK_LMENU.0 => Some(58),     // Left Alt
        _ if vk == VK_RMENU.0 => Some(61),     // Right Alt
        _ if vk == VK_LWIN.0 => Some(55),      // Left Windows/Cmd
        _ if vk == VK_RWIN.0 => Some(55),      // Right Windows/Cmd (map to left)
        
        // Navigation
        _ if vk == VK_HOME.0 => Some(115),     // Home
        _ if vk == VK_END.0 => Some(119),      // End
        _ if vk == VK_PRIOR.0 => Some(116),    // PageUp
        _ if vk == VK_NEXT.0 => Some(121),     // PageDown
        _ if vk == VK_INSERT.0 => Some(114),   // Insert ↔ Help

        // Keypad. Windows has already applied NumLock: with it off these keys
        // arrive as Home/End/arrows, so the numpad codes always mean digits.
        _ if vk == VK_NUMPAD0.0 => Some(82),
        _ if vk == VK_NUMPAD1.0 => Some(83),
        _ if vk == VK_NUMPAD2.0 => Some(84),
        _ if vk == VK_NUMPAD3.0 => Some(85),
        _ if vk == VK_NUMPAD4.0 => Some(86),
        _ if vk == VK_NUMPAD5.0 => Some(87),
        _ if vk == VK_NUMPAD6.0 => Some(88),
        _ if vk == VK_NUMPAD7.0 => Some(89),
        _ if vk == VK_NUMPAD8.0 => Some(91),
        _ if vk == VK_NUMPAD9.0 => Some(92),
        _ if vk == VK_DECIMAL.0 => Some(65),
        _ if vk == VK_MULTIPLY.0 => Some(67),
        _ if vk == VK_ADD.0 => Some(69),
        _ if vk == VK_DIVIDE.0 => Some(75),
        _ if vk == VK_SUBTRACT.0 => Some(78),
        _ if vk == VK_NUMLOCK.0 => Some(71),   // NumLock ↔ Clear
        
        // Punctuation - would need more mappings for full coverage
        _ if vk == VK_OEM_MINUS.0 => Some(27), // Minus
        _ if vk == VK_OEM_PLUS.0 => Some(24),  // Equals/Plus
        _ if vk == VK_OEM_1.0 => Some(41),     // Semicolon
        _ if vk == VK_OEM_7.0 => Some(39),     // Quote
        _ if vk == VK_OEM_3.0 => Some(50),     // Grave
        _ if vk == VK_OEM_4.0 => Some(33),     // LeftBracket
        _ if vk == VK_OEM_6.0 => Some(30),     // RightBracket
        _ if vk == VK_OEM_5.0 => Some(42),     // Backslash
        _ if vk == VK_OEM_COMMA.0 => Some(43), // Comma
        _ if vk == VK_OEM_PERIOD.0 => Some(47), // Period
        _ if vk == VK_OEM_2.0 => Some(44),     // Slash
        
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
        105 => Some(VK_SNAPSHOT.0 as u16), // F13 ↔ Print Screen (ADR 0046)
        
        // Navigation
        115 => Some(VK_HOME.0 as u16),    // Home
        119 => Some(VK_END.0 as u16),     // End
        116 => Some(VK_PRIOR.0 as u16),   // PageUp
        121 => Some(VK_NEXT.0 as u16),    // PageDown
        114 => Some(VK_INSERT.0 as u16),  // Help ↔ Insert

        // Punctuation (US positions; the receiver's layout gives the character)
        27 => Some(VK_OEM_MINUS.0 as u16),  // Minus
        24 => Some(VK_OEM_PLUS.0 as u16),   // Equals
        41 => Some(VK_OEM_1.0 as u16),      // Semicolon
        39 => Some(VK_OEM_7.0 as u16),      // Quote
        50 => Some(VK_OEM_3.0 as u16),      // Grave
        33 => Some(VK_OEM_4.0 as u16),      // LeftBracket
        30 => Some(VK_OEM_6.0 as u16),      // RightBracket
        42 => Some(VK_OEM_5.0 as u16),      // Backslash
        43 => Some(VK_OEM_COMMA.0 as u16),  // Comma
        47 => Some(VK_OEM_PERIOD.0 as u16), // Period
        44 => Some(VK_OEM_2.0 as u16),      // Slash

        // Keypad: a numpad virtual key types its digit whatever NumLock says.
        82 => Some(VK_NUMPAD0.0 as u16),
        83 => Some(VK_NUMPAD1.0 as u16),
        84 => Some(VK_NUMPAD2.0 as u16),
        85 => Some(VK_NUMPAD3.0 as u16),
        86 => Some(VK_NUMPAD4.0 as u16),
        87 => Some(VK_NUMPAD5.0 as u16),
        88 => Some(VK_NUMPAD6.0 as u16),
        89 => Some(VK_NUMPAD7.0 as u16),
        91 => Some(VK_NUMPAD8.0 as u16),
        92 => Some(VK_NUMPAD9.0 as u16),
        65 => Some(VK_DECIMAL.0 as u16),
        67 => Some(VK_MULTIPLY.0 as u16),
        69 => Some(VK_ADD.0 as u16),
        75 => Some(VK_DIVIDE.0 as u16),
        76 => Some(VK_RETURN.0 as u16),   // keypad Enter
        78 => Some(VK_SUBTRACT.0 as u16),
        81 => Some(VK_OEM_PLUS.0 as u16), // keypad = (PC keypads have none)
        71 => Some(VK_NUMLOCK.0 as u16),  // Clear ↔ NumLock
        
        _ => {
            debug!(target: "openkb_keys", "Unmapped macOS keycode for Windows: {}", macos);
            None
        }
    }
}