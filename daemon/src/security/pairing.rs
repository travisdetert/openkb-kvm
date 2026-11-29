//! Pairing decisions that bind trust to a *live, proven* connection
//! (docs/security/pre-production-plan.md, H2). Pure; the coordinator in
//! main.rs applies them.
//!
//! A peer's identity is the fingerprint of the certificate it proved it holds
//! in the TLS handshake (ADR 0038). Until 2026-10-03 the user's Accept trusted
//! whatever fingerprint the UI sent back, and a second handshake claiming the
//! same machine id could replace the live connection — trusted or not — with no
//! new prompt. So an impostor could slip in behind a pending dialog (the user
//! approves the fingerprint they saw; the impostor's connection is what becomes
//! trusted), or knock a trusted peer off.

/// Two connections claim the same machine id: which one stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duplicate {
    KeepNew,
    KeepExisting,
}

/// `tiebreak_keeps_new` is the simultaneous-connect rule (the lower machine id
/// keeps its outgoing connection). It only applies between two connections of
/// the *same* identity; otherwise a trusted connection is never displaced by an
/// untrusted one, and the first connection wins.
pub fn on_duplicate(
    existing_fingerprint: &str,
    existing_trusted: bool,
    new_fingerprint: &str,
    new_trusted: bool,
    tiebreak_keeps_new: bool,
) -> Duplicate {
    if existing_fingerprint == new_fingerprint {
        return if tiebreak_keeps_new { Duplicate::KeepNew } else { Duplicate::KeepExisting };
    }
    if new_trusted && !existing_trusted {
        // The genuine, paired peer displaces an untrusted connection that
        // claimed its id first.
        return Duplicate::KeepNew;
    }
    Duplicate::KeepExisting
}

/// An Accept counts only for the fingerprint the live connection proved.
pub fn accept_matches_live(live_fingerprint: Option<&str>, accepted_fingerprint: &str) -> bool {
    live_fingerprint == Some(accepted_fingerprint)
}

/// An Accept counts only as the answer to an open pairing question for that
/// same key: one the daemon asked, with a code, while the peer was connected.
/// Without this, anything holding the control-socket token could trust a
/// machine that was never shown to a person (auth review, 2026-11-28).
pub fn accept_answers_open_question(open_fingerprint: Option<&str>, accepted_fingerprint: &str) -> bool {
    open_fingerprint == Some(accepted_fingerprint)
}

/// Ask the user about this key and code unless exactly that question is
/// already open. A different key — or a fresh pairing exchange, hence a new
/// code, after a reconnect — is a new question; the old code would no longer
/// match the other screen.
pub fn should_prompt(pending: Option<(&str, &str)>, fingerprint: &str, code: &str) -> bool {
    pending != Some((fingerprint, code))
}

/// Commit-then-reveal for the code both machines show while pairing (plan
/// H3, ADR 0041). Each side picks a random nonce and first sends only its
/// hash; a side reveals its nonce only after it has the other side's
/// commitment; the code mixes both fingerprints *and* both nonces.
///
/// A code from fingerprints alone was the first design (2026-10-03, never
/// shipped). Fingerprints are public — any host can read one by connecting — so
/// an interceptor could mint certificates offline until the codes on the two
/// screens matched (~10^3 tries). With commitments it must fix its nonce before
/// it sees the honest side's, so each attempt matches with probability 10^-6
/// and it gets one attempt per pairing the user is watching.
#[derive(Debug)]
pub struct Exchange {
    nonce: [u8; 32],
    peer_commitment: Option<[u8; 32]>,
    peer_nonce: Option<[u8; 32]>,
}

impl Exchange {
    pub fn new(nonce: [u8; 32]) -> Self {
        Self { nonce, peer_commitment: None, peer_nonce: None }
    }

    /// A fresh exchange with a nonce from the OS RNG.
    pub fn random() -> Self {
        use ring::rand::{SecureRandom, SystemRandom};
        let mut nonce = [0u8; 32];
        SystemRandom::new().fill(&mut nonce).expect("OS random number generator");
        Self::new(nonce)
    }

