//! Edge detection and cursor return on Wayland, via the InputCapture portal.
//!
//! Wayland gives clients no global pointer position and no warp, so the X11
//! edge poll cannot work there. Instead we register pointer barriers on the
//! screen edges; when the pointer hits one the compositor pins it there and
//! tells us where (`Activated`), and `Release` hands it back at a position we
//! choose. See ADR 0007 for the reasoning and the sequence diagram.
//!
//! Only *where the pointer is* comes from the portal. Forwarded input is still
//! read from evdev by `LinuxCapture`, exactly as on X11.
//!
//! The portal session runs on its own tokio task. The adapter talks to it
//! through [`PointerState`], a small mutex-guarded record of the current
//! activation, and the task acts on that record every tick. Keeping the
//! decisions in [`next_release`] — a pure function — makes the rules that stop
//! the pointer being stranded in a capture unit-testable.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ashpd::desktop::input_capture::{
    Barrier, BarrierID, Capabilities, CreateSession2Options, CreateSessionOptions, InputCapture,
    ReleaseOptions, StartOptions,
};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use futures::StreamExt;
use tracing::{debug, info, warn};

use crate::ipc::protocol::CaptureAccess;

/// How long an activation may sit unclaimed before we give the pointer back.
/// Longer than the coordinator's 250 ms transition debounce, so a push that
/// arrives inside the debounce is released rather than held forever.
const UNCLAIMED_TIMEOUT: Duration = Duration::from_millis(400);

/// How long `release()` waits for the coordinator's `warp_cursor` to say where
/// the pointer should reappear before falling back to the edge it left from.
const RELEASE_GRACE: Duration = Duration::from_millis(50);

const TICK: Duration = Duration::from_millis(10);

/// Every portal call in the session loop gets this long. The loop is also what
/// releases the pointer: one call that never answered would leave a capture in
/// place, and while a capture is active GNOME sends this machine's keyboard and
/// mouse to us instead of the desktop (a laptop locked up this way, 2026-10-02).
const PORTAL_CALL_TIMEOUT: Duration = Duration::from_secs(2);

/// A capture nobody claimed that is still active this long after it began has
/// survived every release (the rules release within 400 ms): close the session,
/// which always ends it, rather than leave the machine's input held.
const STUCK_CAPTURE: Duration = Duration::from_secs(2);

/// Waits before trying input capture again after it ended (ADR 0053). A portal
/// retry on GNOME 50 means a fresh Allow dialog, so these grow.
const PORTAL_RETRY: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(60),
    Duration::from_secs(300),
];

/// Waits while the GNOME Shell extension is away (a shell restart, an update).
/// Asking for it is one cheap D-Bus call, so these stay short.
const EXTENSION_RETRY: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10)];

/// A session that lasted this long was working: its loss starts the waits over.
const STABLE_SESSION: Duration = Duration::from_secs(60);

/// How a capture attempt ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Ended {
    /// The user dismissed the consent dialog: stop until they ask again.
    Declined,
    /// A session ended, or never started (the portal failed).
    Lost { lasted: Duration },
    /// The extension connected earlier in this run and is not back yet.
    ExtensionAway,
}

/// After an attempt ended, how long to wait and the attempt count to carry
/// on with, or `None` to stop retrying. Pure; tested.
pub(crate) fn next_attempt(ended: Ended, attempt: u32) -> Option<(Duration, u32)> {
    let attempt = match ended {
        Ended::Declined => return None,
        Ended::Lost { lasted } if lasted >= STABLE_SESSION => 0,
        _ => attempt,
    };
    let schedule: &[Duration] = match ended {
        Ended::ExtensionAway => &EXTENSION_RETRY,
        _ => &PORTAL_RETRY,
    };
    let delay = schedule[(attempt as usize).min(schedule.len() - 1)];
    Some((delay, attempt + 1))
}

/// What the coordinator tells the session task.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Ctl {
    /// A peer started (true) or stopped driving this machine.
    Driven(bool),
    /// The set of edges that lead somewhere changed: re-arm.
    Edges,
}

