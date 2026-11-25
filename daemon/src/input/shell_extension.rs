//! Edge barriers through the OpenKB-KVM GNOME Shell extension (ADR 0052,
//! docs/linux-desktop-integration.md).
//!
//! The same job as the InputCapture portal session in `wayland.rs` — pointer
//! barriers on the edges that lead somewhere, and putting the pointer back —
//! without GNOME asking to Allow at every start. Preferred when the extension
//! is installed and enabled; the portal remains the fallback.
//!
//! Connection: a socket pair is made here and one end handed to the extension
//! in a D-Bus call (`Open(h)`); the extension accepts it only from the
//! installed daemon's executable. Everything else flows over that private
//! socket as newline-delimited JSON, never on the session bus. No keystrokes
//! travel this way at all: forwarded input is read from evdev, as with the
//! portal.

use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::{info, warn};

use super::wayland::{next_release, Activation, Bounds, Ctl, PointerState};
use crate::ipc::protocol::CaptureAccess;

const BUS_NAME: &str = "org.openkb.KVM.Shell";
const OBJECT_PATH: &str = "/org/openkb/KVM/Shell";
const INTERFACE: &str = "org.openkb.KVM.Shell1";
const PROTOCOL_VERSION: u32 = 1;
const TICK: Duration = Duration::from_millis(16);

/// Connect to the extension. Fails fast when it is not installed or enabled
/// (no owner of the bus name) or refuses this process.
pub async fn connect() -> Result<tokio::net::UnixStream> {
    let bus = ashpd::zbus::Connection::session().await.context("session bus")?;
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().context("socketpair")?;
    let fd = ashpd::zbus::zvariant::Fd::from(theirs.as_fd());
    let args = (fd,);
    let call = bus.call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), "Open", &args);
    let reply = tokio::time::timeout(Duration::from_secs(2), call)
        .await
        .map_err(|_| anyhow!("the extension did not answer"))??;
    let (version,): (u32,) = reply.body().deserialize()?;
    if version != PROTOCOL_VERSION {
        return Err(anyhow!("extension speaks protocol {version}, this daemon {PROTOCOL_VERSION}"));
    }
    drop(theirs);
    ours.set_nonblocking(true)?;
    Ok(tokio::net::UnixStream::from_std(ours)?)
}

/// The desktop the barriers surround: the union of the monitors.
pub fn bounds_of(zones: &[(i32, i32, i32, i32)]) -> Option<Bounds> {
    let x = zones.iter().map(|z| z.0).min()?;
    let y = zones.iter().map(|z| z.1).min()?;
    let r = zones.iter().map(|z| z.0 + z.2).max()?;
    let b = zones.iter().map(|z| z.1 + z.3).max()?;
    Some(Bounds { x, y, width: r - x, height: b - y })
}

/// One message from the extension.
#[derive(Debug, PartialEq)]
pub enum FromShell {
    Zones(Vec<(i32, i32, i32, i32)>),
    Hit { x: f64, y: f64 },
    Unknown,
}

/// Parse a line from the extension. Bounded: zones are capped and must be
/// plain integers. Pure; tested.
pub fn parse(line: &str) -> FromShell {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return FromShell::Unknown };
    match v.get("t").and_then(Value::as_str) {
        Some("zones") => {
            let zones = v
                .get("zones")
                .and_then(Value::as_array)
                .map(|zs| {
                    zs.iter()
                        .take(16)
                        .filter_map(|z| {
                            let a = z.as_array()?;
                            let n = |i: usize| a.get(i)?.as_i64().map(|n| n.clamp(-1 << 20, 1 << 20) as i32);
                            Some((n(0)?, n(1)?, n(2)?.max(0), n(3)?.max(0)))
                        })
                        .collect()
                })
                .unwrap_or_default();
            FromShell::Zones(zones)
        }
        Some("hit") => match (v.get("x").and_then(Value::as_f64), v.get("y").and_then(Value::as_f64)) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => FromShell::Hit { x, y },
            _ => FromShell::Unknown,
        },
        _ => FromShell::Unknown,
    }
}

