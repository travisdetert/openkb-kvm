# IPC Protocol

The daemon and UI communicate over a Unix domain socket using newline-delimited JSON messages. The daemon is the server; the Electron UI is the client.

## Transport

| Field | Value |
|-------|-------|
| Socket path | `$TMPDIR/openkb-kvm.sock` (macOS) or `$XDG_RUNTIME_DIR/openkb-kvm.sock` (Linux) |
| Protocol | Newline-delimited JSON (`\n` separator) |
| Direction | Bidirectional: UI sends `UiRequest`, daemon sends `DaemonEvent` |

### Authentication (ADR 0025)

The first line of every connection must be

```json
{"type": "Authenticate", "payload": {"token": "<64 hex characters>"}}
```

sent within 5 s. Until then the client receives no events; a wrong or missing
token closes the connection. The app generates the token per launch and hands
it to the daemon on stdin (`--ipc-token-stdin`). A daemon started by hand writes
its own to `<config dir>/ipc-token` (0600). The socket is created 0600, clients
running as another user are dropped, and a request line over 1 MiB closes the
client.

### JSON Format

Messages use Serde's internally tagged enum format:

```
#[serde(tag = "type", content = "payload")]
```

**Without payload:**
```json
{"type": "GetStatus"}
{"type": "Pong"}
```

**With payload:**
```json
{"type": "ConnectPeer", "payload": {"address": "192.168.1.20:29800"}}
{"type": "FocusChanged", "payload": {"focus": "Remote(peer-abc)"}}
```

## UI -> Daemon: UiRequest

Source: `daemon/src/ipc/protocol.rs`

| Request | Payload | Handler | Description |
|---------|---------|---------|-------------|
| `GetStatus` | none | Coordinator | Returns full status + current arrangement |
| `GetDevices` | none | Coordinator | Returns peer list with live connection state |
| `GetDiagnostics` | none | Coordinator | Returns warnings, peer health, uptime |
| `Ping` | none | RequestHandler | Returns `Pong` |
| `UpdateArrangement` | `{ screens: ScreenRect[] }` | Coordinator | New layout version (ADR 0028), persist, send to peers |
| `ConnectPeer` | `{ address }` | Coordinator | Spawns TLS client task |
| `DisconnectPeer` | `{ machine_id }` | Coordinator | Drops connection, cleans up focus/arrangement |
| `AcceptPeer` | `{ machine_id, fingerprint }` | Coordinator | TOFU accept: trusts the peer (it can then drive input and receive the clipboard) — why only the app may use this socket |
| `RejectPeer` | `{ machine_id }` | Coordinator | TOFU reject |
| `ForgetPeer` | `{ machine_id }` | Coordinator | Forget a paired device: remove its trust, drop it now (ADR 0041) |
| `SendFile` | `{ peer_id, path }` | Coordinator | Offer a file to a paired peer |
| `BroadcastRestart` | none | Coordinator | Sends `RestartRequest` to all peers, re-execs self |
| `BroadcastShowDebugPanel` | none | Coordinator | Sends `ShowDebugPanel` to all peers |
| `SimulatePeer` | `{ hostname, address, screen_width, screen_height }` | RequestHandler | Test only, **debug builds only**: adds fake peer to peer map |
| `SimulatePeerDisconnect` | `{ machine_id }` | RequestHandler | Test only, **debug builds only**: removes fake peer |
| `GetNormalization` | none | Coordinator | Returns `Normalization` |
| `SetPointerSpeed` | `{ machine_id, speed }` | Coordinator | Pointer speed for one peer (clamped 0.5–2), saved to config |
| `SetNormalization` | `{ match_physical_size, match_cursor_size }` | Coordinator | Saved to config; peers are sent our `DisplayInfo` again |
| `GetCaptureAccess` | none | Coordinator | Returns `CaptureAccess` |
| `RequestCaptureAccess` | none | Coordinator | Ask GNOME for input capture again (no-op while pending or granted) — ADR 0027 |

