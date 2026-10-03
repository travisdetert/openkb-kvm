# Security Posture — OpenKB-KVM

> **v0.2.1 and earlier are not safe on an untrusted network — upgrade to 0.2.2.**
> Before 0.2.2 the TLS handshake did not verify that a peer holds the private
> key for its certificate, so any LAN host could impersonate a paired machine
> (Critical), and the packaged app loaded any page named in
> `VITE_DEV_SERVER_URL` (High). Both are fixed in 0.2.2, each with an attack
> test, along with world-readable key files, password-manager clipboard
> leaks, and keystroke logging. Open findings, threat model and fix order:
> [docs/security/pre-production-plan.md](docs/security/pre-production-plan.md).
>
> **Reporting a vulnerability:** contact the maintainer privately, not in a
> public issue. GitHub private vulnerability reporting is to be enabled when the
> repository is made public (plan 0.6) — until then there is no public channel.

OpenKB-KVM captures and injects keyboard/mouse input and moves it, the clipboard,
and files between machines over the LAN. That makes it a high-trust tool: a flaw
can let an unauthorized peer drive another machine's input. Security is a primary
concern, not an afterthought.

## Sensitive data / secrets
- **No long-lived account secrets.** Each daemon generates an Ed25519 TLS identity
  (via `rcgen`) stored under the OS config dir. Treat the private key as sensitive.
- Clipboard contents and transferred files are user data in flight — never log them.
- No API keys or cloud credentials; operation is fully local/LAN.
- **Password-manager clipboard content is never read or sent** (ADR 0040):
  content marked concealed/transient (`org.nspasteboard.ConcealedType`,
  `ExcludeClipboardContentFromMonitorProcessing`, `x-kde-passwordManagerHint`)
  stays local, and clearing the clipboard clears what peers got from us.
- **No keystrokes in logs by default:** key-bearing lines use the `openkb_keys`
  target, enabled only by an explicit `RUST_LOG=openkb_keys=debug`
  (`tests/no_keystroke_logs.rs`). Logs and the config directory are private
  to the user (0600/0700).

## External / untrusted inputs
- **Peer network traffic** — TLS-framed bincode wire protocol (input events,
  clipboard, CRDT arrangement, file chunks). All decoded data is untrusted; bound
  sizes, validate fields, and never inject input from an unaccepted peer.
- **mDNS discovery** — service records from the LAN are untrusted advertising data.
- **Injected input gating** — input is accepted only from the current, accepted
  controller (see `daemon/src/security/` TOFU and the input-guard logic).
- **Clipboard gating** — clipboard content flows only between *accepted* peers,
  in both directions: never sent to an unpaired peer (on connect, on copy, or on
  request) and never written from one. Until 2026-09-29 it was not gated — any
  peer completing the TLS handshake received every copy and could write this
  machine's clipboard (High; fixed in 9f25083, see docs/security.md).
- **IPC from the UI** — JSON `UiRequest` messages over the Unix socket / named pipe.
- **File transfer** — received files: validate paths (no traversal), bound sizes,
  verify the content hash before finalizing. **Enforced since 2026-10-01**
  (`transfer/receiver.rs`, 9390d66): before that the peer's filename was joined
  as given and offers were auto-accepted from any peer — Critical.
- **Deny by default** — every peer message except the heartbeat requires a
  paired (trusted) peer; see docs/security.md.

## Network / IPC / process / filesystem surfaces
- **Network:** P2P TLS listener + mDNS responder/browser on the LAN.
- **Auth:** Trust-On-First-Use — the peer's identity is the fingerprint of the
  certificate it presents during the mutually-authenticated TLS handshake (not a
  self-reported field), accepted by the user on first connect; input is never
  forwarded to/injected from an unaccepted peer. Known peers persisted. See
  [ADR 0002](docs/adr/0002-tls-tofu-peer-identity.md).
- **IPC:** Unix domain socket (macOS/Linux) / named pipe (Windows) between daemon and UI.
  Only the app may use it ([ADR 0025](docs/adr/0025-only-the-app-talks-to-the-daemon.md)):
  a per-launch 32-byte token handed to the daemon over its stdin, presented
  first on every connection (constant-time compare, 5 s deadline); socket 0600
  and peer-uid checked; request lines capped at 1 MiB; test-only requests absent
  from release builds. The window shows only the app's own page — the dev
  server only in an unpackaged run — and the daemon bridge refuses any other
  page (ADR 0039). The packaged Electron binary has the RunAsNode,
  NODE_OPTIONS and inspect fuses off, so it cannot be borrowed as a script
  runner; the built page has a content security policy (scripts only from the
  app, nothing fetched).
- **Process exec:** Electron main process spawns the daemon binary — spawn by fixed
  path, never via a shell with interpolated input.
- **Accepted platform exceptions:** the installed Linux app runs Chromium without
  its sandbox (`--no-sandbox`; the renderer loads only the bundled page — ADR
  0012). On macOS the daemon sets the undocumented window-server property
  `SetsCursorInBackground` so it can hide the cursor while driving another
  machine (looked up at runtime; no data exposure).
- **Filesystem:** config + known-peers + saved-screens under the OS config dir;
  received files under a user-chosen directory.

## Security-pass procedure
Run before the first push and whenever a change touches auth/secrets, network/IPC,
input injection, process exec, filesystem paths, or dependencies:
- `/security-review` skill on the pending diff/branch.
- `gitleaks dir --no-banner .` — secret scan.
- `osv-scanner scan source --recursive .` — dependency CVEs (Cargo + npm); also `npm audit` for the UI.
- `semgrep --config auto` scoped to the changed paths (the full tree is large).

Fix High/Critical before pushing; note Medium/Low in the PR/commit body and, when a
tradeoff is accepted, record it as an ADR under `docs/adr/`.