/// Run the barrier session over a connected extension, until it closes.
pub(crate) async fn run(
    stream: tokio::net::UnixStream,
    state: Arc<Mutex<PointerState>>,
    receiving_remote: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    access: Arc<Mutex<CaptureAccess>>,
    driven_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Ctl>,
) -> Result<()> {
    let (rd, mut wr) = stream.into_split();
    let mut lines = BufReader::new(rd).lines();
    let send = |msg: Value| {
        let mut line = msg.to_string();
        line.push('\n');
        line
    };
    if let Ok(mut a) = access.lock() {
        *a = CaptureAccess::Granted;
    }
    let edges = state.lock().ok().and_then(|s| s.crossing_edges()).unwrap_or([true; 4]);
    wr.write_all(send(json!({"v": PROTOCOL_VERSION, "t": "edges", "edges": edges})).as_bytes()).await?;
    // A reconnect can begin mid-drive (ADR 0053): no barriers then (ADR 0031).
    if receiving_remote.load(Ordering::SeqCst) {
        wr.write_all(send(json!({"v": PROTOCOL_VERSION, "t": "enabled", "on": false})).as_bytes()).await?;
    }
    active.store(true, Ordering::SeqCst);
    info!("Wayland: edge barriers armed by the GNOME Shell extension (no consent prompt)");

    let mut tick = tokio::time::interval(TICK);
    let outcome: Result<()> = async {
        loop {
            tokio::select! {
                line = lines.next_line() => {
                    let Some(line) = line? else {
                        return Err(anyhow!("the extension closed the connection"));
                    };
                    match parse(&line) {
                        FromShell::Zones(zones) => {
                            if let Ok(mut st) = state.lock() {
                                st.set_bounds(bounds_of(&zones));
                            }
                        }
                        FromShell::Hit { x, y } => {
                            info!("Wayland: pointer at an edge barrier ({:.0}, {:.0})", x, y);
                            if let Ok(mut st) = state.lock() {
                                st.set_activation(Some(Activation {
                                    id: None,
                                    x,
                                    y,
                                    since: Instant::now(),
                                    claimed: false,
                                    release_requested: None,
                                    release_to: None,
                                }));
                            }
                        }
                        FromShell::Unknown => {}
                    }
                }
                Some(ctl) = driven_rx.recv() => {
                    let msg = match ctl {
                        Ctl::Edges => {
                            let edges = state.lock().ok().and_then(|s| s.crossing_edges()).unwrap_or([true; 4]);
                            json!({"v": PROTOCOL_VERSION, "t": "edges", "edges": edges})
                        }
                        // No barriers while a peer drives this machine (ADR 0031).
                        Ctl::Driven(driven) => {
                            if driven {
                                if let Ok(mut st) = state.lock() {
                                    st.set_activation(None);
                                }
                            }
                            json!({"v": PROTOCOL_VERSION, "t": "enabled", "on": !driven})
                        }
                    };
                    wr.write_all(send(msg).as_bytes()).await?;
                }
                _ = tick.tick() => {
                    let release = {
                        let Ok(st) = state.lock() else { continue };
                        match (st.activation(), st.bounds()) {
                            (Some(act), Some(bounds)) => next_release(
                                act, bounds, receiving_remote.load(Ordering::SeqCst), Instant::now(),
                            ),
                            _ => None,
                        }
                    };
                    if let Some((x, y)) = release {
                        if let Ok(mut st) = state.lock() {
                            st.set_activation(None);
                        }
                        info!("Wayland: releasing pointer at ({:.0}, {:.0})", x, y);
                        wr.write_all(send(json!({"v": PROTOCOL_VERSION, "t": "release", "x": x, "y": y})).as_bytes()).await?;
                    }
                }
            }
        }
    }
    .await;
    if let Ok(mut st) = state.lock() {
        st.set_activation(None);
    }
    active.store(false, Ordering::SeqCst);
    if let Err(e) = &outcome {
        warn!("Wayland: GNOME Shell extension session ended: {}", e);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zones_and_hits() {
        assert_eq!(
            parse(r#"{"v":1,"t":"zones","zones":[[0,0,1440,900],[1440,0,1920,1080]]}"#),
            FromShell::Zones(vec![(0, 0, 1440, 900), (1440, 0, 1920, 1080)])
        );
        assert_eq!(parse(r#"{"v":1,"t":"hit","x":0.0,"y":512.5}"#), FromShell::Hit { x: 0.0, y: 512.5 });
    }

    #[test]
    fn junk_is_ignored_and_bounded() {
        assert_eq!(parse("not json"), FromShell::Unknown);
        assert_eq!(parse(r#"{"t":"hit","x":"a"}"#), FromShell::Unknown);
        let many = format!(r#"{{"t":"zones","zones":[{}]}}"#, vec!["[0,0,1,1]"; 100].join(","));
        assert!(matches!(parse(&many), FromShell::Zones(z) if z.len() == 16));
        assert_eq!(
            parse(r#"{"t":"zones","zones":[[0,0,-5,99999999999]]}"#),
            FromShell::Zones(vec![(0, 0, 0, 1 << 20)])
        );
    }

    #[test]
    fn bounds_are_the_union_of_the_monitors() {
        assert_eq!(
            bounds_of(&[(0, 0, 1440, 900), (1440, -100, 1920, 1080)]),
            Some(Bounds { x: 0, y: -100, width: 3360, height: 1080 })
        );
        assert_eq!(bounds_of(&[]), None);
    }
}