    /// What we send first.
    pub fn commitment(&self) -> [u8; 32] {
        commit(&self.nonce)
    }

    /// The peer's commitment arrived: now, and only now, reveal ours. `None`
    /// for a second commitment (the first one stands).
    pub fn on_commitment(&mut self, commitment: [u8; 32]) -> Option<[u8; 32]> {
        if self.peer_commitment.is_some() {
            return None;
        }
        self.peer_commitment = Some(commitment);
        Some(self.nonce)
    }

    /// The peer's nonce arrived. Refused unless it opens the commitment the
    /// peer sent earlier.
    pub fn on_reveal(&mut self, nonce: [u8; 32]) -> Result<(), &'static str> {
        let Some(commitment) = self.peer_commitment else {
            return Err("reveal before commitment");
        };
        if self.peer_nonce.is_some() {
            return Err("second reveal");
        }
        if commit(&nonce) != commitment {
            return Err("reveal does not match the commitment");
        }
        self.peer_nonce = Some(nonce);
        Ok(())
    }

    /// The code, once both nonces are in.
    pub fn code(&self, local_fingerprint: &str, peer_fingerprint: &str) -> Option<String> {
        let peer_nonce = self.peer_nonce?;
        Some(pairing_code((local_fingerprint, &self.nonce), (peer_fingerprint, &peer_nonce)))
    }
}

/// How many pairing runs may be unfinished — revealed but never shown to the
/// user as a code — before this machine stops revealing for any pairing.
pub const MAX_UNFINISHED_RUNS: usize = 3;

/// A budget on pairing runs that reveal our nonce but never reach a code.
///
/// An interceptor learns each run's code before it sends its own reveal, so it
/// could abandon every run whose code does not match the other screen and try
/// again — silently, a million times, until one matched (review of the first
/// commit-then-reveal version, 2026-10-03). Every reveal is an open attempt
/// from the moment it is sent; it closes cleanly only when it produces a code
/// the user sees. Abandoned attempts are failures. When open + failed reach
/// MAX_UNFINISHED_RUNS, pairing stops until the daemon restarts, and the user
/// is told. An attacker gets a handful of tries, not a million. Pure; tested.
#[derive(Debug, Default)]
pub struct Budget {
    open: std::collections::HashSet<String>,
    failed: usize,
    tripped: bool,
}

impl Budget {
    /// May we reveal our nonce to `machine_id` now? Records the attempt as
    /// open if so; trips the budget (once) if not.
    pub fn try_reveal(&mut self, machine_id: &str) -> Reveal {
        if self.tripped || self.open.len() + self.failed >= MAX_UNFINISHED_RUNS {
            let first = !self.tripped;
            self.tripped = true;
            return if first { Reveal::JustTripped } else { Reveal::Refused };
        }
        self.open.insert(machine_id.to_string());
        Reveal::Allowed
    }

    /// The run produced a code the user is shown.
    pub fn finished(&mut self, machine_id: &str) {
        self.open.remove(machine_id);
    }

    /// The run ended without a code after we revealed (bad reveal, dropped or
    /// replaced connection). No-op if it was not open.
    pub fn abandoned(&mut self, machine_id: &str) {
        if self.open.remove(machine_id) {
            self.failed += 1;
        }
    }

