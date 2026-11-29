#![allow(dead_code)]

mod clipboard;
mod config;
mod discovery;
mod input;
mod ipc;
mod logfile;
mod memwatch;
mod net;
mod normalize;
mod onboarding;
mod pair_cli;
mod platform;
mod screen;
mod security;
mod timing;
mod transfer;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use config::Config;
use discovery::service::{DiscoveryEvent, DiscoveryService};
use input::types::InputEvent;
use ipc::handler::RequestHandler;
use ipc::protocol::{DaemonEvent, FlashKind, DaemonStatus, DiagnosticInfo, OnboardingMilestoneInfo, PeerHealthInfo, PeerInfo, ScreenRect};
use ipc::IpcServer;
use net::connection::{PeerConnectionHandle, PeerEvent};
use onboarding::{failures, kinds, Recorder};
use clipboard::ClipboardReassembly;
use net::protocol::{ClipboardContent, WireMessage};
use input::shake::ShakeDetector;
use input::translate::{self, PeerOs};
use net::server::PeerServer;
use platform::PlatformEvent;
use screen::arrangement::ScreenArrangement;

// Every allocation goes through the memwatch tripwire, so a runaway buffer logs
// the code that grew it (ADR 0054).
#[global_allocator]
static ALLOC: memwatch::Tripwire = memwatch::Tripwire;
use screen::edge::detect_edge_hit;
use transfer::progress::TransferProgress;
use transfer::receiver::FileReceiver;
use transfer::sender::{prepare_file, FileChunkReader};

#[derive(Parser, Debug)]
#[command(name = "openkb-kvm", about = "Cross-platform keyboard/mouse sharing daemon")]
struct Args {
    /// Override the listen port
    #[arg(short, long)]
    port: Option<u16>,

    /// Override the IPC socket path
    #[arg(short, long)]
    socket: Option<String>,

    /// Disable mDNS discovery
    #[arg(long)]
    no_discovery: bool,

    /// Override the directory holding config, TLS identity, trust store and PID
    /// file. Give each instance its own to run several daemons on one machine.
    #[arg(long)]
    config_dir: Option<PathBuf>,

    /// Read the IPC token from stdin (how the app launches the daemon). Without
    /// it, the daemon makes its own and writes it to `<config dir>/ipc-token`
    /// for development tools (ADR 0025).
    #[arg(long)]
    ipc_token_stdin: bool,

    /// Write the log to this file, rotated by size while running, instead of
    /// stderr. For a daemon started without the app, which otherwise rotates
    /// the log for it (ADR 0058).
    #[arg(long)]
    log_file: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Answer pairing requests from this terminal, for a daemon running
    /// without the app (ADR 0058). Talks to the running daemon; starts nothing.
    Pair,
}

/// Focus state machine.
#[derive(Debug, Clone)]
enum FocusState {
    /// Controlling this local machine.
    Local,
    /// Sending input to a remote peer.
    Remote(String),
}

fn pid_file_path() -> PathBuf {
    config::config_dir().join("daemon.pid")
}

/// Kill any previously running daemon instance and clean up stale state.
fn kill_previous_instance() {
    let pid_path = pid_file_path();
    if let Ok(contents) = std::fs::read_to_string(&pid_path) {
        if let Ok(pid) = contents.trim().parse::<i32>() {
            kill_pid(pid);
        }
        let _ = std::fs::remove_file(&pid_path);
    }
}

#[cfg(unix)]
fn kill_pid(pid: i32) {
    unsafe {
        if libc::kill(pid, 0) == 0 {
            eprintln!("Killing previous daemon instance (pid {})", pid);
            libc::kill(pid, libc::SIGTERM);
            // Give it a moment to shut down.
            std::thread::sleep(Duration::from_millis(500));
            // Force kill if still alive.
            if libc::kill(pid, 0) == 0 {
                libc::kill(pid, libc::SIGKILL);
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(windows)]
fn kill_pid(pid: i32) {
    eprintln!("Killing previous daemon instance (pid {})", pid);
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output();
    std::thread::sleep(Duration::from_millis(200));
}

fn write_pid_file() {
    let pid_path = pid_file_path();
    let _ = config::write_private(&pid_path, std::process::id().to_string().as_bytes());
}

fn remove_pid_file() {
    let _ = std::fs::remove_file(pid_file_path());
}

/// Whether a peer is currently trusted: we have its reported fingerprint and the
/// user has accepted that exact fingerprint for this machine_id (TOFU).
/// The pairing question for `machine_id`, if one should be asked now: the peer
/// is not trusted, its commit-then-reveal exchange has produced a code, and
/// this exact question is not already open (ADR 0041). Records it as open.
#[allow(clippy::too_many_arguments)]
fn pairing_prompt(
    machine_id: &str,
    hostname: &str,
    fingerprint: &str,
    local_fingerprint: &str,
    known_peers: &security::auth::KnownPeers,
    exchanges: &HashMap<String, security::pairing::Exchange>,
    pending_auth: &mut HashMap<String, (String, String)>,
    force: bool,
) -> Option<DaemonEvent> {
    if known_peers.is_trusted(machine_id, fingerprint) {
        return None;
    }
    let code = exchanges.get(machine_id)?.code(local_fingerprint, fingerprint)?;
    let open = pending_auth.get(machine_id).map(|(f, c)| (f.as_str(), c.as_str()));
    if !force && !security::pairing::should_prompt(open, fingerprint, &code) {
        return None;
    }
    pending_auth.insert(machine_id.to_string(), (fingerprint.to_string(), code.clone()));
    Some(DaemonEvent::PeerAuthRequest {
        machine_id: machine_id.to_string(),
        hostname: hostname.to_string(),
        fingerprint: fingerprint.to_string(),
        pairing_code: code,
        key_changed: security::pairing::key_changed(
            known_peers.peers.get(machine_id).map(|p| (p.fingerprint.as_str(), p.trusted)),
            fingerprint,
        ),
    })
}

fn peer_trusted(
    known_peers: &security::auth::KnownPeers,
    peer_fingerprints: &HashMap<String, String>,
    machine_id: &str,
) -> bool {
    peer_fingerprints
        .get(machine_id)
        .map(|fp| known_peers.is_trusted(machine_id, fp))
        .unwrap_or(false)
}


/// How long after a focus arrival the local-reclaim detector is armed. The warp
/// and grab release that place the arriving cursor produce local mouse events;
/// they must drain first or they read as the local user taking over.
const RECLAIM_ARM_DELAY: Duration = Duration::from_millis(100);

/// How long clipboard and file data to a peer pause after focus moves to it, so
/// nothing bulky competes with the cursor arriving there.
const HANDOFF_BULK_HOLD: Duration = Duration::from_millis(250);

/// Shake-to-locate is ignored this long after any crossing (ADR 0022).
const SHAKE_QUIET_AFTER_CROSSING: Duration = Duration::from_secs(2);

/// Share a local copy with one peer: offered when large (the peer fetches it
/// when it is pasted, ADR 0016), streamed in the background otherwise.
///
/// Never blocks and never delays input: the connection writer sends it in small
/// chunks only when nothing latency-critical is waiting, pauses it right after a
/// handoff, and a newer copy replaces it mid-transfer (see `PeerWriter`). The
/// content is shared, not copied, across peers.
fn share_clipboard(
    handle: &PeerConnectionHandle,
    content: &std::sync::Arc<ClipboardContent>,
    stream_id: u64,
    hash: u64,
) {
    if content.byte_len() > net::protocol::MAX_CLIPBOARD_BYTES {
        debug!(
            "Clipboard payload of {} bytes is over the share limit; not sending to {}",
            content.byte_len(),
            handle.machine_id
        );
        return;
    }
    if content.byte_len() >= net::protocol::LAZY_CLIPBOARD_MIN {
        crate::timing::mark("clipboard_offered", format_args!(
            "to={} bytes={}", handle.machine_id, content.byte_len(),
        ));
        handle.write_tx.offer_clipboard(content, stream_id, hash);
        return;
    }
    crate::timing::mark("clipboard_queued", format_args!(
        "to={} bytes={}", handle.machine_id, content.byte_len(),
    ));
    handle.write_tx.send_clipboard(content.clone(), stream_id);
}

/// Apply clipboard content received from a peer, then relay it to the rest of
/// the mesh so every machine converges on the same clipboard.
///
/// The local write is queued, not performed here — PNG decode and the system
/// clipboard call happen on the clipboard writer thread.
/// Write a peer's clipboard content locally. Never forward it.
///
/// Peers form a full mesh — every daemon auto-connects to every other — so the
/// machine where the copy happened already sends to everyone directly. This used
/// to relay received content to every other peer as well, and with three
/// machines that is a cycle with nothing to stop it: A→B→C→A→… A 250 KB
/// screenshot went round about 25 times a second, the daemons pegged four
/// cores, and cursor forwarding stuttered behind it. Echo suppression could not
/// help: it guards the local clipboard watcher, and the relay fired on receipt.
fn apply_peer_clipboard(platform: &dyn platform::PlatformAdapter, content: ClipboardContent) {
    platform.queue_clipboard_write(content);
}

/// A message's variant name, for logs — never its payload (clipboard and file
/// data are user data).
fn message_kind(message: &WireMessage) -> String {
    let full = format!("{:?}", message);
    full.split(|c: char| c == ' ' || c == '(' || c == '{').next().unwrap_or("?").to_string()
}

/// Ask the UI app to flash this machine's displays (ADR 0020). Never waits: a
/// full UI channel drops the flash rather than delay the cursor.
fn flash(broadcast_tx: &mpsc::Sender<DaemonEvent>, kind: ipc::protocol::FlashKind, at: Option<(i32, i32)>) {
    timing::mark("flash_requested", format_args!("kind={:?}", kind));
    let _ = broadcast_tx.try_send(DaemonEvent::Flash { kind, at });
}

/// What motion forwarded to `target` is multiplied by (ADR 0023): its speed
/// setting and, with physical matching on, the density ratio.
fn motion_factor(
    config: &Config,
    own: normalize::DisplayInfo,
    peer_display: &HashMap<String, (normalize::DisplayInfo, bool)>,
    target: &str,
) -> f64 {
    let speed = config.pointer_speed.get(target).copied().map(normalize::clamp_speed).unwrap_or(1.0);
    let ratio = if config.match_physical_size {
        normalize::physical_ratio(own.points_per_mm, peer_display.get(target).and_then(|(d, _)| d.points_per_mm))
    } else {
        1.0
    };
    speed * ratio
}

fn normalization_info(
    config: &Config,
    own: normalize::DisplayInfo,
    peer_display: &HashMap<String, (normalize::DisplayInfo, bool)>,
    peer_ids: impl Iterator<Item = String>,
) -> ipc::protocol::NormalizationInfo {
    let peers = peer_ids
        .map(|id| {
            let display = peer_display.get(&id).map(|(d, _)| *d).unwrap_or_default();
            ipc::protocol::PeerNormalization {
                pointer_speed: config.pointer_speed.get(&id).copied().map(normalize::clamp_speed).unwrap_or(1.0),
                points_per_mm: display.points_per_mm,
                cursor_mm: display.cursor_mm(),
                motion_factor: motion_factor(config, own, peer_display, &id),
                machine_id: id,
            }
        })
        .collect();
    ipc::protocol::NormalizationInfo {
        match_physical_size: config.match_physical_size,
        match_cursor_size: config.match_cursor_size,
        points_per_mm: own.points_per_mm,
        cursor_mm: own.cursor_mm(),
        peers,
    }
}

/// Cancel every transfer with a peer whose connection is gone, and delete the
/// part of any file it was sending us. Called from every path that drops a
/// connection — the disconnect event, the UI's Disconnect, a heartbeat timeout
/// — because before 2026-10-01 only the first one cleaned up, and the others
/// left half-written files in the download folder.
async fn cancel_transfers_with(
    peer: &str,
    active_sends: &mut HashMap<String, (String, PathBuf, TransferProgress)>,
    active_receives: &mut HashMap<String, (String, FileReceiver, TransferProgress)>,
    broadcast_tx: &mpsc::Sender<DaemonEvent>,
) {
    let sends: Vec<String> = active_sends.iter().filter(|(_, (p, _, _))| p == peer).map(|(t, _)| t.clone()).collect();
    for tid in sends {
        if let Some((_, _, progress)) = active_sends.remove(&tid) {
            let _ = broadcast_tx.send(DaemonEvent::Error {
                message: format!("Transfer cancelled (peer disconnected): {}", progress.filename),
            }).await;
        }
    }
    let receives: Vec<String> = active_receives.iter().filter(|(_, (p, _, _))| p == peer).map(|(t, _)| t.clone()).collect();
    for tid in receives {
        if let Some((_, receiver, progress)) = active_receives.remove(&tid) {
            receiver.discard().await;
            let _ = broadcast_tx.send(DaemonEvent::Error {
                message: format!("Transfer cancelled (peer disconnected): {}", progress.filename),
            }).await;
        }
    }
}

/// Derive this machine's view of the layout (ADR 0028) into `arrangement`,
/// which edge detection and crossings read: this machine and every connected
/// one, placed by the document or auto-placed.
fn apply_layout(
    arrangement: &mut screen::arrangement::ScreenArrangement,
    layout: &screen::layout::Layout,
    local: &str,
    local_size: (u32, u32),
    connections: &HashMap<String, PeerConnectionHandle>,
) {
    let mut present = std::collections::BTreeMap::new();
    present.insert(local.to_string(), local_size);
    for (id, handle) in connections {
        present.insert(id.clone(), (handle.screen_width, handle.screen_height));
    }
    arrangement.screens.clear();
    for p in layout.view(local, &present) {
        arrangement.screens.insert(p.machine_id.clone(), screen::arrangement::ScreenPosition {
            machine_id: p.machine_id,
            x: p.x,
            y: p.y,
            width: p.width,
            height: p.height,
            edit_epoch: layout.version.epoch,
            writer_id: layout.version.writer.clone(),
            timestamp: layout.version.timestamp,
        });
    }
}

fn ui_screens(
    arrangement: &screen::arrangement::ScreenArrangement,
    monitors_of: &HashMap<String, Vec<screen::monitors::MonitorRect>>,
) -> Vec<ScreenRect> {
    arrangement.screens.values().map(|s| ScreenRect {
        machine_id: s.machine_id.clone(),
        x: s.x,
        y: s.y,
        width: s.width,
        height: s.height,
        monitors: monitors_of.get(&s.machine_id).cloned().unwrap_or_default(),
    }).collect()
}

fn describe(arrangement: &screen::arrangement::ScreenArrangement) -> Vec<String> {
    let mut v: Vec<String> = arrangement.screens.iter()
        .map(|(id, s)| format!("{}@({},{} {}x{})", &id[..8.min(id.len())], s.x, s.y, s.width, s.height))
        .collect();
    v.sort();
    v
}

/// Resolves when the process is asked to terminate (SIGTERM — how the UI app
/// and the installer stop the daemon). Never on Windows.
async fn terminate_requested() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            term.recv().await;
            return;
        }
    }
    std::future::pending::<()>().await
}

