use std::ffi::c_void;
use std::thread;
use std::time::Duration;
use tracing::warn;

type CGError = i32;

const CG_ERROR_SUCCESS: CGError = 0;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGCursorIsVisible() -> u32;
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> CGError;
    fn CGGetDisplayTransferByTable(
        display: u32,
        capacity: u32,
        red: *mut f32,
        green: *mut f32,
        blue: *mut f32,
        sample_count: *mut u32,
    ) -> CGError;
    fn CGSetDisplayTransferByTable(
        display: u32,
        table_size: u32,
        red: *const f32,
        green: *const f32,
        blue: *const f32,
    ) -> CGError;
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

/// One display's gamma tables, as found before a flash.
struct Gamma {
    display: u32,
    red: Vec<f32>,
    green: Vec<f32>,
    blue: Vec<f32>,
}

impl Gamma {
    /// Every active display's current tables. Displays that will not report
    /// one are skipped (they simply do not flash).
    fn capture_all() -> Vec<Gamma> {
        let mut ids = [0u32; 16];
        let mut n = 0u32;
        if unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) } != CG_ERROR_SUCCESS {
            return Vec::new();
        }
        ids[..n as usize]
            .iter()
            .filter_map(|&display| {
                const CAP: usize = 1024;
                let (mut r, mut g, mut b) = (vec![0f32; CAP], vec![0f32; CAP], vec![0f32; CAP]);
                let mut count = 0u32;
                let err = unsafe {
                    CGGetDisplayTransferByTable(
                        display, CAP as u32, r.as_mut_ptr(), g.as_mut_ptr(), b.as_mut_ptr(), &mut count,
                    )
                };
                if err != CG_ERROR_SUCCESS || count == 0 {
                    return None;
                }
                for t in [&mut r, &mut g, &mut b] {
                    t.truncate(count as usize);
                }
                Some(Gamma { display, red: r, green: g, blue: b })
            })
            .collect()
    }

    /// Blend this display's tables `amount` of the way towards white.
    fn whiten(&self, amount: f32) {
        let lift = |t: &[f32]| t.iter().map(|v| v + (1.0 - v) * amount).collect::<Vec<f32>>();
        let (r, g, b) = (lift(&self.red), lift(&self.green), lift(&self.blue));
        unsafe {
            CGSetDisplayTransferByTable(self.display, r.len() as u32, r.as_ptr(), g.as_ptr(), b.as_ptr());
        }
    }

    /// Put back exactly what was there — Night Shift, calibration and all.
    fn restore(&self) {
        unsafe {
            CGSetDisplayTransferByTable(
                self.display,
                self.red.len() as u32,
                self.red.as_ptr(),
                self.green.as_ptr(),
                self.blue.as_ptr(),
            );
        }
    }
}

/// White pulses on every display, each `(rise_ms, peak, fall_ms)`, with
/// `gap_ms` between pulses. Drawn by stepping the gamma tables each frame.
///
/// This replaced `CGDisplayFade`, which newer macOS rejects (error 1006 on
/// macOS 26: no flash at all) and which first needs a fade reservation. The
/// gamma table takes effect on the next refresh, so the flash starts in the
/// same frame as the cursor that was placed just before it. Returns false if
/// no display would take a gamma table.
fn gamma_pulses(pulses: &[(u64, f32, u64)], gap_ms: u64) -> bool {
    let displays = Gamma::capture_all();
    if displays.is_empty() {
        return false;
    }
    const FRAME: Duration = Duration::from_millis(8);
    let set = |a: f32| displays.iter().for_each(|d| d.whiten(a));
    crate::timing::mark("flash_start", format_args!("displays={}", displays.len()));
    for (i, &(rise_ms, peak, fall_ms)) in pulses.iter().enumerate() {
        if i > 0 {
            thread::sleep(Duration::from_millis(gap_ms));
        }
        let rise = (rise_ms / 8).max(1);
        for step in 1..=rise {
            set(peak * step as f32 / rise as f32);
            thread::sleep(FRAME);
        }
        let fall = (fall_ms / 8).max(1);
        for step in (0..fall).rev() {
            set(peak * step as f32 / fall as f32);
            thread::sleep(FRAME);
        }
    }
    displays.iter().for_each(Gamma::restore);
    true
}

/// Brief white screen flash to signal focus arrival. Returns immediately.
pub fn flash_screen() {
    thread::spawn(|| {
        if !gamma_pulses(&[(100, 0.15, 150)], 0) {
            warn!("No display accepted a gamma table; no arrival flash");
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
    thread::spawn(|| {
        if !gamma_pulses(&[(60, 0.6, 120), (60, 0.6, 120)], 90) {
            warn!("No display accepted a gamma table; no locate flash");
        }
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
