//! The desktop as GNOME lays it out, in logical points (ADR 0023).
//!
//! Under Wayland with fractional scaling, XWayland's root window is the
//! logical desktop scaled up (framework: 1440×900 at 133 % reported as
//! 2880×1800). Peers and the absolute pointer both need the logical size —
//! the unit windows and the pointer move in — which Mutter publishes on
//! `org.gnome.Mutter.DisplayConfig`.

use std::collections::HashMap;
use std::time::Duration;

use ashpd::zbus;
use ashpd::zvariant::OwnedValue;
use tracing::debug;

/// One monitor, placed in the logical desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// The connector, e.g. `eDP-1` — also its name under /sys/class/drm.
    pub connector: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The bounding box of every monitor.
    pub width: u32,
    pub height: u32,
    pub monitors: Vec<Monitor>,
}

impl Layout {
    pub fn primary(&self) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.primary).or(self.monitors.first())
    }
}

type Props = HashMap<String, OwnedValue>;
type MonitorSpec = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Props);
type PhysicalMonitor = (MonitorSpec, Vec<Mode>, Props);
type LogicalMonitor = (i32, i32, f64, u32, bool, Vec<MonitorSpec>, Props);
type State = (u32, Vec<PhysicalMonitor>, Vec<LogicalMonitor>, Props);

/// Ask Mutter for the current layout. `None` off GNOME, or if it does not
/// answer within two seconds.
pub fn logical_layout() -> Option<Layout> {
    // Called from synchronous setup, possibly inside the daemon's runtime, so
    // the D-Bus round trip runs on a thread of its own.
    std::thread::spawn(|| {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
        rt.block_on(async {
            let conn = zbus::Connection::session().await.ok()?;
            let call = conn.call_method(
                Some("org.gnome.Mutter.DisplayConfig"),
                "/org/gnome/Mutter/DisplayConfig",
                Some("org.gnome.Mutter.DisplayConfig"),
                "GetCurrentState",
                &(),
            );
            let reply = match tokio::time::timeout(Duration::from_secs(2), call).await {
                Ok(Ok(reply)) => reply,
                Ok(Err(e)) => {
                    debug!("Mutter DisplayConfig unavailable: {}", e);
                    return None;
                }
                Err(_) => {
                    debug!("Mutter DisplayConfig did not answer");
                    return None;
                }
            };
            let state: State = reply.body().deserialize().ok()?;
            layout_from(&state)
        })
    })
    .join()
    .ok()
    .flatten()
}

fn layout_from((_, physical, logical, props): &State) -> Option<Layout> {
    // 1 = logical layout (sizes are mode ÷ scale), 2 = physical (pixels).
    let logical_mode = props
        .get("layout-mode")
        .and_then(|v| v.downcast_ref::<u32>().ok())
        .unwrap_or(1)
        == 1;
    let mut monitors = Vec::new();
    for (x, y, scale, transform, primary, specs, _) in logical {
        let spec = specs.first()?;
        let (_, modes, _) = physical.iter().find(|(s, _, _)| s == spec)?;
        let (_, w, h, ..) = modes.iter().find(|m| is_current(&m.6))?;
        let divisor = if logical_mode && *scale > 0.0 { *scale } else { 1.0 };
        let (mut w, mut h) = ((*w as f64 / divisor).round() as u32, (*h as f64 / divisor).round() as u32);
        // Rotated a quarter turn either way (transforms 1, 3, 5, 7).
        if transform % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        monitors.push(Monitor { connector: spec.0.clone(), x: *x, y: *y, width: w, height: h, primary: *primary });
    }
    if monitors.is_empty() {
        return None;
    }
    let right = monitors.iter().map(|m| m.x + m.width as i32).max()?;
    let bottom = monitors.iter().map(|m| m.y + m.height as i32).max()?;
    Some(Layout { width: right.max(0) as u32, height: bottom.max(0) as u32, monitors })
}

fn is_current(props: &Props) -> bool {
    props.get("is-current").and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false)
}