/// Re-exec the daemon binary. Spawns a new process from the same exe path,
/// then exits. The new process calls `kill_previous_instance()` on startup
/// for a clean handoff.
fn restart_daemon(token: &ipc::auth::IpcToken) -> ! {
    let exe = std::env::current_exe().expect("failed to get current exe path");
    let args: Vec<String> = std::env::args().collect();
    info!("Re-execing: {:?} {:?}", exe, &args[1..]);
    let reads_token = args.iter().any(|a| a == "--ipc-token-stdin");
    let mut command = std::process::Command::new(&exe);
    command.args(&args[1..]);
    if reads_token {
        command.stdin(std::process::Stdio::piped());
    }
    let mut child = command.spawn().expect("failed to spawn new daemon process");
    // The successor gets the same token the app holds, the same way: a pipe.
    if reads_token {
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = writeln!(stdin, "{}", token.as_str());
        }
    }
    std::process::exit(0);
}

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize rustls crypto provider.
    rustls::crypto::ring::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("Failed to install rustls crypto provider"))?;

    let args = Args::parse();

    // This must come before *anything* touches config, certs, trust or the PID
    // file — they all resolve through `config::config_dir()`, which caches the
    // first answer. In particular it must precede `kill_previous_instance()`,
    // which reads the PID file: resolving that against the default directory
    // would make a second instance kill the first, which is exactly what
    // running two daemons on one machine has to avoid.
    if let Some(dir) = args.config_dir.clone() {
        config::set_config_dir(dir)?;
    }

    // `pair` is a client of the running daemon, so it branches off here: past
    // this point a daemon starts up, rewrites the token file and kills the
    // previous instance — the very daemon `pair` came to talk to.
    if let Some(Command::Pair) = args.command {
        let socket = match args.socket {
            Some(s) => s,
            None => Config::load()?.ipc_socket_path,
        };
        return pair_cli::run(&socket).await;
    }

    // The control socket's secret (ADR 0025): from the app over stdin, or our
    // own, left in a private file for development tools.
    let ipc_token = if args.ipc_token_stdin {
        ipc::auth::IpcToken::from_reader(std::io::stdin().lock())?
    } else {
        let token = ipc::auth::IpcToken::generate()?;
        token.write_file(&ipc::auth::token_file_path())?;
        token
    };

    // Kill any previous instance before setting up logging (so the message is visible).
    kill_previous_instance();
    write_pid_file();

    // `info` by default. Anything carrying a key — what was typed — logs under
    // its own target, `openkb_keys`, outside this crate's namespace, so no
    // `openkb_kvm_daemon=debug` turns it on by accident: only an explicit
    // RUST_LOG=openkb_keys=debug does. A debug default used to write every
    // keystroke, passwords included, to the log of a hand-started daemon
    // (docs/security/pre-production-plan.md, M13; tests/no_keystroke_logs.rs).
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())
    };
    match &args.log_file {
        Some(path) => {
            let file = logfile::RotatingFile::open(path, logfile::MAX_BYTES)
                .with_context(|| format!("opening log file {}", path.display()))?;
            tracing_subscriber::fmt()
                .with_env_filter(filter())
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(file))
                .init();
        }
        None => tracing_subscriber::fmt().with_env_filter(filter()).init(),
    }

    let mut config = Config::load()?;

    if let Some(port) = args.port {
        config.listen_port = port;
    }
    if let Some(socket) = args.socket {
        config.ipc_socket_path = socket;
    }

    let hostname = hostname::get()
        .map(|h| h.to_string_lossy().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    memwatch::spawn_sampler();

    // Onboarding telemetry — records the install → discover → pair → cross-cursor
    // path for the fresh-machine test. See docs/fresh-machine-test.md.
    let daemon_start = Instant::now();
    let recorder = Recorder::new(daemon_start, Some(onboarding::default_log_path()));
    recorder.record_once(kinds::DAEMON_START, Some(format!("v{}", env!("CARGO_PKG_VERSION"))));

    // Create platform adapter (encapsulates all OS-specific behavior).
    let mut platform = platform::create_adapter();
    let (screen_width, screen_height) = platform.screen_size();


    info!(
        "OpenKB-KVM daemon starting (machine_id={}, hostname={}, port={}, screen={}x{})",
        config.machine_id, hostname, config.listen_port, screen_width, screen_height
    );

    // Channel for UI requests → coordinator.
    let (ui_request_tx, mut ui_request_rx) = mpsc::channel(256);

    // Channel for coordinator → UI broadcast.
    let (broadcast_tx, broadcast_rx) = mpsc::channel(256);

    // Channel for peer events → coordinator.
    let (peer_event_tx, mut peer_event_rx) = mpsc::channel(256);

    // Start platform adapter (input capture, clipboard watcher).
    let mut platform_rx = platform.start()
        .expect("Failed to start platform adapter");

    // Start IPC server.
    let ipc_server = IpcServer::new(config.ipc_socket_path.clone(), ui_request_tx, ipc_token.clone());
    info!("IPC socket: {}", ipc_server.socket_path());
    recorder.record_once(kinds::IPC_READY, Some(ipc_server.socket_path().to_string()));

    tokio::spawn(async move {
        if let Err(e) = ipc_server.run(broadcast_rx).await {
            error!("IPC server error: {}", e);
        }
    });

    // Request handler (coordinator for UI requests).
    let handler = RequestHandler::new(
        config.machine_id.clone(),
        hostname.clone(),
        broadcast_tx.clone(),
    );

    // Initialize TLS certificates.
    let cert_manager = security::cert::CertManager::new()?;
    let (cert_pem, key_pem, fingerprint) = cert_manager.ensure_cert()?;
    let local_fingerprint = fingerprint.clone();
    info!("TLS certificate fingerprint: {}", fingerprint);
    recorder.record_once(kinds::TLS_CERT_READY, Some(fingerprint.clone()));

    // Shared client TLS config, built once. Presents our certificate so peers we
    // dial can bind our identity to the TLS session, and TOFU-accepts theirs
    // (identity is verified after the handshake via the presented cert fingerprint).
    let client_tls_config =
        std::sync::Arc::new(net::client::build_client_config(&cert_pem, &key_pem)?);
    let dialer = net::client::Dialer {
        tls: client_tls_config.clone(),
        machine_id: config.machine_id.clone(),
        hostname: hostname.clone(),
        fingerprint: fingerprint.clone(),
        screen_width,
        screen_height,
        events: peer_event_tx.clone(),
        failures: Default::default(),
    };

    // Start TLS peer server.
    let server = PeerServer::new(
        config.listen_port,
        config.machine_id.clone(),
        hostname.clone(),
        screen_width,
        screen_height,
        fingerprint.clone(),
        cert_pem,
        key_pem,
    )?;
    recorder.record_once(kinds::LISTENER_READY, Some(format!("port={}", config.listen_port)));

    let listen_port = config.listen_port;
    let server_peer_tx = peer_event_tx.clone();
    let server_recorder = recorder.clone();
    tokio::spawn(async move {
        if let Err(e) = server.run(server_peer_tx).await {
            error!("Peer server error: {}", e);
            let msg = e.to_string();
            let category = if msg.contains("Address already in use") || msg.contains("address in use") {
                failures::PORT_IN_USE
            } else {
                failures::TCP_LISTEN_FAILED
            };
            server_recorder.record_failure(category, format!("port {}: {}", listen_port, msg));
        }
    });

    // Start mDNS discovery.
    let mut discovery_rx: Option<mpsc::Receiver<DiscoveryEvent>> = None;
    if !args.no_discovery {
        let (disc_tx, disc_rx) = mpsc::channel(64);
        let discovery = DiscoveryService::new(
            config.machine_id.clone(),
            hostname.clone(),
            config.listen_port,
        );
        match discovery.run(disc_tx).await {
            Ok(()) => {
                info!("mDNS discovery started");
                recorder.record_once(kinds::MDNS_STARTED, None);
                discovery_rx = Some(disc_rx);
            }
            Err(e) => {
                warn!("Failed to start mDNS discovery: {}. Continuing without it.", e);
                recorder.record_failure(failures::MDNS_BIND_FAILED, e.to_string());
            }
        }
    } else {
        info!("mDNS discovery disabled");
    }

    // Note: input capture, clipboard watcher, and focus reclaim detection are all
    // handled by the platform adapter — started above via platform.start().

    // Coordinator state.
    let peers = handler.peers();
    let mut connections: HashMap<String, PeerConnectionHandle> = HashMap::new();
    let mut arrangement = ScreenArrangement::new();
    let mut focus = FocusState::Local;
    // Shake-to-locate. Lives on the controller because that is the machine
    // holding the mouse the user is shaking, whichever screen the cursor is on.
    let mut shake = ShakeDetector::new();
    // Push-through resistance for crossings out of this machine (ADR 0018).
    let mut edge_push = screen::push::EdgePush::new();
    // Says why a real push did not cross; those reasons were all silent.
    let mut edge_attempts = screen::attempt::EdgeAttempts::new();
    // No crossing while a mouse button is held (a drag belongs to its screen).
    let mut drag_guard = screen::push::DragGuard::new();
    // Push-through for exits from a machine this one is driving (ADR 0022).
    let mut remote_push = screen::push::EdgePush::new();
    // Keycode of an in-flight switcher gesture, so its KeyUp is swallowed too
    // and never re-broadcast or forwarded as a stray key.
    // A switcher held open on the machine being driven: (target, gesture).
    let mut held_gesture: Option<(String, translate::HeldGesture)> = None;
    // Keys sent to the driven machine as a native tap (ADR 0046): their release is
    // swallowed, since the tap already pressed and released the native keys.
    let mut tapped_keys: HashSet<u16> = HashSet::new();

    // Macro to set focus and broadcast the change to the UI.
    macro_rules! set_focus {
        ($focus:expr, $new_state:expr, $broadcast_tx:expr) => {{
            $focus = $new_state;
            let focus_str = match &$focus {
                FocusState::Local => "local".to_string(),
                FocusState::Remote(id) => format!("remote:{}", id),
            };
            let _ = $broadcast_tx.send(DaemonEvent::FocusChanged { focus: focus_str }).await;
        }};
    }
    // Which peer is currently forwarding input to us (if any).
    let mut controlled_by: Option<String> = None;
    // Keys and buttons injected for the peer driving us, released when it
    // stops driving — however that happens (M3).
    let mut held = input::held::HeldInput::default();
    // Held keys repeat at THIS machine's settings while a peer drives it, where
    // the OS does not repeat injected keys itself (macOS, Windows — ADR 0047).
    let mut repeater = platform.key_repeat().map(|(delay, interval)| {
        info!("Repeating held keys for peers here: delay {:?}, every {:?}", delay, interval);
        input::repeat::Repeater::new(delay, interval)
    });
    // The controller the app was last told about (plan 1.4).
    let mut announced_controller: Option<String> = None;
    // Who the local user last took control back from, and when (M2).
    let mut last_reclaim: Option<(String, Instant)> = None;
    // Normalization (ADR 0023): our display, each peer's (and whether it asks
    // for cursor-size matching while it drives us), and the cursor scale now
    // applied here.
    let own_display = platform.display_info();
    info!("Main display: {:?} points/mm, cursor {:?} points", own_display.points_per_mm, own_display.cursor_points);
    let mut peer_display: HashMap<String, (normalize::DisplayInfo, bool)> = HashMap::new();
    let mut motion = normalize::MotionScaler::default();
    let mut cursor_scale_applied: f64 = 1.0;
    // Input-capture access as last told to the UI (ADR 0027).
    let mut capture_access = platform.capture_access();
    // The machine this one drove as of the last loop pass, so the one it stops
    // driving is told (`FocusLeave`) whichever path moved focus away.
    let mut was_driving: Option<String> = None;
    // The arrangement last turned into crossing edges for the platform.
    let mut crossing_for: Vec<String> = Vec::new();
    // One SIGTERM listener for the daemon's life: re-created each pass, a
    // signal arriving between passes would find no listener, and with the
    // default action replaced the daemon would not exit.
    let mut terminate = std::pin::pin!(terminate_requested());
    // Virtual cursor position on the remote screen (tracked by the controller).
    // Used to detect when the cursor exits the remote screen so we can reclaim focus.
    let mut remote_cursor_x: i32 = 0;
    let mut remote_cursor_y: i32 = 0;
    // Logged once per contact when a wall pins the virtual cursor, so a cursor that
    // "won't leave" a peer shows up in the log instead of being silent.
    let mut wall_logged = false;
    let mut connecting: HashSet<String> = HashSet::new(); // machine_ids we're currently connecting to
    let mut discovered_addresses: HashMap<String, Vec<String>> = HashMap::new(); // machine_id → addresses, best first
    let mut last_rtt: HashMap<String, u64> = HashMap::new(); // machine_id → RTT ms
    // Per-peer clock offset, so handoff timing marks can be merged across machines.
    let mut clocks: HashMap<String, timing::ClockEstimate> = HashMap::new();
    // Timing: set on FocusEnter, cleared by the first injected pointer move.
    let mut first_move_pending = false;
    // When to arm local-reclaim detection after focus arrives from a peer.
    let mut arm_reclaim_at: Option<Instant> = None;
    let mut failed_handshakes: HashMap<String, u32> = HashMap::new(); // IP (no port) → count
    // Partially-received chunked clipboard payloads, keyed by sending peer.
    let mut clipboard_streams: HashMap<String, ClipboardReassembly> = HashMap::new();
    // Monotonic id distinguishing outbound clipboard streams from one another.
    let mut clipboard_stream_id: u64 = 0;
    // The last local copy shared with peers, kept to answer `ClipboardRequest`s
    // for an offered clipboard (ADR 0016).
    let mut shared_clipboard: Option<(u64, std::sync::Arc<ClipboardContent>)> = None;

    // TOFU peer authentication state. Input is only forwarded to / injected from
    // peers whose fingerprint the user has explicitly trusted.
    let mut known_peers = security::auth::KnownPeers::load()
        .unwrap_or_else(|_| security::auth::KnownPeers { peers: HashMap::new() });
    let mut peer_fingerprints: HashMap<String, String> = HashMap::new(); // machine_id → reported fingerprint
    // machine_id → the (fingerprint, pairing code) the user is being asked about (H2, H3).
    let mut pending_auth: HashMap<String, (String, String)> = HashMap::new();
    // machine_id → the commit-then-reveal exchange producing its pairing code (ADR 0041).
    let mut pair_exchanges: HashMap<String, security::pairing::Exchange> = HashMap::new();
    // Each machine's monitors within its screen, ours included (ADR 0043).
    let mut monitors_of: HashMap<String, Vec<screen::monitors::MonitorRect>> = HashMap::new();
    let own_monitors = platform.monitors();
    info!("This machine has {} monitor(s): {:?}", own_monitors.len(), own_monitors);
    monitors_of.insert(config.machine_id.clone(), own_monitors);
    // Pairing runs that revealed our nonce but never reached a code (ADR 0041).
    let mut pair_budget = security::pairing::Budget::default();

    // File transfer state.
    let mut active_sends: HashMap<String, (String, PathBuf, TransferProgress)> = HashMap::new(); // transfer_id → (peer_id, file_path, progress)
    let mut active_receives: HashMap<String, (String, FileReceiver, TransferProgress)> = HashMap::new(); // transfer_id → (peer_id, receiver, progress)

    // The layout document (ADR 0028): from config, or migrated once from the
    // old per-screen `saved_screens`.
    let local_size = (screen_width, screen_height);
    let mut layout = match config.layout.clone() {
        Some(layout) => layout,
        None => {
            let saved: Vec<(String, i32, i32, u64, u64)> = config.saved_screens.iter()
                .map(|s| (s.machine_id.clone(), s.x, s.y, s.edit_epoch, s.timestamp))
                .collect();
            let layout = screen::layout::Layout::migrated(&config.machine_id, &saved).unwrap_or_else(|| {
                screen::layout::Layout {
                    version: Default::default(),
                    positions: [(config.machine_id.clone(), (0, 0))].into(),
                }
            });
            info!("Layout migrated from {} saved screen position(s): version {:?}", saved.len(), layout.version);
            config.layout = Some(layout.clone());
            if let Err(e) = config.save() {
                warn!("Could not save the migrated layout: {}", e);
            }
            layout
        }
    };
    apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &HashMap::new());

    // Edge detection / heartbeat timers.
    let mut edge_check_interval = tokio::time::interval(Duration::from_millis(16));
    let mut heartbeat_interval = tokio::time::interval(Duration::from_secs(2));
    let mut watchdog_interval = tokio::time::interval(Duration::from_secs(1));
    // Watchdog ticks between retry sweeps for discovered-but-disconnected peers.
    const RETRY_SWEEP_TICKS: u64 = 10;
    let mut watchdog_ticks: u64 = 0;
    let mut last_edge_transition = Instant::now();

    info!("Daemon ready, entering coordinator loop");

    loop {
        // Reconciled at the top of every pass (select! arms `continue`), from
        // the state the previous pass left.
        //
        // Barriers (Wayland) only on edges that lead somewhere (ADR 0031).
        let now_described = describe(&arrangement);
        if now_described != crossing_for {
            let edges = screen::edge::active_edges(&arrangement, &config.machine_id);
            info!("Crossing edges [left, right, top, bottom]: {:?}", edges);
            platform.set_crossing_edges(edges);
            crossing_for = now_described;
        }

        // Let go of anything a peer held down once it is no longer driving us
        // (disconnect, local reclaim, FocusLeave, forgotten…): every path that
        // ends control lands here.
        if controlled_by.is_none() {
            if let Some(r) = repeater.as_mut() {
                r.stop();
            }
        }
        if let Some(owner) = held.owner() {
            if controlled_by.as_deref() != Some(owner) {
                if let Some(r) = repeater.as_mut() {
                    r.stop();
                }
                let ups = held.release_all();
                info!("Released {} key(s)/button(s) still held when control ended", ups.len());
                for up in &ups {
                    let _ = platform.inject(up);
                }
            }
        }

        // Who is driving this machine, for the app's persistent indicator.
        if controlled_by != announced_controller {
            announced_controller = controlled_by.clone();
            let hostname = controlled_by.as_ref().and_then(|id| connections.get(id).map(|h| h.hostname.clone()));
            let _ = broadcast_tx.send(DaemonEvent::ControlledBy { machine_id: controlled_by.clone(), hostname }).await;
        }

        // Tell a machine we stopped driving it.
        let driving = match &focus {
            FocusState::Remote(id) => Some(id.clone()),
            FocusState::Local => None,
        };
        if driving != was_driving {
            if let Some(left) = was_driving.take() {
                if let Some(handle) = connections.get(&left) {
                    let _ = handle.send(WireMessage::FocusLeave).await;
                }
            }
            was_driving = driving;
        }

        // Cursor-size matching (ADR 0023): while a peer that asks for it drives
        // this machine, show the cursor at that peer's physical size; put the
        // user's own size back as soon as it stops.
        let wanted = controlled_by
            .as_ref()
            .filter(|c| connections.contains_key(*c))
            .and_then(|c| peer_display.get(c))
            .filter(|(_, asks)| *asks)
            .and_then(|(display, _)| normalize::cursor_scale_for(own_display, *display))
            .unwrap_or(1.0);
        if (wanted - cursor_scale_applied).abs() > 0.01 {
            match platform.set_cursor_scale(wanted) {
                Ok(()) => info!("Cursor scale {:.2} → {:.2}", cursor_scale_applied, wanted),
                Err(e) => debug!("Cursor scale not changed: {}", e),
            }
            // Recorded either way, so a platform without it is not asked again
            // on every loop.
            cursor_scale_applied = wanted;
        }

        tokio::select! {
            // UI requests.
            Some(request) = ui_request_rx.recv() => {
                use ipc::protocol::UiRequest;
                match &request {
                    UiRequest::ConnectPeer { address } => {
                        if connections.values().any(|h| &h.address == address) {
                            debug!("Already connected to {}; not dialling again", address);
                        } else {
                            info!("Manual connect to {}", address);
                            dialer.dial(None, vec![address.clone()], Duration::ZERO);
                        }
                    }
                    UiRequest::DisconnectPeer { machine_id } => {
                        let machine_id = machine_id.clone();
                        info!("Disconnecting peer {}", machine_id);
                        if let Some(handle) = connections.remove(&machine_id) {
                            drop(handle);
                            apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                            if let FocusState::Remote(ref id) = focus {
                                if id == &machine_id {
                                    set_focus!(focus, FocusState::Local, broadcast_tx);
                                    let _ = platform.release();
                                    last_edge_transition = Instant::now();
                                    flash(&broadcast_tx, FlashKind::Arrive, None);
                                    info!("Focus returned to local (peer disconnected)");
                                }
                            }
                            if controlled_by.as_ref() == Some(&machine_id) {
                                controlled_by = None;
                                platform.set_receiving_remote(false);
                                arm_reclaim_at = None;
                            }
                            cancel_transfers_with(&machine_id, &mut active_sends, &mut active_receives, &broadcast_tx).await;
                            peers.lock().await.entry(machine_id.clone()).and_modify(|p| p.connected = false);
                            let _ = broadcast_tx.send(DaemonEvent::PeerDisconnected { machine_id }).await;
                        }
                    }
                    UiRequest::GetCaptureAccess => {
                        let _ = broadcast_tx.send(DaemonEvent::CaptureAccess { state: platform.capture_access() }).await;
                    }
                    UiRequest::RequestCaptureAccess => {
                        info!("Asking for input-capture access again (from the app)");
                        platform.request_capture_access();
                    }
                    UiRequest::GetNormalization => {
                        let info = normalization_info(&config, own_display, &peer_display, connections.keys().cloned());
                        let _ = broadcast_tx.send(DaemonEvent::Normalization(info)).await;
                    }
                    UiRequest::SetPointerSpeed { machine_id, speed } => {
                        let speed = normalize::clamp_speed(*speed);
                        if (speed - 1.0).abs() < 1e-3 {
                            config.pointer_speed.remove(machine_id);
                        } else {
                            config.pointer_speed.insert(machine_id.clone(), speed);
                        }
                        if let Err(e) = config.save() {
                            warn!("Could not save pointer speed: {}", e);
                        }
                        info!("Pointer speed for {}: {:.2}", machine_id, speed);
                        let info = normalization_info(&config, own_display, &peer_display, connections.keys().cloned());
                        let _ = broadcast_tx.send(DaemonEvent::Normalization(info)).await;
                    }
                    UiRequest::SetNormalization { match_physical_size, match_cursor_size } => {
                        config.match_physical_size = *match_physical_size;
                        config.match_cursor_size = *match_cursor_size;
                        if let Err(e) = config.save() {
                            warn!("Could not save normalization settings: {}", e);
                        }
                        info!("Normalization: physical size {}, cursor size {}", match_physical_size, match_cursor_size);
                        // Peers we drive learn whether to match our cursor.
                        let (points_per_mm, cursor_points) = own_display.to_wire();
                        for handle in connections.values() {
                            let _ = handle.send(WireMessage::DisplayInfo {
                                points_per_mm,
                                cursor_points,
                                match_cursor_size: config.match_cursor_size,
                            }).await;
                        }
                        let info = normalization_info(&config, own_display, &peer_display, connections.keys().cloned());
                        let _ = broadcast_tx.send(DaemonEvent::Normalization(info)).await;
                    }
                    UiRequest::BroadcastShowDebugPanel => {
                        info!("BroadcastShowDebugPanel requested — notifying all peers");
                        for handle in connections.values() {
                            let _ = handle.send(WireMessage::ShowDebugPanel).await;
                        }
                    }
                    UiRequest::BroadcastRestart => {
                        info!("BroadcastRestart requested — notifying all peers");
                        for handle in connections.values() {
                            let _ = handle.send(WireMessage::RestartRequest).await;
                        }
                        info!("Restart request sent to {} peers, re-execing self", connections.len());
                        let _ = platform.release();
                        let _ = std::fs::remove_file(&config.ipc_socket_path);
                        remove_pid_file();
                        restart_daemon(&ipc_token);
                    }
                    UiRequest::GetDevices => {
                        let peers_guard = peers.lock().await;
                        let devices: Vec<PeerInfo> = peers_guard.values().map(|p| {
                            let is_connected = connections.contains_key(&p.machine_id);
                            PeerInfo {
                                connected: is_connected,
                                ..p.clone()
                            }
                        }).collect();
                        drop(peers_guard);
                        let _ = broadcast_tx.send(DaemonEvent::DeviceList { devices }).await;
                    }
                    UiRequest::GetStatus => {
                        let connected_peers: Vec<PeerInfo> = connections.values().map(|h| {
                            PeerInfo {
                                machine_id: h.machine_id.clone(),
                                hostname: h.hostname.clone(),
                                address: h.address.clone(),
                                connected: true,
                                screen_width: h.screen_width,
                                screen_height: h.screen_height,
                            }
                        }).collect();
                        let focus_str = match &focus {
                            FocusState::Local => "local".to_string(),
                            FocusState::Remote(id) => format!("remote:{}", id),
                        };
                        let status = DaemonStatus {
                            running: true,
                            machine_id: config.machine_id.clone(),
                            hostname: hostname.clone(),
                            connected_peers,
                            screen_width,
                            screen_height,
                            focus_state: focus_str,
                            uptime_secs: daemon_start.elapsed().as_secs(),
                        };
                        let _ = broadcast_tx.send(DaemonEvent::Status(status)).await;

                        // Pairing questions still waiting for an answer. Each is
                        // broadcast once, when the peer connects — a window that was
                        // not up yet (the tray app starts hidden) never saw it, and
                        // the peer sat connected with nobody asked (found while
                        // capturing the pairing screenshots, 2026-10-03).
                        let open: Vec<(String, String)> =
                            pending_auth.iter().map(|(id, (fp, _))| (id.clone(), fp.clone())).collect();
                        for (id, fp) in open {
                            let Some(hostname) = connections.get(&id).map(|h| h.hostname.clone()) else { continue };
                            if let Some(event) = pairing_prompt(
                                &id, &hostname, &fp, &local_fingerprint,
                                &known_peers, &pair_exchanges, &mut pending_auth, true,
                            ) {
                                let _ = broadcast_tx.send(event).await;
                            }
                        }

                        // Who is driving this machine (plan 1.4), for a window that
                        // opened after it started.
                        let hostname = controlled_by.as_ref().and_then(|id| connections.get(id).map(|h| h.hostname.clone()));
                        let _ = broadcast_tx.send(DaemonEvent::ControlledBy { machine_id: controlled_by.clone(), hostname }).await;

                        // Also send current arrangement so UI reflects saved positions.
                        let _ = broadcast_tx.send(DaemonEvent::ArrangementUpdated { screens: ui_screens(&arrangement, &monitors_of) }).await;
                    }
                    UiRequest::GetDiagnostics => {
                        let uptime = daemon_start.elapsed().as_secs();
                        let focus_str = match &focus {
                            FocusState::Local => "local".to_string(),
                            FocusState::Remote(id) => format!("remote:{}", id),
                        };

                        // Build warnings.
                        let mut warnings = Vec::new();

                        // Failed handshakes.
                        for (ip, count) in &failed_handshakes {
                            if *count >= 3 {
                                warnings.push(format!(
                                    "Peer at {} failed {} handshakes — likely running incompatible version, rebuild at your convenience",
                                    ip, count
                                ));
                            }
                        }

                        // Clipboard disabled.
                        if !platform.clipboard_available() {
                            warnings.push("Clipboard sharing disabled — initialization failed".to_string());
                        }

                        // Discovery disabled.
                        if discovery_rx.is_none() {
                            warnings.push("mDNS discovery disabled — peers must connect manually".to_string());
                        }

                        // No peers connected after startup.
                        if connections.is_empty() && uptime > 10 {
                            warnings.push("No peers connected".to_string());
                        }

                        // Unresponsive peers.
                        for handle in connections.values() {
                            if !handle.is_alive() {
                                let secs = handle.last_heartbeat.elapsed().as_secs();
                                warnings.push(format!(
                                    "Peer {} not responding — last heartbeat {}s ago",
                                    handle.hostname, secs
                                ));
                            }
                        }

                        // Build per-peer health.
                        let peer_health: Vec<PeerHealthInfo> = {
                            let peers_guard = peers.lock().await;
                            peers_guard.values().map(|p| {
                                let conn = connections.get(&p.machine_id);
                                let ip = p.address.split(':').next().unwrap_or(&p.address).to_string();
                                PeerHealthInfo {
                                    machine_id: p.machine_id.clone(),
                                    hostname: p.hostname.clone(),
                                    address: p.address.clone(),
                                    connected: conn.is_some(),
                                    rtt_ms: last_rtt.get(&p.machine_id).copied(),
                                    last_seen_secs_ago: conn
                                        .map(|h| h.last_heartbeat.elapsed().as_secs())
                                        .unwrap_or(0),
                                    failed_handshakes: failed_handshakes.get(&ip).copied().unwrap_or(0),
                                }
                            }).collect()
                        };

                        let onboarding_milestones = recorder
                            .snapshot()
                            .into_iter()
                            .map(|m| OnboardingMilestoneInfo {
                                kind: m.kind,
                                elapsed_ms: m.elapsed_ms,
                                timestamp_ms: m.timestamp_ms,
                                details: m.details,
                            })
                            .collect();
                        let diagnostics = DiagnosticInfo {
                            warnings,
                            peer_health,
                            uptime_secs: uptime,
                            focus_state: focus_str,
                            clipboard_active: platform.clipboard_available(),
                            discovery_active: discovery_rx.is_some(),
                            listen_port: config.listen_port,
                            tls_fingerprint: fingerprint.clone(),
                            onboarding_milestones,
                        };
                        let _ = broadcast_tx.send(DaemonEvent::Diagnostics(diagnostics)).await;
                    }
                    UiRequest::UpdateArrangement { screens } => {
                        // A UI edit writes a new version of the whole layout
                        // (ADR 0028), in this machine's view coordinates, with
                        // this machine pinned back at (0, 0) — dragging a
                        // connected group moves it too.
                        let (ox, oy) = screens.iter()
                            .find(|r| r.machine_id == config.machine_id)
                            .map(|r| (r.x, r.y))
                            .unwrap_or((0, 0));
                        let edits: Vec<(String, i32, i32)> = screens.iter()
                            .map(|r| (r.machine_id.clone(), r.x - ox, r.y - oy))
                            .collect();
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        layout = layout.edited(&config.machine_id, &edits, now);
                        apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                        info!("Layout edited in the UI: version {:?}, {:?}", layout.version, describe(&arrangement));

                        // Suppress false edge hits from arrangement change.
                        last_edge_transition = Instant::now();

                        config.layout = Some(layout.clone());
                        if let Err(e) = config.save() {
                            warn!("Failed to save arrangement to config: {}", e);
                        }
                        let _ = broadcast_tx.send(DaemonEvent::ArrangementUpdated { screens: ui_screens(&arrangement, &monitors_of) }).await;
                        for handle in connections.values() {
                            let _ = handle.send(WireMessage::Layout(layout.clone())).await;
                        }
                    }
                    UiRequest::SendFile { peer_id, path } => {
                        let file_path = PathBuf::from(&path);
                        if !file_path.exists() {
                            let _ = broadcast_tx.send(DaemonEvent::Error {
                                message: format!("File not found: {}", path),
                            }).await;
                        } else if let Some(handle) = connections.get(peer_id) {
                            let transfer_id = uuid::Uuid::new_v4().to_string();
                            let tid = transfer_id.clone();
                            let fp = file_path.clone();
                            let btx = broadcast_tx.clone();
                            let wire_tx = handle.write_tx.clone();

                            // Spawn file preparation + send offer in background.
                            tokio::spawn(async move {
                                match prepare_file(&fp).await {
                                    Ok((filename, size, sha256)) => {
                                        let offer = WireMessage::FileOffer {
                                            transfer_id: tid.clone(),
                                            filename: filename.clone(),
                                            size,
                                            sha256,
                                        };
                                        if let Err(e) = wire_tx.send(offer).await {
                                            warn!("Failed to send FileOffer: {}", e);
                                            return;
                                        }
                                        let _ = btx.send(DaemonEvent::FileTransferProgress {
                                            transfer_id: tid,
                                            filename,
                                            bytes_sent: 0,
                                            bytes_total: size,
                                        }).await;
                                    }
                                    Err(e) => {
                                        let _ = btx.send(DaemonEvent::Error {
                                            message: format!("Failed to prepare file: {}", e),
                                        }).await;
                                    }
                                }
                            });

                            let progress = TransferProgress::new(
                                transfer_id.clone(),
                                file_path.file_name().unwrap_or_default().to_string_lossy().to_string(),
                                0, // size unknown until prepare_file completes
                            );
                            let tid_short = transfer_id.split('-').next().unwrap_or("").to_string();
                            active_sends.insert(transfer_id, (peer_id.clone(), file_path, progress));
                            info!("Initiated file transfer {} to peer {}", tid_short, peer_id);
                        } else {
                            let _ = broadcast_tx.send(DaemonEvent::Error {
                                message: format!("Peer not connected: {}", peer_id),
                            }).await;
                        }
                    }
                    UiRequest::AcceptPeer { machine_id, fingerprint } => {
                        let machine_id = machine_id.clone();
                        let fingerprint = fingerprint.clone();
                        // Only as the answer to a question this daemon asked, with
                        // a code, about this key.
                        let open = pending_auth.get(&machine_id).map(|(f, _)| f.as_str());
                        if !security::pairing::accept_answers_open_question(open, &fingerprint) {
                            warn!("Refusing to trust {}: no pairing question is open for that key", machine_id);
                            let _ = broadcast_tx.send(DaemonEvent::Error {
                                message: "There is no open pairing request for that device. Wait for it to ask again.".into(),
                            }).await;
                            continue;
                        }
                        // Trust only what the live connection proved (H2): the
                        // dialog may be stale, or another connection may have
                        // taken its place since it was shown.
                        let live = connections.contains_key(&machine_id).then(|| peer_fingerprints.get(&machine_id)).flatten();
                        if !security::pairing::accept_matches_live(live.map(String::as_str), &fingerprint) {
                            warn!(
                                "Refusing to trust {}: accepted fingerprint {} is not the live connection's ({})",
                                machine_id, fingerprint, live.map(String::as_str).unwrap_or("none")
                            );
                            let _ = broadcast_tx.send(DaemonEvent::Error {
                                message: "That device's identity changed before you accepted it. Check the new fingerprint.".into(),
                            }).await;
                            if let (Some(live_fp), Some(hostname)) =
                                (live.cloned(), connections.get(&machine_id).map(|h| h.hostname.clone()))
                            {
                                if let Some(event) = pairing_prompt(
                                    &machine_id, &hostname, &live_fp, &local_fingerprint,
                                    &known_peers, &pair_exchanges, &mut pending_auth, true,
                                ) {
                                    let _ = broadcast_tx.send(event).await;
                                }
                            }
                            continue;
                        }
                        let hostname = known_peers
                            .peers
                            .get(&machine_id)
                            .map(|p| p.hostname.clone())
                            .unwrap_or_default();
                        info!("User accepted peer {} (fingerprint {})", machine_id, fingerprint);
                        if let Err(e) = known_peers.trust_peer(security::auth::KnownPeer {
                            machine_id: machine_id.clone(),
                            hostname,
                            fingerprint: fingerprint.clone(),
                            trusted: true,
                        }) {
                            warn!("Failed to persist trusted peer {}: {}", machine_id, e);
                        }
                        peer_fingerprints.insert(machine_id.clone(), fingerprint);
                        pending_auth.remove(&machine_id);
                        if pair_exchanges.remove(&machine_id).is_some() { pair_budget.abandoned(&machine_id); }
                        // Now trusted: bring it up to date with our clipboard, which
                        // it was not sent while unpaired.
                        if let (Some(content), Some(hash), Some(handle)) =
                            (platform.current_clipboard(), platform.current_clipboard_hash(), connections.get(&machine_id))
                        {
                            clipboard_stream_id += 1;
                            let content = std::sync::Arc::new(content);
                            share_clipboard(handle, &content, clipboard_stream_id, hash);
                            shared_clipboard = Some((clipboard_stream_id, content));
                        }
                        recorder.record_once(kinds::FINGERPRINT_ACCEPTED, Some(machine_id));
                    }
                    UiRequest::RejectPeer { machine_id } | UiRequest::ForgetPeer { machine_id } => {
                        let machine_id = machine_id.clone();
                        if matches!(request, UiRequest::ForgetPeer { .. }) {
                            info!("User forgot peer {} — removing its trust and dropping the connection", machine_id);
                        } else {
                            info!("User rejected peer {} — dropping connection", machine_id);
                            recorder.record_failure(failures::FINGERPRINT_REJECTED, machine_id.clone());
                        }
                        let _ = known_peers.remove_peer(&machine_id);
                        pending_auth.remove(&machine_id);
                        if pair_exchanges.remove(&machine_id).is_some() { pair_budget.abandoned(&machine_id); }
                        peer_fingerprints.remove(&machine_id);
                        if let Some(handle) = connections.remove(&machine_id) {
                            drop(handle);
                            apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                            if controlled_by.as_ref() == Some(&machine_id) {
                                controlled_by = None;
                                platform.set_receiving_remote(false);
                                arm_reclaim_at = None;
                            }
                            if let FocusState::Remote(ref id) = focus {
                                if id == &machine_id {
                                    set_focus!(focus, FocusState::Local, broadcast_tx);
                                    let _ = platform.release();
                                }
                            }
                            peers.lock().await.entry(machine_id.clone()).and_modify(|p| p.connected = false);
                            let _ = broadcast_tx.send(DaemonEvent::PeerDisconnected { machine_id }).await;
                        }
                    }
                    _ => {
                        handler.handle(request).await;
                    }
                }
            }

            // Peer events from connection handlers.
            Some(event) = peer_event_rx.recv() => {
                match event {
                    PeerEvent::HandshakeComplete {
                        machine_id,
                        hostname: peer_hostname,
                        address,
                        peer_os,
                        screen_width: peer_sw,
                        screen_height: peer_sh,
                        cert_fingerprint,
                        framed,
                        is_initiator,
                    } => {
                        // Don't connect to ourselves.
                        if machine_id == config.machine_id {
                            info!("Skipping self-connection");
                            continue;
                        }

                        // Handle duplicate connections deterministically.
                        // When both sides connect simultaneously, the machine
                        // with the LOWER ID keeps its INITIATED (outgoing)
                        // connection. Both sides apply the same rule so they
                        // agree on which connection to keep.
                        if connections.contains_key(&machine_id) {
                            let we_are_lower = config.machine_id < machine_id;
                            let tiebreak_keeps_new = if we_are_lower {
                                is_initiator // we're lower, keep our outgoing
                            } else {
                                !is_initiator // we're higher, keep incoming (peer's outgoing)
                            };
                            // The tie-break is for two connections of the SAME
                            // identity; a different key never displaces a trusted
                            // connection (H2, security::pairing).
                            let existing_fp = peer_fingerprints.get(&machine_id).cloned().unwrap_or_default();
                            let keep_new = security::pairing::on_duplicate(
                                &existing_fp,
                                known_peers.is_trusted(&machine_id, &existing_fp),
                                &cert_fingerprint,
                                known_peers.is_trusted(&machine_id, &cert_fingerprint),
                                tiebreak_keeps_new,
                            ) == security::pairing::Duplicate::KeepNew;
                            if existing_fp != cert_fingerprint && !keep_new {
                                warn!(
                                    "Refusing a second connection claiming {} with a different key ({}); keeping the existing one",
                                    machine_id, cert_fingerprint
                                );
                            }
                            if keep_new {
                                info!("Replacing existing connection with {} (initiator={}, we_are_lower={})",
                                    machine_id, is_initiator, we_are_lower);
                                connections.remove(&machine_id);
                                // Fall through to set up the new connection
                            } else {
                                info!("Keeping existing connection, dropping duplicate with {} (initiator={}, we_are_lower={})",
                                    machine_id, is_initiator, we_are_lower);
                                continue;
                            }
                        }

                        info!("Peer connected: {} ({}) at {} - {}x{}", peer_hostname, machine_id, address, peer_sw, peer_sh);
                        recorder.record_once(
                            kinds::FIRST_PEER_CONNECTED,
                            Some(format!("{} ({})", peer_hostname, machine_id)),
                        );

                        // TOFU: record the peer's reported fingerprint and, if it is not
                        // already trusted, prompt the user. The connection still comes up
                        // (so heartbeats/layout work) but input is gated until accepted —
                        // see the trust checks on input forward/inject below.
                        peer_fingerprints.insert(machine_id.clone(), cert_fingerprint.clone());
                        // Each connection pairs afresh: an exchange from an earlier
                        // connection has already revealed its nonce. If it never
                        // reached a code, that run was abandoned.
                        if pair_exchanges.remove(&machine_id).is_some() {
                            pair_budget.abandoned(&machine_id);
                        }
                        let start_pairing = !known_peers.is_trusted(&machine_id, &cert_fingerprint);
                        if start_pairing {
                            if !known_peers.is_known(&machine_id) {
                                let _ = known_peers.trust_peer(security::auth::KnownPeer {
                                    machine_id: machine_id.clone(),
                                    hostname: peer_hostname.clone(),
                                    fingerprint: cert_fingerprint.clone(),
                                    trusted: false,
                                });
                            }
                            warn!("Peer {} ({}) is not trusted — pairing (commit-then-reveal), then asking the user", peer_hostname, machine_id);
                        } else {
                            pending_auth.remove(&machine_id);
                        }

                        let handle = PeerConnectionHandle::spawn(
                            machine_id.clone(),
                            peer_hostname.clone(),
                            address.clone(),
                            peer_sw,
                            peer_sh,
                            peer_os,
                            framed,
                            peer_event_tx.clone(),
                        );
                        // Tell the peer our display and cursor (ADR 0023), and our
                        // monitors (ADR 0043; dropped by it until we are paired).
                        let (points_per_mm, cursor_points) = own_display.to_wire();
                        let _ = handle.send(WireMessage::DisplayInfo {
                            points_per_mm,
                            cursor_points,
                            match_cursor_size: config.match_cursor_size,
                        }).await;
                        let _ = handle.send(WireMessage::Monitors(platform.monitors())).await;
                        if start_pairing {
                            // Step 1 of pairing: commit to a fresh nonce (ADR 0041).
                            let exchange = security::pairing::Exchange::random();
                            let _ = handle.send(WireMessage::PairCommit { commitment: exchange.commitment() }).await;
                            pair_exchanges.insert(machine_id.clone(), exchange);
                        }
                        connections.insert(machine_id.clone(), handle);
                        connecting.remove(&machine_id);
                        // A stream from a previous session for this peer is stale.
                        clipboard_streams.remove(&machine_id);

                        // Bring the new peer up to date with our clipboard, so a copy
                        // made while it was offline still pastes there. This uses the
                        // watcher's cached payload — no re-read, no re-encode.
                        // Only once paired: the clipboard holds passwords and the like.
                        if let Some(content) = platform.current_clipboard()
                            .filter(|_| peer_trusted(&known_peers, &peer_fingerprints, &machine_id))
                        {
                            if let (Some(handle), Some(hash)) = (connections.get(&machine_id), platform.current_clipboard_hash()) {
                                clipboard_stream_id += 1;
                                let content = std::sync::Arc::new(content);
                                share_clipboard(handle, &content, clipboard_stream_id, hash);
                                shared_clipboard = Some((clipboard_stream_id, content));
                            }
                        }

                        // Place it from the layout document (ADR 0028).
                        apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                        info!("Arrangement after peer connect: {:?}", describe(&arrangement));

                        // Suppress false edge hits caused by cursor already being at a
                        // boundary when the arrangement changes.
                        last_edge_transition = Instant::now();

                        // Update peer info.
                        let peer_info = PeerInfo {
                            machine_id: machine_id.clone(),
                            hostname: peer_hostname.clone(),
                            address,
                            connected: true,
                            screen_width: peer_sw,
                            screen_height: peer_sh,
                        };
                        peers.lock().await.insert(machine_id.clone(), peer_info.clone());
                        let _ = broadcast_tx.send(DaemonEvent::PeerConnected(peer_info)).await;

                        let _ = broadcast_tx.send(DaemonEvent::ArrangementUpdated { screens: ui_screens(&arrangement, &monitors_of) }).await;

                        // Send our layout to the new peer; the newer one wins on both
                        // sides.
                        if let Some(handle) = connections.get(&machine_id) {
                            let _ = handle.send(WireMessage::Layout(layout.clone())).await;
                        }
                    }

                    PeerEvent::ConnectFailed { machine_id } => {
                        // Every address failed. Clear the guard so the retry
                        // sweep (watchdog) or the next discovery can try again.
                        connecting.remove(&machine_id);
                    }
                    PeerEvent::HandshakeFailed { address } => {
                        let ip = address.split(':').next().unwrap_or(&address).to_string();
                        let count = failed_handshakes.entry(ip.clone()).or_insert(0);
                        *count += 1;
                        warn!("Handshake failed from {} (total: {})", address, count);
                        recorder.record_failure(
                            failures::TLS_HANDSHAKE_FAILED,
                            format!("{} (count={})", address, count),
                        );
                        if *count == 3 {
                            recorder.record_failure(
                                failures::PEER_VERSION_SKEW,
                                format!("{} failed 3 handshakes — likely incompatible build", ip),
                            );
                        }
                    }

                    PeerEvent::Disconnected { machine_id, conn_id } => {
                        // A replaced connection's late disconnect is not about the
                        // current one (plan 1.9).
                        if connections.get(&machine_id).is_some_and(|h| h.conn_id != conn_id) {
                            debug!("Ignoring the disconnect of a replaced connection to {}", machine_id);
                            continue;
                        }
                        // Drop any half-received clipboard payload; it can never complete.
                        clipboard_streams.remove(&machine_id);
                        // Its pairing exchange and open question died with the
                        // connection: a reconnect pairs afresh, with a new code. A run
                        // cut off after we revealed counts as abandoned.
                        if pair_exchanges.remove(&machine_id).is_some() {
                            pair_budget.abandoned(&machine_id);
                        }
                        pending_auth.remove(&machine_id);
                        if let Some(handle) = connections.remove(&machine_id) {
                            warn!("Peer disconnected: {} ({})", handle.hostname, machine_id);
                            apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);

                            // If focus was on this peer, return to local.
                            if let FocusState::Remote(ref id) = focus {
                                if id == &machine_id {
                                    set_focus!(focus, FocusState::Local, broadcast_tx);
                                    let _ = platform.release();
                                    last_edge_transition = Instant::now();
                                    flash(&broadcast_tx, FlashKind::Arrive, None);
                                    info!("Focus returned to local (peer disconnected)");
                                }
                            }
                            if controlled_by.as_ref() == Some(&machine_id) {
                                controlled_by = None;
                                platform.set_receiving_remote(false);
                                arm_reclaim_at = None;
                            }

                            // Clean up file transfers for this peer.
                            cancel_transfers_with(&machine_id, &mut active_sends, &mut active_receives, &broadcast_tx).await;

                            peers.lock().await.entry(machine_id.clone()).and_modify(|p| p.connected = false);
                            let _ = broadcast_tx.send(DaemonEvent::PeerDisconnected { machine_id: machine_id.clone() }).await;

                            // Try reconnect if peer is still discovered.
                            if let Some(addrs) = discovered_addresses.get(&machine_id) {
                                if connecting.insert(machine_id.clone()) {
                                    info!("Will try to reconnect to {} at {} in 3s", machine_id, addrs.join(", "));
                                    dialer.dial(Some(machine_id.clone()), addrs.clone(), Duration::from_secs(3));
                                }
                            }
                        }
                    }

                    PeerEvent::Message { machine_id, conn_id, message } => {
                        // Only the peer's current connection speaks for it: messages
                        // a replaced connection had already queued are dropped, never
                        // attributed to its successor (plan 1.9).
                        if connections.get(&machine_id).map(|h| h.conn_id) != Some(conn_id) {
                            debug!("Dropping {} from a stale connection to {}", message_kind(&message), machine_id);
                            continue;
                        }
                        // Deny by default: an unpaired peer stays connected so the
                        // user can accept it, and for that only heartbeats are
                        // needed. Everything else — input, focus, clipboard, files,
                        // layout, restart, locate — needs a trusted fingerprint.
                        // Checking each message separately missed some: an unpaired
                        // peer could restart this daemon or write files.
                        if !matches!(
                            message,
                            WireMessage::Ping(_) | WireMessage::Pong(_) | WireMessage::PairCommit { .. } | WireMessage::PairReveal { .. }
                        ) && !peer_trusted(&known_peers, &peer_fingerprints, &machine_id)
                        {
                            debug!("Dropping {} from unpaired peer {}", message_kind(&message), machine_id);
                            continue;
                        }
                        match message {
                            // Pairing (ADR 0041). Its own messages are the only ones an
                            // unpaired peer may send besides heartbeats.
                            WireMessage::PairCommit { commitment } => {
                                let Some(handle) = connections.get(&machine_id) else { continue };
                                if !pair_exchanges.contains_key(&machine_id) {
                                    // The peer started pairing (we already trust it, or it
                                    // got there first): commit before revealing anything.
                                    let exchange = security::pairing::Exchange::random();
                                    let _ = handle.send(WireMessage::PairCommit { commitment: exchange.commitment() }).await;
                                    pair_exchanges.insert(machine_id.clone(), exchange);
                                }
                                if let Some(nonce) = pair_exchanges.get_mut(&machine_id).and_then(|e| e.on_commitment(commitment)) {
                                    // Revealing hands the peer this run's code before it
                                    // reveals its own; bounded so an interceptor cannot
                                    // abandon runs until one matches (ADR 0041).
                                    match pair_budget.try_reveal(&machine_id) {
                                        security::pairing::Reveal::Allowed => {
                                            let _ = handle.send(WireMessage::PairReveal { nonce }).await;
                                        }
                                        security::pairing::Reveal::JustTripped => {
                                            warn!("Pairing paused: {} pairing runs were abandoned after we revealed", security::pairing::MAX_UNFINISHED_RUNS);
                                            let _ = broadcast_tx.send(DaemonEvent::Error {
                                                message: "Several pairing attempts were abandoned partway — someone may be trying to impersonate a device. Pairing is paused until OpenKB-KVM restarts.".into(),
                                            }).await;
                                        }
                                        security::pairing::Reveal::Refused => {
                                            debug!("Pairing paused; not revealing to {}", machine_id);
                                        }
                                    }
                                }
                                continue;
                            }
                            WireMessage::PairReveal { nonce } => {
                                let Some(exchange) = pair_exchanges.get_mut(&machine_id) else { continue };
                                if let Err(why) = exchange.on_reveal(nonce) {
                                    // A run abandoned after we revealed: counted, and the
                                    // connection dropped — a retry needs a new connection.
                                    warn!("Pairing with {} failed: {} — dropping the connection", machine_id, why);
                                    pair_exchanges.remove(&machine_id);
                                    pair_budget.abandoned(&machine_id);
                                    if connections.remove(&machine_id).is_some() {
                                        apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                                        peers.lock().await.entry(machine_id.clone()).and_modify(|p| p.connected = false);
                                        let _ = broadcast_tx.send(DaemonEvent::PeerDisconnected { machine_id: machine_id.clone() }).await;
                                    }
                                    continue;
                                }
                                // A code exists: this run finished.
                                pair_budget.finished(&machine_id);
                                let (Some(fp), Some(hostname)) = (
                                    peer_fingerprints.get(&machine_id).cloned(),
                                    connections.get(&machine_id).map(|h| h.hostname.clone()),
                                ) else { continue };
                                if let Some(event) = pairing_prompt(
                                    &machine_id, &hostname, &fp, &local_fingerprint,
                                    &known_peers, &pair_exchanges, &mut pending_auth, false,
                                ) {
                                    let _ = broadcast_tx.send(event).await;
                                }
                                continue;
                            }
                            WireMessage::Monitors(monitors) => {
                                // Drawn only; still bounded (screen::monitors::accept_from_peer).
                                let screen = connections.get(&machine_id).map(|h| (h.screen_width, h.screen_height)).unwrap_or((0, 0));
                                match screen::monitors::accept_from_peer(monitors, screen) {
                                    Some(m) => {
                                        info!("{} has {} monitor(s)", machine_id, m.len());
                                        monitors_of.insert(machine_id.clone(), m);
                                        let _ = broadcast_tx.send(DaemonEvent::ArrangementUpdated { screens: ui_screens(&arrangement, &monitors_of) }).await;
                                    }
                                    None => warn!("Ignoring implausible monitor list from {}", machine_id),
                                }
                                continue;
                            }
                            WireMessage::Ping(ts) => {
                                clocks.entry(machine_id.clone()).or_default().on_ping(ts);
                                if let Some(handle) = connections.get_mut(&machine_id) {
                                    handle.update_heartbeat();
                                    let _ = handle.send(WireMessage::Pong(ts)).await;
                                }
                            }
                            WireMessage::Pong(ts) => {
                                if let Some(handle) = connections.get_mut(&machine_id) {
                                    handle.update_heartbeat();
                                    let rtt = {
                                        let now = std::time::SystemTime::now()
                                            .duration_since(std::time::UNIX_EPOCH)
                                            .unwrap_or_default()
                                            .as_millis() as u64;
                                        now.saturating_sub(ts)
                                    };
                                    last_rtt.insert(machine_id.clone(), rtt);
                                    clocks.entry(machine_id.clone()).or_default().on_rtt(rtt);
                                    debug!("Pong from {} (RTT: {}ms)", machine_id, rtt);
                                }
                            }
                            WireMessage::Input(ref input_event) => {
                                // Security gate: never inject input from an untrusted peer.
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Dropping input from untrusted peer {}", machine_id);
                                    continue;
                                }
                                // Only inject input from the peer that is currently
                                // controlling us. Drop stale events from any other
                                // peer (or from a peer after FocusReclaim cleared
                                // controlled_by) to prevent phantom cursor movement.
                                if controlled_by.as_ref() != Some(&machine_id) {
                                    debug!("Dropping input from {} (not our controller)", machine_id);
                                    continue;
                                }
                                match input_event {
                                    InputEvent::KeyDown { keycode, .. } => {
                                        debug!(target: "openkb_keys", "Injecting KeyDown(keycode={}) from {}", keycode, machine_id);
                                    }
                                    InputEvent::KeyUp { keycode, .. } => {
                                        debug!(target: "openkb_keys", "Injecting KeyUp(keycode={}) from {}", keycode, machine_id);
                                    }
                                    InputEvent::ModifierChange { modifiers } => {
                                        debug!(target: "openkb_keys", "Injecting ModifierChange({:?}) from {}", modifiers, machine_id);
                                    }
                                    _ => {}
                                }
                                // Already in this machine's conventions: the sender translates
                                // once, knowing both operating systems (input::translate). A
                                // second, receiver-side pass used to read that result as if it
                                // were still a Mac's, so Cmd+C from a Mac arrived on Linux as
                                // Super+C (ADR 0046).
                                let translated = input_event.clone();
                                // Caps Lock is a toggle (ADR 0048): a KeyDown is one
                                // press — injected as a full press, which toggles on
                                // Linux/Windows (macOS toggles the HID state) — and a
                                // KeyUp means nothing.
                                match &translated {
                                    InputEvent::KeyUp { keycode, .. } if *keycode == input::types::CAPS_LOCK => continue,
                                    InputEvent::KeyDown { keycode, modifiers } if *keycode == input::types::CAPS_LOCK => {
                                        let _ = platform.inject(&translated);
                                        let _ = platform.inject(&InputEvent::KeyUp { keycode: *keycode, modifiers: *modifiers });
                                        continue;
                                    }
                                    _ => {}
                                }
                                if let Err(e) = platform.inject(&translated) {
                                    warn!("Failed to inject input: {}", e);
                                } else {
                                    held.note(&machine_id, &translated);
                                    if let Some(r) = repeater.as_mut() {
                                        match &translated {
                                            InputEvent::KeyDown { keycode, modifiers } => r.key_down(*keycode, *modifiers, Instant::now()),
                                            InputEvent::KeyUp { keycode, modifiers } => r.key_up(*keycode, *modifiers),
                                            _ => {}
                                        }
                                    }
                                }
                                if first_move_pending && matches!(translated, InputEvent::MouseMove { .. }) {
                                    first_move_pending = false;
                                    timing::mark("first_move_applied", format_args!("from={}", machine_id));
                                }
                            }
                            WireMessage::FocusEnter { x, y } => {
                                // Security gate: ignore focus hand-off from untrusted peers.
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Ignoring FocusEnter from untrusted peer {}", machine_id);
                                    continue;
                                }
                                // The person at this machine just took control back from
                                // this peer: refuse it for a moment (M2). Answer with a
                                // reclaim so it releases its own input instead of
                                // forwarding into nothing.
                                if !security::control::may_take_control(
                                    last_reclaim.as_ref().map(|(id, at)| (id.as_str(), *at)),
                                    &machine_id,
                                    Instant::now(),
                                ) {
                                    warn!("Refusing control from {}: the local user took it back moments ago", machine_id);
                                    if let Some(handle) = connections.get(&machine_id) {
                                        let _ = handle.send(WireMessage::FocusReclaim).await;
                                    }
                                    continue;
                                }
                                timing::mark("enter_handled", format_args!(
                                    "from={} peer_clock_offset_ms={}",
                                    machine_id,
                                    clocks.get(&machine_id).and_then(|c| c.offset_ms())
                                        .map_or("unknown".to_string(), |o| o.to_string()),
                                ));
                                // The cursor first, and the flash in the same instant: nothing
                                // may run between deciding the handoff and drawing the pointer
                                // (no clipboard work, no waiting, no UI notification). The
                                // flash runs on its own thread; `on_focus_arrived` returns at
                                // once.
                                let _ = platform.warp_cursor(x, y);
                                let _ = platform.release();
                                flash(&broadcast_tx, FlashKind::Arrive, Some((x, y)));
                                timing::mark("cursor_placed", format_args!("x={} y={}", x, y));
                                first_move_pending = true;
                                controlled_by = Some(machine_id.clone());
                                last_edge_transition = Instant::now();
                                // Reclaim detection is armed shortly after, not now: the warp
                                // and release produce local mouse events that would read as
                                // the local user taking over. That delay used to be a sleep
                                // right here, which froze the whole coordinator — forwarded
                                // moves included — for 100 ms after every arrival. It is now
                                // a deadline, checked on the 16 ms tick.
                                arm_reclaim_at = Some(Instant::now() + RECLAIM_ARM_DELAY);
                                // Peer is sending us focus - we become the active machine.
                                set_focus!(focus, FocusState::Local, broadcast_tx);
                                info!("Focus received from {} at ({}, {}) - now controlling locally", machine_id, x, y);
                            }
                            WireMessage::FocusReclaim => {
                                info!("FocusReclaim from {} - local user reclaimed input", machine_id);
                                // The remote user physically used their machine.
                                // Release our grab and return to local focus.
                                if let FocusState::Remote(ref target_id) = focus {
                                    if target_id == &machine_id {
                                        set_focus!(focus, FocusState::Local, broadcast_tx);
                                        let _ = platform.release();
                                        last_edge_transition = Instant::now();
                                        flash(&broadcast_tx, FlashKind::Arrive, None);
                                        info!("Focus returned to local (remote user reclaimed)");
                                    }
                                }
                            }
                            WireMessage::FocusLeave => {
                                // Our controller stopped driving us. Until this was
                                // sent (2026-10-01), the driven machine kept believing
                                // it was driven until someone touched it: it would not
                                // start a crossing of its own, and a cursor matched to
                                // the controller kept its size.
                                if controlled_by.as_ref() == Some(&machine_id) {
                                    info!("{} stopped driving this machine", machine_id);
                                    controlled_by = None;
                                    arm_reclaim_at = None;
                                    platform.set_receiving_remote(false);
                                } else {
                                    debug!("FocusLeave from {} (not our controller)", machine_id);
                                }
                            }
                            WireMessage::LocateCursor => {
                                info!("LocateCursor from {} — flashing this screen", machine_id);
                                // A peer driving us asks where its cursor is: we put it
                                // there, so on Wayland too the rings can be drawn at it
                                // instead of flashing the whole screen.
                                flash(&broadcast_tx, FlashKind::Locate, platform.pointer_hint());
                            }
                            WireMessage::RestartRequest => {
                                info!("RestartRequest received from peer {} — re-execing", machine_id);
                                let _ = platform.release();
                                let _ = std::fs::remove_file(&config.ipc_socket_path);
                                remove_pid_file();
                                restart_daemon(&ipc_token);
                            }
                            WireMessage::ShowDebugPanel => {
                                info!("ShowDebugPanel received from peer {}", machine_id);
                                let _ = broadcast_tx.send(DaemonEvent::ShowDebugPanel).await;
                            }
                            WireMessage::DisplayInfo { points_per_mm, cursor_points, match_cursor_size } => {
                                let theirs = normalize::DisplayInfo::from_wire(points_per_mm, cursor_points);
                                info!("Display of {}: {:?} points/mm, cursor {:?} points, asks to match cursor: {}",
                                    machine_id, theirs.points_per_mm, theirs.cursor_points, match_cursor_size);
                                peer_display.insert(machine_id.clone(), (theirs, match_cursor_size));
                                let info = normalization_info(&config, own_display, &peer_display, connections.keys().cloned());
                                let _ = broadcast_tx.send(DaemonEvent::Normalization(info)).await;
                            }
                            WireMessage::ClipboardUpdate { content } => {
                                // Security gate: clipboard content flows only between paired peers —
                                // reading ours or writing onto it are both off-limits to anyone else.
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Ignoring clipboard message from untrusted peer {}", machine_id);
                                    continue;
                                }
                                debug!("ClipboardUpdate from peer {}", machine_id);
                                timing::mark("clipboard_received", format_args!("from={} bytes={}", machine_id, content.byte_len()));
                                clipboard_stream_id += 1;
                                apply_peer_clipboard(&*platform, content);
                            }
                            WireMessage::ClipboardBegin { id, kind, total_bytes } => {
                                // Security gate: paired peers only (see ClipboardUpdate).
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Ignoring clipboard message from untrusted peer {}", machine_id);
                                    continue;
                                }
                                match ClipboardReassembly::begin(id, kind, total_bytes) {
                                    Some(stream) => {
                                        // A new stream supersedes any partial one from
                                        // this peer — clipboard is last-write-wins.
                                        clipboard_streams.insert(machine_id.clone(), stream);
                                    }
                                    None => {
                                        warn!(
                                            "Refusing clipboard stream of {} bytes from {} (over limit)",
                                            total_bytes, machine_id
                                        );
                                        clipboard_streams.remove(&machine_id);
                                    }
                                }
                            }
                            WireMessage::ClipboardChunk { id, seq, data, last } => {
                                // Security gate: paired peers only (see ClipboardUpdate).
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Ignoring clipboard message from untrusted peer {}", machine_id);
                                    continue;
                                }
                                let finished = match clipboard_streams.get_mut(&machine_id) {
                                    Some(stream) => match stream.accept(id, seq, data, last) {
                                        Ok(done) => done,
                                        Err(e) => {
                                            warn!("Malformed clipboard stream from {}: {}", machine_id, e);
                                            clipboard_streams.remove(&machine_id);
                                            None
                                        }
                                    },
                                    // Chunk for a stream we refused or never saw.
                                    None => None,
                                };
                                if let Some(content) = finished {
                                    clipboard_streams.remove(&machine_id);
                                    timing::mark("clipboard_received", format_args!("from={} bytes={}", machine_id, content.byte_len()));
                                    debug!(
                                        "Clipboard stream from {} complete ({} bytes)",
                                        machine_id,
                                        content.byte_len()
                                    );
                                    clipboard_stream_id += 1;
                                    apply_peer_clipboard(&*platform, content);
                                }
                            }
                            WireMessage::ClipboardOffer { id, total_bytes, hash, .. } => {
                                // Security gate: paired peers only (see ClipboardUpdate).
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Ignoring clipboard message from untrusted peer {}", machine_id);
                                    continue;
                                }
                                timing::mark("clipboard_offer_received", format_args!("from={} bytes={}", machine_id, total_bytes));
                                // An offer supersedes any partial stream from this peer.
                                clipboard_streams.remove(&machine_id);
                                // Already ours (a copy that came back round — Universal
                                // Clipboard carried one to a peer, which offered it back):
                                // nothing to fetch, and promising it would replace the
                                // original with a round trip.
                                if platform.current_clipboard_hash() == Some(hash) {
                                    timing::mark("clipboard_offer_already_here", format_args!("from={} bytes={}", machine_id, total_bytes));
                                    continue;
                                }
                                // If it reaches the clipboard by another route, it is not
                                // a new local copy to offer back out.
                                platform.expect_clipboard(hash);
                                // Fetch it now, in the background: a paste must never wait
                                // on the network (ADR 0019 — no clipboard promises).
                                if let Some(handle) = connections.get(&machine_id) {
                                    let _ = handle.send(WireMessage::ClipboardRequest { id }).await;
                                }
                            }
                            WireMessage::ClipboardRequest { id } => {
                                // Security gate: paired peers only (see ClipboardUpdate).
                                if !peer_trusted(&known_peers, &peer_fingerprints, &machine_id) {
                                    warn!("Ignoring clipboard message from untrusted peer {}", machine_id);
                                    continue;
                                }
                                // Answer with the current content — what was copied last —
                                // even if the request raced a newer copy.
                                match (&shared_clipboard, connections.get(&machine_id)) {
                                    (Some((current, content)), Some(handle)) => {
                                        timing::mark("clipboard_requested", format_args!(
                                            "from={} id={} current={} bytes={}", machine_id, id, current, content.byte_len(),
                                        ));
                                        handle.write_tx.send_clipboard(content.clone(), *current);
                                    }
                                    _ => debug!("ClipboardRequest {} from {} but nothing shared", id, machine_id),
                                }
                            }
                            WireMessage::ScreenLayoutUpdate { .. } => {
                                // The per-screen merge this carried is gone (ADR 0028).
                                debug!("Ignoring a per-screen layout update from {}", machine_id);
                            }
                            WireMessage::Layout(theirs) => {
                                if theirs.is_newer_than(&layout) {
                                    info!("Layout from {}: version {:?} replaces {:?}", machine_id, theirs.version, layout.version);
                                    layout = theirs;
                                    apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                                    info!("Arrangement after layout update: {:?}", describe(&arrangement));
                                    last_edge_transition = Instant::now();
                                    config.layout = Some(layout.clone());
                                    if let Err(e) = config.save() {
                                        warn!("Failed to save arrangement to config: {}", e);
                                    }
                                    let _ = broadcast_tx.send(DaemonEvent::ArrangementUpdated { screens: ui_screens(&arrangement, &monitors_of) }).await;
                                    // Pass it on, so a peer this one cannot reach directly
                                    // still converges.
                                    for (id, handle) in &connections {
                                        if id != &machine_id {
                                            let _ = handle.send(WireMessage::Layout(layout.clone())).await;
                                        }
                                    }
                                } else if layout.is_newer_than(&theirs) {
                                    // They are behind: send ours back, so disagreement heals.
                                    if let Some(handle) = connections.get(&machine_id) {
                                        let _ = handle.send(WireMessage::Layout(layout.clone())).await;
                                    }
                                }
                            }
                            WireMessage::FileOffer { transfer_id, filename, size, sha256 } => {
                                info!("FileOffer from {}: {} ({} bytes)", machine_id, filename, size);
                                let download_dir = PathBuf::from(&config.download_dir);
                                if let Err(e) = tokio::fs::create_dir_all(&download_dir).await {
                                    warn!("Failed to create download dir: {}", e);
                                    if let Some(handle) = connections.get(&machine_id) {
                                        let _ = handle.send(WireMessage::FileReject { transfer_id }).await;
                                    }
                                } else if let Err(why) = transfer::receiver::check_offer(
                                    active_receives.contains_key(&transfer_id),
                                    active_receives.values().filter(|(peer, _, _)| peer == &machine_id).count(),
                                    active_receives.values().filter(|(peer, _, _)| peer == &machine_id).map(|(_, _, p)| p.bytes_total).sum(),
                                    size,
                                    transfer::receiver::free_bytes(&download_dir),
                                ) {
                                    // Bounded per peer (plan M4).
                                    warn!("Refusing file offer from {}: {}", machine_id, why);
                                    if let Some(handle) = connections.get(&machine_id) {
                                        let _ = handle.send(WireMessage::FileReject { transfer_id }).await;
                                    }
                                } else {
                                    // Accept only once the receiver exists — an accept
                                    // followed by a reject used to start the sender
                                    // streaming into nothing.
                                    match FileReceiver::new(&download_dir, &filename, size, sha256).await {
                                        Ok(receiver) => {
                                            if let Some(handle) = connections.get(&machine_id) {
                                                let _ = handle.send(WireMessage::FileAccept { transfer_id: transfer_id.clone() }).await;
                                            }
                                            let progress = TransferProgress::new(transfer_id.clone(), filename.clone(), size);
                                            let _ = broadcast_tx.send(DaemonEvent::FileTransferProgress {
                                                transfer_id: transfer_id.clone(),
                                                filename: filename.clone(),
                                                bytes_sent: 0,
                                                bytes_total: size,
                                            }).await;
                                            active_receives.insert(transfer_id, (machine_id.clone(), receiver, progress));
                                        }
                                        Err(e) => {
                                            warn!("Failed to create file receiver: {}", e);
                                            if let Some(handle) = connections.get(&machine_id) {
                                                let _ = handle.send(WireMessage::FileReject { transfer_id }).await;
                                            }
                                        }
                                    }
                                }
                            }
                            WireMessage::FileAccept { transfer_id } => {
                                info!("FileAccept for transfer {}", transfer_id);
                                if let Some((peer_id, file_path, progress)) = active_sends.remove(&transfer_id) {
                                    if let Some(handle) = connections.get(&peer_id) {
                                        let wire_tx = handle.write_tx.clone();
                                        let tid = transfer_id.clone();
                                        let btx = broadcast_tx.clone();
                                        let filename = progress.filename.clone();
                                        let fp = file_path.clone();

                                        // Spawn chunk streaming task.
                                        tokio::spawn(async move {
                                            match FileChunkReader::new(&fp).await {
                                                Ok(mut reader) => {
                                                    let file_size = tokio::fs::metadata(&fp).await
                                                        .map(|m| m.len()).unwrap_or(0);
                                                    let mut bytes_sent: u64 = 0;
                                                    loop {
                                                        match reader.next_chunk().await {
                                                            Ok(Some((offset, data))) => {
                                                                let chunk_len = data.len() as u64;
                                                                if wire_tx.send(WireMessage::FileChunk {
                                                                    transfer_id: tid.clone(),
                                                                    offset,
                                                                    data,
                                                                }).await.is_err() {
                                                                    warn!("Connection closed during transfer {}", tid);
                                                                    return;
                                                                }
                                                                bytes_sent += chunk_len;
                                                                // Throttle progress: every 256KB.
                                                                if bytes_sent % (256 * 1024) < chunk_len {
                                                                    let _ = btx.send(DaemonEvent::FileTransferProgress {
                                                                        transfer_id: tid.clone(),
                                                                        filename: filename.clone(),
                                                                        bytes_sent,
                                                                        bytes_total: file_size,
                                                                    }).await;
                                                                }
                                                            }
                                                            Ok(None) => break, // EOF
                                                            Err(e) => {
                                                                warn!("Error reading file for transfer {}: {}", tid, e);
                                                                let _ = btx.send(DaemonEvent::Error {
                                                                    message: format!("Transfer read error: {}", e),
                                                                }).await;
                                                                return;
                                                            }
                                                        }
                                                    }
                                                    // Send FileComplete.
                                                    let _ = wire_tx.send(WireMessage::FileComplete {
                                                        transfer_id: tid.clone(),
                                                    }).await;
                                                    let _ = btx.send(DaemonEvent::FileTransferComplete {
                                                        transfer_id: tid,
                                                        filename,
                                                    }).await;
                                                }
                                                Err(e) => {
                                                    warn!("Failed to open file for streaming: {}", e);
                                                    let _ = btx.send(DaemonEvent::Error {
                                                        message: format!("Failed to stream file: {}", e),
                                                    }).await;
                                                }
                                            }
                                        });
                                    }
                                }
                            }
                            WireMessage::FileReject { transfer_id } => {
                                info!("FileReject for transfer {}", transfer_id);
                                if let Some((_peer_id, _path, progress)) = active_sends.remove(&transfer_id) {
                                    let _ = broadcast_tx.send(DaemonEvent::Error {
                                        message: format!("File transfer rejected: {}", progress.filename),
                                    }).await;
                                }
                            }
                            WireMessage::FileChunk { transfer_id, offset: _, data } => {
                                // Only the peer that offered the file may write into it.
                                if active_receives.get(&transfer_id).is_some_and(|(peer, _, _)| peer != &machine_id) {
                                    warn!("Chunk for transfer {} from {}, which did not offer it — ignored", transfer_id, machine_id);
                                    continue;
                                }
                                if let Some((_peer_id, ref mut receiver, ref mut progress)) = active_receives.get_mut(&transfer_id) {
                                    if let Err(e) = receiver.write_chunk(&data).await {
                                        warn!("Failed to write chunk for transfer {}: {}", transfer_id, e);
                                        if let Some((_, receiver, _)) = active_receives.remove(&transfer_id) {
                                            receiver.discard().await;
                                        }
                                    } else {
                                        progress.update(data.len() as u64);
                                        // Throttle UI updates: every 256KB.
                                        if progress.bytes_transferred % (256 * 1024) < data.len() as u64 || progress.is_complete() {
                                            let _ = broadcast_tx.send(DaemonEvent::FileTransferProgress {
                                                transfer_id: transfer_id.clone(),
                                                filename: progress.filename.clone(),
                                                bytes_sent: progress.bytes_transferred,
                                                bytes_total: progress.bytes_total,
                                            }).await;
                                        }
                                    }
                                }
                            }
                            WireMessage::FileComplete { transfer_id } => {
                                if active_receives.get(&transfer_id).is_some_and(|(peer, _, _)| peer != &machine_id) {
                                    warn!("FileComplete for transfer {} from {}, which did not offer it — ignored", transfer_id, machine_id);
                                    continue;
                                }
                                if let Some((_peer_id, receiver, progress)) = active_receives.remove(&transfer_id) {
                                    match receiver.finalize().await {
                                        Ok(path) => {
                                            info!("File transfer {} complete: {}", transfer_id, path.display());
                                            let _ = broadcast_tx.send(DaemonEvent::FileTransferComplete {
                                                transfer_id,
                                                filename: progress.filename,
                                            }).await;
                                        }
                                        Err(e) => {
                                            warn!("File transfer {} verification failed: {}", transfer_id, e);
                                            let _ = broadcast_tx.send(DaemonEvent::Error {
                                                message: format!("Transfer failed (integrity check): {}", e),
                                            }).await;
                                        }
                                    }
                                }
                            }
                            _ => {
                                debug!("Unhandled message from {}: {:?}", machine_id, message);
                            }
                        }
                    }
                }
            }

            // Discovery events.
            Some(event) = async {
                match discovery_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match event {
                    DiscoveryEvent::Found(mut peer) => {
                        // A record without a name keeps the one we know (from the
                        // live connection, or an earlier record), else a short id.
                        if peer.hostname.is_empty() {
                            peer.hostname = match connections.get(&peer.machine_id) {
                                Some(handle) => handle.hostname.clone(),
                                None => match peers.lock().await.get(&peer.machine_id) {
                                    Some(known) if !known.hostname.is_empty() => known.hostname.clone(),
                                    _ => peer.machine_id.chars().take(8).collect(),
                                },
                            };
                        }
                        info!("Peer discovered via mDNS: {} at {}", peer.hostname, peer.addresses.join(", "));
                        recorder.record_once(
                            kinds::FIRST_PEER_DISCOVERED,
                            Some(format!("{} @ {}", peer.hostname, peer.address())),
                        );
                        let address = peer.address().to_string();
                        // Discovery says where a machine can be reached, nothing
                        // more. Its connection state and screen come from the live
                        // connection: this used to reset them to disconnected and
                        // 0x0 on every mDNS refresh (hundreds a day), so every window
                        // showed no machine connected and redrew screens at a
                        // fallback size, in the wrong places (2026-10-02).
                        let live = connections.get(&peer.machine_id);
                        let peer_info = PeerInfo {
                            machine_id: peer.machine_id.clone(),
                            hostname: peer.hostname.clone(),
                            address: live.map(|h| h.address.clone()).unwrap_or_else(|| address.clone()),
                            connected: live.is_some(),
                            screen_width: live.map(|h| h.screen_width).unwrap_or(0),
                            screen_height: live.map(|h| h.screen_height).unwrap_or(0),
                        };

                        // Remove stale entries for the same hostname with a different machine_id
                        // (happens when a peer regenerates its config/UUID) — never one
                        // with a live connection. Adverts are unauthenticated: one
                        // reusing a connected peer's hostname used to drop that
                        // connection (plan M6). A live connection ends on its own
                        // terms (heartbeat, disconnect), not on hearsay.
                        {
                            let mut peers_guard = peers.lock().await;
                            let stale_ids: Vec<String> = peers_guard.iter()
                                .filter(|(id, p)| {
                                    p.hostname == peer.hostname && *id != &peer.machine_id && !connections.contains_key(*id)
                                })
                                .map(|(id, _)| id.clone())
                                .collect();
                            for stale_id in &stale_ids {
                                peers_guard.remove(stale_id);
                                discovered_addresses.remove(stale_id);
                                connections.remove(stale_id);
                                connecting.remove(stale_id);
                                apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);
                                info!("Removed stale peer {} (hostname {} now has machine_id {})", stale_id, peer.hostname, peer.machine_id);
                            }
                            peers_guard.insert(peer.machine_id.clone(), peer_info.clone());
                        }
                        // Where to reach it. While connected, keep the addresses that
                        // work; offline, try the known ones first and the advertised
                        // ones after — an unauthenticated advert must not redirect
                        // reconnects (plan M6; a wrong address now only reaches an
                        // untrusted impostor, ADR 0038, but it cost the connection).
                        let merged = net::discovery_addresses::merge(
                            discovered_addresses.get(&peer.machine_id).map(Vec::as_slice),
                            &peer.addresses,
                            connections.contains_key(&peer.machine_id),
                        );
                        discovered_addresses.insert(peer.machine_id.clone(), merged);
                        let _ = broadcast_tx.send(DaemonEvent::PeerDiscovered(peer_info)).await;

                        // Auto-connect to discovered peers.
                        if !connections.contains_key(&peer.machine_id)
                            && !connecting.contains(&peer.machine_id)
                            && peer.machine_id != config.machine_id
                        {
                            connecting.insert(peer.machine_id.clone());
                            info!("Auto-connecting to discovered peer {} at {}", peer.hostname, peer.addresses.join(", "));
                            recorder.record_once(
                                kinds::FIRST_PEER_CONNECT_ATTEMPT,
                                Some(format!("{} @ {}", peer.hostname, address)),
                            );
                            dialer.dial(Some(peer.machine_id.clone()), peer.addresses.clone(), Duration::ZERO);
                        }
                    }
                    DiscoveryEvent::Lost(fullname) => {
                        warn!("Peer lost via mDNS: {}", fullname);
                        let mut peers_guard = peers.lock().await;
                        let lost_id = peers_guard
                            .iter()
                            .find(|(_, p)| {
                                fullname.contains(&p.machine_id[..8.min(p.machine_id.len())])
                                    || fullname.contains(&p.hostname)
                            })
                            .map(|(id, _)| id.clone());
                        if let Some(machine_id) = lost_id {
                            peers_guard.remove(&machine_id);
                            discovered_addresses.remove(&machine_id);
                            connecting.remove(&machine_id);
                            drop(peers_guard);
                            let _ = broadcast_tx
                                .send(DaemonEvent::PeerLost { machine_id })
                                .await;
                        }
                    }
                }
            }

            // Platform events (input capture, focus reclaim, clipboard changes).
            Some(event) = platform_rx.recv() => {
                match event {
                    PlatformEvent::InputCaptured(input_event) => {
                        // Shake-to-locate. Captured deltas arrive here whether
                        // focus is local or remote, so this one check covers
                        // both; the flash is then sent to whichever machine is
                        // actually holding the cursor.
                        drag_guard.feed(&input_event, Instant::now());
                        if let InputEvent::MouseMove { dx, dy } = &input_event {
                            // Raw motion keeps arriving while the OS pins the pointer
                            // at an edge; that is what a push-through is made of.
                            if matches!(focus, FocusState::Local) && controlled_by.is_none() {
                                edge_push.feed(*dx, *dy, Instant::now());
                                edge_attempts.feed(*dx, *dy);
                            }
                            // Fast movement right after a crossing is not a request to
                            // find the cursor — the arrival already showed it. 19 of 35
                            // shakes in a day's log fired within 4 s of a crossing, each
                            // flashing whole screens just as the user looked for the
                            // pointer (ADR 0022).
                            let just_crossed = last_edge_transition.elapsed() < SHAKE_QUIET_AFTER_CROSSING;
                            if shake.feed(*dx, *dy) && !just_crossed {
                                match &focus {
                                    FocusState::Local => {
                                        info!("Mouse shake detected — flashing local screen");
                                        // The app reads its own pointer; on Wayland it cannot, and
                                        // the remembered driven position is stale once local input
                                        // moves the pointer, so no hint here.
                                        flash(&broadcast_tx, FlashKind::Locate, None);
                                    }
                                    FocusState::Remote(target_id) => {
                                        info!("Mouse shake detected — asking {} to flash", target_id);
                                        if let Some(handle) = connections.get(target_id) {
                                            let _ = handle.send(WireMessage::LocateCursor).await;
                                        }
                                    }
                                }
                            }
                        }

                        // Switcher gestures (Cmd+Tab / Alt+Tab and friends) act on the
                        // machine being driven, and only there (ADR 0011). Locally they
                        // are not touched at all — the OS handles its own switcher.
                        // Remotely the switcher is HELD open for as long as the user
                        // holds the modifier, in the target's native combination.
                        if let FocusState::Remote(target_id) = &focus {
                            if let Some(handle) = connections.get(target_id) {
                                let target_os = handle.peer_os;
                                let send_all = |events: Vec<InputEvent>| async move {
                                    for ev in events {
                                        let _ = handle.send(WireMessage::Input(ev)).await;
                                    }
                                };
                                let held = held_gesture
                                    .as_ref()
                                    .filter(|(t, _)| t == target_id)
                                    .map(|(_, h)| h.clone());
                                match &input_event {
                                    InputEvent::KeyDown { keycode, modifiers } => {
                                        if let Some(h) = held.as_ref().filter(|h| h.source_key == *keycode) {
                                            send_all(h.step(modifiers.shift)).await;
                                            continue;
                                        }
                                        match translate::route_gesture(*keycode, *modifiers, PeerOs::local(), target_os) {
                                            Some(translate::GestureRoute::Drop) => continue,
                                            Some(translate::GestureRoute::Open(h)) => {
                                                debug!("Opening a held switcher on {}", target_id);
                                                send_all(h.open(modifiers.shift)).await;
                                                held_gesture = Some((target_id.clone(), h));
                                                continue;
                                            }
                                            _ => {}
                                        }
                                        // Text navigation and system actions, in the target's
                                        // own keys (word/line/document moves, delete word,
                                        // search, close, screenshot — ADR 0046).
                                        match translate::route_tap(*keycode, *modifiers, PeerOs::local(), target_os) {
                                            Some(translate::TapRoute::Send(events)) => {
                                                send_all(events).await;
                                                tapped_keys.insert(*keycode);
                                                continue;
                                            }
                                            Some(translate::TapRoute::Drop) => {
                                                tapped_keys.insert(*keycode);
                                                continue;
                                            }
                                            _ => {}
                                        }
                                    }
                                    InputEvent::KeyUp { keycode, .. } => {
                                        if tapped_keys.remove(keycode) {
                                            continue;
                                        }
                                        if let Some(h) = held.as_ref() {
                                            if h.source_key == *keycode {
                                                continue;
                                            }
                                            // Letting go of the modifier commits the switch.
                                            if translate::is_switcher_modifier(*keycode) {
                                                send_all(h.close()).await;
                                                held_gesture = None;
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }

                        match &focus {
                            FocusState::Local => {
                                // Local focus: input events are processed locally (nothing to do).
                            }
                            FocusState::Remote(target_id) => {
                                // Speed and physical-size matching (ADR 0023), applied
                                // before the virtual cursor so it and the forwarded
                                // motion always agree.
                                let input_event = match input_event {
                                    InputEvent::MouseMove { dx, dy } => {
                                        let factor = motion_factor(&config, own_display, &peer_display, target_id);
                                        let (dx, dy) = motion.scale(dx, dy, factor);
                                        InputEvent::MouseMove { dx, dy }
                                    }
                                    other => other,
                                };
                                // Track virtual cursor on remote screen.
                                if let InputEvent::MouseMove { dx, dy } = &input_event {
                                    remote_cursor_x += dx;
                                    remote_cursor_y += dy;

                                    // The machine holding the physical mouse decides every
                                    // crossing (screen::edge::resolve_remote_exit): back home,
                                    // on to a third machine, or against a wall.
                                    let exit = screen::edge::resolve_remote_exit(
                                        &arrangement, target_id, remote_cursor_x, remote_cursor_y,
                                    );
                                    // Every exit takes a push through the edge, and none
                                    // happens mid-drag (ADR 0022). Until then it is a wall:
                                    // the virtual cursor stays pinned at the edge, as a real
                                    // one would, and the push builds up there. Without this
                                    // a cursor that arrived 6 px from an edge left again on
                                    // the slightest jitter.
                                    let now = Instant::now();
                                    let past = arrangement.screens.get(target_id).and_then(|ts| {
                                        screen::push::outside_edge(ts.width, ts.height, remote_cursor_x, remote_cursor_y)
                                    });
                                    remote_push.feed(*dx, *dy, now);
                                    let pushed = remote_push.at_edge(past, now);
                                    let exit = match exit {
                                        Some(screen::edge::RemoteExit::Enter { .. })
                                            if !pushed || drag_guard.dragging(now) =>
                                        {
                                            Some(screen::edge::RemoteExit::Wall { x: remote_cursor_x, y: remote_cursor_y })
                                        }
                                        other => other,
                                    };
                                    let settling = last_edge_transition.elapsed() < Duration::from_millis(250);
                                    match exit {
                                        None => wall_logged = false,
                                        Some(screen::edge::RemoteExit::Enter { machine_id: next, x, y })
                                            if !settling && next == config.machine_id =>
                                        {
                                            timing::mark("remote_exit", format_args!("from={} to=local", target_id));
                                            let left = target_id.clone();
                                            // Cursor, then flash in the same instant — before any
                                            // logging or UI notification.
                                            let _ = platform.release();
                                            let _ = platform.warp_cursor(x, y);
                                            flash(&broadcast_tx, FlashKind::Arrive, Some((x, y)));
                                            timing::mark("cursor_placed", format_args!("x={} y={}", x, y));
                                            last_edge_transition = Instant::now();
                                            info!("Remote cursor left {} at ({}, {}) — focus returns here at ({}, {})",
                                                left, remote_cursor_x, remote_cursor_y, x, y);
                                            set_focus!(focus, FocusState::Local, broadcast_tx);
                                            info!("Focus returned to local (cursor exited remote screen)");
                                            continue;
                                        }
                                        Some(screen::edge::RemoteExit::Enter { machine_id: next, x, y })
                                            if !settling
                                                && connections.contains_key(&next)
                                                && peer_trusted(&known_peers, &peer_fingerprints, &next) =>
                                        {
                                            timing::mark("remote_exit", format_args!("from={} to={}", target_id, next));
                                            info!("Remote cursor left {} at ({}, {}) — handing focus on to {} at ({}, {})",
                                                target_id, remote_cursor_x, remote_cursor_y, next, x, y);
                                            // Release modifiers on the machine being left so none stick there.
                                            if let Some(old) = connections.get(target_id) {
                                                let mods = input::types::Modifiers::default();
                                                for keycode in platform.modifier_release_keycodes() {
                                                    let _ = old.send(WireMessage::Input(
                                                        InputEvent::KeyUp { keycode, modifiers: mods }
                                                    )).await;
                                                }
                                            }
                                            if let Some(handle) = connections.get(&next) {
                                                handle.write_tx.hold_bulk(HANDOFF_BULK_HOLD);
                                                let _ = handle.send(WireMessage::FocusEnter { x, y }).await;
                                                timing::mark("enter_queued", format_args!("to={}", next));
                                            }
                                            set_focus!(focus, FocusState::Remote(next.clone()), broadcast_tx);
                                            remote_cursor_x = x;
                                            remote_cursor_y = y;
                                            last_edge_transition = Instant::now();
                                            continue;
                                        }
                                        Some(other) => {
                                            // A wall, an untrusted/absent peer, or still settling:
                                            // hold the virtual cursor on the driven screen.
                                            if !settling && !wall_logged {
                                                info!("Virtual cursor on {} held at ({}, {}): {:?}",
                                                    target_id, remote_cursor_x, remote_cursor_y, other);
                                                wall_logged = true;
                                            }
                                            if let Some(ts) = arrangement.screens.get(target_id) {
                                                remote_cursor_x = remote_cursor_x.clamp(0, ts.width as i32 - 1);
                                                remote_cursor_y = remote_cursor_y.clamp(0, ts.height as i32 - 1);
                                            }
                                        }
                                    }
                                }

                                // Forward input to remote peer.
                                if let Some(handle) = connections.get(target_id) {
                                    match &input_event {
                                        InputEvent::KeyDown { keycode, .. } => {
                                            debug!(target: "openkb_keys", "Forwarding KeyDown(keycode={}) to {}", keycode, target_id);
                                        }
                                        InputEvent::KeyUp { keycode, .. } => {
                                            debug!(target: "openkb_keys", "Forwarding KeyUp(keycode={}) to {}", keycode, target_id);
                                        }
                                        InputEvent::ModifierChange { modifiers } => {
                                            debug!(target: "openkb_keys", "Forwarding ModifierChange({:?}) to {}", modifiers, target_id);
                                        }
                                        _ => {}
                                    }
                                    recorder.record_once(kinds::FIRST_INPUT_FORWARDED, Some(target_id.clone()));
                                    let translated = translate::translate_event(input_event, PeerOs::local(), handle.peer_os);
                                    let _ = handle.send(WireMessage::Input(translated)).await;
                                }
                            }
                        }
                    }
                    PlatformEvent::FocusReclaimed => {
                        if let Some(ref controller_id) = controlled_by {
                            info!("Local physical input detected - sending FocusReclaim to {}", controller_id);
                            recorder.record_once(kinds::FIRST_FOCUS_RECLAIMED, Some(controller_id.clone()));
                            if let Some(handle) = connections.get(controller_id) {
                                let _ = handle.send(WireMessage::FocusReclaim).await;
                            }
                            last_reclaim = Some((controller_id.clone(), Instant::now()));
                            controlled_by = None;
                            platform.set_receiving_remote(false);
                            arm_reclaim_at = None;
                            last_edge_transition = Instant::now();
                        }
                    }
                    PlatformEvent::ClipboardChanged { content, hash } => {
                        debug!(
                            "Sharing clipboard change ({} bytes) with {} peers",
                            content.byte_len(),
                            connections.len()
                        );
                        clipboard_stream_id += 1;
                        let content = std::sync::Arc::new(content);
                        // Paired peers only; an unpaired one stays connected (so it can
                        // be accepted) but never sees the clipboard.
                        for (id, handle) in &connections {
                            if peer_trusted(&known_peers, &peer_fingerprints, id) {
                                share_clipboard(handle, &content, clipboard_stream_id, hash);
                            }
                        }
                        shared_clipboard = Some((clipboard_stream_id, content));
                    }
                }
            }

            // Edge detection polling + cursor keep-hidden.
            _ = edge_check_interval.tick() => {
                // A peer is holding a key down here: repeat it (ADR 0047).
                if controlled_by.is_some() {
                    if let Some((keycode, modifiers)) = repeater.as_mut().and_then(|r| r.due(Instant::now())) {
                        let _ = platform.inject(&InputEvent::KeyDown { keycode, modifiers });
                    }
                }
                // The portal answers on its own task; tell the UI when it does.
                let access = platform.capture_access();
                if access != capture_access {
                    info!("Input-capture access: {:?} → {:?}", capture_access, access);
                    capture_access = access;
                    let _ = broadcast_tx.try_send(DaemonEvent::CaptureAccess { state: access });
                }
                if arm_reclaim_at.is_some_and(|at| Instant::now() >= at) {
                    arm_reclaim_at = None;
                    if controlled_by.is_some() {
                        platform.set_receiving_remote(true);
                    }
                }
                // While focus is remote, keep the cursor hidden every tick.
                // The platform adapter handles OS-specific behavior (e.g., macOS
                // re-shows cursor after CGWarp, so it needs periodic re-hide).
                if let FocusState::Remote(_) = &focus {
                    platform.on_grab_tick();
                }

                if let FocusState::Local = &focus {
                    if connections.is_empty() {
                        continue;
                    }

                    // A machine being driven by a peer never starts a crossing: the
                    // controller tracks the cursor and decides (resolve_remote_exit).
                    // Both deciding is what ping-ponged focus between machines.
                    if controlled_by.is_some() {
                        continue;
                    }

                    // Debounce: require 250ms since last transition.
                    if last_edge_transition.elapsed() < Duration::from_millis(250) {
                        continue;
                    }

                    if let Ok((cx, cy)) = platform.cursor_position() {
                        // Log arrangement state periodically for debugging (every ~5s = 300 ticks at 16ms).
                        static EDGE_TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                        let tick = EDGE_TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if tick % 300 == 0 {
                            let local_screen = arrangement.screens.get(&config.machine_id);
                            let edges = if let Some(ls) = local_screen {
                                format!("local_bounds=[x:{}..{} y:{}..{}] at_edge=[L:{} R:{} T:{} B:{}]",
                                    ls.x, ls.x + ls.width as i32,
                                    ls.y, ls.y + ls.height as i32,
                                    cx <= ls.x + 5, cx >= ls.x + ls.width as i32 - 5,
                                    cy <= ls.y + 5, cy >= ls.y + ls.height as i32 - 5,
                                )
                            } else {
                                "NO LOCAL SCREEN IN ARRANGEMENT".to_string()
                            };
                            // DEBUG, not INFO: a status line on a timer was 52k of the
                            // log's lines and grew it to 22.5 MB in a day (harness
                            // ADR-0009). RUST_LOG=openkb_kvm_daemon=debug brings it back.
                            debug!("Edge poll: focus={:?} conns={} cursor=({},{}) {} screens={:?}",
                                focus, connections.len(), cx, cy, edges,
                                arrangement.screens.iter().map(|(id, s)| format!("{}@({},{} {}x{} e={})", &id[..8], s.x, s.y, s.width, s.height, s.edit_epoch)).collect::<Vec<_>>()
                            );
                        }

                        // Touching an edge is not crossing it: the pointer has to be
                        // pushed through (ADR 0018), or reaching for a Mac's menu bar
                        // with a machine arranged above sends the keyboard away.
                        let raw_hit = detect_edge_hit(&arrangement, &config.machine_id, cx, cy);
                        let dragging = drag_guard.dragging(Instant::now());
                        // A drag (screenshot selection, window, file) stays here.
                        let hit = raw_hit.clone().filter(|_| !dragging);
                        let pushed_through = edge_push.at_edge(hit.as_ref().map(|h| h.edge), Instant::now());
                        // Which desktop edge the pointer is against, neighbour or not.
                        let at_side = arrangement.screens.get(&config.machine_id).and_then(|ls| {
                            if cx <= ls.x + 5 {
                                Some(screen::edge::ScreenEdge::Left)
                            } else if cx >= ls.x + ls.width as i32 - 5 {
                                Some(screen::edge::ScreenEdge::Right)
                            } else if cy <= ls.y + 5 {
                                Some(screen::edge::ScreenEdge::Top)
                            } else if cy >= ls.y + ls.height as i32 - 5 {
                                Some(screen::edge::ScreenEdge::Bottom)
                            } else {
                                None
                            }
                        });
                        let why_not = match &raw_hit {
                            None => Some("no screen is arranged beside this part of the edge".to_string()),
                            Some(_) if dragging => Some("a mouse button is held down".to_string()),
                            Some(h) if !connections.contains_key(&h.target_machine_id) => {
                                Some(format!("{} is in the layout but not connected", h.target_machine_id))
                            }
                            Some(h) if !peer_trusted(&known_peers, &peer_fingerprints, &h.target_machine_id) => {
                                Some(format!("{} is not paired with this machine", h.target_machine_id))
                            }
                            Some(_) if pushed_through => None,
                            Some(_) => Some("the push stopped before it crossed (ADR 0018)".to_string()),
                        };
                        if let Some(line) = edge_attempts.observe(at_side, (cx, cy), why_not, Instant::now()) {
                            info!("{}", line);
                        }
                        if let Some(hit) = hit.filter(|_| pushed_through) {
                            if !connections.contains_key(&hit.target_machine_id) {
                                recorder.record_failure(
                                    failures::EDGE_HIT_NO_TARGET,
                                    format!(
                                        "edge {:?} → {} (peer in arrangement but not connected)",
                                        hit.edge, hit.target_machine_id
                                    ),
                                );
                            }
                            if connections.contains_key(&hit.target_machine_id)
                                && peer_trusted(&known_peers, &peer_fingerprints, &hit.target_machine_id)
                            {
                                timing::mark("edge_hit", format_args!("to={}", hit.target_machine_id));
                                edge_attempts.crossed();
                                info!(
                                    "Edge hit! {} edge → peer {} at ({}, {})",
                                    format!("{:?}", hit.edge),
                                    hit.target_machine_id,
                                    hit.entry_x,
                                    hit.entry_y
                                );
                                recorder.record_once(
                                    kinds::FIRST_EDGE_HIT,
                                    Some(format!("{:?} edge → {}", hit.edge, hit.target_machine_id)),
                                );

                                // Grab input IMMEDIATELY to hide cursor and freeze mouse,
                                // before anything else on this path.
                                if let Err(e) = platform.grab() {
                                    recorder.record_failure(failures::FOCUS_GRAB_FAILED, e.to_string());
                                }

                                // Transition to Remote focus.
                                set_focus!(focus, FocusState::Remote(hit.target_machine_id.clone()), broadcast_tx);
                                controlled_by = None;
                                platform.set_receiving_remote(false);
                                arm_reclaim_at = None;
                                last_edge_transition = Instant::now();
                                // Track the virtual cursor position on the remote screen.
                                remote_cursor_x = hit.entry_x;
                                remote_cursor_y = hit.entry_y;

                                // Warp to center so the cursor doesn't flash at the edge
                                // if the grab is momentarily broken.
                                let local_screen = arrangement.screens.get(&config.machine_id);
                                if let Some(ls) = local_screen {
                                    let warp_x = ls.x + ls.width as i32 / 2;
                                    let warp_y = ls.y + ls.height as i32 / 2;
                                    let _ = platform.warp_cursor(warp_x, warp_y);
                                }

                                // Hand off focus. This path does no clipboard work at
                                // all: the clipboard is kept in sync continuously, so
                                // reading and re-encoding it here would only stall the
                                // coordinator loop at the exact moment the user is
                                // waiting for their cursor to appear on the other screen.
                                if let Some(handle) = connections.get(&hit.target_machine_id) {
                                    match handle.send(WireMessage::FocusEnter {
                                        x: hit.entry_x,
                                        y: hit.entry_y,
                                    }).await {
                                        Ok(_) => {
                                            handle.write_tx.hold_bulk(HANDOFF_BULK_HOLD);
                                            timing::mark("enter_queued", format_args!("to={}", hit.target_machine_id));
                                            info!("FocusEnter sent successfully to {}", hit.target_machine_id)
                                        }
                                        Err(e) => error!("Failed to send FocusEnter to {}: {}", hit.target_machine_id, e),
                                    }
                                } else {
                                    error!("Connection lost for {} before FocusEnter could be sent", hit.target_machine_id);
                                }

                                // Release all modifier keys on the remote to prevent stuck keys.
                                if let Some(handle) = connections.get(&hit.target_machine_id) {
                                    let mods = input::types::Modifiers::default();
                                    for keycode in platform.modifier_release_keycodes() {
                                        let _ = handle.send(WireMessage::Input(
                                            InputEvent::KeyUp { keycode, modifiers: mods }
                                        )).await;
                                    }
                                }

                                info!("Focus transferred to {}", hit.target_machine_id);
                            }
                        }
                    }
                }
            }

            // Heartbeat: send Ping to all connected peers.
            _ = heartbeat_interval.tick() => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                for handle in connections.values() {
                    let _ = handle.send(WireMessage::Ping(now_ms)).await;
                }
            }

            // Watchdog: check for timed-out peers and grab safety.
            _ = watchdog_interval.tick() => {
                // Retry sweep: any peer mDNS still sees that we are neither
                // connected to nor dialling gets another attempt. Without this a
                // failed reconnect waited for an mDNS re-announcement that may
                // never come, and the pair stayed apart until a restart.
                watchdog_ticks += 1;
                if watchdog_ticks % RETRY_SWEEP_TICKS == 0 {
                    for (machine_id, addrs) in &discovered_addresses {
                        if !connections.contains_key(machine_id) && connecting.insert(machine_id.clone()) {
                            // Debug: the dialer reports the outcome, once per failure streak.
                            debug!("Retrying connection to {} at {}", machine_id, addrs.join(", "));
                            dialer.dial(Some(machine_id.clone()), addrs.clone(), Duration::ZERO);
                        }
                    }
                }

                // Safety: detect if the escape hotkey force-released the grab while
                // we still think focus is remote. Sync coordinator state.
                if let FocusState::Remote(ref _target_id) = focus {
                    if !platform.is_grabbing() {
                        warn!("Grab was force-released (escape hotkey) - returning focus to local");
                        set_focus!(focus, FocusState::Local, broadcast_tx);
                        last_edge_transition = Instant::now();
                    }
                }

                // Safety timeout: if the remote peer is unreachable, force-release.
                if let FocusState::Remote(ref target_id) = focus {
                    let peer_alive = connections.get(target_id).map_or(false, |h| h.is_alive());
                    if !peer_alive {
                        warn!(
                            "Safety timeout: remote peer {} unreachable, releasing grab",
                            target_id
                        );
                        set_focus!(focus, FocusState::Local, broadcast_tx);
                        last_edge_transition = Instant::now();
                        let _ = platform.release();

                        // Warp cursor to center to prevent immediate re-trigger.
                        let local_screen = arrangement.screens.get(&config.machine_id);
                        if let Some(ls) = local_screen {
                            let warp_x = ls.x + ls.width as i32 / 2;
                            let warp_y = ls.y + ls.height as i32 / 2;
                            let _ = platform.warp_cursor(warp_x, warp_y);
                        }
                    }
                }

                let timed_out: Vec<String> = connections
                    .iter()
                    .filter(|(_, h)| !h.is_alive())
                    .map(|(id, _)| id.clone())
                    .collect();
                for machine_id in timed_out {
                    warn!("Peer {} timed out (no heartbeat for >6s)", machine_id);
                    if let Some(handle) = connections.remove(&machine_id) {
                        apply_layout(&mut arrangement, &layout, &config.machine_id, local_size, &connections);

                        if let FocusState::Remote(ref id) = focus {
                            if id == &machine_id {
                                set_focus!(focus, FocusState::Local, broadcast_tx);
                                let _ = platform.release();
                                info!("Focus returned to local (peer timed out)");
                            }
                        }
                        if controlled_by.as_ref() == Some(&machine_id) {
                            controlled_by = None;
                            platform.set_receiving_remote(false);
                            arm_reclaim_at = None;
                        }
                        cancel_transfers_with(&machine_id, &mut active_sends, &mut active_receives, &broadcast_tx).await;

                        peers.lock().await.entry(machine_id.clone()).and_modify(|p| p.connected = false);
                        let _ = broadcast_tx
                            .send(DaemonEvent::PeerDisconnected { machine_id: machine_id.clone() })
                            .await;

                        // Try reconnect if still discovered.
                        if let Some(addrs) = discovered_addresses.get(&machine_id) {
                            if connecting.insert(machine_id.clone()) {
                                info!("Will try to reconnect to {} at {} in 3s", machine_id, addrs.join(", "));
                                dialer.dial(Some(machine_id.clone()), addrs.clone(), Duration::from_secs(3));
                            }
                        }

                        drop(handle);
                    }
                }
            }

            // Ctrl+C or SIGTERM shutdown.
            _ = async {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = &mut terminate => {}
                }
            } => {
                info!("Shutting down...");
                // Always release grab before exiting to prevent stuck input.
                let _ = platform.release();
                if (cursor_scale_applied - 1.0).abs() > 0.01 {
                    let _ = platform.set_cursor_scale(1.0);
                }
                let _ = std::fs::remove_file(&config.ipc_socket_path);
                remove_pid_file();
                break;
            }
        }

    }

    // Exit now that cleanup is done. Returning from main waits for the runtime's
    // threads, and the input readers sit in blocking reads: the daemon lingered
    // ~30 s after "Shutting down…" (seen on a GNOME/Wayland laptop, 2026-10-02), still holding the
    // input-capture session — the machine's own keyboard and mouse — meanwhile.
    // Exiting drops every connection, the portal's included, at once.
    info!("Daemon stopped");
    std::process::exit(0);
}
