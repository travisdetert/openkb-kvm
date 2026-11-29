---
verdict: CHANGES-REQUIRED
date: 2026-11-28
reviewer: auth-security-reviewer
scope: openkb-kvm-daemon `pair` subcommand (terminal pairing client for headless daemons, ADR 0058)
blobs:
  - f634c788488a216478e2a0080cae0aca445e2d94  openkb-kvm:daemon/src/pair_cli.rs
  - 446c403740cbdee9e4c6b0f2be8492e83c55cb7b  openkb-kvm:daemon/src/main.rs
---

# `openkb-kvm-daemon pair`: auth review

## Verdict

Not yet. The command is built the right way round: it starts before the daemon
code that rewrites the token and kills the running daemon, it never accepts by
default, it never logs the token, and the daemon still checks that the key being
accepted is the one the live connection proved. One flaw has to be fixed first.
The other machine chooses its own name (`hostname`), and the command prints that
name to the terminal unfiltered. A name can carry terminal control codes, which
move the cursor and rewrite text already on screen. So an attacker who sits
between two machines while you pair them can make the terminal show the same
six-digit code the other screen shows. You compare, they match, you type `y`, and
the attacker's machine is trusted to drive this Mac's keyboard and mouse. The
pairing code (ADR 0041) exists to stop exactly that. In the window app this cannot
happen, because React shows the name as plain text. The fix is small: remove
control characters before printing. Better still, have the person type the code
from the other screen instead of answering y/n.

The gate does not cover this change today. `auth-surface.py` printed nothing,
because no path matches the gate's name patterns and the project has no
`.claude/auth-surface`. I list blobs for the two code files I reviewed anyway.

## What I reviewed

- **Repository:** openkb-kvm (no submodules touched). `git status`, `git diff HEAD`.
  `auth-surface.py /Users/travis/Sites/openkb-kvm` exited 0 with **no output**.
