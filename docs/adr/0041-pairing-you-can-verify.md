# 41. Pairing you can verify, bound to the live connection

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**. Builds on ADR 0002 and ADR 0038.

## Context

The pre-production review (docs/security/pre-production-plan.md) found three
pairing problems that remained once peers had to prove their keys (ADR 0038).

- **H2, accept was not bound to a connection.** `AcceptPeer` trusted whatever
  fingerprint the UI sent back. A second handshake claiming a machine's id
  could replace the live connection, trusted or not, by the simultaneous-
  connect tie-break, and no new prompt appeared. So an impostor could slip in
  behind a pending dialog, or knock a paired peer off.
- **H3, nothing a person could realistically check.** The dialog showed a
  95-character fingerprint and a hostname the peer chose. A changed key looked
  exactly like a new device. Rubber-stamp trust on first use cannot catch an
  interceptor at first pairing.
- **M7, no way to forget a device.**

Capturing the pairing screenshots surfaced a fourth problem. A pairing
question is broadcast once, when the peer connects. A window that was not open
yet (the tray app starts hidden) never saw it, and the peer sat connected with
nobody asked.

## Decision

All of these live in `security::pairing` (pure, unit-tested) and the
coordinator.

- **Pairing code, by commit-then-reveal** (`security::pairing::Exchange`; as
  in Bluetooth numeric comparison and ZRTP). On every new connection to a
  machine we don't trust, each side:
  1. picks a 32-byte random nonce and sends only its hash (`PairCommit`);
  2. reveals the nonce (`PairReveal`) only after receiving the peer's
     commitment;
  3. refuses a reveal that doesn't open the commitment.

  The code is six digits from SHA-256 over both (fingerprint, nonce) pairs,
  sorted by fingerprint, so both machines compute the same value. Both
  screens already show a dialog, since each side accepts the other
  separately; now both show the same code. An interceptor must commit to its
  nonce before it learns the honest side's, so it matches with probability
  10⁻⁶, once per pairing. The question is asked only once the code exists.
  There is no fingerprint-only fallback, because that would be a downgrade.
  The dialog leads with the code; the full fingerprint sits behind a
  disclosure.

- **A budget on abandoned runs** (`security::pairing::Budget`). An
  interceptor learns each run's code from our reveal before it sends its own,
  so it could abandon every run whose code doesn't match and retry, silently,
  until one did. So:
  - every reveal counts as an open attempt the moment it is sent;
  - an attempt closes cleanly only when it produces a code;
  - a bad reveal, or a run cut off by a dropped or replaced connection, is a
    failure, and a bad reveal also drops the connection;
  - at `MAX_UNFINISHED_RUNS` (3) open plus failed, this machine stops
    revealing for any pairing until it restarts, and tells the user someone
    may be trying to impersonate a device.

  `tests/attack_pairing_retry.rs` runs that interceptor against the real
  daemon binary: 3 reveals in total, where the unbudgeted version gave one per
  attempt (shown by disabling the budget: 8 of 8).

  *Correction, before release:* the first version derived the code from the
  two fingerprints alone. The security review of the change caught that
  fingerprints are public: any host reads one by connecting. So an
  interceptor could mint certificates offline until the two screens' codes
  matched, in about 10³ tries, seconds of work. That version was never
  committed.
- **Key changed.** A machine trusted before that presents a different key
  gets a red "identity changed" dialog, distinct from a new device.
- **Accept binds to the live connection.** An Accept counts only for the
  fingerprint the live connection proved. Otherwise it is refused and the
  question is asked again with the live key.
- **Duplicates.** The tie-break applies only between two connections of the
  same identity. A different key never displaces a trusted connection, and
  never takes over a pending one.
- **A new key for a pending machine is a new question.**
- **Unanswered questions are re-sent** whenever the window asks for state
  (`GetStatus`).
- **Forget device** (`ForgetPeer`; the device panel's Trust section, with a
  confirm step) removes trust and drops the connection at once.
- `ConnectPeer` skips an address already connected, instead of opening a
  duplicate connection on every click.

## Consequences

- An interceptor gets 3 attempts per restart of the victim's app, each
  matching with probability 10⁻⁶, and only while the user is pairing and
  comparing codes.
- Residual, noted by review, below the bar but worth closing: peer events
  are keyed by machine id, not by connection. A replaced connection's
  already-queued messages, or its late Disconnected, are attributed to its
  successor. Tagging events with a connection id is plan item 1.9.

- New pairings need both machines on this version. A 0.2.x peer cannot decode
  `PairCommit`, and there is deliberately no weaker path. Machines already
  paired are unaffected, because no exchange runs between them. A versioned
  protocol is plan item 2.1.

- First pairing can be checked by a person in seconds. Interception shows up
  as a mismatch, provided the user actually compares, which the dialog's
  wording asks them to do.
- Verified end to end with two local daemons: request with code, accept,
  trusted, forget, gone. The screenshots come from a real pairing
  (`npm run screenshots:pairing`).
- Open: a rate limit on pairing prompts from hosts that cycle machine ids
  (plan 1.8).