/// A connector's physical size in millimetres, from its EDID's first
/// detailed timing descriptor (the base block's 54-byte offset). `None` when
/// there is no EDID or it gives no size (projectors report 0).
pub fn edid_size_mm(connector: &str) -> Option<(u32, u32)> {
    let dir = std::fs::read_dir("/sys/class/drm").ok()?;
    for entry in dir.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // card1-eDP-1 → eDP-1
        if name.split_once('-').map(|(_, c)| c) == Some(connector) {
            let edid = std::fs::read(entry.path().join("edid")).ok()?;
            return parse_edid_size_mm(&edid);
        }
    }
    None
}

fn parse_edid_size_mm(edid: &[u8]) -> Option<(u32, u32)> {
    let dtd = edid.get(54..72)?;
    // A pixel clock of 0 means this descriptor is not a timing.
    if dtd[0] == 0 && dtd[1] == 0 {
        return None;
    }
    let w = dtd[12] as u32 | ((dtd[14] as u32 & 0xF0) << 4);
    let h = dtd[13] as u32 | ((dtd[14] as u32 & 0x0F) << 8);
    (w > 0 && h > 0).then_some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ashpd::zvariant::Value;

    fn props(pairs: &[(&str, Value<'static>)]) -> Props {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), OwnedValue::try_from(v.clone()).unwrap()))
            .collect()
    }

    fn spec(c: &str) -> MonitorSpec {
        (c.into(), "BOE".into(), "panel".into(), "0".into())
    }

    fn mode(w: i32, h: i32, current: bool) -> Mode {
        (format!("{w}x{h}"), w, h, 60.0, 1.0, vec![1.0], props(&[("is-current", Value::from(current))]))
    }

    #[test]
    fn framework_at_133_percent_is_1440_by_900() {
        // framework, 2026-10-01: a 1920×1200 panel at scale 4/3.
        let state: State = (
            1,
            vec![(spec("eDP-1"), vec![mode(1920, 1080, false), mode(1920, 1200, true)], props(&[]))],
            vec![(0, 0, 1.3333333730697632, 0, true, vec![spec("eDP-1")], props(&[]))],
            props(&[("layout-mode", Value::from(1u32))]),
        );
        let layout = layout_from(&state).unwrap();
        assert_eq!((layout.width, layout.height), (1440, 900));
        assert_eq!(layout.primary().unwrap().connector, "eDP-1");
    }

    #[test]
    fn two_monitors_and_a_rotated_one() {
        let state: State = (
            1,
            vec![
                (spec("DP-1"), vec![mode(3840, 2160, true)], props(&[])),
                (spec("DP-2"), vec![mode(1920, 1080, true)], props(&[])),
            ],
            vec![
                (0, 0, 2.0, 0, true, vec![spec("DP-1")], props(&[])),
                (1920, 0, 1.0, 1, false, vec![spec("DP-2")], props(&[])), // portrait
            ],
            props(&[("layout-mode", Value::from(1u32))]),
        );
        let layout = layout_from(&state).unwrap();
        assert_eq!((layout.width, layout.height), (1920 + 1080, 1920));
    }

    #[test]
    fn physical_layout_mode_keeps_pixels() {
        let state: State = (
            1,
            vec![(spec("eDP-1"), vec![mode(2880, 1800, true)], props(&[]))],
            vec![(0, 0, 2.0, 0, true, vec![spec("eDP-1")], props(&[]))],
            props(&[("layout-mode", Value::from(2u32))]),
        );
        assert_eq!(layout_from(&state).map(|l| (l.width, l.height)), Some((2880, 1800)));
    }

    #[test]
    fn edid_size_from_framework_panel() {
        // framework's eDP-1, bytes 54..72 of its EDID.
        let mut edid = vec![0u8; 128];
        edid[54..72].copy_from_slice(&[51, 63, 128, 220, 112, 176, 60, 64, 48, 32, 54, 0, 7, 164, 16, 0, 0, 26]);
        assert_eq!(parse_edid_size_mm(&edid), Some((263, 164)));
        assert_eq!(parse_edid_size_mm(&[0u8; 128]), None);
    }
}