    pub fn tripped(&self) -> bool {
        self.tripped
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reveal {
    Allowed,
    /// Refused, and this is the moment the budget ran out — tell the user.
    JustTripped,
    Refused,
}

fn commit(nonce: &[u8; 32]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"openkb-kvm pairing commit v1\n");
    h.update(nonce);
    h.finalize().into()
}

/// Six digits from both (fingerprint, nonce) pairs, order-independent so both
/// machines compute the same value.
pub fn pairing_code(a: (&str, &[u8; 32]), b: (&str, &[u8; 32])) -> String {
    use sha2::{Digest, Sha256};
    let (first, second) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let mut h = Sha256::new();
    h.update(b"openkb-kvm pairing code v2\n");
    for (fingerprint, nonce) in [first, second] {
        h.update(fingerprint.as_bytes());
        h.update(b"\n");
        h.update(nonce);
    }
    let digest = h.finalize();
    let n = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// A machine we trusted shows up with a different key: not a new device, a
/// changed identity — reinstalled, or impersonated.
pub fn key_changed(stored: Option<(&str, bool)>, presented: &str) -> bool {
    matches!(stored, Some((fingerprint, true)) if fingerprint != presented)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_accept_must_answer_an_open_question_for_that_key() {
        use super::accept_answers_open_question as ok;
        assert!(ok(Some("AA"), "AA"));
        assert!(!ok(None, "AA"), "nothing was asked");
        assert!(!ok(Some("BB"), "AA"), "a different key was asked about");
    }

    use super::*;

    /// Two honest machines run the exchange and show the same code.
    fn run(a: &mut Exchange, b: &mut Exchange) {
        let reveal_a = a.on_commitment(b.commitment()).unwrap();
        let reveal_b = b.on_commitment(a.commitment()).unwrap();
        a.on_reveal(reveal_b).unwrap();
        b.on_reveal(reveal_a).unwrap();
    }

    #[test]
    fn both_machines_compute_the_same_code() {
        let (mut a, mut b) = (Exchange::new([1; 32]), Exchange::new([2; 32]));
        assert!(a.code(REAL, "CC:OTHER").is_none(), "no code before the exchange");
        run(&mut a, &mut b);
        let code = a.code(REAL, "CC:OTHER").unwrap();
        assert_eq!(Some(code.clone()), b.code("CC:OTHER", REAL));
        assert_eq!(code.len(), 7);
        assert!(code.chars().enumerate().all(|(i, c)| if i == 3 { c == ' ' } else { c.is_ascii_digit() }));
    }

    /// A nonce is revealed only after the peer has committed.
    #[test]
    fn nothing_is_revealed_before_the_peer_commits() {
        let mut a = Exchange::new([1; 32]);
        assert_eq!(a.on_reveal([2; 32]), Err("reveal before commitment"));
        assert!(a.on_commitment(commit(&[2; 32])).is_some());
        assert!(a.on_commitment(commit(&[3; 32])).is_none(), "the first commitment stands");
    }

    /// Attack: change the nonce after seeing ours (what grinding needs).
    #[test]
    fn a_reveal_that_does_not_open_the_commitment_is_refused() {
        let mut a = Exchange::new([1; 32]);
        a.on_commitment(commit(&[2; 32]));
        assert_eq!(a.on_reveal([9; 32]), Err("reveal does not match the commitment"));
        assert!(a.code(REAL, IMPOSTOR).is_none());
        assert!(a.on_reveal([2; 32]).is_ok());
        assert_eq!(a.on_reveal([2; 32]), Err("second reveal"));
    }

    /// Attack: abandon every run whose code doesn't match and retry. Only a
    /// handful of reveals are ever given out.
    #[test]
    fn abandoned_runs_cannot_be_retried_indefinitely() {
        let mut budget = Budget::default();
        let mut reveals = 0;
        for attempt in 0..1_000 {
            let id = format!("attacker-{attempt}");
            if budget.try_reveal(&id) == Reveal::Allowed {
                reveals += 1;
                budget.abandoned(&id);
            }
        }
        assert_eq!(reveals, MAX_UNFINISHED_RUNS);
        assert!(budget.tripped());
    }

    /// Parallel runs that are never finished count at once, not at disconnect.
    #[test]
    fn open_runs_count_against_the_budget_immediately() {
        let mut budget = Budget::default();
        for i in 0..MAX_UNFINISHED_RUNS {
            assert_eq!(budget.try_reveal(&format!("id-{i}")), Reveal::Allowed);
        }
        assert_eq!(budget.try_reveal("one-more"), Reveal::JustTripped, "the user is told once");
        assert_eq!(budget.try_reveal("again"), Reveal::Refused);
    }

    /// Ordinary pairings that reach a code never use up the budget.
    #[test]
    fn finished_runs_do_not_use_up_the_budget() {
        let mut budget = Budget::default();
        for i in 0..100 {
            let id = format!("peer-{i}");
            assert_eq!(budget.try_reveal(&id), Reveal::Allowed);
            budget.finished(&id);
        }
        assert!(!budget.tripped());
    }

    /// The code depends on the nonces, not only on the (public) fingerprints:
    /// the same two keys give unrelated codes in different pairings.
    #[test]
    fn the_code_depends_on_both_nonces() {
        let fp = (REAL, "CC:OTHER");
        let c1 = pairing_code((fp.0, &[1; 32]), (fp.1, &[2; 32]));
        assert_ne!(c1, pairing_code((fp.0, &[1; 32]), (fp.1, &[3; 32])));
        assert_ne!(c1, pairing_code((fp.0, &[4; 32]), (fp.1, &[2; 32])));
        assert_eq!(c1, pairing_code((fp.1, &[2; 32]), (fp.0, &[1; 32])), "order-independent");
    }

    #[test]
    fn a_changed_key_is_told_apart_from_a_new_device() {
        assert!(key_changed(Some((REAL, true)), IMPOSTOR));
        assert!(!key_changed(Some((REAL, true)), REAL));
        assert!(!key_changed(Some((REAL, false)), IMPOSTOR), "never accepted: still just new");
        assert!(!key_changed(None, IMPOSTOR));
    }

    const REAL: &str = "AA:REAL";
    const IMPOSTOR: &str = "BB:IMPOSTOR";

    /// Attack: an untrusted handshake claiming a paired peer's id must not
    /// replace its live connection, whatever the simultaneous-connect rule says.
    #[test]
    fn untrusted_cannot_kick_a_trusted_connection() {
        for tiebreak in [true, false] {
            assert_eq!(on_duplicate(REAL, true, IMPOSTOR, false, tiebreak), Duplicate::KeepExisting);
        }
    }

    /// Attack: while the user looks at a pending dialog for the real
    /// fingerprint, an impostor connects with the same id. Its connection must
    /// not take the pending one's place.
    #[test]
    fn untrusted_cannot_swap_in_behind_a_pending_dialog() {
        for tiebreak in [true, false] {
            assert_eq!(on_duplicate(REAL, false, IMPOSTOR, false, tiebreak), Duplicate::KeepExisting);
        }
    }

    /// …and the user's Accept, carrying the fingerprint they were shown, does
    /// not transfer to a different live connection.
    #[test]
    fn accept_does_not_transfer_to_a_different_connection() {
        assert!(!accept_matches_live(Some(IMPOSTOR), REAL));
        assert!(!accept_matches_live(None, REAL), "no live connection: nothing to accept");
        assert!(accept_matches_live(Some(REAL), REAL));
    }

    /// A different key for an already-pending machine is asked about again.
    #[test]
    fn a_new_key_for_a_pending_machine_is_a_new_prompt() {
        assert!(should_prompt(None, REAL, "111 111"));
        assert!(!should_prompt(Some((REAL, "111 111")), REAL, "111 111"), "same question: no duplicate dialog");
        assert!(should_prompt(Some((REAL, "111 111")), IMPOSTOR, "111 111"));
        assert!(should_prompt(Some((REAL, "111 111")), REAL, "222 222"), "reconnected: a new code");
    }

    #[test]
    fn same_identity_follows_the_simultaneous_connect_rule() {
        assert_eq!(on_duplicate(REAL, true, REAL, true, true), Duplicate::KeepNew);
        assert_eq!(on_duplicate(REAL, true, REAL, true, false), Duplicate::KeepExisting);
    }

    #[test]
    fn the_paired_peer_displaces_an_untrusted_squatter() {
        assert_eq!(on_duplicate(IMPOSTOR, false, REAL, true, false), Duplicate::KeepNew);
    }
}
