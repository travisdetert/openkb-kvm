//! Full-screen flash for Windows.
//!
//! Windows has no equivalent of macOS's `CGDisplayFade`, so the flash is a
//! layered window stretched over the whole virtual desktop and faded in and out
//! by changing its alpha. It is created and destroyed per flash rather than
//! kept around, because a permanently-alive topmost window is a liability: it
//! shows up in alt-tab implementations, capture tools and screen readers for
//! the 99.9% of the time it is invisible.
//!
//! Three window styles do the real work here:
//! `WS_EX_TRANSPARENT` makes it click-through, `WS_EX_NOACTIVATE` stops it
//! stealing focus from whatever the user is typing into, and `WS_EX_TOOLWINDOW`
//! keeps it out of the taskbar and alt-tab.

use std::thread;
use std::time::Duration;

use tracing::warn;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
    PeekMessageW, RegisterClassW, SetLayeredWindowAttributes, ShowWindow, TranslateMessage,
    LWA_ALPHA, MSG, PM_REMOVE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS_NAME: windows::core::PCWSTR = w!("OpenKbKvmLocateFlash");

/// Peak opacity of the flash, 0-255.
const PEAK_ALPHA: u8 = 150;

/// Steps in each fade ramp. Enough to read as a fade rather than a blink.
const FADE_STEPS: u8 = 10;

/// Delay between alpha steps.
const STEP_DELAY: Duration = Duration::from_millis(8);

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Register the window class once per process. Re-registering the same class
/// name fails, so a repeat registration is not treated as an error.
fn ensure_class_registered() -> bool {
    use std::sync::OnceLock;
    static REGISTERED: OnceLock<bool> = OnceLock::new();

    *REGISTERED.get_or_init(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            warn!("Locate flash: GetModuleHandleW failed");
            return false;
        };

        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            // White fill; the layered alpha is what makes it a flash.
            hbrBackground: CreateSolidBrush(COLORREF(0x00FF_FFFF)),
            ..Default::default()
        };

        let ok = RegisterClassW(&class) != 0;
        if !ok {
            warn!("Locate flash: RegisterClassW failed");
        }
        ok
    })
}

/// Pump any messages the flash window has queued.
///
/// The window is created on this thread, so it owns the message queue and
/// nothing else will service it. Skipping this makes the window unresponsive
/// to the system and the fade visibly stutters.
unsafe fn pump_messages() {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// Two white pulses across every display, to answer "where is my cursor?".
pub fn locate_flash() {
    thread::spawn(|| unsafe {
        if !ensure_class_registered() {
            return;
        }

        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let instance: HINSTANCE = module.into();

        // Cover the whole virtual desktop, so the flash reaches the display the
        // user is actually looking at rather than only the primary one.
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if width <= 0 || height <= 0 {
            warn!("Locate flash: virtual screen has no size");
            return;
        }

        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!(""),
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(&instance),
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(e) => {
                warn!("Locate flash: CreateWindowExW failed: {}", e);
                return;
            }
        };

        // Start fully transparent so showing the window doesn't blink at full
        // opacity before the first fade step lands.
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);

        for pulse in 0..2 {
            if pulse > 0 {
                thread::sleep(Duration::from_millis(90));
            }
            for step in 1..=FADE_STEPS {
                let alpha = (PEAK_ALPHA as u32 * step as u32 / FADE_STEPS as u32) as u8;
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
                pump_messages();
                thread::sleep(STEP_DELAY);
            }
            for step in (0..FADE_STEPS).rev() {
                let alpha = (PEAK_ALPHA as u32 * step as u32 / FADE_STEPS as u32) as u8;
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
                pump_messages();
                thread::sleep(STEP_DELAY);
            }
        }

        let _ = DestroyWindow(hwnd);
        pump_messages();
    });
}

/// Windows has no cursor-scaling API comparable to macOS's private
/// `CGSSetCursorScale`; the pointer size is a system-wide accessibility
/// setting. The flash alone has to carry the gesture here.
pub fn enlarge_cursor_briefly() {}
