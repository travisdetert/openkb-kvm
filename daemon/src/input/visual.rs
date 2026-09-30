use std::ffi::c_void;
use std::thread;
use std::time::Duration;
use tracing::warn;

type CGError = i32;
type CGDisplayFadeReservationToken = u32;
type CGDisplayFadeInterval = f32;
type CGDisplayBlendFraction = f32;

const CG_ERROR_SUCCESS: CGError = 0;
const CG_DISPLAY_FADE_RESERVATION_INVALID_TOKEN: CGDisplayFadeReservationToken = 0;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGAcquireDisplayFadeReservation(
        seconds: CGDisplayFadeInterval,
        token: *mut CGDisplayFadeReservationToken,
    ) -> CGError;
    fn CGDisplayFade(
        token: CGDisplayFadeReservationToken,
        duration: CGDisplayFadeInterval,
        start_blend: CGDisplayBlendFraction,
        end_blend: CGDisplayBlendFraction,
        red: f32,
        green: f32,
        blue: f32,
        synchronous: i32,
    ) -> CGError;
    fn CGReleaseDisplayFadeReservation(token: CGDisplayFadeReservationToken) -> CGError;
    fn CGCursorIsVisible() -> u32;
}

// CGSSetCursorScale lives in the private SkyLight framework — load via dlopen.
unsafe fn set_cursor_scale(scale: f32) -> bool {
    extern "C" {
        fn dlopen(path: *const u8, mode: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
    }
    const RTLD_LAZY: i32 = 0x1;

    let handle = dlopen(
        b"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight\0".as_ptr(),
        RTLD_LAZY,
    );
    if handle.is_null() {
        return false;
    }

    let main_conn_fn = dlsym(handle, b"CGSMainConnectionID\0".as_ptr());
    let set_scale_fn = dlsym(handle, b"CGSSetCursorScale\0".as_ptr());
    if main_conn_fn.is_null() || set_scale_fn.is_null() {
        return false;
    }

    let cgs_main: extern "C" fn() -> i32 = std::mem::transmute(main_conn_fn);
    let cgs_set_scale: extern "C" fn(i32, f32) = std::mem::transmute(set_scale_fn);

    let cid = cgs_main();
    cgs_set_scale(cid, scale);
    true
}

/// Brief white screen flash to signal focus arrival.
pub fn flash_screen() {
    thread::spawn(|| {
        unsafe {
            let mut token: CGDisplayFadeReservationToken = CG_DISPLAY_FADE_RESERVATION_INVALID_TOKEN;
            let err = CGAcquireDisplayFadeReservation(2.0, &mut token);
            if err != CG_ERROR_SUCCESS || token == CG_DISPLAY_FADE_RESERVATION_INVALID_TOKEN {
                warn!("Failed to acquire display fade reservation: {}", err);
                return;
            }
            crate::timing::mark("flash_start", format_args!(""));

            // Fade in: transparent → translucent white
            let err = CGDisplayFade(token, 0.1, 0.0, 0.15, 1.0, 1.0, 1.0, 1);
            if err != CG_ERROR_SUCCESS {
                warn!("CGDisplayFade (in) failed: {}", err);
                CGReleaseDisplayFadeReservation(token);
                return;
            }

            // Fade out: translucent white → transparent
            let err = CGDisplayFade(token, 0.15, 0.15, 0.0, 1.0, 1.0, 1.0, 1);
            if err != CG_ERROR_SUCCESS {
                warn!("CGDisplayFade (out) failed: {}", err);
            }

            CGReleaseDisplayFadeReservation(token);
        }
    });
}

/// Temporarily enlarge cursor to 3x, then animate back to 1x.
pub fn enlarge_cursor_briefly() {
    thread::spawn(|| {
        unsafe {
            if !set_cursor_scale(3.0) {
                warn!("Failed to load SkyLight cursor scale API");
                return;
            }

            for &scale in &[2.5_f32, 2.0, 1.5, 1.0] {
                thread::sleep(Duration::from_millis(100));
                set_cursor_scale(scale);
            }
        }
    });
}

/// Two strong white pulses to answer "where is my cursor?".
///
/// Deliberately much more assertive than [`flash_screen`]: that one confirms a
/// focus handover the user already initiated and knows about, whereas this one
/// has to catch the eye of someone scanning several displays and not looking
/// at any particular one. A double pulse reads as a signal rather than as a
/// rendering glitch.
pub fn locate_flash() {
    thread::spawn(|| unsafe {
        let mut token: CGDisplayFadeReservationToken = CG_DISPLAY_FADE_RESERVATION_INVALID_TOKEN;
        let err = CGAcquireDisplayFadeReservation(2.0, &mut token);
        if err != CG_ERROR_SUCCESS || token == CG_DISPLAY_FADE_RESERVATION_INVALID_TOKEN {
            warn!("Failed to acquire display fade reservation: {}", err);
            return;
        }

        const PEAK_BLEND: f32 = 0.6;
        for pulse in 0..2 {
            if pulse > 0 {
                thread::sleep(Duration::from_millis(90));
            }
            let err = CGDisplayFade(token, 0.06, 0.0, PEAK_BLEND, 1.0, 1.0, 1.0, 1);
            if err != CG_ERROR_SUCCESS {
                warn!("CGDisplayFade (locate in) failed: {}", err);
                break;
            }
            let err = CGDisplayFade(token, 0.12, PEAK_BLEND, 0.0, 1.0, 1.0, 1.0, 1);
            if err != CG_ERROR_SUCCESS {
                warn!("CGDisplayFade (locate out) failed: {}", err);
                break;
            }
        }

        CGReleaseDisplayFadeReservation(token);
    });
}

/// Timing only: poll until the window server shows the cursor at (x, y) —
/// global display coordinates — and log `cursor_visible`, or give up after a
/// second and log that it never became visible there.
pub fn watch_cursor_arrival(x: i32, y: i32) {
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut polls = 0u32;
        while start.elapsed() < Duration::from_secs(1) {
            polls += 1;
            let visible = unsafe { CGCursorIsVisible() } != 0;
            let at = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
                .ok()
                .and_then(|s| CGEvent::new(s).ok())
                .map(|e| e.location());
            if let Some(p) = at {
                // The pointer may already have moved on from the entry point.
                if visible && ((p.x as i32 - x).abs() < 200 && (p.y as i32 - y).abs() < 200) {
                    crate::timing::mark("cursor_visible", format_args!("polls={}", polls));
                    return;
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        crate::timing::mark("cursor_visible", format_args!("never_within_ms=1000 polls={}", polls));
    });
}
