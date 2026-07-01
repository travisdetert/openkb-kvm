# Security Posture — OpenKB-KVM

OpenKB-KVM captures and injects keyboard/mouse input and moves it, the clipboard,
and files between machines over the LAN. That makes it a high-trust tool: a flaw
can let an unauthorized peer drive another machine's input. Security is a primary
concern, not an afterthought.

## Sensitive data / secrets
- **No long-lived account secrets.** Each daemon generates an Ed25519 TLS identity
  (via `rcgen`) stored under the OS config dir. Treat the private key as sensitive.
- Clipboard contents and transferred files are user data in flight — never log them.
- No API keys or cloud credentials; operation is fully local/LAN.

## External / untrusted inputs
- **Peer network traffic** — TLS-framed bincode wire protocol (input events,
  clipboard, CRDT arrangement, file chunks). All decoded data is untrusted; bound
  sizes, validate fields, and never inject input from an unaccepted peer.
- **mDNS discovery** — service records from the LAN are untrusted advertising data.
- **Injected input gating** — input is accepted only from the current, accepted
  controller (see `daemon/src/security/` TOFU and the input-guard logic).
- **IPC from the UI** — JSON `UiRequest` messages over the Unix socket / named pipe.
- **File transfer** — received files: validate paths (no traversal), bound sizes,
  verify the content hash before finalizing.

## Network / IPC / process / filesystem surfaces
- **Network:** P2P TLS listener + mDNS responder/browser on the LAN.
- **Auth:** Trust-On-First-Use — the peer's identity is the fingerprint of the
  certificate it presents during the mutually-authenticated TLS handshake (not a
  self-reported field), accepted by the user on first connect; input is never
  forwarded to/injected from an unaccepted peer. Known peers persisted. See
  [ADR 0002](docs/adr/0002-tls-tofu-peer-identity.md).
- **IPC:** Unix domain socket (macOS/Linux) / named pipe (Windows) between daemon and UI.
- **Process exec:** Electron main process spawns the daemon binary — spawn by fixed
  path, never via a shell with interpolated input.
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
