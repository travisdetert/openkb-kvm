# Networking

Peers communicate over TLS 1.3 connections using a binary wire protocol. Each daemon acts as both a TLS server (accepting inbound connections) and a TLS client (initiating outbound connections).

## Protocol Stack

```
+---------------------+----------------------------+
|  4-byte BE length   |   bincode(WireMessage)     |
+---------------------+----------------------------+
          |                        |
          +--- TLS 1.3 (Ed25519 self-signed) ------+
          |                                         |
          +--- TCP (port 29800, nodelay) -----------+
```

- **Framing**: 4-byte big-endian length prefix followed by a bincode-serialized `WireMessage`
- **Max frame size**: 10 MB — oversized frames are rejected at the codec level with an `InvalidData` error
- **Serialization**: bincode (compact binary, no schema overhead)
- **TLS**: Ed25519 self-signed certificates, authentication via [TOFU](security.md)

Source: `daemon/src/net/codec.rs`

## Wire Messages

All peer-to-peer communication uses the `WireMessage` enum, serialized with bincode.

Source: `daemon/src/net/protocol.rs`

```rust
enum WireMessage {
    // Handshake
    // `os` drives cross-platform shortcut translation (ADR 0005).
    Hello { machine_id, hostname, screen_width, screen_height, cert_fingerprint, os },
    HelloAck { machine_id, hostname, screen_width, screen_height, cert_fingerprint, os },

    // Input forwarding
    Input(InputEvent),

    // Focus control
    FocusEnter { x, y },   // no clipboard payload — see clipboard-and-transfer.md
    FocusLeave,
    FocusReclaim,
    LocateCursor,          // shake-to-locate: flash the cursor owner's screen

    // Clipboard (bulk lane)
    ClipboardUpdate { content },                   // small payloads, inline
    ClipboardBegin { id, kind, total_bytes },     // start of a chunked payload
    ClipboardChunk { id, seq, data, last },       // 64 KB chunks

    // Heartbeat
    Ping(u64),       // sender's timestamp (ms)
    Pong(u64),       // echoes sender's timestamp

    // File transfer
    FileOffer { transfer_id, filename, size, sha256 },
    FileAccept { transfer_id },
    FileReject { transfer_id },
    FileChunk { transfer_id, offset, data: Vec<u8> },
    FileComplete { transfer_id },


    // Clipboard
    ClipboardUpdate { content },

    // Screen layout
    ScreenLayoutUpdate { screens: Vec<ScreenInfo> },   // ignored since ADR 0028
    Layout(Layout),                                    // the whole layout document, verbatim

    // Lifecycle
    RestartRequest,
    ShowDebugPanel,
}
```

### ScreenInfo

Carried inside the old `ScreenLayoutUpdate`, which is now ignored — the layout travels as one `Layout` document ([ADR 0028](adr/0028-the-layout-is-one-document.md)):

```rust
struct ScreenInfo {
    machine_id: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    edit_epoch: u64,
    writer_id: String,
    timestamp: u64,
}
```

## Connection Architecture

Each connected peer is represented by a `PeerConnectionHandle` that owns two async tasks:

```
+----------------------------------+
|     PeerConnectionHandle         |
|                                  |
|  machine_id: String              |
|  hostname: String                |
|  last_heartbeat: Instant         |
|                                  |
|  write_tx --> Writer Task --> TLS stream (out)
|                                  |
|  Reader Task <-- TLS stream (in) |
|      |                           |
|      +--> peer_event_tx --> Coordinator
+----------------------------------+
```

- The TLS stream is split into a read half and a write half using `tokio_util::codec::Framed`
- The **reader task** decodes incoming frames and sends `PeerEvent::Message` to the coordinator
- The **writer task** receives `WireMessage` values from `write_tx` and encodes them to the stream
- Both tasks abort automatically when the handle is dropped

Source: `daemon/src/net/connection.rs`

## Connection Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Discovered: mDNS resolved
    Discovered --> Connecting: auto-connect
    Connecting --> Connected: Handshake complete
    Connecting --> Discovered: every address failed (ConnectFailed)
    Discovered --> Connecting: retry sweep (every 10s)

    state Connected {
        [*] --> Alive
        Alive --> Alive: Pong received (reset timer)
        Alive --> Stale: no Pong for 6s
    }

    Connected --> Disconnected: error / stale timeout
    Disconnected --> Connecting: reconnect after 3s (if still discovered)
    Disconnected --> [*]: mDNS lost
    Discovered --> [*]: mDNS lost
```

### Outbound Connection (Client)

1. TCP connect to each of the peer's ranked addresses in turn, **3 s** per address,
   first to answer wins (with `nodelay`). A dead address costs 3 s, not the OS's
   ~2-minute SYN timeout.
2. TLS handshake using `tokio_rustls::TlsConnector` with `AcceptAnyCertVerifier` (TOFU at app layer)
3. Send `Hello` message (includes local machine info and fingerprint)
4. Wait for `HelloAck` response
5. Emit `PeerEvent::HandshakeComplete` with `is_initiator: true`

Steps 2–4 must finish within **10 s**. Every dial path (auto-connect, reconnect,
retry sweep, manual `ConnectPeer`) goes through `Dialer::dial`, which emits
`ConnectFailed` on failure.

Failures are logged once per **streak**, not once per attempt (`DialFailures`):
the first failure for a peer is a full `WARN Connect to … failed:`; repeats of
the same error are `debug`; a different error logs `now failing differently`;
every 10 minutes a still-failing peer logs `still failing: N attempts over M
min`; and the first success after failures logs `Connected to … after N failed
attempts`. Before this one refusing peer, re-dialled every 10 s, wrote ~43,000
lines a day and rotated the 5 MB log in about four hours. The per-address
`Connecting to peer at …` and the sweep's `Retrying connection …` lines are
`debug`.

Source: `daemon/src/net/client.rs`

### Inbound Connection (Server)

1. Listen on `0.0.0.0:{port}` (TCP)
2. Accept connection, spawn per-connection task
3. TLS accept via `tokio_rustls::TlsAcceptor`
4. Wait for `Hello` from peer
5. Send `HelloAck`
6. Emit `PeerEvent::HandshakeComplete` with `is_initiator: false`

TLS server name: `openkb-kvm.local`

Source: `daemon/src/net/server.rs`

### Duplicate Connection Resolution

When both peers discover each other simultaneously, both may initiate connections. The coordinator resolves this deterministically:

```
if local_machine_id < peer_machine_id:
    keep the OUTGOING connection (we initiated)