/// Replace the barriers. The portal refuses SetPointerBarriers on an enabled
/// session ("Session already enabled" — the new set is rejected and the old one
/// lost), so an enabled session is disabled around it. A failed Disable is not
/// fatal: the session may already be disabled.
async fn rearm(
    portal: &Portal,
    session: &Session<Portal>,
    state: &Arc<Mutex<PointerState>>,
    enabled: bool,
) -> ashpd::Result<()> {
    if enabled {
        if let Err(e) = bounded("Disable", portal.disable(session, Default::default())).await {
            debug!("Wayland: disable before re-arming: {}", e);
        }
    }
    if let Ok(mut st) = state.lock() {
        st.activation = None;
    }
    bounded("SetPointerBarriers", set_barriers(portal, session, state)).await?;
    if enabled {
        bounded("Enable", portal.enable(session, Default::default())).await?;
    }
    Ok(())
}

/// Await a portal call for at most `PORTAL_CALL_TIMEOUT`.
async fn bounded<T>(what: &str, call: impl std::future::Future<Output = ashpd::Result<T>>) -> ashpd::Result<T> {
    match tokio::time::timeout(PORTAL_CALL_TIMEOUT, call).await {
        Ok(result) => result,
        Err(_) => Err(ashpd::Error::Zbus(ashpd::zbus::Error::Failure(format!("portal {what} did not answer")))),
    }
}

/// True when this process is running inside a Wayland session.
pub fn is_wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE").map(|v| v == "wayland").unwrap_or(false)
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// The pointer's current capture, as the portal reported it.
#[derive(Debug, Clone, PartialEq)]
pub struct Activation {
    pub id: Option<u32>,
    /// Where the compositor pinned the pointer, in zone (logical) coordinates.
    pub x: f64,
    pub y: f64,
    pub since: Instant,
    /// The coordinator grabbed input for this activation (focus went remote).
    pub claimed: bool,
    /// `release()` was called at this moment.
    pub release_requested: Option<Instant>,
    /// `warp_cursor` supplied where the pointer should reappear.
    pub release_to: Option<(f64, f64)>,
}

/// Union of the portal's zones: the desktop the barriers surround.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    /// Clamp a point onto the desktop, `inset` pixels inside its outer edge.
    pub fn clamp(&self, x: f64, y: f64, inset: i32) -> (f64, f64) {
        let lo_x = (self.x + inset) as f64;
        let hi_x = (self.x + self.width - 1 - inset) as f64;
        let lo_y = (self.y + inset) as f64;
        let hi_y = (self.y + self.height - 1 - inset) as f64;
        (x.clamp(lo_x, hi_x), y.clamp(lo_y, hi_y))
    }
}

/// Decide whether the current activation should be released now, and where.
///
/// The three rules that keep the pointer from being stranded (ADR 0007):
/// 1. `release()` always releases — at `warp_cursor`'s target if one arrived,
///    otherwise just inside the edge once the grace period passes.
/// 2. An activation while a peer is driving us is released at once.
/// 3. An activation nobody claims within `UNCLAIMED_TIMEOUT` is released.
pub fn next_release(
    act: &Activation,
    bounds: Bounds,
    receiving_remote: bool,
    now: Instant,
) -> Option<(f64, f64)> {
    let inside = || bounds.clamp(act.x, act.y, 1);
    if let Some(to) = act.release_to {
        return Some(bounds.clamp(to.0, to.1, 0));
    }
    if let Some(at) = act.release_requested {
        return (now.duration_since(at) >= RELEASE_GRACE).then(inside);
    }
    if act.claimed {
        return None;
    }
    if receiving_remote || now.duration_since(act.since) >= UNCLAIMED_TIMEOUT {
        return Some(inside());
    }
    None
}

/// Shared between the adapter (sync calls from the coordinator) and the portal
/// task.
#[derive(Default)]
pub struct PointerState {
    activation: Option<Activation>,
    bounds: Option<Bounds>,
    /// Edges that lead somewhere, `[left, right, top, bottom]`; `None` (not
    /// told yet) arms all four.
    crossing_edges: Option<[bool; 4]>,
}

