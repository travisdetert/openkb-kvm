use anyhow::Result;
use core_foundation::base::TCFType;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::display::{CGDisplay, CGPoint};
use foreign_types_shared::ForeignType;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use super::capture::InputCapture;
use super::inject::InputInjector;
use super::types::{InputEvent, Modifiers, MouseButton};

/// Magic value set on CGEventSourceUserData for injected (forwarded) events.
/// Physical hardware events have userData=0, so we can distinguish them.
const INJECTED_EVENT_TAG: i64 = 0x4F4B_4B56_4D00; // "OKKVM\0"

/// NX_SYSDEFINED: the event type macOS uses for media keys.
const NX_SYSDEFINED: u64 = 14;
/// kCGEventSourceUserData, where injected events carry INJECTED_EVENT_TAG.
const SOURCE_USER_DATA_FIELD: u32 = 42;

/// Media keys on macOS. Their payload lives in the `NSEvent` view of a
/// system-defined event (`subtype` 8, `data1`), which CoreGraphics does not
/// expose, so this goes through the Objective-C runtime — the only way; the
/// key tables themselves are platform-neutral (`input::media`).
mod media_macos {
    use std::ffi::c_void;

    use crate::input::media::{decode_macos_aux, encode_macos_aux};
    use crate::input::types::MediaKey;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}
    extern "C" {
        fn objc_getClass(name: *const u8) -> *mut c_void;
        fn sel_registerName(name: *const u8) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
        fn CGEventPost(tap: u32, event: *mut c_void);
    }

    /// `objc_msgSend`, looked up rather than declared: each call casts it to the
    /// exact signature of the method it sends (required on arm64), and another
    /// module already declares it with a variadic signature.
    fn msg_send_ptr() -> *const c_void {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        unsafe { dlsym(RTLD_DEFAULT, b"objc_msgSend\0".as_ptr()) as *const c_void }
    }

    const AUX_CONTROL_BUTTONS: i16 = 8;
    const SYSTEM_DEFINED: usize = 14;

    /// The media key a system-defined event carries, if it is one.
    pub unsafe fn decode(cg_event: *mut c_void) -> Option<(MediaKey, bool)> {
        let pool = objc_autoreleasePoolPush();
        let msg_id: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(msg_send_ptr());
        let msg_i16: extern "C" fn(*mut c_void, *mut c_void) -> i16 = std::mem::transmute(msg_send_ptr());
        let msg_isize: extern "C" fn(*mut c_void, *mut c_void) -> isize = std::mem::transmute(msg_send_ptr());
        let ns = msg_id(
            objc_getClass(b"NSEvent\0".as_ptr()),
            sel_registerName(b"eventWithCGEvent:\0".as_ptr()),
            cg_event,
        );
        let out = if ns.is_null() || msg_i16(ns, sel_registerName(b"subtype\0".as_ptr())) != AUX_CONTROL_BUTTONS {
            None
        } else {
            decode_macos_aux(msg_isize(ns, sel_registerName(b"data1\0".as_ptr())) as i64)
        };
        objc_autoreleasePoolPop(pool);
        out
    }

    /// Post a media key press or release, tagged as ours.
    pub unsafe fn post(key: MediaKey, down: bool) -> anyhow::Result<()> {
        let pool = objc_autoreleasePoolPush();
        type Make = extern "C" fn(
            *mut c_void, *mut c_void, usize, Point, usize, f64, isize, *mut c_void, i16, isize, isize,
        ) -> *mut c_void;
        let make: Make = std::mem::transmute(msg_send_ptr());
        let msg_ptr: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(msg_send_ptr());
        let ns = make(
            objc_getClass(b"NSEvent\0".as_ptr()),
            sel_registerName(b"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:\0".as_ptr()),
            SYSTEM_DEFINED,
            Point { x: 0.0, y: 0.0 },
            if down { 0xA00 } else { 0xB00 },
            0.0,
            0,
            std::ptr::null_mut(),
            AUX_CONTROL_BUTTONS,
            encode_macos_aux(key, down) as isize,
            -1,
        );
        let result = if ns.is_null() {
            Err(anyhow::anyhow!("could not create media key event"))
        } else {
            let cg = msg_ptr(ns, sel_registerName(b"CGEvent\0".as_ptr()));
            if cg.is_null() {
                Err(anyhow::anyhow!("media key event has no CGEvent"))
            } else {
                CGEventSetIntegerValueField(cg, super::SOURCE_USER_DATA_FIELD, super::INJECTED_EVENT_TAG);
                CGEventPost(0, cg); // kCGHIDEventTap
                Ok(())
            }
        };
        objc_autoreleasePoolPop(pool);
        result
    }
}

/// The desktop as the KVM sees it: the union of every active display, in points.
///
/// Returned as `(origin_x, origin_y, width, height)` in global CoreGraphics
/// coordinates, where the main display's top-left is (0, 0) and a display to its
/// left or above has negative coordinates.
///
/// The KVM used to see only the main display. A Mac with a second monitor to the
/// right of its main one had its "right edge" at the seam between its own two
/// displays: a slow push crossed to the next machine there, a fast one slid onto
/// the second monitor, and the real outer edge never crossed at all.
pub fn desktop_bounds() -> (i32, i32, u32, u32) {
    let rects = display_rects();
    if rects.is_empty() {
        let b = CGDisplay::main().bounds();
        return (0, 0, b.size.width as u32, b.size.height as u32);
    }
    union_bounds(&rects)
}

/// Every active display's rect `(x, y, width, height)` in global points.
pub fn display_rects() -> Vec<(f64, f64, f64, f64)> {
    CGDisplay::active_displays()
        .unwrap_or_default()
        .into_iter()
        .map(|id| {
            let b = CGDisplay::new(id).bounds();
            (b.origin.x, b.origin.y, b.size.width, b.size.height)
        })
        .collect()
}

/// How close to a display's edge the cursor counts as on it. Matches the edge
/// detector's deadzone (screen::edge::DEADZONE_PX).
const OUTER_EDGE_PX: i32 = 5;

/// Move a cursor that sits against an OUTER edge of its display onto the matching
/// edge of the desktop's bounding box.
///
/// The desktop is the bounding box of every display, and edge detection looks at
/// that box's edges. When displays differ in size the box has corners no display
/// covers: a 1080-tall monitor beside a 1152-tall main display can never put
/// the cursor on the box's bottom edge, so a machine placed below that monitor was
/// unreachable. An edge is outer when no other display continues past it at that
/// point; an edge shared with another local display is left alone, so it still
/// never crosses. `rects` and `p` are desktop-local (box top-left at 0, 0).
pub fn project_to_desktop_edge(
    rects: &[(i32, i32, i32, i32)],
    (px, py): (i32, i32),
    (w, h): (i32, i32),
) -> (i32, i32) {
    let covered = |x: i32, y: i32| rects.iter().any(|&(rx, ry, rw, rh)| x >= rx && x < rx + rw && y >= ry && y < ry + rh);
    let Some(&(rx, ry, rw, rh)) = rects
        .iter()
        .find(|&&(rx, ry, rw, rh)| px >= rx && px < rx + rw && py >= ry && py < ry + rh)
    else {
        return (px, py);
    };
    let (mut x, mut y) = (px, py);
    if py >= ry + rh - OUTER_EDGE_PX && !covered(px, ry + rh) {
        y = h - 1;
    } else if py <= ry + OUTER_EDGE_PX && !covered(px, ry - 1) {
        y = 0;
    }
    if px >= rx + rw - OUTER_EDGE_PX && !covered(rx + rw, py) {
        x = w - 1;
    } else if px <= rx + OUTER_EDGE_PX && !covered(rx - 1, py) {
        x = 0;
    }
    (x, y)
}

