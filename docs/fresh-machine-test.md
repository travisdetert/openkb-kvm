# Fresh-Machine Test

The single most important test for a "default-recommendation" KVM is **how long it takes a brand-new user to cross the cursor between two machines**. Everything else is downstream of that. This test gives us a reproducible script + a numeric goal + a list of failure points to instrument.

## Goal

A non-technical user, on a brand-new machine, with **zero prior context**, gets the cursor moving across two machines in **under 5 minutes** with **zero terminal commands**.

If we hit that consistently, we win the category.

## Pre-conditions

- Two machines on the same LAN (mix of macOS/Windows/Linux is best — pick whichever combination we're worst at).
- The "fresh" machine has never run OpenKB-KVM. Wipe the config directory and
  any prior install before each run. 🔴 **It is not `~/.config` on macOS** — see
  [Configuration](configuration.md); wiping the wrong path silently leaves the
  existing certificate and trust store in place, so you get no pairing prompt
  and the test is invalid. The safe alternative is to run against a scratch
  directory: `--config-dir "$(mktemp -d)"`.
- The "host" machine already has OpenKB-KVM running and ready to pair.
- A stopwatch on the operator's phone (don't trust subjective time).
- Operator does **not** read the prompts aloud, narrate, or coach. Only reads the script verbatim.

## Script

Hand the test subject a printed copy of this and a laptop:

> "You have two computers. The other one is running already. Get your cursor onto the other computer's screen. You can install whatever this app tells you to. Stop when the cursor moves between the two screens — or when you give up."

Start the stopwatch the moment they touch the trackpad.

## Checkpoints (record elapsed seconds for each)

| # | Checkpoint | What it measures |
|---|---|---|
| T0 | Subject begins | Wall-clock zero |
| T1 | App downloaded | Distribution friction (website, store, package manager) |
| T2 | App installed | Install friction (gatekeeper, notarization, signing) |
| T3 | App launched first time | First-launch friction (permission dialogs, daemon spawn) |
| T4 | Daemon `IpcReady` milestone fires | UI ↔ daemon connection time |
| T5 | mDNS discovery active | Network/firewall friction |
| T6 | Other machine appears in UI | Discovery latency on this LAN |
| T7 | Pairing prompt shown | Identity/TOFU UX moment |
| T8 | Pairing accepted on both ends | How much friction the trust step adds |
| T9 | Screen arrangement correct without manual drag | Default arrangement quality |
| T10 | First successful edge cross | The actual win |
| T11 | (Optional) cursor returns to local without help | Reclaim UX |

## Failure modes to watch for (and tag in the daemon log)

The instrumentation in `daemon/src/onboarding.rs` records milestones to `<config dir>/onboarding.jsonl`. Every failure category below has a corresponding `record_failure()` call so we can grep the log after the test.

**Install / launch**
- `install_blocked_gatekeeper` — macOS Gatekeeper blocked unsigned binary
- `install_blocked_smartscreen` — Windows SmartScreen blocked the .exe
- `daemon_spawn_failed` — daemon binary didn't start (panicked, missing dep, sandbox)
- `accessibility_permission_missing` — macOS user hasn't granted accessibility

**Network / discovery**
- `mdns_bind_failed` — port in use or no multicast permission
- `tcp_listen_failed` — TLS port unavailable (29800 in use)
- `firewall_block_suspected` — peer discovered but TCP connect refused/timed-out
- `port_in_use` — listen port collision with another process

**Pairing / TLS**
- `tls_handshake_failed` — cert mismatch, version skew, broken TLS config
- `fingerprint_rejected` — user clicked "no" on TOFU prompt
- `peer_version_skew` — repeated handshake failures from same IP (>3) → likely incompatible build

**Cursor crossing**
- `arrangement_wrong_orientation` — peer auto-positioned but cursor never reaches it (likely a screen-edge config bug)
- `edge_hit_no_target` — edge poll detects edge but no target peer found
- `focus_grab_failed` — platform.grab() failed, cursor visible at edge

If any failure category fires during the test, that's the #1 priority before anything else lands.

## Rerun cadence

- Before any release tagged for public download.
- After any change to `discovery/`, `net/`, `security/`, or platform input/permission code.
- Once a quarter on a freshly-imaged machine even if nothing changed (catches OS-update regressions in permission UX).

## Reading the log after a run

```bash
# Show every milestone in order with elapsed seconds.
cat <config dir>/onboarding.jsonl | jq -c '{elapsed_ms, kind, details}'

# Show only failures.
cat <config dir>/onboarding.jsonl | jq -c 'select(.kind | endswith("_failed") or endswith("_blocked") or endswith("_missing"))'

# Time between IpcReady and FirstEdgeHit.
cat <config dir>/onboarding.jsonl | \
  jq -s 'map({(.kind): .elapsed_ms}) | add | .FirstEdgeHit - .IpcReady'
```

## When to declare "ready to recommend"

Three runs in a row, fresh machine each time, three different OS pairs (mac↔mac, mac↔win, mac↔linux), every one under 5 minutes T0→T10 with zero failure-category log entries. That's the bar.
