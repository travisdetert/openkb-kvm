---
verdict: APPROVED-WITH-CONDITIONS
date: 2026-11-28
reviewer: auth-security-reviewer
scope: openkb-kvm-daemon `pair` (typed-code pairing in a terminal) and the daemon's AcceptPeer open-question check; re-review of 2026-11-28-pair-subcommand.md
blobs:
  - ac1ad78ad6ff52c49a412e5f212a31b2fd47685a  openkb-kvm:.claude/auth-surface
  - eaa781461774404705471e3a41be2623a26af645  openkb-kvm:daemon/src/main.rs
  - 0368690e50e9a8fd61851c1cb55e80c2bd7c3e5a  openkb-kvm:daemon/src/pair_cli.rs
  - 3380edbd4770f1d120d86426e5cbb7af60009a24  openkb-kvm:daemon/src/security/pairing.rs
---

# `openkb-kvm-daemon pair`, revised: auth review

## Verdict

It can ship. The attack that blocked the first version no longer works. The
terminal used to show the code and ask y/n. Now it never shows the code: the
person types the code from the *other* machine's screen, and only an exact match
with the code this daemon worked out sends an accept. Whatever an attacker paints
on the terminal can't change what the person reads off the other screen. Names
are also stripped of control characters now, so the painting itself is gone. The
daemon has also tightened. It now refuses an accept unless it has actually asked
about that exact key, so no client (this one, the app, or anything else holding
the token) can trust a machine nobody was asked about. One risk remains, and the
project now records it honestly as accepted rather than closed. On a headless
Mac, any program running under your account can read the control token from a
file and pair a machine it controls when the daemon asks. That is the condition
below, and PROJECT.md tracks it.

## What I reviewed

- **Delta since my first record** (`2026-11-28-pair-subcommand.md`, CHANGES-REQUIRED):
  `git status`, `git diff HEAD`, and the untracked files `daemon/src/pair_cli.rs` and
  `.claude/auth-surface`. `auth-surface.py` now lists four files, which are the blobs above.
- **Read in full:** `daemon/src/pair_cli.rs` (295 lines) and `.claude/auth-surface`.
- **Read the changed and related parts:** `main.rs` (the `pair` branch at 466–475, still
  before the token write and `kill_previous_instance`; `AcceptPeer` at 1220–1290;
  `GetStatus` re-asking at 1016–1033; disconnect cleanup at 1518–1530; code-ready prompt
  at 1630–1645; every `pending_auth` site). `security/pairing.rs`
  (`accept_answers_open_question` and its test, `Budget::try_reveal/finished/abandoned`).
  `ipc/protocol.rs` (the `type`/`payload` tagging that `pair` relies on to recognise
  `Status`). The diffs to ADR 0058, PROJECT.md, docs/scripts.md and install-headless.sh.
- **Ran:** `cargo test --bin openkb-kvm-daemon -- pair`: 22 passed, 0 failed (the pair_cli
  and security::pairing tests, including the new escape-payload and open-question tests).
  I did not rerun the full suite or the cross-compiles. I am relying on the caller's
  report of 903 passed and clean Linux/Windows builds.

## How each earlier finding was resolved (checked in the code)