/// Bounding box of display rects `(x, y, width, height)`.
pub fn union_bounds(rects: &[(f64, f64, f64, f64)]) -> (i32, i32, u32, u32) {
    let min_x = rects.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
    let min_y = rects.iter().map(|r| r.1).fold(f64::INFINITY, f64::min);
    let max_x = rects.iter().map(|r| r.0 + r.2).fold(f64::NEG_INFINITY, f64::max);
    let max_y = rects.iter().map(|r| r.1 + r.3).fold(f64::NEG_INFINITY, f64::max);
    (min_x as i32, min_y as i32, (max_x - min_x) as u32, (max_y - min_y) as u32)
}

/// When reclaim detection was last armed (control arrived from a peer).
static RECLAIM_ARMED_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Event-tap health, reported every few seconds by `tap_health` — counted in the
/// callback (which must not block, so must not log) and read elsewhere.
static TAP_SLOWEST_US: AtomicU64 = AtomicU64::new(0);
static TAP_DROPPED: AtomicU64 = AtomicU64::new(0);
static TAP_TIMEOUTS: AtomicU64 = AtomicU64::new(0);

/// A callback slower than this is worth reporting: macOS starts delaying input
/// long before it gives up on the tap.
const TAP_SLOW: Duration = Duration::from_millis(20);

/// Report tap trouble — timeouts, dropped events, slow callbacks — from its own
/// thread, every `period`, only when there was some.
fn tap_health(running: Arc<AtomicBool>, period: Duration) {
    std::thread::Builder::new()
        .name("tap-health".into())
        .spawn(move || {
            while running.load(Ordering::SeqCst) {
                std::thread::sleep(period);
                let slowest = TAP_SLOWEST_US.swap(0, Ordering::Relaxed);
                let dropped = TAP_DROPPED.swap(0, Ordering::Relaxed);
                let timeouts = TAP_TIMEOUTS.swap(0, Ordering::Relaxed);
                if timeouts > 0 || dropped > 0 || slowest >= TAP_SLOW.as_micros() as u64 {
                    warn!(
                        "CGEventTap health (last {:?}): disabled by timeout {}x (re-enabled), \
                         {} events dropped, slowest callback {:.1} ms",
                        period, timeouts, dropped, slowest as f64 / 1000.0
                    );
                }
            }
        })
        .ok();
}

/// How long after control arrives pointer movement is not taken as the local user
/// returning. Placing the arriving cursor is a warp, and macOS reports the jump as
/// an untagged mouse move — on an older MacBook about 250 ms later, after the 100 ms the
/// coordinator already waits — so control bounced straight back to the sender.
/// Clicks and keys still reclaim at once, and a person taking over moves for
/// longer than this.
const RECLAIM_MOVE_GRACE: Duration = Duration::from_millis(500);

/// Does this local event mean the local user is taking the machine back?
pub fn reclaims(event: &InputEvent, since_armed: Duration) -> bool {
    !(matches!(event, InputEvent::MouseMove { .. }) && since_armed < RECLAIM_MOVE_GRACE)
}

fn arm_reclaim(receiving: bool) {
    if receiving {
        if let Ok(mut at) = RECLAIM_ARMED_AT.lock() {
            *at = Some(Instant::now());
        }
    }
}

/// A cursor warp made while input is grabbed, not yet seen in an event.
///
/// macOS reports the jump of `CGWarpMouseCursorPosition` in the DELTA fields of
/// the next mouse event, as if the user had flung the mouse. The coordinator warps
/// to the screen centre the moment it grabs, so that artefact arrived as the very
/// first forwarded move: a crossing at the bottom-left edge sent (+1014, -574),
/// the peer's virtual cursor left its screen at once, and control bounced
/// straight back. The capture strips it (SDL handles the same quirk this way).
static PENDING_WARP: Mutex<Option<(i32, i32, Instant)>> = Mutex::new(None);

/// A pending warp older than this is stale — no mouse event carried it.
const WARP_ARTEFACT_WINDOW: Duration = Duration::from_millis(500);

/// Remove a warp's jump from the delta of the first event after it.
///
/// Only strips when the event actually carries the jump: each warped axis must
/// point the same way and cover at least half the warp. An event that doesn't
/// (the OS already absorbed it) passes through untouched rather than being
/// pushed the opposite way.
pub fn strip_warp(dx: i32, dy: i32, wx: i32, wy: i32) -> (i32, i32) {
    let carries = |d: i32, w: i32| w == 0 || (d.signum() == w.signum() && d.abs() * 2 >= w.abs());
    if (wx, wy) != (0, 0) && carries(dx, wx) && carries(dy, wy) {
        (dx - wx, dy - wy)
    } else {
        (dx, dy)
    }
}

/// macOS input capture using CGEventTap.
pub struct MacOSCapture {
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
    /// Set to true when a remote peer is forwarding input to us.
    /// Physical input detected while this is true triggers a reclaim signal.
    receiving_remote: Arc<AtomicBool>,
    /// Fires once when local physical input is detected while receiving remote input.
    reclaim_tx: mpsc::Sender<()>,
    pub reclaim_rx: Option<mpsc::Receiver<()>>,
}

impl MacOSCapture {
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

    /// Mark that a remote peer is now forwarding input to us.
    pub fn set_receiving_remote(&self, receiving: bool) {
        arm_reclaim(receiving);
        self.receiving_remote.store(receiving, Ordering::SeqCst);
    }

    /// Get a clone of the grabbing flag to share with the injector.
    pub fn grab_state(&self) -> Arc<AtomicBool> {
        self.grabbing.clone()
    }
}

impl InputCapture for MacOSCapture {
    fn start(&mut self, tx: mpsc::Sender<InputEvent>) -> Result<()> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.running.store(true, Ordering::SeqCst);
        info!("macOS input capture starting (CGEventTap)");
        allow_background_cursor_hiding();
        tap_health(self.running.clone(), Duration::from_secs(5));

        let running = self.running.clone();
        let grabbing = self.grabbing.clone();
        let receiving_remote = self.receiving_remote.clone();
        let reclaim_tx = self.reclaim_tx.clone();

        std::thread::spawn(move || {
            run_event_tap(tx, running, grabbing, receiving_remote, reclaim_tx);
        });

        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running.store(false, Ordering::SeqCst);
        info!("macOS input capture stopped");
        Ok(())
    }

    fn grab(&mut self) -> Result<()> {
        if self.grabbing.load(Ordering::SeqCst) {
            return Ok(()); // Already grabbing — avoid double hide
        }
        self.grabbing.store(true, Ordering::SeqCst);
        apply_cursor(CursorOp::Hide);
        info!("macOS input grab enabled (cursor frozen and hidden)");
        Ok(())
    }

    fn release(&mut self) -> Result<()> {
        if !self.grabbing.load(Ordering::SeqCst) {
            return Ok(()); // Not grabbing — avoid unbalanced show
        }
        self.grabbing.store(false, Ordering::SeqCst);
        apply_cursor(CursorOp::Show);
        info!("macOS input grab released (cursor shown and reconnected)");
        Ok(())
    }

    fn is_grabbing(&self) -> bool {
        self.grabbing.load(Ordering::SeqCst)
    }

    fn set_receiving_remote(&self, receiving: bool) {
        arm_reclaim(receiving);
        self.receiving_remote.store(receiving, Ordering::SeqCst);
    }

    fn take_reclaim_rx(&mut self) -> Option<mpsc::Receiver<()>> {
        self.reclaim_rx.take()
    }
}