else:
    keep the INCOMING connection (peer initiated)
```

Both sides apply the same lexicographic rule, so they converge on keeping exactly one connection.

## Heartbeat

- **Interval**: every 2 seconds, the coordinator sends `Ping(timestamp_ms)` to all connected peers
- **Response**: peer replies with `Pong(timestamp_ms)`, echoing the original timestamp
- **RTT calculation**: `now_ms - original_timestamp` stored in `last_rtt` map
- **Timeout**: if `last_heartbeat.elapsed() >= 6s`, the peer is considered dead and disconnected
- **Watchdog**: a 1-second timer checks for stuck focus states (grab held for a dead peer)

## Peer Events

The connection layer communicates with the coordinator via `PeerEvent`:

| Event | Meaning |
|-------|---------|
| `HandshakeComplete { ... }` | TLS + Hello/HelloAck succeeded, connection ready |
| `HandshakeFailed { address }` | An **inbound** TLS or protocol handshake failed |
| `ConnectFailed { machine_id }` | An **outbound** dial failed on every address; clears the `connecting` guard |
| `Disconnected { machine_id }` | Reader task hit EOF or error |
| `Message { machine_id, message }` | Decoded `WireMessage` from peer |

## Daemon Lifecycle

### PID File

### Listener address family

The peer listener binds `[::]` with `IPV6_V6ONLY` explicitly **disabled**, so one
socket accepts both IPv4 and IPv6 (ADR 0006). This matters because mDNS
advertises every address an interface has: on an IPv6-enabled LAN peers dial
IPv6 first, and an IPv4-only listener refuses them — which looks exactly like a
firewall problem.

The flag is set rather than inherited because its default differs per platform
(Windows defaults it on, Linux/macOS usually off). If the dual-stack bind fails
because IPv6 is disabled on the host, the daemon falls back to `0.0.0.0` and
logs a warning. Check the startup line to see which you got:

```
Peer server listening on port 29800 (TLS enabled, IPv4 + IPv6)
Peer server listening on port 29800 (TLS enabled, IPv4 only)     <- fallback
```

IPv4 peers arriving on the dual-stack socket appear as `::ffff:a.b.c.d`; the
server unmaps that before logging or storing it, so one machine never looks like
two peers.

The daemon writes its PID to `<config dir>/daemon.pid` on startup. On each start, `kill_previous_instance()` reads this file, sends `SIGTERM` to the old process, waits 500ms, and sends `SIGKILL` if still alive. The PID file is removed on clean shutdown.

### Restart

`BroadcastRestart` sends `WireMessage::RestartRequest` to all connected peers, then calls `restart_daemon()` which:

1. Releases the input grab
2. Removes the IPC socket file
3. Removes the PID file
4. Spawns a new process from the same executable with the same CLI args
5. Exits the current process

The new process calls `kill_previous_instance()` on startup for a clean handoff. Peers receiving `RestartRequest` follow the same re-exec procedure.

### Reconnect Strategy

Reconnection uses a **fixed 3-second delay** (no exponential backoff). When a peer disconnects or times out:

1. The coordinator checks if the peer is still in `discovered_addresses` (i.e., mDNS still sees it)
2. If yes and the peer is not already in the `connecting` set, it schedules a reconnect
3. After 3 seconds, dials the peer's ranked addresses
4. If that fails, `ConnectFailed` clears the guard and the watchdog's **retry
   sweep** re-dials every 10 s for as long as mDNS still sees the peer.

Before the sweep existed, a failed reconnect left the `connecting` guard set
forever — the two machines stayed apart until one was restarted.

### Shutdown

On Ctrl+C (`tokio::signal::ctrl_c`):
1. Releases the input grab
2. Removes the IPC socket file
3. Removes the PID file
4. Exits the coordinator loop

## Key Constants

| Constant | Value | Location |
|----------|-------|----------|
| Default port | 29800 | `config.rs` |
| Max wire frame | 16 MB | `codec.rs` |
| Heartbeat interval | 2s | `main.rs` |
| Peer timeout | 6s | `connection.rs` |
| Reconnect delay | 3s | `main.rs` |
| Retry sweep interval | 10s | `main.rs` (`RETRY_SWEEP_TICKS`) |
| Per-address connect timeout | 3s | `client.rs` |
| Handshake timeout | 10s | `client.rs` |
| Repeated dial-failure summary | 10 min | `client.rs` (`FAILURE_SUMMARY_EVERY`) |

### `Monitors` (ADR 0043)

`Monitors(Vec<MonitorRect>)`, sent after the handshake: the sender's monitors
relative to its screen's top-left. It is drawn only, and checked first by
`screen::monitors::accept_from_peer`. Like every message but heartbeats and
pairing, it is dropped from unpaired peers.