impl PointerState {
    pub(crate) fn crossing_edges(&self) -> Option<[bool; 4]> {
        self.crossing_edges
    }
    pub(crate) fn bounds(&self) -> Option<Bounds> {
        self.bounds
    }
    pub(crate) fn set_bounds(&mut self, bounds: Option<Bounds>) {
        self.bounds = bounds;
    }
    pub(crate) fn activation(&self) -> Option<&Activation> {
        self.activation.as_ref()
    }
    pub(crate) fn set_activation(&mut self, activation: Option<Activation>) {
        self.activation = activation;
    }
}

/// Wayland pointer tracking for the Linux adapter.
pub struct WaylandPointer {
    state: Arc<Mutex<PointerState>>,
    receiving_remote: Arc<AtomicBool>,
    /// The portal session is up and its barriers are live.
    active: Arc<AtomicBool>,
    /// Where the user's answer stands, for the UI (ADR 0027).
    access: Arc<Mutex<CaptureAccess>>,
    /// Tells the session whether a peer is driving this machine: its barriers
    /// are switched off meanwhile (ADR 0031).
    driven_tx: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<Ctl>>>>,
    /// The capture task is running (attempting, in a session, or waiting to
    /// retry). It stops only when the user declines (ADR 0053).
    running: Arc<AtomicBool>,
    /// Cuts a retry wait short ("ask again").
    retry_now: Arc<tokio::sync::Notify>,
}

impl Default for WaylandPointer {
    fn default() -> Self {
        Self::new()
    }
}