/// Continuously re-hide the cursor. Called every 16ms while grabbing.
/// Counteracts any macOS behavior that silently re-shows the cursor.
pub unsafe fn rehide_cursor() {
    apply_cursor(CursorOp::Rehide);
}

/// Let this background process hide the cursor.
///
/// macOS applies `CGDisplayHideCursor` only for the frontmost app; from a
/// background daemon it is ignored, so while this machine drove another one
/// its own cursor stayed on screen and it was hard to tell which cursor was
/// live. Every macOS KVM (Barrier, Synergy, Deskflow) sets the window-server
/// connection property `SetsCursorInBackground` to lift that — undocumented,
/// but stable for well over a decade, and there is no public way to hide the
/// system cursor from the background. Looked up at runtime: if a future macOS
/// drops it, this logs and the daemon carries on as before.
fn allow_background_cursor_hiding() {
    use std::ffi::c_void;
    extern "C" {
        fn dlopen(path: *const u8, mode: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const u8, encoding: u32) -> *const c_void;
        static kCFBooleanTrue: *const c_void;
    }
    const RTLD_LAZY: i32 = 0x1;
    const UTF8: u32 = 0x0800_0100;
    unsafe {
        let sky = dlopen(b"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight\0".as_ptr(), RTLD_LAZY);
        let main_conn = if sky.is_null() { std::ptr::null_mut() } else { dlsym(sky, b"CGSMainConnectionID\0".as_ptr()) };
        let set_prop = if sky.is_null() { std::ptr::null_mut() } else { dlsym(sky, b"CGSSetConnectionProperty\0".as_ptr()) };
        if main_conn.is_null() || set_prop.is_null() {
            warn!("Cannot hide the cursor from the background on this macOS (SkyLight call missing); it will stay visible while driving another machine");
            return;
        }
        let main_conn: extern "C" fn() -> i32 = std::mem::transmute(main_conn);
        let set_prop: extern "C" fn(i32, i32, *const c_void, *const c_void) -> i32 = std::mem::transmute(set_prop);
        let key = CFStringCreateWithCString(std::ptr::null(), b"SetsCursorInBackground\0".as_ptr(), UTF8);
        let cid = main_conn();
        let err = set_prop(cid, cid, key, kCFBooleanTrue);
        if err == 0 {
            info!("Cursor can be hidden while this daemon is in the background");
        } else {
            warn!("SetsCursorInBackground refused (error {}); the cursor may stay visible while driving another machine", err);
        }
    }
}

/// A change to the cursor's visibility or its link to the mouse.
#[derive(Clone, Copy)]
enum CursorOp {
    /// Freeze and hide it (a grab).
    Hide,
    /// Hide it again, without touching the mouse link.
    Rehide,
    /// Show it and reconnect it to the mouse (a release).
    Show,
}

/// Apply a cursor change. Called from the coordinator, which runs on the
/// process's main thread (`#[tokio::main]` polls it there) — the only place
/// `CGDisplayHideCursor` and friends take effect reliably. For a while the
/// coordinator ran elsewhere (clipboard promises, since removed — ADR 0019)
/// and the controlling Mac's cursor stayed visible after a crossing.
fn apply_cursor(op: CursorOp) {
    // macOS counts hides: the cursor reappears only after as many shows. The
    // grab re-hides every 16 ms (macOS re-shows it behind our back), so count
    // every hide and undo them all on release — one show would leave the
    // cursor hidden after coming home.
    static HIDES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    unsafe {
        let display = CGDisplay::main().id;
        match op {
            CursorOp::Hide => {
                ffi::CGAssociateMouseAndMouseCursorPosition(0);
                ffi::CGDisplayHideCursor(display);
                HIDES.fetch_add(1, Ordering::SeqCst);
            }
            CursorOp::Rehide => {
                ffi::CGDisplayHideCursor(display);
                HIDES.fetch_add(1, Ordering::SeqCst);
            }
            CursorOp::Show => {
                let hides = HIDES.swap(0, Ordering::SeqCst).max(1);
                for _ in 0..hides {
                    ffi::CGDisplayShowCursor(display);
                }
                ffi::CGAssociateMouseAndMouseCursorPosition(1);
            }
        }
    }
}

// Raw FFI declarations for CGEventTap functions not exposed by core-graphics 0.24.
mod ffi {
    use core_foundation::mach_port::CFMachPortRef;
    use core_foundation::runloop::CFRunLoopSourceRef;
    use std::ffi::c_void;

    pub type CGEventTapProxy = *mut c_void;
    pub type CGEventRef = *mut c_void;
    pub type CGEventMask = u64;

    pub type CGEventTapCallback = unsafe extern "C" fn(
        proxy: CGEventTapProxy,
        event_type: u32,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef;

    extern "C" {
        pub fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: CGEventMask,
            callback: CGEventTapCallback,
            user_info: *mut c_void,
        ) -> CFMachPortRef;

        pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
        pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    }

    extern "C" {
        pub fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: CFMachPortRef,
            order: i64,
        ) -> CFRunLoopSourceRef;

        pub fn CFRunLoopAddSource(
            rl: *const c_void,
            source: CFRunLoopSourceRef,
            mode: *const c_void,
        );

        pub fn CGDisplayHideCursor(display: u32) -> i32;
        pub fn CGDisplayShowCursor(display: u32) -> i32;
        pub fn CGAssociateMouseAndMouseCursorPosition(connected: i32) -> i32;
        pub fn CGWarpMouseCursorPosition(point: core_graphics::geometry::CGPoint) -> i32;
    }
}

struct TapState {
    tx: mpsc::Sender<InputEvent>,
    grabbing: Arc<AtomicBool>,
    receiving_remote: Arc<AtomicBool>,
    reclaim_tx: mpsc::Sender<()>,
    tap: core_foundation::mach_port::CFMachPortRef,
}

/// How often to retry the event tap while permission is missing.
const TAP_RETRY: Duration = Duration::from_secs(2);

/// Whether the event tap exists — i.e. macOS granted Accessibility and Input
/// Monitoring. Reported to the app as input-capture access (ADR 0027): a Mac
/// waiting for them used to look connected and simply never cross, and macOS
/// shows no prompt at all when a stale entry for an earlier signature of the
/// app is already in the list.
static TAP_READY: AtomicBool = AtomicBool::new(false);

pub fn tap_ready() -> bool {
    TAP_READY.load(Ordering::SeqCst)
}

/// Request the permissions the event tap needs, if not already held.
///
/// These are the official entry points (macOS 10.15+): each shows the system's
/// prompt the first time and adds the app to its list in System Settings, so the
/// user only has to turn a switch on. Attributed to the app that launched us.
fn request_input_access() {
    let (post, listen) = input_access();
    // macOS prompts only an app with no entry in the list. An entry left by an
    // earlier signature of this app looks switched on, matches nothing, and
    // silently swallows the request: no prompt, and a connected-looking app
    // that never crosses (v0.2.1, 2026-10-03). Clear this app's entry for
    // just the missing permission — a working grant is never touched — so the
    // request below shows the system dialog, whose button opens the right pane
    // with the app already listed (ADR 0035).
    if !post {
        reset_tcc(&["Accessibility", "PostEvent"]);
        info!("Requesting Accessibility (post events) permission");
        ffi_access::request_post();
    }
    if !listen {
        reset_tcc(&["ListenEvent"]);
        info!("Requesting Input Monitoring (listen events) permission");
        ffi_access::request_listen();
    }
}

/// This app's bundle identifier, as macOS's privacy database knows it.
const BUNDLE_ID: &str = "com.openkb.kvm";