- **Read in full:** `daemon/src/pair_cli.rs` (new, 208 lines), `daemon/src/ipc/auth.rs`.
- **Read in the relevant parts:** `daemon/src/main.rs`: Args/subcommand (54–95), the
  startup order in `main` (450–520), `pairing_prompt` (156–192), the
  `AcceptPeer`/`RejectPeer` handlers (1220–1308), and `HandshakeComplete` (1315–1420).
  `daemon/src/ipc/mod.rs` (socket auth loop, 60–160). `daemon/src/security/pairing.rs`
  (`accept_matches_live`, `should_prompt`, `Exchange::code`, budget). `daemon/src/net/server.rs`
  260–320 and `net/client.rs` 320–360 (where the peer's `hostname`/`machine_id` come from).
  `daemon/src/config.rs` (`config_dir`, `Config::load`, `default_socket_path`).
  `scripts/install-headless.sh` (launchd `ProgramArguments`).
- **History:** `SECURITY.md`, ADR 0002, ADR 0025, ADR 0041, ADR 0058 (full, including
  this diff), `docs/security/pre-production-plan.md` (H1, item 1.8). There are no earlier
  auth signoffs in this repo.
- **Entry points traced:** (a) the peer's `Hello`/`HelloAck` → `HandshakeComplete` →
  `pairing_prompt` → `DaemonEvent::PeerAuthRequest` broadcast → `pair_cli::parse_request`
  → terminal output; (b) terminal answer → `accept_line` → IPC → `UiRequest::AcceptPeer`
  handler → `known_peers.trust_peer`; (c) token file → `IpcToken::parse` → `Authenticate`.
- **Ran:** `cargo test --bin openkb-kvm-daemon pair_cli` (4 passed). `gitleaks dir` on
  `pair_cli.rs` (no leaks). `semgrep --config auto` on `pair_cli.rs` (no output).
  A Python round trip showing that a JSON `hostname` holding `\u001b[1A…` decodes back to
  raw ESC bytes, which is what `serde_json` hands `pair_cli`.

## Findings

| # | Severity | Where | What an attacker does → what they get | Fix | How I know |
|---|---|---|---|---|---|
| 1 | **High** | `pair_cli.rs:136,139,141` print `req.hostname` / `req.machine_id` raw. They come from the peer's `Hello` unvalidated (`net/server.rs:267-283`, `net/client.rs:327-343`) and pass through `main.rs:181-183` untouched | **Plainly:** the other machine names itself, and the name can hold invisible terminal commands that rewrite what's on screen. **Path:** (1) during your pairing, the attacker sits in the middle on the LAN (spoofed mDNS, so your new machine H connects to the attacker A). (2) A completes the code exchange with H and learns the code D that H's window shows. (3) A connects to the headless Mac M with its own key and a `hostname` such as `framework\x1b[1A\r\x1b[2K    code here:  D\x1b[1B\r`. (4) `pair` prints the real code line, then prints the hostname again in the prompt (line 141). The escape codes move up one line, clear it and write `code here:  D`. (5) You see D on both screens and answer `y`. `pair` sends `AcceptPeer` for A's key, which *is* the live key, so `accept_matches_live` passes (`main.rs:1227`). M now trusts A, and A can type on M. The same trick can erase the red "DIFFERENT key" warning (lines 136–137). **Likelihood:** needs an active attacker on the LAN at the moment you pair a headless Mac. That is the threat ADR 0041 explicitly puts in scope, and this flaw takes it from a 10⁻⁶ chance to a certain win. | Before printing, strip or visibly escape every control character in each peer-supplied field: C0 (including ESC and CR), DEL, C1 U+0080–U+009F, and bidi/format characters (U+200B–U+200F, U+202A–U+202E, U+2066–U+2069). Check that `pairing_code` matches `^\d{3} \d{3}$` and that the fingerprint uses the expected character set, and refuse the request otherwise. Add a unit test with ESC in the hostname. **Stronger:** ask the person to *type* the code shown on the other machine and compare it with `req.code`. That also defeats screen forgery and rubber-stamping (see #5, #6). Defence in depth: sanitise `hostname`/`machine_id` once in the daemon at the handshake, which also protects logs. | **read** (code paths above); **ran** (JSON round trip keeps raw ESC); **inferred** (rendering: standard VT100/xterm CUU `ESC[1A` and EL `ESC[2K`, which Terminal.app and iTerm follow. I did not run it against a live terminal) |
| 2 | Medium (existed before this diff; an accepted decision is being reversed) | `scripts/install-headless.sh:106-111` launches the daemon without `--ipc-token-stdin`, so `main.rs:478-482` writes `<config dir>/ipc-token`. The ADR 0058 diff adds: "Anything that can read that 0600 file already runs as the owner." | **Plainly:** on a headless Mac, any program running under your account can read the control password from a file and pair a machine it controls. That machine can then type on this Mac through the daemon's Accessibility and Input Monitoring grants, which that program was never given. **Path:** read `~/Library/Application Support/openkb-kvm/ipc-token`, send `Authenticate`, then `ConnectPeer` to the attacker's host, then `AcceptPeer` with its fingerprint. The handler checks only the live fingerprint (`main.rs:1220-1262`). ADR 0025 names this exact attack as the hole it closed, and plan H1 rated a same-user bypass of ADR 0025 **High**. The new ADR sentence reverses that threat model in a Consequences bullet, not in a superseding ADR. `pair` itself does not widen the hole, because it only uses a file the headless daemon already writes (since 58c80d7). | Record the decision properly: write a new ADR that amends ADR 0025 for headless mode, and either accept the risk with its reasoning or narrow it. Narrowing options: a pairing-only token scoped to Accept/Reject; the daemon refusing `AcceptPeer` unless a question with a code is open (#3); or both. Correct the ADR 0058 sentence either way. | **read**; severity **inferred**. It needs code already running as the user, which is the boundary ADR 0025 drew |
| 3 | Low (the behaviour existed before; the claim is new) | ADR 0058 diff: "The daemon still enforces the code exchange". `pair_cli.rs:8-9` says the same. `main.rs:1220-1235` | **Plainly:** the daemon does not check that a code was ever shown before it accepts. Any authenticated client can send `AcceptPeer` for a connected peer whose exchange never produced a code, or for a peer nobody was asked about. `pair` doesn't do that (it requires a code, `pair_cli.rs:65`), but the claim that the daemon enforces it is not true. | In the `AcceptPeer` handler, require `pending_auth[machine_id] == (fingerprint, code)` with a code, and refuse otherwise. This also narrows #2. Or correct the two sentences. | **read** |
| 4 | Low | `pair_cli.rs:128-133` dedupes on `(machine_id, fingerprint)`. The daemon asks again whenever the *code* changes (`pairing.rs:51`, `main.rs:176-180`) | **Plainly:** if the other machine reconnects while you're pairing, its screen shows a new code but the terminal keeps the old one. It fails safe (you see a mismatch and reject), but it teaches people that mismatches happen on honest pairings, which wears down the one check that matters. | Key on `(machine_id, fingerprint, code)` and say "the code changed, compare again". | **read** |
| 5 | Low | `pair_cli.rs:97-107` reads stdin one line per prompt | **Plainly:** a `y` and Enter typed ahead (a double Enter, a paste) sits in the terminal buffer and answers the *next* request before the person has seen it. | Flush pending terminal input (`tcflush(TCIFLUSH)`) before each prompt, or ask for the typed code (#1). | **read**; **inferred** (tty line buffering) |
| 6 | Low / wording | `pair_cli.rs:11-12,111-113`, ADR 0058 "a piped 'yes' must not do it" | The `is_terminal()` check is a guard against accidents, not a security boundary. `script(1)` or `expect` supplies a pty, and any token holder can send `AcceptPeer` without `pair` at all. The check is fine to keep. The docs should not present it as a guarantee. | Reword it. The typed-code design (#1) makes the guard meaningful. | **read** |
| 7 | Info | `config.rs:81-84`, `pair_cli.rs:159` | `pair` with a mistyped `--config-dir` creates a fresh config (new `machine_id`) through `Config::load`. A stale token file (left by an earlier hand-started daemon while the app runs the live one) fails authentication silently and ends with "The daemon closed the connection." and exit 0. Neither is a security hole, but both mislead. | Don't create config in `pair`. Report a closed connection with no events as "authentication failed? is this a headless daemon?" and exit non-zero. | **read** |
| 8 | Process | repo root | The commit gate cannot see this repo's auth code: `auth-surface.py` lists nothing for `pair_cli.rs`, `ipc/auth.rs`, `security/pairing.rs`, `security/auth.rs` or the pairing handlers in `main.rs`. | Add `.claude/auth-surface` with globs for `daemon/src/pair_cli.rs`, `daemon/src/ipc/**`, `daemon/src/security/**` and `daemon/src/main.rs` (or move the pairing handlers out of `main.rs`), and `ui/src/main/**` for the token handoff. | **ran** (empty output); **read** |

What is right, and I checked it: the `pair` branch sits after `set_config_dir` (so it honours
`--config-dir`/`OPENKB_CONFIG_DIR`) and before the token rewrite (`main.rs:478-482`) and
`kill_previous_instance` (`main.rs:487`). The token is validated (`IpcToken::parse`), never
printed or logged, and sent only to the configured socket. The daemon checks the peer uid
(ADR 0025), so a socket squatter running as another user could not reuse it. IPC messages are
built with `serde_json`, so a peer's strings cannot inject fields. Only an exact `y`/`yes`
accepts; Enter or anything else leaves the request open. The `AcceptPeer` sent names the
fingerprint the daemon reported, and the daemon re-checks it against the live connection.

## Conditions

None. Verdict is CHANGES-REQUIRED. **Must change before commit:** finding #1 (sanitise
peer-supplied strings and validate the code, with a test; the typed-code prompt is recommended).
**Must be corrected in the same change:** the ADR 0058 sentences behind #2 and #3, either
reworded to what the code does or backed by a new ADR amending ADR 0025 for headless mode.
#4–#8 are recommended. If any is deferred, give it a backlog row.

## Accepted risks I checked

- **ADR 0025, only the app talks to the daemon.** No longer holds on headless Macs, and has
  not since the headless install (58c80d7). See #2. This diff states the reversal in a
  Consequences bullet without amending ADR 0025.
- **ADR 0041, interceptor gets 10⁻⁶ per attempt, 3 attempts per restart.** This holds for the
  window app. It does **not** hold for `pair` until #1 is fixed, because the attacker can
  forge the comparison on screen.
- **ADR 0041 open item / plan 1.8, no rate limit on pairing prompts.** Unchanged. `pair` asks
  each (machine, key) once, so a host cycling machine ids produces a prompt for each one.
  That is a nuisance, not a bypass, since nothing is accepted without `y`.
- **ADR 0002 TOFU.** Unchanged. Accept still binds to the TLS-proven fingerprint.

## Unknowns

- I did not render the escape payload in a live Terminal.app or iTerm session. The finding
  rests on standard VT100/xterm cursor and erase semantics. A one-line test (print a hostname
  with `\x1b[1A\r\x1b[2K` after a line) would confirm it.
- I did not check whether `tracing-subscriber`'s formatter escapes ANSI in the `info!` lines
  that log the peer hostname (`net/server.rs:279`, `main.rs:1373`). If it doesn't, someone
  tailing the log is exposed to the same trick. Sanitising at the handshake (#1 fix, defence
  in depth) would settle it either way.
- I did not verify what reads `~/Library/Application Support/openkb-kvm/` on macOS 10.15–12
  under TCC. As far as I know that directory is not TCC-protected, so #2 assumes any same-user
  process can read it.
- Windows: `pair` connects to the named pipe. ADR 0025 notes the pipe has no DACL yet. Not
  re-examined here; headless mode is macOS-only today.