Requests not explicitly matched in the coordinator's `tokio::select!` loop fall through to `RequestHandler::handle()`. The coordinator handles: `GetStatus`, `GetDevices`, `GetDiagnostics`, `UpdateArrangement`, `ConnectPeer`, `DisconnectPeer`, `AcceptPeer`, `RejectPeer`, `SendFile`, `BroadcastRestart`, `BroadcastShowDebugPanel`, `GetNormalization`, `SetPointerSpeed`, `SetNormalization`.

## Daemon -> UI: DaemonEvent

| Event | Payload | Description |
|-------|---------|-------------|
| `Status` | `DaemonStatus` | Full daemon status snapshot |
| `PeerDiscovered` | `PeerInfo` | New peer found via mDNS |
| `PeerLost` | `{ machine_id }` | Peer disappeared from mDNS |
| `PeerConnected` | `PeerInfo` | TLS connection established |
| `PeerDisconnected` | `{ machine_id }` | Peer connection dropped |
| `PeerAuthRequest` | `{ machine_id, hostname, fingerprint, pairing_code, key_changed }` | Pairing: ask the user, with the six-digit code both machines show (ADR 0041); re-sent on `GetStatus` while unanswered |
| `FileTransferProgress` | `{ transfer_id, filename, bytes_sent, bytes_total }` | Transfer progress update |
| `FileTransferComplete` | `{ transfer_id, filename }` | Transfer finished |
| `Diagnostics` | `DiagnosticInfo` | Health report response |
| `Error` | `{ message }` | Error message |
| `InputEvent` | `InputEventInfo` | Input event for debug display |
| `Pong` | none | Liveness response |
| `DeviceList` | `{ devices: PeerInfo[] }` | List of known devices |
| `ArrangementUpdated` | `{ screens: ScreenRect[] }` | Screen layout changed. Each `ScreenRect` carries `monitors` (its displays, relative to it; ADR 0043) |
| `ControlledBy` | `{ machine_id, hostname }` (null when nobody) | Who is driving this machine — shown persistently in the tray (security plan 1.4); also re-sent on `GetStatus` |
| `FocusChanged` | `{ focus }` | Focus state changed (e.g., `"Local"`, `"Remote(peer-abc)"`) |
| `ShowDebugPanel` | none | Remote peer requested debug panel |
| `Flash` | `{ kind: "arrive" \| "locate", at: [x, y] \| null }` | Draw the arrival or locate cue (ADR 0020, 0024); intercepted by the app's main process, never reaches the renderer. `at` is where the daemon placed the cursor, used where the app cannot read the pointer (Wayland) |
| `CaptureAccess` | `{ state: "granted" \| "waiting" \| "declined" \| "unavailable" }` | Input-capture consent (GNOME/Wayland; always `granted` elsewhere), on every change — ADR 0027 |
| `Normalization` | `NormalizationInfo` | Settings plus measurements: our points/mm and cursor mm, and per peer its speed, points/mm, cursor mm and effective `motion_factor` ([ADR 0023](adr/0023-normalize-machines.md)) |

## Data Types

### DaemonStatus

```json
{
    "running": true,
    "machine_id": "abc-123",
    "hostname": "my-macbook",
    "connected_peers": [],
    "screen_width": 2560,
    "screen_height": 1440,
    "focus_state": "Local",
    "uptime_secs": 3600
}
```

### PeerInfo

```json
{
    "machine_id": "def-456",
    "hostname": "work-desktop",
    "address": "192.168.1.50:29800",
    "connected": true,
    "screen_width": 1920,
    "screen_height": 1080
}
```

### DiagnosticInfo

```json
{
    "warnings": [],
    "peer_health": [
        {
            "machine_id": "def-456",
            "hostname": "work-desktop",
            "address": "192.168.1.50:29800",
            "connected": true,
            "rtt_ms": 2,
            "last_seen_secs_ago": 1,
            "failed_handshakes": 0
        }
    ],
    "uptime_secs": 3600,
    "focus_state": "Local",
    "clipboard_active": true,
    "discovery_active": true,
    "listen_port": 29800,
    "tls_fingerprint": "AA:BB:CC:..."
}
```