/// Forget this app's privacy decisions for `services` (tccutil, fixed
/// arguments). Only for permissions this app does not hold.
fn reset_tcc(services: &[&str]) {
    for service in services {
        match std::process::Command::new("/usr/bin/tccutil").args(["reset", service, BUNDLE_ID]).output() {
            Ok(out) if out.status.success() => info!("Cleared any stale {} entry for {}", service, BUNDLE_ID),
            Ok(out) => debug!("tccutil reset {}: {}", service, String::from_utf8_lossy(&out.stderr).trim()),
            Err(e) => debug!("tccutil unavailable: {}", e),
        }
    }
}

/// The CoreGraphics permission calls, looked up at run time rather than linked.
///
/// The SDK marks them macOS 10.15, but Catalina's CoreGraphics does not export
/// them (10.15.8: `dyld: Symbol not found: _CGPreflightPostEventAccess`), and a
/// hard link to a missing symbol kills the whole daemon on first call. Where they
/// are absent we fall back to `AXIsProcessTrusted` (macOS 10.9+) for
/// Accessibility, and let the event tap itself — which macOS gates on Input
/// Monitoring, and prompts for — be the test of the other.
mod ffi_access {
    use core_foundation::base::{CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use std::ffi::c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
    }
    extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
    }

    /// A `bool (void)` CoreGraphics function, if this macOS has it.
    fn cg_bool_fn(name: &'static [u8]) -> Option<extern "C" fn() -> bool> {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        let f = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
        (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, extern "C" fn() -> bool>(f) })
    }

    pub fn preflight_post() -> bool {
        match cg_bool_fn(b"CGPreflightPostEventAccess\0") {
            Some(f) => f(),
            None => unsafe { AXIsProcessTrusted() },
        }
    }

    /// `None` where macOS offers no way to ask without trying the tap.
    pub fn preflight_listen() -> Option<bool> {
        cg_bool_fn(b"CGPreflightListenEventAccess\0").map(|f| f())
    }

    pub fn request_post() {
        match cg_bool_fn(b"CGRequestPostEventAccess\0") {
            Some(f) => {
                f();
            }
            None => {
                // kAXTrustedCheckOptionPrompt's value: shows the system prompt.
                let options = CFDictionary::from_CFType_pairs(&[(
                    CFString::from_static_string("AXTrustedCheckOptionPrompt"),
                    CFBoolean::true_value(),
                )]);
                unsafe { AXIsProcessTrustedWithOptions(options.as_CFTypeRef()) };
            }
        }
    }

    /// Where absent, creating the event tap shows the Input Monitoring prompt.
    pub fn request_listen() {
        if let Some(f) = cg_bool_fn(b"CGRequestListenEventAccess\0") {
            f();
        }
    }
}

/// Which input permissions this app holds: (Accessibility / posting events,
/// Input Monitoring / listening to events). Where macOS cannot report Input
/// Monitoring without trying, it is assumed held and the event tap decides.
pub fn input_access() -> (bool, bool) {
    (ffi_access::preflight_post(), ffi_access::preflight_listen().unwrap_or(true))
}

