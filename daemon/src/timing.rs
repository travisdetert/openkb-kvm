//! Handoff timing marks — where the time goes when focus crosses a screen edge.
//!
//! Every mark is one `stage=` log line carrying wall-clock microseconds, so
//! lines from different machines can be merged into one timeline (after the
//! per-peer clock offset each receiving side logs). `scripts/handoff-timeline.mjs`
//! does the merging.
//!
//! Stages, in order:
//!
//! | stage | machine | meaning |
//! |---|---|---|
//! | `edge_hit` | controller | local cursor hit an edge with a peer behind it |
//! | `remote_exit` | controller | virtual cursor left the driven screen |
//! | `enter_queued` | controller | `FocusEnter` handed to the connection's writer |
//! | `enter_written` | controller | `FocusEnter` written to the TLS stream |
//! | `enter_read` | target | `FocusEnter` decoded by the connection reader |
//! | `enter_handled` | target | coordinator reached it (after anything queued ahead) |
//! | `cursor_placed` | either | warp + show-cursor calls returned |
//! | `cursor_visible` | either | window server reports the cursor shown at its target |
//! | `flash_start` | either | the display fade actually began |

use std::time::{SystemTime, UNIX_EPOCH};

/// Wall-clock microseconds since the Unix epoch.
pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

/// Log one timing mark. `detail` is free-form `key=value` text.
pub fn mark(stage: &str, detail: std::fmt::Arguments<'_>) {
    // Default target (this module's path), so the app's RUST_LOG filter,
    // `openkb_kvm_daemon=info`, lets it through.
    tracing::info!("t_us={} stage={} {}", now_us(), stage, detail);
}

/// Estimate of a peer's clock offset (peer − local), from heartbeats.
///
/// A `Ping(t)` carries the peer's send time in ms; on arrival `local − t` is the
/// offset plus the one-way delay. The minimum over recent pings removes most of
/// the queueing noise, and half the minimum round trip stands in for the
/// one-way delay. Accurate to a few milliseconds on a LAN — good enough to
/// place a 10+ ms stage, not to split hairs below that.
#[derive(Default)]
pub struct ClockEstimate {
    ping_samples: std::collections::VecDeque<i64>,
    rtt_samples: std::collections::VecDeque<i64>,
}

const WINDOW: usize = 30;

impl ClockEstimate {
    pub fn on_ping(&mut self, peer_sent_ms: u64) {
        let local_ms = (now_us() / 1000) as i64;
        push(&mut self.ping_samples, local_ms - peer_sent_ms as i64);
    }

    pub fn on_rtt(&mut self, rtt_ms: u64) {
        push(&mut self.rtt_samples, rtt_ms as i64);
    }

    /// Peer clock minus local clock, in ms, once both kinds of sample exist.
    pub fn offset_ms(&self) -> Option<i64> {
        let arrival = self.ping_samples.iter().min()?;
        let rtt = self.rtt_samples.iter().min()?;
        // local_arrival − peer_send = −offset + one_way  ⇒  offset = one_way − (local − peer)
        Some(rtt / 2 - arrival)
    }
}

fn push(v: &mut std::collections::VecDeque<i64>, x: i64) {
    if v.len() == WINDOW {
        v.pop_front();
    }
    v.push_back(x);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_needs_both_samples() {
        let mut c = ClockEstimate::default();
        assert_eq!(c.offset_ms(), None);
        c.on_rtt(4);
        assert_eq!(c.offset_ms(), None);
    }

    #[test]
    fn offset_takes_the_least_delayed_ping() {
        let mut c = ClockEstimate::default();
        // A peer 50 ms ahead, 2 ms one way: arrivals look like −48, plus queueing.
        c.ping_samples.extend([-48, -30, -45]);
        c.rtt_samples.extend([9, 4, 6]);
        assert_eq!(c.offset_ms(), Some(50));
    }
}