### ScreenRect

```json
{
    "machine_id": "abc-123",
    "x": 0,
    "y": 0,
    "width": 2560,
    "height": 1440
}
```

## Request -> Action -> Event Mapping

| UiRequest | Coordinator Action | DaemonEvent(s) |
|-----------|-------------------|----------------|
| `GetStatus` | Build status from live state | `Status(DaemonStatus)` |
| `GetDevices` | List peers + connection state | `DeviceList { devices }` |
| `GetDiagnostics` | Build health report | `Diagnostics(DiagnosticInfo)` |
| `Ping` | Heartbeat check | `Pong` |
| `UpdateArrangement` | New layout version, persist, broadcast | peers get a `Layout` wire message |
| `ConnectPeer` | Spawn TLS client task | `PeerConnected` on success |
| `DisconnectPeer` | Drop connection, cleanup | `PeerDisconnected` |
| `AcceptPeer` | TOFU auth decision | connection proceeds |
| `RejectPeer` | TOFU auth decision | connection dropped |
| `SendFile` | Start file transfer | `FileTransferProgress` (ongoing) |
| `BroadcastRestart` | Send `RestartRequest` to all peers, re-exec | daemon restarts |
| `BroadcastShowDebugPanel` | Send `ShowDebugPanel` to all peers | peers show debug panel |

## Electron IPC Bridge

Source: `ui/src/main/ipc-bridge.ts`

The Electron main process connects to the daemon's Unix socket and bridges messages to/from the renderer process.

```mermaid
sequenceDiagram
    participant Renderer as React Renderer
    participant Main as Electron Main
    participant Bridge as IpcBridge
    participant Socket as Unix Socket
    participant Daemon as Daemon

    Main->>Bridge: new IpcBridge(socket_path)
    Bridge->>Socket: net.createConnection()
    Socket-->>Bridge: connected

    Bridge->>Daemon: GetStatus (JSON + newline)
    Daemon-->>Bridge: Status event (JSON + newline)
    Bridge->>Main: emit('event', parsed)
    Main->>Renderer: webContents.send('daemon-event', event)

    Renderer->>Main: ipcRenderer.invoke('daemon-request', req)
    Main->>Bridge: send(req)
    Bridge->>Daemon: JSON + newline
```

### Features

- **Authenticates first**: the `Authenticate` line is written before anything else on every (re)connection
- **Auto-reconnect**: on disconnect, retries every 3 seconds
- **Initial status**: sends `GetStatus` immediately after connecting
- **Line buffering**: handles split TCP segments by buffering partial JSON lines
- **Preload API**: exposes `window.daemon` via `contextBridge` with `send(request)` and `onEvent(callback)`

### Socket Path Resolution

The bridge resolves the socket path in order:
1. `$XDG_RUNTIME_DIR/openkb-kvm.sock`
2. `/run/user/<uid>/openkb-kvm.sock`
3. `$TMPDIR/openkb-kvm.sock`

## Daemon IPC Server

Source: `daemon/src/ipc/mod.rs`, `daemon/src/ipc/handler.rs`

The daemon listens on the Unix socket and spawns a task per connected client. Each client gets its own JSON line reader/writer.

### RequestHandler

The `RequestHandler` processes `UiRequest` messages and produces `DaemonEvent` responses:

```rust
struct RequestHandler {
    machine_id: String,
    hostname: String,
    broadcast_tx: Sender<DaemonEvent>,
    peers: Arc<Mutex<HashMap<String, PeerInfo>>>,
}
```

Most requests are handled directly by the coordinator's `tokio::select!` loop in `main.rs`. The `RequestHandler` provides fallback handling for simpler requests (`Ping`, `GetStatus`, `GetDevices`, `SimulatePeer`).

Responses are broadcast to **all** connected IPC clients via `broadcast_tx`, not just the requesting client.