fn run_event_tap(
    tx: mpsc::Sender<InputEvent>,
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
    receiving_remote: Arc<AtomicBool>,
    reclaim_tx: mpsc::Sender<()>,
) {
    use core_foundation::runloop::CFRunLoop;

    let event_mask: u64 = (1 << CGEventType::KeyDown as u64)
        | (1 << CGEventType::KeyUp as u64)
        | (1 << CGEventType::FlagsChanged as u64)
        | (1 << CGEventType::MouseMoved as u64)
        | (1 << CGEventType::LeftMouseDown as u64)
        | (1 << CGEventType::LeftMouseUp as u64)
        | (1 << CGEventType::RightMouseDown as u64)
        | (1 << CGEventType::RightMouseUp as u64)
        | (1 << CGEventType::OtherMouseDown as u64)
        | (1 << CGEventType::OtherMouseUp as u64)
        | (1 << CGEventType::ScrollWheel as u64)
        | (1 << CGEventType::LeftMouseDragged as u64)
        | (1 << CGEventType::RightMouseDragged as u64)
        | (1 << CGEventType::OtherMouseDragged as u64)
        // Media keys (play/pause, volume, brightness …) arrive as system-defined
        // events, not key events; without this they never left this machine.
        | (1 << NX_SYSDEFINED);

    // Allocate state with a null tap initially - we'll fill it in after creating the tap.
    let state = Box::new(TapState {
        tx,
        grabbing,
        receiving_remote,
        reclaim_tx,
        tap: std::ptr::null_mut(),
    });
    let state_ptr = Box::into_raw(state);

    unsafe extern "C" fn callback(
        proxy: ffi::CGEventTapProxy,
        event_type_raw: u32,
        cg_event: ffi::CGEventRef,
        user_info: *mut std::ffi::c_void,
    ) -> ffi::CGEventRef {
        let started = Instant::now();
        let out = callback_inner(proxy, event_type_raw, cg_event, user_info);
        TAP_SLOWEST_US.fetch_max(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        out
    }

    // Every local click and keystroke waits for this function to return, so it
    // must never block: no waiting on channels, and logging only on rare paths.
    unsafe fn callback_inner(
        _proxy: ffi::CGEventTapProxy,
        event_type_raw: u32,
        cg_event: ffi::CGEventRef,
        user_info: *mut std::ffi::c_void,
    ) -> ffi::CGEventRef {
        let state = &mut *(user_info as *mut TapState);

        // Handle macOS disabling the tap due to timeout - re-enable it. Counted,
        // not logged here: the health reporter thread says so (tap_health).
        // kCGEventTapDisabledByTimeout = 0xFFFFFFFE
        if event_type_raw == 0xFFFFFFFE {
            TAP_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
            ffi::CGEventTapEnable(state.tap, true);
            return cg_event;
        }

        // kCGEventTapDisabledByUserInput = 0xFFFFFFFF - just pass through.
        if event_type_raw == 0xFFFFFFFF {
            return cg_event;
        }

        // Media keys: a system-defined event, decoded before the transmute below
        // (14 is not a CGEventType variant the binding knows).
        if event_type_raw as u64 == NX_SYSDEFINED {
            let user_data = ffi::CGEventGetIntegerValueField(cg_event, SOURCE_USER_DATA_FIELD);
            if user_data == INJECTED_EVENT_TAG {
                return cg_event; // our own injection on a driven machine
            }
            if let Some((key, down)) = media_macos::decode(cg_event) {
                let _ = state.tx.try_send(InputEvent::MediaKey { key, down });
                if state.grabbing.load(Ordering::SeqCst) {
                    return std::ptr::null_mut(); // it belongs to the driven machine
                }
            }
            return cg_event;
        }

        let event_type: CGEventType = std::mem::transmute(event_type_raw);

        // Wrap the raw pointer in a CGEvent without taking ownership.
        let event = CGEvent::from_ptr(cg_event as *mut _);

        // Escape hotkey: Ctrl+Option+Escape (keycode 53) force-releases grab.
        // CGEventType::KeyDown = 10
        if event_type_raw == 10 {
            let keycode = event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
            let flags = event.get_flags();
            // Escape = keycode 53, check Ctrl + Option
            if keycode == 53
                && flags.contains(CGEventFlags::CGEventFlagControl)
                && flags.contains(CGEventFlags::CGEventFlagAlternate)
            {
                info!("Escape hotkey (Ctrl+Option+Escape) detected - force releasing grab");
                state.grabbing.store(false, Ordering::SeqCst);
                apply_cursor(CursorOp::Show);
                std::mem::forget(event);
                // Swallow the escape key itself so it doesn't trigger other things.
                return std::ptr::null_mut();
            }
        }

        // Check if this event was injected by us (forwarded from remote peer).
        let user_data = event.get_integer_value_field(EventField::EVENT_SOURCE_USER_DATA);
        let is_injected = user_data == INJECTED_EVENT_TAG;

        // Injected events are a peer's input replayed here, not local input. Let
        // them through to the system untouched and keep them out of the capture
        // stream: fed back in, a forwarded wiggle tripped this machine's own shake
        // detector (both screens flashed) and counted as local activity.
        if is_injected {
            std::mem::forget(event);
            return cg_event;
        }

        let input_event = convert_event(event_type, &event);
        // macOS's own auto-repeat of a held key. Never forwarded: the driven
        // machine repeats held keys at its own settings (ADR 0047). Still
        // swallowed below while grabbing, so it does not type here either.
        let autorepeat = matches!(event_type, CGEventType::KeyDown)
            && event.get_integer_value_field(EventField::KEYBOARD_EVENT_AUTOREPEAT) != 0;

        // Caps Lock while driving another machine (ADR 0049). The HID system
        // toggles this Mac's own Caps Lock before any tap sees the key, so the
        // keyboard in your hands flipped as well as the machine you were typing
        // on. The press is forwarded and this Mac's lock put back. The restore
        // reaches taps as a modifier event with keycode 255 (measured), which
        // convert_event discards — it is never forwarded as a second press.
        let forward = !autorepeat;
        let caps_press = matches!(input_event, Some(InputEvent::KeyDown { keycode, .. }) if keycode == crate::input::types::CAPS_LOCK);
        if caps_press && state.grabbing.load(Ordering::SeqCst) {
            // Off the tap thread: never make macOS wait on the callback.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                if let Err(e) = caps_lock::toggle() {
                    warn!("Could not restore this machine's Caps Lock: {}", e);
                }
            });
        }

        // Don't drop the CGEvent - we don't own it.
        std::mem::forget(event);

        // If we're receiving remote input and this is physical (not injected),
        // signal the main loop to reclaim focus from the remote controller.
        let since_armed = RECLAIM_ARMED_AT
            .lock()
            .ok()
            .and_then(|at| at.map(|t| t.elapsed()))
            .unwrap_or(Duration::MAX);
        if input_event.as_ref().is_some_and(|e| reclaims(e, since_armed))
            && state.receiving_remote.load(Ordering::SeqCst)
        {
            // Fire once - clear the flag to avoid spamming.
            state.receiving_remote.store(false, Ordering::SeqCst);
            // Name the event that did it: a reclaim nobody meant is otherwise
            // impossible to tell apart from a real touch.
            info!("Reclaim triggered by local {:?} (event type {}, userData {:#x})",
                input_event, event_type_raw, user_data);
            let _ = state.reclaim_tx.try_send(());
        }

        if let Some(input_event) = input_event {
            // Never wait here. `blocking_send` did, whenever the coordinator fell
            // 1024 events behind — and while this callback waits, macOS holds
            // every click and keystroke on the machine, then disables the tap
            // for timing out (seen on an older MacBook: input frozen for seconds).
            // Dropping an event when that far behind is the lesser harm.
            if forward && state.tx.try_send(input_event).is_err() {
                TAP_DROPPED.fetch_add(1, Ordering::Relaxed);
            }

            if state.grabbing.load(Ordering::SeqCst) {
                return std::ptr::null_mut();
            }
        }

        cg_event
    }

    // Ask macOS for the two permissions the tap needs, so the user gets the
    // system's own prompt ("Open System Settings") and finds the app already
    // listed — rather than hunting for the pane and adding it by hand.
    request_input_access();

    unsafe {
        // Keep trying until the permissions are granted. The tap used to be
        // attempted once at startup, so granting access meant quitting and
        // reopening the app; now it starts working the moment the switch flips.
        let mut waited = false;
        let tap = loop {
            let tap = ffi::CGEventTapCreate(
                CGEventTapLocation::Session as u32,
                0, // kCGHeadInsertEventTap
                0, // kCGEventTapOptionDefault
                event_mask,
                callback,
                state_ptr as *mut std::ffi::c_void,
            );
            if !tap.is_null() {
                break tap;
            }
            if !waited {
                error!(
                    "Failed to create CGEventTap — waiting for permission. Grant OpenKB-KVM \
                     Accessibility and Input Monitoring in System Settings > Privacy & Security; \
                     input starts as soon as they are on."
                );
                waited = true;
            }
            if !running.load(Ordering::SeqCst) {
                let _ = Box::from_raw(state_ptr);
                return;
            }
            std::thread::sleep(TAP_RETRY);
        };
        if waited {
            info!("Input permission granted");
        }

        info!("CGEventTap created successfully");
        TAP_READY.store(true, Ordering::SeqCst);

        // Store tap reference in state so the callback can re-enable it.
        (*state_ptr).tap = tap;

        let source = ffi::CFMachPortCreateRunLoopSource(
            std::ptr::null(),
            tap,
            0,
        );

        let run_loop = CFRunLoop::get_current();
        ffi::CFRunLoopAddSource(
            run_loop.as_concrete_TypeRef() as *const _,
            source,
            core_foundation::runloop::kCFRunLoopCommonModes as *const _,
        );
        ffi::CGEventTapEnable(tap, true);

        info!("CGEventTap running on CFRunLoop");

        while running.load(Ordering::SeqCst) {
            CFRunLoop::run_in_mode(
                core_foundation::runloop::kCFRunLoopDefaultMode,
                Duration::from_millis(100),
                false,
            );
        }

        ffi::CGEventTapEnable(tap, false);
        core_foundation::base::CFRelease(source as *const _);
        core_foundation::base::CFRelease(tap as *const _);
        let _ = Box::from_raw(state_ptr);
        info!("CGEventTap stopped");
    }
}

