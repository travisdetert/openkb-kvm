# Security

OpenKB-KVM uses TLS 1.3 (only — 1.2 is not compiled in) with self-signed
Ed25519 certificates, mutual authentication, and a Trust-On-First-Use (TOFU)
model. All peer-to-peer traffic is encrypted. Open findings and their order:
[security/pre-production-plan.md](security/pre-production-plan.md).

## TLS Certificates

Source: `daemon/src/security/cert.rs`

Each daemon generates a self-signed Ed25519 certificate on first run and reuses it across restarts.

### Certificate Details

| Field | Value |
|-------|-------|
| Algorithm | Ed25519 (`rcgen::PKCS_ED25519`) |
| Common Name | `OpenKB-KVM` |
| Subject Alt Name | `openkb-kvm.local` |
| Storage | `<config dir>/cert.pem` and `key.pem` |

### Fingerprint

The certificate fingerprint is a SHA-256 hash of the certificate's DER bytes
(identical to `openssl x509 -fingerprint -sha256`), formatted with
colon-separated hex bytes:

```
AA:BB:CC:DD:EE:FF:00:11:22:33:...
```

This fingerprint is:
- Taken from the certificate the peer **presented and proved it holds the key
  for** in the TLS handshake — never from a self-reported field (the copy in
  `Hello`/`HelloAck` is ignored for trust)
- Displayed to the user during TOFU verification
- Stored in `known_peers.toml` after trust is established

### Certificate Lifecycle

```mermaid
flowchart TD
    A[Daemon starts] --> B{cert.pem exists?}
    B -->|Yes| C[Load cert + key from disk]
    B -->|No| D[Generate Ed25519 keypair]
    D --> E[Create self-signed cert]
    E --> F[Write cert.pem + key.pem]
    F --> C
    C --> G[Compute SHA-256 fingerprint]
    G --> H[Configure TLS server + client]
```

### CertManager API

```rust
struct CertManager {
    cert_path: PathBuf,
    key_path: PathBuf,
}

impl CertManager {
    fn new() -> Result<Self>
    fn ensure_cert(&self) -> Result<(String, String, String)>
    //                               cert_pem, key_pem, fingerprint
}
```

## Trust-On-First-Use (TOFU)

Source: `daemon/src/security/auth.rs`

The first time two peers connect, the user is prompted to verify the remote peer's certificate fingerprint. Once accepted, the fingerprint is stored and automatically trusted on subsequent connections.

### TOFU Flow

An unpaired peer's connection comes up — heartbeats and screen layout flow, so
it can appear in the UI and be accepted — but **nothing that touches this
machine's input or data** crosses it until the user accepts its fingerprint:

**Deny by default.** The coordinator drops every message from an unpaired
peer except the heartbeat (`Ping`/`Pong`), before looking at what it is, so a
new message type is gated without anyone having to remember to.

| Gated on trust | Why |
|---|---|
| Injecting its input, forwarding ours to it, focus handoffs and reclaims | control of the machine |
| **Clipboard, both directions** — sending ours (on connect, on every copy, or on request), and accepting its content, offers or requests | the clipboard holds passwords, and content written onto it gets pasted, e.g. into a terminal |
| **File transfer** — offers, chunks, completion | files land on disk; see the receiver's defences in clipboard-and-transfer.md |
| Restart, debug panel, locate flash, screen layout | denial of service and layout tampering |

Until 2026-10-01 only input, focus and (from 2026-09-29) the clipboard were
gated: an unpaired peer that completed the TLS handshake could restart this
daemon, rewrite the arrangement, and — **Critical** — send a file whose name
(`../../.zshrc`, or an absolute path) was written anywhere in the user's
account, accepted automatically (fixed in 9390d66).

Accepting a peer sends it the current clipboard then. Rejecting drops the
connection and forgets the fingerprint. Until 2026-09-29 the clipboard was
**not** gated: every connected peer, paired or not, was sent each copy and
could write this machine's clipboard. The gate was added with ADR 0016, whose
`ClipboardRequest` would otherwise have let an unpaired peer pull it on demand.

```mermaid
sequenceDiagram
    participant A as Daemon A
    participant B as Daemon B
    participant UI as UI (Machine A)

    A->>B: Hello { cert_fingerprint: "AA:BB:..." }
    B->>A: HelloAck { cert_fingerprint: "CC:DD:..." }

    A->>A: Check known_peers.toml for B's machine_id

    alt First connection (unknown peer)
        A->>B: PairCommit H(nA) · B->>A: PairCommit H(nB)
        A->>B: PairReveal nA (only after H(nB)) · B->>A: PairReveal nB
        A->>UI: PeerAuthRequest { fingerprint, pairing_code(fpA,nA,fpB,nB) }
        Note over UI: Shows a 6-digit code from BOTH keys.<br/>B's screen shows the same code — or a<br/>different one if someone is in between.
        alt Codes match — user pairs
            UI->>A: AcceptPeer { machine_id, fingerprint }
            A->>A: fingerprint == the LIVE connection's? (else refuse, re-ask)
            A->>A: Store in known_peers.toml (trusted: true)
        else User rejects
            UI->>A: RejectPeer { machine_id }
            A->>A: Drop connection
        end

    else Known peer, fingerprint matches
        A->>A: Auto-trust, proceed with connection

    else Known peer, fingerprint changed
        A->>UI: PeerAuthRequest { key_changed: true, pairing_code }
        Note over UI: Red "identity changed" dialog
    end
```

**Pairing rules (ADR 0041, `security::pairing`):**
- **Pairing code, by commit-then-reveal.** Each side commits to a random
  nonce (`PairCommit`, a hash) and reveals it (`PairReveal`) only after
  receiving the other side's commitment. The six digits come from both
  fingerprints *and* both nonces. An interceptor must fix its nonce before it
  sees the honest one, so it cannot search for a match. (Fingerprints alone
  are public, so a code made only from them could be ground offline.)