impl WaylandPointer {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(PointerState::default())),
            receiving_remote: Arc::new(AtomicBool::new(false)),
            active: Arc::new(AtomicBool::new(false)),
            access: Arc::new(Mutex::new(CaptureAccess::Unavailable)),
            driven_tx: Arc::new(Mutex::new(None)),
            running: Arc::new(AtomicBool::new(false)),
            retry_now: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub fn access(&self) -> CaptureAccess {
        self.access.lock().map(|a| *a).unwrap_or(CaptureAccess::Unavailable)
    }

    /// Ask again — only when nothing is pending or granted, so a click never
    /// stacks a second dialog on the first.
    pub fn request_again(&self) {
        if matches!(self.access(), CaptureAccess::Declined | CaptureAccess::Unavailable) {
            self.start();
        }
    }

    /// Start input capture on the current tokio runtime: the GNOME Shell
    /// extension when it answers, else the portal, where GNOME shows a consent
    /// dialog and no edge can fire until someone answers it.
    ///
    /// The task keeps capture alive (ADR 0053): whenever a session ends — the
    /// compositor destroyed it, a stuck capture was closed, the extension went
    /// away — it tries again after a growing wait. Only the user declining
    /// stops it. Called while the task runs, this cuts its wait short.
    pub fn start(&self) {
        if self.running.swap(true, Ordering::SeqCst) {
            self.retry_now.notify_one();
            return;
        }
        let state = self.state.clone();
        let receiving_remote = self.receiving_remote.clone();
        let active = self.active.clone();
        let access = self.access.clone();
        let running = self.running.clone();
        let retry_now = self.retry_now.clone();
        let set = |access: &Arc<Mutex<CaptureAccess>>, to: CaptureAccess| {
            if let Ok(mut a) = access.lock() {
                *a = to;
            }
        };
        set(&access, CaptureAccess::Waiting);
        let (driven_tx, mut driven_rx) = tokio::sync::mpsc::unbounded_channel();
        if let Ok(mut slot) = self.driven_tx.lock() {
            *slot = Some(driven_tx);
        }
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            // Once the extension has served this run, its absence is a gap
            // (shell restart, update), not a reason to prompt via the portal.
            let mut extension_seen = false;
            loop {
                // Queued for an earlier session; a new one reads current state.
                while driven_rx.try_recv().is_ok() {}
                let began = Instant::now();
                // The GNOME Shell extension, when installed and enabled: the
                // same barriers with no consent prompt (ADR 0052).
                let ended = match super::shell_extension::connect().await {
                    Ok(stream) => {
                        info!("Wayland: using the OpenKB-KVM GNOME Shell extension for edge barriers");
                        extension_seen = true;
                        let _ = super::shell_extension::run(
                            stream,
                            state.clone(),
                            receiving_remote.clone(),
                            active.clone(),
                            access.clone(),
                            &mut driven_rx,
                        )
                        .await;
                        Ended::Lost { lasted: began.elapsed() }
                    }
                    Err(e) if extension_seen => {
                        debug!("Wayland: GNOME Shell extension not back yet ({})", e);
                        Ended::ExtensionAway
                    }
                    Err(e) => {
                        if attempt == 0 {
                            info!("Wayland: GNOME Shell extension not available ({}) — using the input-capture portal", e);
                            info!("Wayland: requesting input capture — GNOME will ask to allow it on this machine");
                        } else {
                            debug!("Wayland: GNOME Shell extension not available ({})", e);
                        }
                        set(&access, CaptureAccess::Waiting);
                        match run_session(
                            state.clone(),
                            receiving_remote.clone(),
                            active.clone(),
                            access.clone(),
                            &mut driven_rx,
                        )
                        .await
                        {
                            Ok(()) => {
                                info!("Wayland: input capture session ended");
                                Ended::Lost { lasted: began.elapsed() }
                            }
                            Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
                                warn!(
                                    "Wayland: input capture was declined. This machine can still be \
                                     controlled, but cannot hand the cursor to a peer until it is \
                                     allowed (the app offers to ask again)."
                                );
                                Ended::Declined
                            }
                            Err(e) => {
                                let ended = Ended::Lost { lasted: began.elapsed() };
                                // A desktop with no portal fails every attempt:
                                // say so once, not every few minutes.
                                if next_attempt(ended, attempt).is_some_and(|(_, n)| n <= 1) {
                                    warn!(
                                        "Wayland: input capture ended or unavailable ({}). This machine \
                                         can still be controlled, but cannot hand the cursor to a peer \
                                         until it is back.",
                                        e
                                    );
                                } else {
                                    debug!("Wayland: input capture still unavailable ({})", e);
                                }
                                ended
                            }
                        }
                    }
                };
                active.store(false, Ordering::SeqCst);
                let Some((delay, next)) = next_attempt(ended, attempt) else {
                    // Stopped before the state says so: an "ask again" that
                    // sees Declined must find the task gone and start it anew.
                    running.store(false, Ordering::SeqCst);
                    set(&access, CaptureAccess::Declined);
                    return;
                };
                attempt = next;
                set(&access, CaptureAccess::Unavailable);
                if ended == Ended::ExtensionAway || attempt > 2 {
                    debug!("Wayland: trying input capture again in {}s", delay.as_secs());
                } else {
                    info!("Wayland: trying input capture again in {}s", delay.as_secs());
                }
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = retry_now.notified() => {
                        info!("Wayland: asked to try input capture again now");
                        attempt = 0;
                    }
                }
            }
        });
    }

    /// The pointer position, when it is known: pinned against a barrier and
    /// not yet claimed. Everywhere else Wayland does not tell us.
    pub fn position(&self) -> Option<(i32, i32)> {
        let st = self.state.lock().ok()?;
        let act = st.activation.as_ref()?;
        if act.claimed || act.release_requested.is_some() {
            return None;
        }
        let (x, y) = match st.bounds {
            Some(b) => b.clamp(act.x, act.y, 0),
            None => (act.x, act.y),
        };
        Some((x as i32, y as i32))
    }

    /// The coordinator grabbed input: keep the pointer captured.
    pub fn claim(&self) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(act) = st.activation.as_mut() {
                act.claimed = true;
            }
        }
    }

    /// The coordinator released input: give the pointer back (see `place`).
    pub fn release(&self) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(act) = st.activation.as_mut() {
                if act.release_requested.is_none() {
                    act.release_requested = Some(Instant::now());
                }
            }
        }
    }

    /// Route a cursor warp. Returns true if the portal handles it: either the
    /// pointer is captured (a warp is meaningless until release) or a release
    /// is pending, in which case this is where it reappears. Returns false
    /// when nothing is captured, and the caller should move the pointer itself.
    pub fn place(&self, x: i32, y: i32) -> bool {
        let Ok(mut st) = self.state.lock() else { return false };
        let Some(act) = st.activation.as_mut() else { return false };
        if act.release_requested.is_some() || !act.claimed {
            act.release_requested.get_or_insert_with(Instant::now);
            act.release_to = Some((x as f64, y as f64));
        }
        true
    }

    pub fn set_receiving_remote(&self, receiving: bool) {
        self.receiving_remote.store(receiving, Ordering::SeqCst);
        if let Some(tx) = self.driven_tx.lock().ok().and_then(|t| t.clone()) {
            let _ = tx.send(Ctl::Driven(receiving));
        }
    }

    /// Arm barriers only on these edges, `[left, right, top, bottom]`: one on
    /// an edge that leads nowhere can only capture the pointer (ADR 0031).
    pub fn set_crossing_edges(&self, edges: [bool; 4]) {
        let changed = match self.state.lock() {
            Ok(mut st) => {
                let changed = st.crossing_edges != Some(edges);
                st.crossing_edges = Some(edges);
                changed
            }
            Err(_) => false,
        };
        if changed {
            if let Some(tx) = self.driven_tx.lock().ok().and_then(|t| t.clone()) {
                let _ = tx.send(Ctl::Edges);
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }
}

type Portal = InputCapture;

/// Where the InputCapture portal's restore token is kept (portal v2+). It is a
/// standing grant to capture this machine's input, so it is private to the
/// user (0600).
fn restore_token_path() -> std::path::PathBuf {
    crate::config::config_dir().join("input-capture-restore-token")
}

fn load_restore_token() -> Option<String> {
    std::fs::read_to_string(restore_token_path())
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn save_restore_token(token: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = restore_token_path();
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| f.write_all(token.as_bytes()));
    if let Err(e) = written {
        warn!("Could not save the input-capture restore token to {}: {}", path.display(), e);
    }
}

async fn run_session(
    state: Arc<Mutex<PointerState>>,
    receiving_remote: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    access: Arc<Mutex<CaptureAccess>>,
    driven_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Ctl>,
) -> ashpd::Result<()> {
    let portal = InputCapture::new().await?;
    let wanted = Capabilities::Keyboard | Capabilities::Pointer;
    let session = if portal.version() >= 2 {
        // Version 2 can remember the grant: ask once, then restore it silently
        // at every later start until the user revokes it — no dialog, which on
        // GNOME opens unattached (we have no window to parent it to) and so
        // tends to sit behind other windows.
        let token = load_restore_token();
        let restoring = token.is_some();
        let session = portal.create_session2(CreateSession2Options::default()).await?;
        let started = portal
            .start(
                &session,
                None,
                StartOptions::default()
                    .set_capabilities(wanted)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token),
            )
            .await?
            .response()?;
        if let Some(next) = started.restore_token() {
            save_restore_token(next); // single-use: replace it every time
        }
        info!(
            "Wayland: input capture allowed (capabilities {:?}, {})",
            started.capabilities(),
            if restoring { "restored without asking" } else { "remembered for next time" }
        );
        session
    } else {
        // Version 1 (GNOME 50 / xdg-desktop-portal 1.21, 2026-10):
        // no persistence — the user is asked at every start.
        let (session, caps) = portal
            .create_session(None, CreateSessionOptions::default().set_capabilities(wanted))
            .await?;
        info!("Wayland: input capture allowed (capabilities {:?}; portal v1 cannot remember it)", caps);
        session
    };
    if let Ok(mut a) = access.lock() {
        *a = CaptureAccess::Granted;
    }

    let mut activated = portal.receive_activated().await?;
    let mut deactivated = portal.receive_deactivated().await?;
    let mut disabled = portal.receive_disabled().await?;
    let mut zones_changed = portal.receive_zones_changed().await?;

    set_barriers(&portal, &session, &state).await?;
    // The portal requires an EIS connection before Enable. Forwarded input is
    // read from evdev, so the socket is only held open, never read (ADR 0007).
    let _eis: OwnedFd = portal.connect_to_eis(&session, Default::default()).await?;
    portal.enable(&session, Default::default()).await?;
    active.store(true, Ordering::SeqCst);
    info!("Wayland: edge barriers armed");

    // Signals are delivered only to the session's owner, and this process
    // holds a single session, so every event below is ours.
    let mut tick = tokio::time::interval(TICK);
    // Barriers are on unless a peer is driving this machine (ADR 0031).
    let mut enabled = true;
    // A Disabled signal shortly after a Disable of our own (re-arm, being driven)
    // is that Disable echoing back, not the compositor: re-arming on it would
    // disable again and loop.
    let mut own_disable_at: Option<Instant> = None;
    // A session that replaces a lost one can begin mid-drive (ADR 0053); the
    // Driven(true) that said so went to the old session.
    if receiving_remote.load(Ordering::SeqCst) {
        own_disable_at = Some(Instant::now());
        bounded("Disable", portal.disable(&session, Default::default())).await?;
        enabled = false;
        info!("Wayland: edge barriers off while this machine is being driven");
    }
    let echo = |at: &Option<Instant>| at.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
    let outcome: ashpd::Result<()> = async {
        loop {
            tokio::select! {
                Some(ev) = activated.next() => {
                    let (x, y) = ev.cursor_position().unwrap_or((0.0, 0.0));
                    info!("Wayland: pointer captured at a barrier ({:.0}, {:.0}) id={:?}", x, y, ev.activation_id());
                    if let Ok(mut st) = state.lock() {
                        st.activation = Some(Activation {
                            id: ev.activation_id(),
                            x: x as f64,
                            y: y as f64,
                            since: Instant::now(),
                            claimed: false,
                            release_requested: None,
                            release_to: None,
                        });
                    }
                }
                Some(ev) = deactivated.next() => {
                    // The compositor ended the capture itself.
                    if let Ok(mut st) = state.lock() {
                        if st.activation.as_ref().map(|a| a.id) == Some(ev.activation_id()) {
                            st.activation = None;
                        }
                    }
                }
                Some(_) = disabled.next() => {
                    if let Ok(mut st) = state.lock() {
                        st.activation = None;
                    }
                    // The compositor disabled the session (displays changed, …).
                    // Our own Disable may also end here: re-arm only when the
                    // barriers are meant to be on, and never end the session over
                    // a re-arm that loses a race with our own Enable.
                    if enabled && !echo(&own_disable_at) {
                        info!("Wayland: input capture disabled by compositor — re-arming barriers");
                        own_disable_at = Some(Instant::now());
                        if let Err(e) = rearm(&portal, &session, &state, true).await {
                            warn!("Wayland: could not re-arm after a compositor disable: {}", e);
                        }
                    }
                }
                Some(_) = zones_changed.next() => {
                    info!("Wayland: display layout changed — re-arming barriers");
                    own_disable_at = Some(Instant::now());
                    rearm(&portal, &session, &state, enabled).await?;
                }
                Some(ctl) = driven_rx.recv() => match ctl {
                    Ctl::Edges => {
                        // While driven (disabled) the new set simply waits for Enable.
                        info!("Wayland: crossing edges changed — re-arming barriers");
                        own_disable_at = Some(Instant::now());
                        rearm(&portal, &session, &state, enabled).await?;
                    }
                    // Being driven, this machine needs no barriers — the controller
                    // decides every exit — and each one the driven pointer touched
                    // captured it, freezing and hiding the cursor (ADR 0031).
                    Ctl::Driven(true) if enabled => {
                        if let Ok(mut st) = state.lock() {
                            st.activation = None;
                        }
                        own_disable_at = Some(Instant::now());
                        bounded("Disable", portal.disable(&session, Default::default())).await?;
                        enabled = false;
                        info!("Wayland: edge barriers off while this machine is being driven");
                    }
                    Ctl::Driven(false) if !enabled => {
                        bounded("Enable", portal.enable(&session, Default::default())).await?;
                        enabled = true;
                        info!("Wayland: edge barriers back on");
                    }
                    Ctl::Driven(_) => {}
                },
                _ = tick.tick() => {
                    let (release, stuck) = {
                        let Ok(st) = state.lock() else { continue };
                        let stuck = st.activation.as_ref().is_some_and(|a| {
                            !a.claimed && a.release_requested.is_none() && a.since.elapsed() >= STUCK_CAPTURE
                        });
                        let release = match (st.activation.as_ref(), st.bounds) {
                            (Some(act), Some(bounds)) => next_release(
                                act,
                                bounds,
                                receiving_remote.load(Ordering::SeqCst),
                                Instant::now(),
                            )
                            .map(|pos| (act.id, pos)),
                            _ => None,
                        };
                        (release, stuck)
                    };
                    if stuck {
                        warn!("Wayland: a capture outlived every release — closing the session to free this machine's input");
                        return Err(ashpd::Error::Zbus(ashpd::zbus::Error::Failure("capture stuck".into())));
                    }
                    if let Some((id, (x, y))) = release {
                        if let Ok(mut st) = state.lock() {
                            st.activation = None;
                        }
                        info!("Wayland: releasing pointer at ({:.0}, {:.0})", x, y);
                        let released = bounded(
                            "Release",
                            portal.release(
                                &session,
                                ReleaseOptions::default()
                                    .set_activation_id(id)
                                    .set_cursor_position((x, y)),
                            ),
                        )
                        .await;
                        if let Err(e) = released {
                            warn!("Wayland: failed to release pointer: {}", e);
                            // A release that did not happen leaves the capture in
                            // place: end the session, which always frees it.
                            return Err(e);
                        }
                    }
                }
            }
        }
    }
    .await;
    // Closing the session ends any capture still active, whatever the reason we
    // are leaving.
    if let Err(e) = bounded("Close", session.close()).await {
        warn!("Wayland: could not close the input-capture session: {}", e);
    }
    if let Ok(mut st) = state.lock() {
        st.activation = None;
    }
    outcome
}