fn convert_event(
    event_type: CGEventType,
    event: &CGEvent,
) -> Option<InputEvent> {
    match event_type {
        CGEventType::KeyDown => {
            let keycode =
                event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
            let modifiers = extract_modifiers(event.get_flags());
            debug!(target: "openkb_keys", "Captured KeyDown: keycode={} modifiers={:?}", keycode, modifiers);
            Some(InputEvent::KeyDown { keycode, modifiers })
        }
        CGEventType::KeyUp => {
            let keycode =
                event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
            let modifiers = extract_modifiers(event.get_flags());
            debug!(target: "openkb_keys", "Captured KeyUp: keycode={} modifiers={:?}", keycode, modifiers);
            Some(InputEvent::KeyUp { keycode, modifiers })
        }
        CGEventType::FlagsChanged => {
            // Convert modifier press/release into KeyDown/KeyUp with the actual keycode,
            // so the remote side can inject a proper key event instead of a synthetic FlagsChanged.
            let keycode = event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
            // A real modifier key carries its keycode. Without one this is macOS
            // re-announcing the modifier state — it does so, untagged, after an
            // injected modifier — not a key: read as one it became "A released",
            // which on a driven machine reclaimed focus mid-shortcut
            // (an older MacBook, 2026-10-01).
            if !is_modifier_keycode(keycode) {
                return None;
            }
            let flags = event.get_flags();
            let modifiers = extract_modifiers(flags);
            // Caps Lock reports "on" on one press and "off" on the next, with no
            // release: each change is one press of a toggle (ADR 0048). Read as
            // down-then-up a press later, it looked held, and leaving the driven
            // machine "released" it — undoing it (2026-10-04).
            if keycode == crate::input::types::CAPS_LOCK {
                return Some(InputEvent::KeyDown { keycode, modifiers });
            }
            let pressed = is_modifier_pressed(keycode, flags);
            if pressed {
                debug!(target: "openkb_keys", "Captured FlagsChanged as KeyDown: keycode={} modifiers={:?}", keycode, modifiers);
                Some(InputEvent::KeyDown { keycode, modifiers })
            } else {
                debug!(target: "openkb_keys", "Captured FlagsChanged as KeyUp: keycode={} modifiers={:?}", keycode, modifiers);
                Some(InputEvent::KeyUp { keycode, modifiers })
            }
        },
        CGEventType::MouseMoved
        | CGEventType::LeftMouseDragged
        | CGEventType::RightMouseDragged
        | CGEventType::OtherMouseDragged => {
            let mut dx = event.get_integer_value_field(EventField::MOUSE_EVENT_DELTA_X) as i32;
            let mut dy = event.get_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y) as i32;

            // First move after a grabbed warp: take the warp's jump back out.
            if let Some((wx, wy, at)) = PENDING_WARP.lock().ok().and_then(|mut p| p.take()) {
                if at.elapsed() <= WARP_ARTEFACT_WINDOW {
                    let (sx, sy) = strip_warp(dx, dy, wx, wy);
                    if (sx, sy) != (dx, dy) {
                        debug!("Stripped warp artefact ({}, {}) from move ({}, {})", wx, wy, dx, dy);
                    }
                    (dx, dy) = (sx, sy);
                }
            }

            if dx == 0 && dy == 0 {
                return None;
            }

            Some(InputEvent::MouseMove { dx, dy })
        }
        CGEventType::LeftMouseDown => Some(InputEvent::MouseButtonDown {
            button: MouseButton::Left,
        }),
        CGEventType::LeftMouseUp => Some(InputEvent::MouseButtonUp {
            button: MouseButton::Left,
        }),
        CGEventType::RightMouseDown => Some(InputEvent::MouseButtonDown {
            button: MouseButton::Right,
        }),
        CGEventType::RightMouseUp => Some(InputEvent::MouseButtonUp {
            button: MouseButton::Right,
        }),
        CGEventType::OtherMouseDown => {
            let button_number =
                event.get_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER) as u32;
            Some(InputEvent::MouseButtonDown {
                button: macos_button_to_button(button_number),
            })
        }
        CGEventType::OtherMouseUp => {
            let button_number =
                event.get_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER) as u32;
            Some(InputEvent::MouseButtonUp {
                button: macos_button_to_button(button_number),
            })
        }
        CGEventType::ScrollWheel => {
            // A trackpad or Magic Mouse scrolls continuously: its line deltas
            // are rounded and mostly 0 for a slow drag, so it travels in points
            // (ADR 0026). A wheel mouse travels in notches.
            if event.get_integer_value_field(EventField::SCROLL_WHEEL_EVENT_IS_CONTINUOUS) != 0 {
                let dy = event.get_integer_value_field(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1) as i32;
                let dx = event.get_integer_value_field(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2) as i32;
                return (dx != 0 || dy != 0).then_some(InputEvent::ScrollSmooth { dx, dy });
            }
            let dy = event
                .get_integer_value_field(EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_1)
                as i32;
            let dx = event
                .get_integer_value_field(EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_2)
                as i32;
            Some(InputEvent::ScrollWheel { dx, dy })
        }
        _ => None,
    }
}

/// Determine if a modifier key was pressed or released based on its keycode and current flags.
/// Maps each modifier keycode to the flag it controls and checks if that flag is set.
/// Keycodes of the physical modifier keys: Command, Shift, Caps Lock, Option,
/// Control (both sides), and Fn.
fn is_modifier_keycode(keycode: u16) -> bool {
    (54..=63).contains(&keycode)
}

fn is_modifier_pressed(keycode: u16, flags: CGEventFlags) -> bool {
    let flag = match keycode {
        56 | 60 => CGEventFlags::CGEventFlagShift,         // Left/Right Shift
        59 | 62 => CGEventFlags::CGEventFlagControl,       // Left/Right Control
        58 | 61 => CGEventFlags::CGEventFlagAlternate,     // Left/Right Option
        55 | 54 => CGEventFlags::CGEventFlagCommand,       // Left/Right Command
        57     => CGEventFlags::CGEventFlagAlphaShift,     // Caps Lock
        _      => return false,                            // Unknown modifier key
    };
    flags.contains(flag)
}

/// The event type a forwarded key is injected as. A held modifier (Command,
/// Shift, Option, Control, either side) is a flags-changed event, as from a
/// real keyboard — not a key-down. Injected as a key-down, macOS never saw
/// Command held: the app switcher opened and committed on every Tab, so holding
/// Command and tapping Tab to walk the list only ever flipped between the two
/// most recent apps (an older MacBook, 2026-10-01). Caps Lock toggles rather than
/// being held and keeps its key events.
fn injected_key_type(keycode: u16, down: bool) -> CGEventType {
    match keycode {
        54 | 55 | 56 | 58 | 59 | 60 | 61 | 62 => CGEventType::FlagsChanged,
        _ if down => CGEventType::KeyDown,
        _ => CGEventType::KeyUp,
    }
}

fn extract_modifiers(flags: CGEventFlags) -> Modifiers {
    Modifiers {
        shift: flags.contains(CGEventFlags::CGEventFlagShift),
        control: flags.contains(CGEventFlags::CGEventFlagControl),
        alt: flags.contains(CGEventFlags::CGEventFlagAlternate),
        meta: flags.contains(CGEventFlags::CGEventFlagCommand),
    }
}

fn modifiers_to_cg_flags(modifiers: Modifiers) -> CGEventFlags {
    let mut flags = CGEventFlags::CGEventFlagNull;
    if modifiers.shift {
        flags |= CGEventFlags::CGEventFlagShift;
    }
    if modifiers.control {
        flags |= CGEventFlags::CGEventFlagControl;
    }
    if modifiers.alt {
        flags |= CGEventFlags::CGEventFlagAlternate;
    }
    if modifiers.meta {
        flags |= CGEventFlags::CGEventFlagCommand;
    }
    flags
}

fn macos_button_to_button(button: u32) -> MouseButton {
    match button {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        _ => MouseButton::Middle,
    }
}

/// macOS input injection using CGEvent.
pub struct MacOSInjector {
    grabbing: Arc<AtomicBool>,
}

impl MacOSInjector {
    pub fn new() -> Self {
        Self {
            grabbing: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Create an injector that shares grab state with a capture instance.
    pub fn with_grab_state(grabbing: Arc<AtomicBool>) -> Self {
        Self { grabbing }
    }
}

impl InputInjector for MacOSInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .map_err(|_| anyhow::anyhow!("Failed to create CGEventSource"))?;

        /// Tag a CGEvent as injected so the event tap can distinguish it from physical input.
        fn tag(ev: &CGEvent) {
            ev.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, INJECTED_EVENT_TAG);
        }

