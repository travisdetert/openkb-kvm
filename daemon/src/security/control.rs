//! When a paired peer may take control of this machine
//! (docs/security/pre-production-plan.md, M2). Pure; applied in main.rs.
//!
//! Local physical input always takes control back (FocusReclaimed). Until
//! 2026-10-03 the peer could take it again on its very next message, so a
//! misbehaving or compromised peer could keep seizing the machine from the
//! person sitting at it. After a local reclaim, that peer is refused for a
//! short while; the person at this machine wins.

use std::time::{Duration, Instant};

/// How long a peer is refused after the local user takes control back from it.
/// Long enough to stop a peer re-seizing control in a loop; short enough that
/// someone deliberately moving back across the edge barely notices.
pub const RECLAIM_COOLDOWN: Duration = Duration::from_secs(2);

/// May `peer` take control now, given who the local user last reclaimed
/// control from, and when?
pub fn may_take_control(last_reclaim: Option<(&str, Instant)>, peer: &str, now: Instant) -> bool {
    match last_reclaim {
        Some((from, at)) if from == peer => now.saturating_duration_since(at) >= RECLAIM_COOLDOWN,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Attack: the peer re-seizes control right after the local user took it back.
    #[test]
    fn a_peer_cannot_reseize_control_right_after_a_reclaim() {
        let t = Instant::now();
        assert!(!may_take_control(Some(("peer", t)), "peer", t));
        assert!(!may_take_control(Some(("peer", t)), "peer", t + Duration::from_millis(1900)));
    }

    #[test]
    fn it_may_again_after_the_cooldown() {
        let t = Instant::now();
        assert!(may_take_control(Some(("peer", t)), "peer", t + RECLAIM_COOLDOWN));
    }

    #[test]
    fn other_peers_and_no_reclaim_are_unaffected() {
        let t = Instant::now();
        assert!(may_take_control(Some(("peer", t)), "other", t));
        assert!(may_take_control(None, "peer", t));
    }
}