/// Register a barrier on every edge of every zone. Edges shared between two
/// monitors are rejected by the compositor, which is what we want — only the
/// outer edges of the desktop should trigger a crossing.
async fn set_barriers(
    portal: &Portal,
    session: &Session<Portal>,
    state: &Arc<Mutex<PointerState>>,
) -> ashpd::Result<()> {
    let zones = portal.zones(session, Default::default()).await?.response()?;
    let crossing = state.lock().ok().and_then(|st| st.crossing_edges).unwrap_or([true; 4]);
    let mut barriers = Vec::new();
    let mut union: Option<(i32, i32, i32, i32)> = None;
    for (n, r) in zones.regions().iter().enumerate() {
        let (x, y, w, h) = (r.x_offset(), r.y_offset(), r.width() as i32, r.height() as i32);
        union = Some(match union {
            None => (x, y, x + w, y + h),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x + w), y1.max(y + h)),
        });
        let edges = [
            (x, y, x, y + h - 1),         // left
            (x + w, y, x + w, y + h - 1), // right
            (x, y, x + w - 1, y),         // top
            (x, y + h, x + w - 1, y + h), // bottom
        ];
        for (i, pos) in edges.into_iter().enumerate() {
            if !crossing[i] {
                continue; // leads nowhere: a barrier here could only capture
            }
            if let Some(id) = BarrierID::new((n * 4 + i + 1) as u32) {
                barriers.push(Barrier::new(id, pos));
            }
        }
    }
    if let Some((x0, y0, x1, y1)) = union {
        if let Ok(mut st) = state.lock() {
            st.bounds = Some(Bounds { x: x0, y: y0, width: x1 - x0, height: y1 - y0 });
        }
    }
    let resp = portal
        .set_pointer_barriers(session, &barriers, zones.zone_set(), Default::default())
        .await?
        .response()?;
    info!(
        "Wayland: {} zone(s), {} barrier(s) set, {} rejected (shared edges)",
        zones.regions().len(),
        barriers.len() - resp.failed_barriers().len(),
        resp.failed_barriers().len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Bounds = Bounds { x: 0, y: 0, width: 1920, height: 1200 };

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn declining_stops_the_retries() {
        assert_eq!(next_attempt(Ended::Declined, 0), None);
        assert_eq!(next_attempt(Ended::Declined, 7), None);
    }

    #[test]
    fn a_failing_portal_is_retried_less_and_less_often() {
        let failed = Ended::Lost { lasted: Duration::ZERO };
        let mut attempt = 0;
        let mut waits = Vec::new();
        for _ in 0..6 {
            let (wait, next) = next_attempt(failed, attempt).unwrap();
            waits.push(wait);
            attempt = next;
        }
        assert_eq!(waits, [secs(2), secs(10), secs(60), secs(300), secs(300), secs(300)]);
    }

    #[test]
    fn losing_a_working_session_starts_the_waits_over() {
        // The 2026-11-20 case: a session hours old destroyed by a display change.
        let lost = Ended::Lost { lasted: secs(3600) };
        assert_eq!(next_attempt(lost, 5), Some((secs(2), 1)));
        // A session that barely started does not reset them.
        assert_eq!(next_attempt(Ended::Lost { lasted: secs(5) }, 3), Some((secs(300), 4)));
    }

    #[test]
    fn waiting_for_the_extension_stays_short() {
        assert_eq!(next_attempt(Ended::ExtensionAway, 0), Some((secs(2), 1)));
        assert_eq!(next_attempt(Ended::ExtensionAway, 50), Some((secs(10), 51)));
    }

    fn act(x: f64, y: f64, since: Instant) -> Activation {
        Activation {
            id: Some(1),
            x,
            y,
            since,
            claimed: false,
            release_requested: None,
            release_to: None,
        }
    }

    #[test]
    fn fresh_activation_is_held_for_the_coordinator() {
        let now = Instant::now();
        assert_eq!(next_release(&act(1920.0, 500.0, now), B, false, now), None);
    }

    #[test]
    fn unclaimed_activation_is_released_just_inside_the_edge() {
        let t0 = Instant::now();
        let later = t0 + UNCLAIMED_TIMEOUT;
        assert_eq!(
            next_release(&act(1920.0, 500.0, t0), B, false, later),
            Some((1918.0, 500.0))
        );
        assert_eq!(
            next_release(&act(0.0, 13.0, t0), B, false, later),
            Some((1.0, 13.0))
        );
    }

    #[test]
    fn claimed_activation_is_held_indefinitely() {
        let t0 = Instant::now();
        let mut a = act(1920.0, 500.0, t0);
        a.claimed = true;
        assert_eq!(next_release(&a, B, false, t0 + Duration::from_secs(60)), None);
    }

    #[test]
    fn activation_while_controlled_by_a_peer_is_released_at_once() {
        let now = Instant::now();
        assert_eq!(
            next_release(&act(0.0, 600.0, now), B, true, now),
            Some((1.0, 600.0))
        );
    }

    #[test]
    fn release_goes_to_the_warp_target() {
        let t0 = Instant::now();
        let mut a = act(1920.0, 500.0, t0);
        a.claimed = true;
        a.release_requested = Some(t0);
        a.release_to = Some((1910.0, 300.0));
        assert_eq!(next_release(&a, B, false, t0), Some((1910.0, 300.0)));
    }

    #[test]
    fn release_without_a_warp_falls_back_after_the_grace_period() {
        let t0 = Instant::now();
        let mut a = act(1920.0, 500.0, t0);
        a.claimed = true;
        a.release_requested = Some(t0);
        assert_eq!(next_release(&a, B, false, t0), None);
        assert_eq!(
            next_release(&a, B, false, t0 + RELEASE_GRACE),
            Some((1918.0, 500.0))
        );
    }

    #[test]
    fn warp_target_is_clamped_onto_the_desktop() {
        let t0 = Instant::now();
        let mut a = act(1920.0, 500.0, t0);
        a.release_requested = Some(t0);
        a.release_to = Some((5000.0, -20.0));
        assert_eq!(next_release(&a, B, false, t0), Some((1919.0, 0.0)));
    }
}