        match event {
            InputEvent::MediaKey { key, down } => {
                debug!(target: "openkb_keys", "Injecting media key {:?} down={}", key, down);
                // SAFETY: Objective-C runtime calls with the exact signatures of the NSEvent methods.
                unsafe { media_macos::post(*key, *down)? };
            }
            // Caps Lock: a synthetic key event cannot change the lock state on
            // macOS; the HID system can (ADR 0048). KeyDown = toggle; KeyUp = nothing.
            InputEvent::KeyDown { keycode, .. } if *keycode == crate::input::types::CAPS_LOCK => {
                caps_lock::toggle()?;
            }
            InputEvent::KeyUp { keycode, .. } if *keycode == crate::input::types::CAPS_LOCK => {}
            InputEvent::KeyDown { keycode, modifiers } => {
                debug!(target: "openkb_keys", "Injecting KeyDown: keycode={} modifiers={:?}", keycode, modifiers);
                let cg_event = CGEvent::new_keyboard_event(source, *keycode, true)
                    .map_err(|_| anyhow::anyhow!("Failed to create keyboard event"))?;
                cg_event.set_type(injected_key_type(*keycode, true));
                // For a modifier, the flags after the change: Command set on
                // press, clear on release — what tells macOS it is held.
                cg_event.set_flags(modifiers_to_cg_flags(*modifiers));
                tag(&cg_event);
                cg_event.post(CGEventTapLocation::HID);
            }
            InputEvent::KeyUp { keycode, modifiers } => {
                debug!(target: "openkb_keys", "Injecting KeyUp: keycode={} modifiers={:?}", keycode, modifiers);
                let cg_event = CGEvent::new_keyboard_event(source, *keycode, false)
                    .map_err(|_| anyhow::anyhow!("Failed to create keyboard event"))?;
                cg_event.set_type(injected_key_type(*keycode, false));
                // For a modifier, the flags after the change: Command set on
                // press, clear on release — what tells macOS it is held.
                cg_event.set_flags(modifiers_to_cg_flags(*modifiers));
                tag(&cg_event);
                cg_event.post(CGEventTapLocation::HID);
            }
            InputEvent::ModifierChange { .. } => {
                debug!("Ignoring legacy ModifierChange event (modifiers are now sent as KeyDown/KeyUp)");
            }
            InputEvent::MouseMove { dx, dy } => {
                let (cx, cy) = self.cursor_position()?;
                let new_x = cx + dx;
                let new_y = cy + dy;
                let point = CGPoint::new(new_x as f64, new_y as f64);
                let cg_event =
                    CGEvent::new_mouse_event(source, CGEventType::MouseMoved, point, CGMouseButton::Left)
                        .map_err(|_| anyhow::anyhow!("Failed to create mouse move event"))?;
                tag(&cg_event);
                cg_event.post(CGEventTapLocation::HID);
            }
            InputEvent::MouseMoveAbsolute { x, y } => {
                let point = CGPoint::new(*x as f64, *y as f64);
                let cg_event =
                    CGEvent::new_mouse_event(source, CGEventType::MouseMoved, point, CGMouseButton::Left)
                        .map_err(|_| anyhow::anyhow!("Failed to create mouse move event"))?;
                tag(&cg_event);
                cg_event.post(CGEventTapLocation::HID);
            }
            InputEvent::MouseButtonDown { button } => {
                let (event_type, cg_button) = mouse_button_to_cg_down(*button);
                let (cx, cy) = self.cursor_position()?;
                let point = CGPoint::new(cx as f64, cy as f64);
                let cg_event = CGEvent::new_mouse_event(source, event_type, point, cg_button)
                    .map_err(|_| anyhow::anyhow!("Failed to create mouse button event"))?;
                tag(&cg_event);
                cg_event.post(CGEventTapLocation::HID);
            }
            InputEvent::MouseButtonUp { button } => {
                let (event_type, cg_button) = mouse_button_to_cg_up(*button);
                let (cx, cy) = self.cursor_position()?;
                let point = CGPoint::new(cx as f64, cy as f64);
                let cg_event = CGEvent::new_mouse_event(source, event_type, point, cg_button)
                    .map_err(|_| anyhow::anyhow!("Failed to create mouse button event"))?;
                tag(&cg_event);
                cg_event.post(CGEventTapLocation::HID);
            }
            InputEvent::ScrollWheel { dx, dy } | InputEvent::ScrollSmooth { dx, dy } => {
                // Notches are lines; points are pixels. Before 2026-10-01 notches
                // went out as pixels (unit 0, mislabelled "line"): one wheel
                // notch scrolled one pixel, and a trackpad's mostly-zero line
                // deltas scrolled next to nothing (ADR 0026).
                const UNIT_PIXEL: u32 = 0; // kCGScrollEventUnitPixel
                const UNIT_LINE: u32 = 1; // kCGScrollEventUnitLine
                let unit = if matches!(event, InputEvent::ScrollSmooth { .. }) { UNIT_PIXEL } else { UNIT_LINE };
                unsafe {
                    let cg_event = CGEventCreateScrollWheelEvent(
                        source.as_ptr() as *const _,
                        unit,
                        2, // wheelCount
                        *dy,
                        *dx,
                    );
                    if !cg_event.is_null() {
                        let event = CGEvent::from_ptr(cg_event);
                        tag(&event);
                        event.post(CGEventTapLocation::HID);
                    }
                }
            }
        }

        Ok(())
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        debug!("Warping cursor to ({}, {})", x, y);
        // While grabbed, the next event will report this jump as motion; record it
        // so the capture can take it back out (see PENDING_WARP).
        if self.grabbing.load(Ordering::SeqCst) {
            if let Ok((cx, cy)) = self.cursor_position() {
                if let Ok(mut p) = PENDING_WARP.lock() {
                    *p = Some((x - cx, y - cy, Instant::now()));
                }
            }
        }
        let point = CGPoint::new(x as f64, y as f64);
        let result = unsafe {
            ffi::CGWarpMouseCursorPosition(point)
        };
        if result != 0 {
            return Err(anyhow::anyhow!("CGWarpMouseCursorPosition failed"));
        }
        // CGWarpMouseCursorPosition temporarily reconnects mouse and cursor,
        // which can re-show a hidden cursor. Re-hide and re-disassociate
        // to ensure the cursor stays invisible during a grab.
        if self.grabbing.load(Ordering::SeqCst) {
            apply_cursor(CursorOp::Hide);
        }
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .map_err(|_| anyhow::anyhow!("Failed to create CGEventSource"))?;
        let event = CGEvent::new(source)
            .map_err(|_| anyhow::anyhow!("Failed to create CGEvent for position query"))?;
        let location = event.location();
        Ok((location.x as i32, location.y as i32))
    }

    fn screen_size(&self) -> Result<(u32, u32)> {
        // Use display bounds in points (not pixels) to match CGEvent.location()
        // coordinate space. pixels_wide()/pixels_high() returns physical pixels
        // which are 2x on Retina displays, causing edge detection to fail.
        let display = CGDisplay::main();
        let bounds = display.bounds();
        let width = bounds.size.width as u32;
        let height = bounds.size.height as u32;
        Ok((width, height))
    }
}

extern "C" {
    fn CGEventCreateScrollWheelEvent(
        source: *const std::ffi::c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
    ) -> core_graphics::sys::CGEventRef;
}

fn mouse_button_to_cg_down(button: MouseButton) -> (CGEventType, CGMouseButton) {
    match button {
        MouseButton::Left => (CGEventType::LeftMouseDown, CGMouseButton::Left),
        MouseButton::Right => (CGEventType::RightMouseDown, CGMouseButton::Right),
        MouseButton::Middle | MouseButton::Back | MouseButton::Forward => {
            (CGEventType::OtherMouseDown, CGMouseButton::Center)
        }
    }
}

fn mouse_button_to_cg_up(button: MouseButton) -> (CGEventType, CGMouseButton) {
    match button {
        MouseButton::Left => (CGEventType::LeftMouseUp, CGMouseButton::Left),
        MouseButton::Right => (CGEventType::RightMouseUp, CGMouseButton::Right),
        MouseButton::Middle | MouseButton::Back | MouseButton::Forward => {
            (CGEventType::OtherMouseUp, CGMouseButton::Center)
        }
    }
}