| # | Was | Now | How I know |
|---|---|---|---|
| 1 | High: a peer's name could paint a fake code | **Fixed.** The code is never printed. `judge()` (`pair_cli.rs:70-83`) returns `Match` only when six typed digits equal the daemon's code, and `y`/`yes` now count as `Unclear`. A man in the middle's code with this Mac is a fresh random value, so the digits the person reads off the other screen match it with probability 10⁻⁶, as ADR 0041 intends. Names and machine ids pass through `printable()` (`:38-46`), which removes Unicode `Cc` (C0, DEL, C1) and bidi/format characters and caps the length at 64. `parse_request` requires `ddd ddd` (`:49-52`, `:110`). The fingerprint and code are never printed. Tests at `:239-261`, `:272-278`. | **read**, **ran** |
| 2 | Medium: the token file reopens ADR 0025 on headless Macs | **Accepted, tracked.** The ADR 0058 Consequences bullet now states it as an accepted risk and describes the attack correctly. The PROJECT.md Backlog row "Headless control-socket token" carries the follow-up (a pairing-only token, or a daemon-side typed-code check, and an ADR amending 0025). The open-question check (#3) narrows it: a token holder must now wait for the daemon to ask about its machine. It cannot accept one out of nowhere. | **read** |
| 3 | Low: the daemon did not require an open question | **Fixed.** `main.rs:1223-1232` refuses `AcceptPeer` unless `pending_auth[machine_id]` holds that fingerprint. `pending_auth` is filled only by `pairing_prompt` once a code exists (`main.rs:175-180`), and is cleared on disconnect (`:1526`), accept (`:1272`), reject/forget (`:1295`) and when the peer becomes trusted (`:1412`). So a stale entry can't outlive its connection. The live-key check still follows. The app's dialog flow is unaffected, because it only accepts after a `PeerAuthRequest`, which sets the entry. | **read** |
| 4 | Low: stale code after a reconnect | **Fixed.** Requests are deduped on (machine, key, code) (`pair_cli.rs:176,187`). | **read** |
| 5 | Low: typed-ahead `y` | **Fixed by design.** A buffered line now has to equal the real code to accept. A buffered wrong code rejects, which fails safe. | **read** |
| 6 | Wording | **Fixed.** The module docs (`:23-24`) and ADR 0058 say the terminal check guards against accidents. | **read** |
| 7 | Info | **Fixed:** with a stale token the connection closes before any `Status`, and `pair` then exits with an error (`:173-185`, `:225-227`). The `--config-dir` item has been moved to the backlog row. | **read** (I did not repeat the caller's live run) |
| 8 | Process | **Fixed.** `.claude/auth-surface` covers `pair_cli.rs`, `main.rs`, `ipc/*`, `security/*`, `ui/src/main/*`. `auth-surface.py` now lists this change. | **ran** |

## Findings

| # | Severity | Where | What an attacker does → what they get | Fix | How I know |
|---|---|---|---|---|---|
| A | Medium (accepted, tracked) | ADR 0058, the headless `ipc-token` | Finding #2 above. A program running as the owner on a headless Mac can read the token, connect the daemon to a machine it controls, and accept that machine when the daemon asks. That machine then controls this Mac's keyboard and mouse without holding an Accessibility grant of its own. It needs malicious code already running under the user's account. | PROJECT.md backlog row: a pairing-only token or a daemon-side typed-code check, plus an ADR amending 0025. | **read** |
| B | Low | `pair_cli.rs:38-46` | `printable()` still lets through characters that don't move the cursor but can mislead a reader: U+2028/U+2029, soft hyphen U+00AD, tag characters U+E0000–E007F, and look-alike letters. A peer could pose as "framework" with a look-alike name. Now that the person types the code from the other screen, this can't produce an accept. It can only confuse which machine is asking, and the window app has the same issue. | Optional: also drop `Zl`/`Zp`/`Cf` and tag characters. Or show the machine's address next to its name. | **read**; **inferred** (impact) |
| C | Low (existed before; shared with the app's dialog) | `main.rs:1286-1295` (RejectPeer → `known_peers.remove_peer`) | While a paired machine is offline, a stranger can connect claiming that machine's id with a different key. The daemon asks, flagged as "DIFFERENT key". A reject (or, in `pair`, a mistyped code) deletes the *real* machine's stored trust, which then has to pair again. That's a nuisance that depends on a person answering, not a path to control. | Make reject of a key-changed question forget only that key and keep the stored trusted record. Worth a backlog line. | **read** |
| D | Info | `.claude/` | `.claude/settings.local.json` is untracked beside `.claude/auth-surface`. The caller says it won't be committed. Stage `.claude/auth-surface` alone. | — | **ran** (`git status`) |

## Conditions

1. **Headless control-socket token (finding A).** Tracked by the PROJECT.md Backlog row
   "Headless control-socket token — open (auth review, 2026-11-28)", which is in this change.
   The row and the ADR 0058 bullet must be committed together with the code.
   Close it with a pairing-only token or a daemon-side code check, plus an ADR that amends
   ADR 0025 for headless mode.
2. Finding C is optional. If it's deferred, add a backlog line so it isn't lost.

## Accepted risks I checked

- **ADR 0025:** still does not hold on headless Macs. This is now stated as an accepted
  risk in ADR 0058, narrowed by the open-question check and tracked (condition 1).
- **ADR 0041 (10⁻⁶ per attempt, 3 unfinished runs per restart):** holds again for `pair`.
  A wrong typed code produces a reject after the code existed (`Budget::finished` already
  closed the run), so typos don't use up the budget (`pairing.rs:150-177`, `main.rs:1634`).
- **Plan 1.8 (no rate limit on pairing prompts):** unchanged. `pair` asks once per
  question, and nothing is accepted without the matching code.
- **ADR 0002 TOFU:** unchanged.

## Unknowns

- I did not run `pair` against a live daemon or render it in a terminal. The behaviour
  above comes from the code and the unit tests. The caller reports a live good-token and
  bad-token run.
- I did not rerun the full test suite or the cross-compiles (the caller reports 903 passed
  and clean Linux/Windows builds).
- Whether `tracing`'s formatter escapes control characters in the hostname log lines
  (`net/server.rs:279`, `main.rs:1373`) is still unverified. That affects anyone tailing
  the log, not pairing. Sanitising names once at the handshake would settle it.
