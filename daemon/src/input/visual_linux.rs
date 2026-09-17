//! Full-screen flash for Linux/X11.
//!
//! X has no fade API, so the flash is an override-redirect window mapped over
//! the whole screen for a few frames. Override-redirect means the window
//! manager never sees it: no decorations, no focus stealing, no taskbar entry,
//! and it maps instantly on top of everything.
//!
//! Two details keep it from being a nuisance:
//!
//! - **It must not eat clicks.** An InputOutput window normally swallows the
//!   pointer events under it. XFIXES lets us set an *empty input region*, so
//!   the window is visible but completely transparent to input — the user can
//!   keep clicking through it while it fades.
//! - **Translucency is best-effort.** A real alpha blend needs a 32-bit ARGB
//!   visual *and* a running compositor. We use one when it is available and
//!   fall back to an opaque flash otherwise, which is less pretty but still
//!   does the job. That fallback is why the pulses are kept short.

use std::thread;
use std::time::Duration;

use tracing::{debug, warn};
use x11rb::connection::Connection;
use x11rb::protocol::shape::SK;
use x11rb::protocol::xfixes::ConnectionExt as XfixesConnectionExt;
use x11rb::protocol::xproto::{
    self, ColormapAlloc, ConnectionExt, CreateWindowAux, EventMask, VisualClass, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::COPY_FROM_PARENT;

/// Visible duration of one pulse.
const PULSE_ON: Duration = Duration::from_millis(70);

/// Gap between the two pulses.
const PULSE_GAP: Duration = Duration::from_millis(90);

/// Flash colour when an ARGB visual is available: ~60% white.
const ARGB_WHITE: u32 = 0x9900_0000 | 0x00FF_FFFF;

/// Two white pulses across the screen, to answer "where is my cursor?".
pub fn locate_flash() {
    thread::spawn(|| {
        if let Err(e) = flash() {
            warn!("Locate flash failed: {}", e);
        }
    });
}

fn flash() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let width = screen.width_in_pixels;
    let height = screen.height_in_pixels;

    // Prefer a 32-bit ARGB visual so the flash is translucent rather than a
    // solid white slab over the user's work.
    let argb = find_argb_visual(screen);

    let window = conn.generate_id()?;
    let mut aux = CreateWindowAux::new()
        // override_redirect keeps the window manager out of it entirely.
        .override_redirect(1)
        .event_mask(EventMask::NO_EVENT);

    let (depth, visual) = match argb {
        Some(visual_id) => {
            let colormap = conn.generate_id()?;
            conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual_id)?;
            // A 32-bit window on a 24-bit parent needs its own colormap and an
            // explicit border pixel, or CreateWindow fails with BadMatch.
            aux = aux
                .colormap(colormap)
                .border_pixel(0)
                .background_pixel(ARGB_WHITE);
            (32, visual_id)
        }
        None => {
            debug!("No ARGB visual available; locate flash will be opaque");
            aux = aux.background_pixel(screen.white_pixel);
            (COPY_FROM_PARENT as u8, screen.root_visual)
        }
    };

    conn.create_window(
        depth,
        window,
        root,
        0,
        0,
        width,
        height,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &aux,
    )?;

    // Make the window transparent to input: visible, but clicks and motion
    // pass straight through to whatever is underneath.
    if let Err(e) = set_empty_input_region(&conn, window) {
        // Not fatal — a flash that briefly eats a click is still better than no
        // flash — but worth knowing about.
        warn!("Locate flash: could not make the overlay click-through: {}", e);
    }

    for pulse in 0..2 {
        if pulse > 0 {
            thread::sleep(PULSE_GAP);
        }
        conn.map_window(window)?;
        conn.flush()?;
        thread::sleep(PULSE_ON);
        conn.unmap_window(window)?;
        conn.flush()?;
    }

    conn.destroy_window(window)?;
    conn.sync()?;
    Ok(())
}

/// Find a 32-bit TrueColor visual on this screen, if the server offers one.
fn find_argb_visual(screen: &xproto::Screen) -> Option<u32> {
    screen
        .allowed_depths
        .iter()
        .find(|d| d.depth == 32)?
        .visuals
        .iter()
        .find(|v| v.class == VisualClass::TRUE_COLOR)
        .map(|v| v.visual_id)
}

/// Set the window's input shape to an empty region, so it never receives
/// pointer events.
fn set_empty_input_region<C: Connection>(
    conn: &C,
    window: xproto::Window,
) -> Result<(), Box<dyn std::error::Error>> {
    // XFIXES has to be negotiated before its requests are legal.
    conn.xfixes_query_version(5, 0)?.reply()?;

    let region = conn.generate_id()?;
    conn.xfixes_create_region(region, &[])?;
    conn.xfixes_set_window_shape_region(window, SK::INPUT, 0, 0, region)?;
    conn.xfixes_destroy_region(region)?;
    Ok(())
}

/// X11 has no equivalent of macOS's private cursor-scaling API — cursor size is
/// a theme setting, applied per-cursor at creation time. The flash carries the
/// gesture on its own here.
pub fn enlarge_cursor_briefly() {}