#[cfg(test)]
mod reclaim_tests {
    use super::*;

    #[test]
    fn a_warp_artefact_right_after_arrival_does_not_reclaim() {
        let mv = InputEvent::MouseMove { dx: -622, dy: -488 };
        assert!(!reclaims(&mv, Duration::from_millis(250)));
    }

    #[test]
    fn movement_after_the_grace_reclaims() {
        let mv = InputEvent::MouseMove { dx: 4, dy: 1 };
        assert!(reclaims(&mv, Duration::from_millis(700)));
    }

    #[test]
    fn a_key_or_click_reclaims_immediately() {
        let key = InputEvent::KeyDown { keycode: 0, modifiers: Default::default() };
        let click = InputEvent::MouseButtonDown { button: MouseButton::Left };
        assert!(reclaims(&key, Duration::ZERO));
        assert!(reclaims(&click, Duration::ZERO));
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::{project_to_desktop_edge, union_bounds};

    /// A 2048x1152 main display with a 1920x1080 monitor to its right.
    const MAIN_PLUS_SIDE: [(i32, i32, i32, i32); 2] = [(0, 0, 2048, 1152), (2048, 0, 1920, 1080)];
    const BOX: (i32, i32) = (3968, 1152);

    #[test]
    fn bottom_of_the_shorter_monitor_reaches_the_desktop_bottom() {
        // The cursor can never go below y=1079 there; it must still read as the bottom edge.
        assert_eq!(project_to_desktop_edge(&MAIN_PLUS_SIDE, (2180, 1079), BOX), (2180, 1151));
    }

    #[test]
    fn the_seam_between_local_displays_stays_interior() {
        // Right edge of the main display, where the monitor continues: not an edge.
        assert_eq!(project_to_desktop_edge(&MAIN_PLUS_SIDE, (2046, 500), BOX), (2046, 500));
    }

    #[test]
    fn middle_of_a_display_is_untouched() {
        assert_eq!(project_to_desktop_edge(&MAIN_PLUS_SIDE, (3000, 500), BOX), (3000, 500));
    }

    #[test]
    fn a_true_outer_edge_is_already_the_box_edge() {
        assert_eq!(project_to_desktop_edge(&MAIN_PLUS_SIDE, (3966, 500), BOX), (3967, 500));
        assert_eq!(project_to_desktop_edge(&MAIN_PLUS_SIDE, (900, 1150), BOX), (900, 1151));
    }

    #[test]
    fn single_display_is_itself() {
        assert_eq!(union_bounds(&[(0.0, 0.0, 1680.0, 1050.0)]), (0, 0, 1680, 1050));
    }

    #[test]
    fn studio_main_plus_monitor_to_the_right() {
        let r = [(0.0, 0.0, 2048.0, 1152.0), (2048.0, 0.0, 1920.0, 1080.0)];
        assert_eq!(union_bounds(&r), (0, 0, 3968, 1152));
    }

    #[test]
    fn display_left_of_main_moves_the_origin() {
        let r = [(0.0, 0.0, 1440.0, 900.0), (-1920.0, -180.0, 1920.0, 1080.0)];
        assert_eq!(union_bounds(&r), (-1920, -180, 3360, 1080));
    }
}

#[cfg(test)]
mod warp_tests {
    use super::strip_warp;

    #[test]
    fn strips_the_jump_the_event_carries() {
        // Grabbed at the bottom-left, warped to centre: the next event carried the jump.
        assert_eq!(strip_warp(1020, -570, 1014, -574), (6, 4));
    }

    #[test]
    fn leaves_an_event_that_does_not_carry_it() {
        // The OS already absorbed the warp: a small genuine move must pass through.
        assert_eq!(strip_warp(3, 2, 1014, -574), (3, 2));
        // Opposite direction on an axis: not the artefact.
        assert_eq!(strip_warp(-900, -570, 1014, -574), (-900, -570));
    }

    #[test]
    fn single_axis_warp_checks_only_that_axis() {
        assert_eq!(strip_warp(1030, 5, 1024, 0), (6, 5));
    }

    #[test]
    fn no_warp_is_a_no_op() {
        assert_eq!(strip_warp(7, -3, 0, 0), (7, -3));
    }
}

#[cfg(test)]
mod injected_key_tests {
    use super::*;

    #[test]
    fn held_modifiers_are_injected_as_flags_changed() {
        for keycode in [54, 55, 56, 58, 59, 60, 61, 62] {
            assert!(matches!(injected_key_type(keycode, true), CGEventType::FlagsChanged), "{keycode} down");
            assert!(matches!(injected_key_type(keycode, false), CGEventType::FlagsChanged), "{keycode} up");
        }
    }

    #[test]
    fn a_flags_change_without_a_modifier_key_is_not_a_key() {
        // macOS's own state sync after an injected modifier comes with keycode 0.
        assert!(!is_modifier_keycode(0));
        assert!(!is_modifier_keycode(48));
        for keycode in 54..=63 {
            assert!(is_modifier_keycode(keycode), "{keycode}");
        }
    }

    #[test]
    fn other_keys_and_caps_lock_stay_key_events() {
        for keycode in [48, 0, 53, 57] {
            assert!(matches!(injected_key_type(keycode, true), CGEventType::KeyDown), "{keycode}");
            assert!(matches!(injected_key_type(keycode, false), CGEventType::KeyUp), "{keycode}");
        }
    }
}

/// The real Caps Lock state, through the HID system (ADR 0048).
mod caps_lock {
    use std::ffi::{c_char, c_void};

    type IoObject = u32;
    type IoConnect = u32;
    const KIO_HID_PARAM_CONNECT_TYPE: u32 = 1;
    const KIO_HID_CAPS_LOCK_STATE: i32 = 1;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> *mut c_void;
        fn IOServiceGetMatchingService(main_port: u32, matching: *mut c_void) -> IoObject;
        fn IOServiceOpen(service: IoObject, owning_task: u32, kind: u32, connect: *mut IoConnect) -> i32;
        fn IOServiceClose(connect: IoConnect) -> i32;
        fn IOObjectRelease(object: IoObject) -> i32;
        fn IOHIDGetModifierLockState(connect: IoConnect, selector: i32, state: *mut bool) -> i32;
        fn IOHIDSetModifierLockState(connect: IoConnect, selector: i32, state: bool) -> i32;
    }
    extern "C" {
        static mach_task_self_: u32;
    }

    /// Flip Caps Lock.
    pub fn toggle() -> anyhow::Result<()> {
        // SAFETY: IOKit calls with their documented signatures; the service and
        // connection are released on every path.
        unsafe {
            let service = IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
            if service == 0 {
                anyhow::bail!("IOHIDSystem not found");
            }
            let mut connect: IoConnect = 0;
            let opened = IOServiceOpen(service, mach_task_self_, KIO_HID_PARAM_CONNECT_TYPE, &mut connect);
            IOObjectRelease(service);
            if opened != 0 {
                anyhow::bail!("IOServiceOpen(IOHIDSystem) failed: {opened:#x}");
            }
            let mut on = false;
            let result = if IOHIDGetModifierLockState(connect, KIO_HID_CAPS_LOCK_STATE, &mut on) == 0 {
                IOHIDSetModifierLockState(connect, KIO_HID_CAPS_LOCK_STATE, !on)
            } else {
                -1
            };
            IOServiceClose(connect);
            if result != 0 {
                anyhow::bail!("could not toggle Caps Lock: {result:#x}");
            }
            tracing::debug!("Caps Lock toggled {}", if on { "off" } else { "on" });
            Ok(())
        }
    }
}

