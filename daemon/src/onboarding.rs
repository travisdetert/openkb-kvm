//! Onboarding telemetry. Records first-run milestones and known-category
//! failure tags to a JSONL file alongside the config. Used by the
//! fresh-machine test in `docs/fresh-machine-test.md` to find the slowest
//! step in the install → discover → pair → cross-cursor path.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Milestone {
    pub kind: String,
    pub elapsed_ms: u64,
    pub timestamp_ms: u64,
    pub details: Option<String>,
}

#[derive(Debug)]
struct Inner {
    start: Instant,
    log_path: Option<PathBuf>,
    milestones: Vec<Milestone>,
    once_seen: std::collections::HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct Recorder {
    inner: Arc<Mutex<Inner>>,
}

impl Recorder {
    pub fn new(start: Instant, log_path: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                start,
                log_path,
                milestones: Vec::new(),
                once_seen: std::collections::HashSet::new(),
            })),
        }
    }

    /// Record a first-only milestone. Subsequent calls with the same kind are no-ops.
    /// Returns true if this call was the one that recorded.
    pub fn record_once(&self, kind: &str, details: Option<String>) -> bool {
        let mut inner = self.inner.lock().expect("onboarding lock poisoned");
        if !inner.once_seen.insert(kind.to_string()) {
            return false;
        }
        let m = build_milestone(inner.start, kind, details);
        append_to_disk(&inner.log_path, &m);
        inner.milestones.push(m);
        true
    }

    /// Record a known failure category. Always recorded — failures may repeat.
    pub fn record_failure(&self, category: &str, reason: impl Into<String>) {
        let mut inner = self.inner.lock().expect("onboarding lock poisoned");
        let m = build_milestone(inner.start, category, Some(reason.into()));
        append_to_disk(&inner.log_path, &m);
        inner.milestones.push(m);
    }

    pub fn snapshot(&self) -> Vec<Milestone> {
        self.inner
            .lock()
            .expect("onboarding lock poisoned")
            .milestones
            .clone()
    }
}

fn build_milestone(start: Instant, kind: &str, details: Option<String>) -> Milestone {
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    Milestone {
        kind: kind.to_string(),
        elapsed_ms,
        timestamp_ms,
        details,
    }
}

fn append_to_disk(path: &Option<PathBuf>, m: &Milestone) {
    let Some(path) = path else { return };
    if let Some(parent) = path.parent() {
        let _ = crate::config::create_private_dir(parent);
    }
    let Ok(line) = serde_json::to_string(m) else { return };
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Ok(mut f) = options.open(path) {
        let _ = writeln!(f, "{}", line);
    }
}

/// Default log path: `<config dir>/onboarding.jsonl`.
pub fn default_log_path() -> PathBuf {
    crate::config::config_dir().join("onboarding.jsonl")
}

// ---- Well-known milestone kinds -----------------------------------------
// Keep these as &'static str so call sites are typo-checkable.

pub mod kinds {
    // Lifecycle.
    pub const DAEMON_START: &str = "DaemonStart";
    pub const IPC_READY: &str = "IpcReady";
    pub const TLS_CERT_READY: &str = "TlsCertReady";
    pub const LISTENER_READY: &str = "ListenerReady";
    pub const MDNS_STARTED: &str = "MdnsStarted";

    // First-time-X events (recorded with record_once).
    pub const FIRST_PEER_DISCOVERED: &str = "FirstPeerDiscovered";
    pub const FIRST_PEER_CONNECT_ATTEMPT: &str = "FirstPeerConnectAttempt";
    pub const FIRST_PEER_CONNECTED: &str = "FirstPeerConnected";
    pub const FIRST_EDGE_HIT: &str = "FirstEdgeHit";
    pub const FIRST_INPUT_FORWARDED: &str = "FirstInputForwarded";
    pub const FIRST_FOCUS_RECLAIMED: &str = "FirstFocusReclaimed";
    pub const FINGERPRINT_ACCEPTED: &str = "FingerprintAccepted";
}

pub mod failures {
    // Install / launch.
    pub const ACCESSIBILITY_PERMISSION_MISSING: &str = "accessibility_permission_missing";

    // Network / discovery.
    pub const MDNS_BIND_FAILED: &str = "mdns_bind_failed";
    pub const TCP_LISTEN_FAILED: &str = "tcp_listen_failed";
    pub const PORT_IN_USE: &str = "port_in_use";

    // Pairing / TLS.
    pub const TLS_HANDSHAKE_FAILED: &str = "tls_handshake_failed";
    pub const PEER_VERSION_SKEW: &str = "peer_version_skew";
    pub const FINGERPRINT_REJECTED: &str = "fingerprint_rejected";

    // Cursor crossing.
    pub const EDGE_HIT_NO_TARGET: &str = "edge_hit_no_target";
    pub const FOCUS_GRAB_FAILED: &str = "focus_grab_failed";
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::tempdir;

    #[test]
    fn record_once_dedupes_by_kind() {
        let r = Recorder::new(Instant::now(), None);
        assert!(r.record_once(kinds::DAEMON_START, None));
        assert!(!r.record_once(kinds::DAEMON_START, None));
        assert_eq!(r.snapshot().len(), 1);
    }

    #[test]
    fn record_failure_always_records() {
        let r = Recorder::new(Instant::now(), None);
        r.record_failure(failures::TLS_HANDSHAKE_FAILED, "bad cert");
        r.record_failure(failures::TLS_HANDSHAKE_FAILED, "bad cert again");
        let snap = r.snapshot();
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[0].details.as_deref(), Some("bad cert"));
        assert_eq!(snap[1].details.as_deref(), Some("bad cert again"));
    }

    #[test]
    fn elapsed_ms_increases() {
        let r = Recorder::new(Instant::now(), None);
        r.record_once("a", None);
        std::thread::sleep(Duration::from_millis(20));
        r.record_once("b", None);
        let snap = r.snapshot();
        assert!(snap[1].elapsed_ms >= snap[0].elapsed_ms);
        assert!(snap[1].elapsed_ms - snap[0].elapsed_ms >= 15);
    }

    #[test]
    fn appends_jsonl_to_disk() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("onboarding.jsonl");
        let r = Recorder::new(Instant::now(), Some(path.clone()));
        r.record_once(kinds::DAEMON_START, Some("hello".into()));
        r.record_failure(failures::PORT_IN_USE, "29800 busy");

        let contents = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(lines.len(), 2);

        let m0: Milestone = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(m0.kind, kinds::DAEMON_START);
        assert_eq!(m0.details.as_deref(), Some("hello"));

        let m1: Milestone = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(m1.kind, failures::PORT_IN_USE);
        assert_eq!(m1.details.as_deref(), Some("29800 busy"));
    }

    #[test]
    fn snapshot_is_a_clone_not_a_reference() {
        let r = Recorder::new(Instant::now(), None);
        r.record_once("a", None);
        let s1 = r.snapshot();
        r.record_once("b", None);
        assert_eq!(s1.len(), 1);
        assert_eq!(r.snapshot().len(), 2);
    }
}