- **Abandoned runs are budgeted.** An interceptor sees each code before
  revealing, so it could abandon mismatches and retry. After 3 runs that
  revealed our nonce without reaching a code, pairing pauses until restart,
  and the user is told.
- **Bound to the live connection.** An Accept counts only if its fingerprint
  is the one the live connection proved. A second connection claiming a
  paired machine's id with a different key never replaces the trusted
  connection, and never takes over a pending one.
- **A new key is a new question.** A different key for a machine that is
  already pending is asked about again.
- **Pending questions are re-asked to a window that opens later** (on
  `GetStatus`). The tray app starts hidden, and a missed question used to
  leave the peer connected with nobody asked.
- **Forget device** (`ForgetPeer`, the device panel) removes trust and drops
  the connection at once. If the device connects again, you are asked again.

### Known Peers Storage

Trusted peers are stored in TOML format at `<config dir>/known_peers.toml`:

```toml
[peers.abc-123-def]
machine_id = "abc-123-def"
hostname = "work-laptop"
fingerprint = "AA:BB:CC:DD:..."
trusted = true
```

### KnownPeers API

```rust
struct KnownPeers {
    peers: HashMap<String, KnownPeer>,
}

struct KnownPeer {
    machine_id: String,
    hostname: String,
    fingerprint: String,
    trusted: bool,
}

impl KnownPeers {
    fn load() -> Result<Self>                              // Load from known_peers.toml
    fn save(&self) -> Result<()>                           // Persist to known_peers.toml
    fn is_known(&self, machine_id: &str) -> bool
    fn is_trusted(&self, machine_id: &str, fingerprint: &str) -> bool
    fn trust_peer(&mut self, peer: KnownPeer) -> Result<()>
    fn remove_peer(&mut self, machine_id: &str) -> Result<()>
}
```

### Trust Verification

`is_trusted(machine_id, fingerprint)` returns `true` only if:
1. The machine_id exists in the known peers map
2. The stored fingerprint matches the provided fingerprint
3. The `trusted` flag is `true`

If the fingerprint has changed (e.g., the peer regenerated its certificate), `is_trusted` returns `false` and the user must re-verify.

## TLS Configuration

Both sides pin **TLS 1.3**, and both present a certificate (mutual TLS).

### Proof of possession (ADR 0038)

There is no CA, so neither side checks *who signed* a certificate (TOFU). Both
**do** check the handshake signature (CertificateVerify) against the presented
certificate — `security::cert::verify_possession`. That is what makes the
fingerprint an identity: a certificate is public (every daemon hands its own to
anyone who connects), and until 2026-10-03 this check was stubbed out on both
sides, so any LAN host could replay a paired peer's certificate and be treated
as that peer. `tests/attack_cert_replay.rs` plays that attacker in both
directions and must be refused.

### Server Side

- `tokio_rustls::TlsAcceptor` with the local cert and key; requires a client certificate (`AcceptAnyClientCert`: any issuer, proven possession)
- Key parsing: tries PKCS8 first, falls back to any recognized private key format

### Client Side

- `tokio_rustls::TlsConnector` with `AcceptAnyCertVerifier` (any issuer, proven possession); presents our own certificate
- Server name: `openkb-kvm.local`
- After the handshake, the fingerprint of the certificate the server presented is checked against `known_peers.toml`

## Control Socket (ADR 0025)

The UI ↔ daemon socket is the daemon's control surface: through it, a client
can pair a machine (`ConnectPeer` + `AcceptPeer`), which then drives this
machine's input and receives its clipboard. So only the app may use it:

| Defense | Where |
|---|---|
| Per-launch 32-byte token, app → daemon over **stdin** (never argv, env or a file) | `ui/src/main/daemon-lifecycle.ts`, `daemon/src/ipc/auth.rs` |
| First line must be `Authenticate { token }` within 5 s; constant-time compare; no events before it | `daemon/src/ipc/mod.rs` |
| Socket mode 0600; clients whose peer uid differs are dropped | `daemon/src/ipc/transport.rs` |
| Request lines over 1 MiB close the client | `daemon/src/ipc/mod.rs` |
| `SimulatePeer*` only in debug builds | `daemon/src/ipc/protocol.rs` |
| Electron fuses RunAsNode / NODE_OPTIONS / inspect **off**, flipped before signing | `ui/build/after-pack.cjs` |
| Built page CSP: `default-src 'none'`, scripts from the app + the theme script by hash | `ui/vite.config.ts` |

A daemon re-executing itself (`BroadcastRestart`) passes the token to its
successor over the same kind of pipe. A daemon started by hand (development)
makes its own token and writes it to `<config dir>/ipc-token` (0600) for tools
such as `scripts/simulate-peer.js`. The installed app never creates that file.

Out of scope: a same-user attacker who can rewrite the installed app bundle
(an admin write). Windows: the token applies to the named pipe, but no
current-user-only DACL is set yet.

## File Paths

Everything in the config directory is private to the user: the directory is
0700 and every file 0600, written via `config::write_private` (create 0600,
then rename) and repaired at startup by `config::secure_dir`. Until 2026-10-03
`key.pem` was world-readable, so another local account could copy this
machine's identity.

| File | Purpose |
|------|---------|
| `<config dir>/cert.pem` | Ed25519 TLS certificate |
| `<config dir>/key.pem` | Ed25519 private key |
| `<config dir>/known_peers.toml` | Trusted peer fingerprints |
| `<config dir>/ipc-token` | IPC token of a daemon started by hand (0600; never written by the installed app) |
