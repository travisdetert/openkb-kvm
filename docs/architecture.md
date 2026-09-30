# OpenKB-KVM Architecture Reference

> Auto-generated from codebase analysis, 2026-02-28

## Table of Contents

- [System Overview](#system-overview)
- [Process Architecture](#process-architecture)
- [Daemon Internals](#daemon-internals)
  - [Coordinator Loop](#coordinator-loop)
  - [State Variables](#state-variables)
  - [Wire Protocol](#wire-protocol)
  - [IPC Protocol](#ipc-protocol)
  - [Connection Lifecycle](#connection-lifecycle)
  - [CRDT Screen Arrangement](#crdt-screen-arrangement)
  - [Edge Detection & Focus](#edge-detection--focus)
  - [Discovery](#discovery)
  - [Input System](#input-system)
  - [Config](#config)
- [UI Internals](#ui-internals)
  - [Electron Main Process](#electron-main-process)
  - [IPC Bridge](#ipc-bridge)
  - [Zustand Store](#zustand-store)
  - [React Components](#react-components)
- [Data Flow Diagrams](#data-flow-diagrams)
- [State Machines](#state-machines)
- [Message Reference](#message-reference)

---

## System Overview

```
┌──────────────────────────────────────────────────────────────┐
│                        Machine A                             │
│                                                              │
│  ┌─────────────────┐   Unix Socket    ┌──────────────────┐  │
│  │   Electron UI   │◄───(JSON/NL)────►│   Rust Daemon    │  │
│  │  React+Zustand  │                  │  tokio::select!  │  │
│  └─────────────────┘                  └────────┬─────────┘  │
│                                                │             │
└────────────────────────────────────────────────┼─────────────┘
                                                 │ TLS (bincode)
                                                 │ Port 29800
┌────────────────────────────────────────────────┼─────────────┐
│                        Machine B               │             │
│                                                │             │
│  ┌─────────────────┐   Unix Socket    ┌────────┴─────────┐  │
│  │   Electron UI   │◄───(JSON/NL)────►│   Rust Daemon    │  │
│  │  React+Zustand  │                  │  tokio::select!  │  │
│  └─────────────────┘                  └──────────────────┘  │
│                                                              │
└──────────────────────────────────────────────────────────────┘
```

**Protocol Stack:**
- **Peer-to-peer:** TLS 1.3 over TCP, length-prefixed bincode (4-byte BE, max 10MB)
- **UI ↔ Daemon:** Newline-delimited JSON over Unix socket
- **Discovery:** mDNS (`_openkb-kvm._tcp.local.`)

---

## Process Architecture

```mermaid
graph TB
    subgraph Electron["Electron Process"]
        Main["Main Process<br/>(daemon-lifecycle, ipc-bridge, tray)"]
        Preload["Preload Script<br/>(contextBridge)"]
        Renderer["Renderer Process<br/>(React + Zustand)"]
    end

    subgraph Daemon["Rust Daemon Process"]
        Coord["Coordinator<br/>(tokio::select! loop)"]
        IPC["IPC Server<br/>(Unix socket)"]
        TLS["TLS Server<br/>(port 29800)"]
        Discovery["mDNS Discovery"]
        Capture["Input Capture"]
        Inject["Input Injector"]
        Clipboard["Clipboard Watcher"]
    end

    Main -->|spawns| Daemon
    Main -->|Unix socket| IPC
    Main -->|Electron IPC| Preload
    Preload -->|contextBridge| Renderer

    IPC --> Coord
    TLS --> Coord
    Discovery --> Coord
    Capture --> Coord
    Clipboard --> Coord
    Coord --> Inject
```

---

## Daemon Internals

### Coordinator Loop

The daemon is a single `tokio::select!` loop in `main.rs` multiplexing 7+ event sources:

```mermaid
graph LR
    subgraph Inputs["Event Sources"]
        UI["ui_request_rx<br/>(IPC from UI)"]
        Peer["peer_event_rx<br/>(TLS connections)"]
        Disc["discovery_rx<br/>(mDNS)"]
        Input["input_event_rx<br/>(keyboard/mouse)"]
        Reclaim["reclaim_rx<br/>(physical input)"]
        Clip["clipboard_event_rx<br/>(clipboard changes)"]
        Edge["edge_check_interval<br/>(16ms timer)"]
        HB["heartbeat_interval<br/>(2s timer)"]
        WD["watchdog_interval<br/>(1s timer)"]
    end

    subgraph Coordinator["Coordinator (tokio::select!)"]
        Match["match event"]
    end

    subgraph Outputs["Side Effects"]
        Conn["connections<br/>HashMap&lt;id, Handle&gt;"]
        Arr["arrangement<br/>ScreenArrangement"]
        Focus["focus<br/>FocusState"]
        Bcast["broadcast_tx<br/>→ UI events"]
    end

    UI --> Match
    Peer --> Match
    Disc --> Match
    Input --> Match
    Reclaim --> Match
    Clip --> Match
    Edge --> Match
    HB --> Match
    WD --> Match

    Match --> Conn
    Match --> Arr
    Match --> Focus
    Match --> Bcast
```

**Which thread runs it.** `main()` hands the runtime to
`platform::run_process`. On Linux and Windows the coordinator runs on the main
thread. On macOS it gets a `coordinator` thread, because the main thread must
run the system run loop: macOS only asks a clipboard promise for its data on
the main thread of the process that made it (ADR 0016). The process exits when
the coordinator returns. Cursor hide/show (`CGDisplayHideCursor`, mouse
association) is also dispatched to the main queue: it only takes effect
reliably there, and after the move the controlling Mac's cursor stayed visible
when it crossed to another machine.

```mermaid
flowchart LR
    subgraph macOS["macOS daemon process"]
        M["main thread<br/>CFRunLoop + main dispatch queue<br/>clipboard promises · cursor hide/show"]
        C["coordinator thread<br/>tokio runtime · select! loop"]
        T["tap thread<br/>CGEventTap (never blocks)"]
        W["clipboard watcher / writer threads"]
    end
    C -- "promise(peer, id)" --> M
    M -- "ClipboardWanted (a paste)" --> C
    T -- "InputEvent (try_send)" --> C
    W -- "ClipboardChanged" --> C
```

### State Variables

| Variable | Type | Purpose |
|----------|------|---------|
| `connections` | `HashMap<String, PeerConnectionHandle>` | Live peer connections (can send WireMessages) |
| `peers` | `Arc<Mutex<HashMap<String, PeerInfo>>>` | All known peers (discovered + connected) |
| `arrangement` | `ScreenArrangement` | Spatial CRDT layout of all screens |
| `focus` | `FocusState` | `Local` or `Remote(machine_id)` — where input goes |
| `controlled_by` | `Option<String>` | Which peer is sending us input |
| `connecting` | `HashSet<String>` | Peers currently in handshake |
| `discovered_addresses` | `HashMap<String, String>` | mDNS-discovered peer addresses |
| `last_rtt` | `HashMap<String, u64>` | Ping/pong round-trip times |
| `failed_handshakes` | `HashMap<IpAddr, u32>` | Handshake failure counts per IP |
| `last_edge_transition` | `Instant` | Debounce timer for edge detection (250ms) |

### Wire Protocol

`daemon/src/net/protocol.rs` — Binary messages between peers over TLS.

```
┌────────────────────┬────────────────────────────┐
│  4-byte BE length  │   bincode(WireMessage)     │
└────────────────────┴────────────────────────────┘
```

```rust
enum WireMessage {
    // Handshake
    // `os` drives cross-platform shortcut translation (ADR 0005).
    Hello { machine_id, hostname, screen_width, screen_height, cert_fingerprint, group_id, os },
    HelloAck { machine_id, hostname, screen_width, screen_height, cert_fingerprint, os },

    // Input
    Input(InputEvent),

    // Focus
    FocusEnter { x, y },
    FocusLeave,
    FocusReclaim,
    LocateCursor,

    // Heartbeat
    Ping(u64),    // timestamp_ms
    Pong(u64),    // echo timestamp

    // File Transfer
    FileOffer { transfer_id, filename, size, sha256 },
    FileAccept { transfer_id },
    FileReject { transfer_id },
    FileChunk { transfer_id, offset, data },
    FileComplete { transfer_id },

    // Group
    GroupJoin { group_id },
    GroupLeave { group_id },
    GroupMemberList { group_id, members },

    // Clipboard
    ClipboardUpdate { content },

    // Screen
    ScreenLayoutUpdate { screens: Vec<ScreenInfo> },

    // Lifecycle
    RestartRequest,

    // Debug
    ShowDebugPanel,
}
```

### IPC Protocol

`daemon/src/ipc/protocol.rs` — JSON messages between daemon and UI over Unix socket.

**Format:** `#[serde(tag = "type", content = "payload")]` — e.g. `{"type":"GetStatus"}` or `{"type":"UpdateArrangement","payload":{"screens":[...]}}`

```rust
enum UiRequest {
    GetStatus,
    GetDevices,
    GetDiagnostics,
    Ping,
    CreateGroup { name },
    JoinGroup { group_id },
    LeaveGroup { group_id },
    UpdateArrangement { screens: Vec<ScreenRect> },
    ConnectPeer { address },
    DisconnectPeer { machine_id },
    AcceptPeer { machine_id, fingerprint },
    RejectPeer { machine_id },
    SendFile { peer_id, path },
    SimulatePeer { hostname, address, screen_width, screen_height },  // test only
    SimulatePeerDisconnect { machine_id },                            // test only
    BroadcastRestart,
    BroadcastShowDebugPanel,
}

enum DaemonEvent {
    Status(DaemonStatus),
    PeerDiscovered(PeerInfo),
    PeerLost { machine_id },
    PeerConnected(PeerInfo),
    PeerDisconnected { machine_id },
    PeerAuthRequest { machine_id, hostname, fingerprint },
    GroupUpdated(GroupInfo),
    FileTransferProgress { transfer_id, filename, bytes_sent, bytes_total },
    FileTransferComplete { transfer_id, filename },
    Diagnostics(DiagnosticInfo),
    Error { message },
    InputEvent(InputEventInfo),
    Pong,
    DeviceList { devices: Vec<PeerInfo> },
    ArrangementUpdated { screens: Vec<ScreenRect> },
    FocusChanged { focus },     // "local" or "remote:<machine_id>"
    ShowDebugPanel,
}
```

### Connection Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Discovered: mDNS Found
    Discovered --> Connecting: auto-connect
    Connecting --> Connected: HandshakeComplete
    Connecting --> Discovered: HandshakeFailed
    Connected --> Connected: Ping/Pong (2s)
    Connected --> Disconnected: timeout (6s) / error
    Disconnected --> Connecting: reconnect (3s, if still discovered)
    Disconnected --> [*]: mDNS Lost
```

**Duplicate Connection Resolution:**

When both peers discover each other simultaneously and both initiate connections:

```
if local_machine_id < peer_machine_id:
    keep the OUTGOING connection (we initiated)
else:
    keep the INCOMING connection (peer initiated)
```

Both sides apply the same rule, so they deterministically keep the same connection.

**PeerConnectionHandle** (per connected peer):
```
┌──────────────────────────────────┐
│     PeerConnectionHandle         │
│                                  │
│  machine_id: String              │
│  hostname: String                │
│  last_heartbeat: Instant         │
│  write_tx ──► Writer Task ──► TLS stream (out)
│                                  │
│  Reader Task ◄── TLS stream (in) │
│      │                           │
│      └──► peer_event_tx ──► Coordinator
└──────────────────────────────────┘
```

### CRDT Screen Arrangement

`daemon/src/screen/arrangement.rs`

**Per-screen Last-Write-Wins register** with three-tier conflict resolution:

```
1. Higher edit_epoch wins           (user edits always beat auto-positioning)
2. Same epoch → higher timestamp    (later edit wins)
3. Same timestamp → higher writer_id (deterministic tie-breaker)
```

**Write Paths:**

| Function | Caller | edit_epoch | Behavior |
|----------|--------|------------|----------|
| `set_screen()` | Auto-position on connect | 0 | No epoch bump |
| `set_screen_from_ui()` | Single screen edit | counter++ | Bumps global counter |
| `set_screens_from_ui()` | Batch drag-drop | counter++ (once) | Atomic: all screens get same epoch/timestamp |
| `set_screen_from_saved()` | Config restore | preserved | Restores full CRDT metadata |

**Merge Flow (on receiving ScreenLayoutUpdate):**

```mermaid
flowchart TD
    A["Receive ScreenLayoutUpdate<br/>from peer"] --> B["Find local screen in<br/>remote's coordinate system"]
    B --> C["Calculate offset (dx, dy)"]
    C --> D["Transform all remote positions<br/>to local coords: subtract (dx, dy)"]
    D --> E["Per-screen LWW merge:<br/>remote_wins() check"]
    E --> F["Prune unknown machine_ids<br/>(stale UUIDs)"]
    F --> G["Re-pin local screen at (0,0)<br/>translate all coords"]
    G --> H["Persist to config"]
    H --> I{"Did merge change<br/>anything?"}
    I -->|Yes| J["Relay to other peers"]
    I -->|No| K["Skip relay (idempotent)"]
    J --> L["Notify UI:<br/>ArrangementUpdated"]
    K --> L
```

### Edge Detection & Focus

`daemon/src/screen/edge.rs` — 16ms polling interval

**Edge Hit Algorithm:**
1. Get cursor position `(cx, cy)` from injector
2. Early exit if cursor > 55px from local screen bounds
3. Detect which edge (within 5px deadzone): Left / Right / Top / Bottom
4. Find nearest screen in that direction
5. Compute entry point in target's local coordinates
6. Return `EdgeHit { edge, target_machine_id, entry_x, entry_y }`

**Focus State Machine:**

```mermaid
stateDiagram-v2
    Local --> Remote: edge hit detected
    Remote --> Local: FocusReclaim received
    Remote --> Local: peer disconnected
    Remote --> Local: peer heartbeat timeout (6s)
    Remote --> Local: escape hotkey (watchdog)

    state Local {
        [*] --> Idle
        Idle --> ControlledBy: FocusEnter received
        ControlledBy --> Idle: physical input (reclaim)
    }
```

**Key distinction:**
- `focus = Remote(id)` → We are **sending** input to peer (grab active)
- `controlled_by = Some(id)` → Peer is **sending** input to us (receiving)
- These are independent and can coexist

### Discovery

`daemon/src/discovery/service.rs`

- **Service type:** `_openkb-kvm._tcp.local.`
- **Instance name:** `openkb-{machine_id[0..8]}`
- **Properties:** `machine_id`, `hostname`, `group_id`
- **Stale cleanup:** If same hostname discovered with different machine_id, old entries pruned

### Input System

```rust
enum InputEvent {
    KeyDown { keycode: u16, modifiers: Modifiers },
    KeyUp { keycode: u16, modifiers: Modifiers },
    ModifierChange { modifiers: Modifiers },
    MouseMove { dx: i32, dy: i32 },
    MouseMoveAbsolute { x: i32, y: i32 },
    MouseButtonDown { button: MouseButton },
    MouseButtonUp { button: MouseButton },
    ScrollWheel { dx: i32, dy: i32 },
}
```

**Platform implementations:** `macos.rs`, `linux.rs`, `windows.rs`

**Capture** (`InputCapture` trait):
- `grab()` / `release()` — intercept/restore local input processing
- `set_receiving_remote(bool)` — enable physical input detection for reclaim
- macOS: `CGEventTapCreate` for capture, raw FFI for scroll events

**Injector** (`InputInjector` trait):
- `inject(event)` — synthesize input event on local system
- `warp_cursor(x, y)` — move cursor to absolute position
- `cursor_position()` — get current cursor position
- `screen_size()` — get primary screen dimensions

**Modifier key release on focus transition:** All modifier keys (Shift, Control, Alt, Meta — macOS keycodes 54-62) are explicitly released on the remote when edge hit transitions to Remote focus, preventing stuck modifiers.

### Config

`daemon/src/config.rs` — TOML at `<config dir>/config.toml`

```toml
machine_id = "uuid-v4"
listen_port = 29800

[[saved_screens]]
machine_id = "..."
x = 1920
y = 0
width = 2560
height = 1440
edit_epoch = 3
writer_id = "..."
timestamp = 1709123456789
```

**Persistence:** `update_saved_screens()` merges current arrangement into saved_screens, preserving entries for peers not currently connected (survive daemon restarts).

---

## UI Internals

### Electron Main Process

```mermaid
sequenceDiagram
    participant App as Electron App
    participant DL as daemon-lifecycle
    participant IB as IpcBridge
    participant Win as BrowserWindow
    participant Renderer as React Renderer

    App->>DL: startDaemon()
    DL->>DL: Find binary (dev/prod)
    DL->>DL: Kill stale processes
    DL->>DL: Spawn daemon process
    DL->>DL: Wait for socket (5s)
    App->>Win: createWindow()
    Win->>IB: new IpcBridge()
    IB->>IB: connect(socket_path)
    IB-->>Win: 'connected' event

    loop Daemon Events
        IB-->>Win: 'event' (parsed JSON)
        Win->>Renderer: webContents.send('daemon-event', event)
    end

    Renderer->>Win: ipcRenderer.invoke('daemon-request', req)
    Win->>IB: ipcBridge.send(req)
```

**Binary resolution:**
- Dev: `target/debug/openkb-kvm-daemon`
- Prod: `resources/bin/openkb-kvm-daemon`

**Socket path:** `$XDG_RUNTIME_DIR/openkb-kvm.sock` → `/run/user/<uid>/openkb-kvm.sock` → `$TMPDIR/openkb-kvm.sock`

### IPC Bridge

`ui/src/main/ipc-bridge.ts`

- Connects to Unix socket with `net.createConnection()`
- Newline-delimited JSON protocol (matches daemon's IPC server)
- Auto-reconnects every 3s on disconnect
- Sends `GetStatus` on initial connect
- Buffers partial lines for split TCP segments

### Zustand Store

`ui/src/renderer/store/index.ts`

```
┌─────────────────────────────────────────────┐
│                AppState                      │
├─────────────────────────────────────────────┤
│ daemonConnected: boolean                     │
│ status: DaemonStatus | null                  │
│ peers: Map<string, PeerInfo>                 │
│ groups: GroupInfo[]                           │
│ screens: ScreenRect[]                        │
│ transfers: Map<string, FileTransferProgress>  │
│ authRequests: { machine_id, hostname, fp }[] │
│ focusState: string                           │
│ selectedDevice: string | null                │
│ lastError: string | null                     │
├─────────────────────────────────────────────┤
│ setStatus(), addPeer(), updatePeer(),        │
│ setScreens(), setSelectedDevice(),           │
│ setFocusState(), addAuthRequest(), ...       │
└─────────────────────────────────────────────┘
```

All components read from the store via selectors — no prop drilling.

### React Components

```
App
├── <header> — status bar (connection indicator, hostname)
├── <div.main-content>
│   ├── ScreenArrangement — SVG canvas, drag-and-drop screens
│   └── DeviceDetail — slide-out right panel (device info, groups, debug)
└── AuthDialog — modal for TOFU fingerprint verification (conditional)
```

**Unused/available components:** `DeviceList`, `FileTransfer`, `GroupPanel`, `Settings`

**ScreenArrangement** key details:
- Fixed-scale viewBox: `FIXED_SCALE = 7.5` logical units per CSS pixel
- All screens rendered at uniform 1920×1080 logical size
- Edge indicators: orange lines at pixel-perfect adjacencies
- Lock/unlock per screen (unlocked = can be dragged independently)
- Connected group drag: flood-fill of adjacent locked screens
- Snap-to-edge on drop
- Focus flash animation on focus state change

---

## Data Flow Diagrams

### End-to-End: UI Drag → Peer Update

```mermaid
sequenceDiagram
    participant User
    participant SVG as ScreenArrangement
    participant Store as Zustand Store
    participant Bridge as IPC Bridge
    participant DaemonA as Daemon A (Coordinator)
    participant DaemonB as Daemon B

    User->>SVG: Drag screen, release
    SVG->>SVG: snapGroupToEdges()
    SVG->>Store: setScreens(rects)
    SVG->>Bridge: sendRequest({type: 'UpdateArrangement', payload: {screens}})
    Bridge->>DaemonA: JSON over Unix socket
    DaemonA->>DaemonA: set_screens_from_ui() — bump epoch
    DaemonA->>DaemonA: Persist to config.toml
    DaemonA->>DaemonB: WireMessage::ScreenLayoutUpdate (TLS/bincode)
    DaemonB->>DaemonB: Transform coords to local system
    DaemonB->>DaemonB: CRDT merge (per-screen LWW)
    DaemonB->>DaemonB: Re-pin local at (0,0)
    DaemonB->>DaemonB: Persist to config.toml
    DaemonB-->>DaemonB: broadcast_tx → ArrangementUpdated
    Note over DaemonB: UI on Machine B updates
```

### End-to-End: Focus Transition

```mermaid
sequenceDiagram
    participant CursorA as Cursor (Machine A)
    participant DaemonA as Daemon A
    participant DaemonB as Daemon B
    participant CursorB as Cursor (Machine B)

    CursorA->>DaemonA: cursor at edge (16ms poll)
    DaemonA->>DaemonA: detect_edge_hit() → EdgeHit
    DaemonA->>DaemonB: FocusEnter { x, y }
    DaemonA->>DaemonA: focus = Remote(B), grab input
    DaemonA->>DaemonA: warp cursor to center

    DaemonB->>DaemonB: controlled_by = A
    DaemonB->>CursorB: warp_cursor(x, y)
    DaemonB->>DaemonB: flash_screen(), enlarge_cursor()

    loop Input forwarding
        CursorA->>DaemonA: InputEvent (captured)
        DaemonA->>DaemonB: WireMessage::Input(event)
        DaemonB->>CursorB: inject(event)
    end

    Note over CursorB: User moves mouse on Machine B
    CursorB->>DaemonB: Physical input detected (reclaim)
    DaemonB->>DaemonA: FocusReclaim
    DaemonA->>DaemonA: focus = Local, release grab
    DaemonA->>DaemonA: flash_screen(), enlarge_cursor()
```

### Clipboard Mesh Propagation

```mermaid
graph LR
    A["Machine A<br/>clipboard changes"] -->|"ClipboardBegin + chunks"| B["Machine B"]
    A -->|ClipboardUpdate| C["Machine C"]
    B -->|re-broadcast| C
    C -->|re-broadcast| B

    style A fill:#0f3460,stroke:#00d4ff
    style B fill:#0f3460,stroke:#00d4ff
    style C fill:#0f3460,stroke:#00d4ff
```

Echo suppression prevents infinite loops: each machine suppresses clipboard-change events for content it just wrote from a peer. The suppressor keeps the 16 most recent hashes, so bursts and three-plus-machine meshes cannot outrun it.

Clipboard payloads travel as one latest-wins job per peer, cut into 16 KB frames as they are sent and paused around handoffs, so they can never queue ahead of input. See `clipboard-and-transfer.md`.

---

## State Machines

### Peer Connection State

```mermaid
stateDiagram-v2
    [*] --> Discovered: mDNS resolved
    Discovered --> Connecting: auto-connect (not in connecting set)
    Connecting --> Connected: HandshakeComplete
    Connecting --> Discovered: HandshakeFailed (retry via discovery)

    state Connected {
        [*] --> Alive
        Alive --> Alive: Pong received (reset timer)
        Alive --> Stale: no Pong for 6s
    }

    Connected --> Disconnected: error / Stale timeout
    Disconnected --> Connecting: 3s reconnect (if still discovered)
    Disconnected --> [*]: mDNS Lost
    Discovered --> [*]: mDNS Lost
```

### Focus + Control State

```mermaid
stateDiagram-v2
    state "Focus State (where WE send input)" as Focus {
        FLocal: Local
        FRemote: Remote(peer_id)

        FLocal --> FRemote: edge hit → grab + FocusEnter
        FRemote --> FLocal: FocusReclaim / disconnect / timeout / escape
    }

    state "Control State (who sends input to US)" as Control {
        CNone: None
        CBy: controlled_by(peer_id)

        CNone --> CBy: receive FocusEnter
        CBy --> CNone: physical input → send FocusReclaim
        CBy --> CNone: controller disconnects
    }

    note right of Focus: These are INDEPENDENT.\nA machine can be both\nRemote(X) and controlled_by(Y)\nsimultaneously (chain control).
```

---

## Message Reference

### UiRequest → Coordinator Action → DaemonEvent

| UiRequest | Coordinator Action | DaemonEvent(s) |
|-----------|-------------------|----------------|
| `GetStatus` | Build status from live state | `Status(DaemonStatus)` |
| `GetDevices` | List peers + connection state | `DeviceList { devices }` |
| `GetDiagnostics` | Build health report | `Diagnostics(DiagnosticInfo)` |
| `UpdateArrangement` | CRDT update, persist, broadcast to peers | _(peers get ScreenLayoutUpdate)_ |
| `ConnectPeer` | Spawn TLS client task | `PeerConnected` (on success) |
| `DisconnectPeer` | Drop connection, cleanup | `PeerDisconnected` |
| `BroadcastRestart` | Send RestartRequest to all peers, re-exec | _(daemon restarts)_ |
| `BroadcastShowDebugPanel` | Send ShowDebugPanel to all peers | _(peers get ShowDebugPanel)_ |
| `CreateGroup` | Create UUID, broadcast | `GroupUpdated` |
| `AcceptPeer` / `RejectPeer` | TOFU auth decision | _(connection proceeds or drops)_ |
| `SendFile` | Start file transfer | `FileTransferProgress` (ongoing) |
| `Ping` | Heartbeat check | `Pong` |

### WireMessage → Coordinator Action

| WireMessage | Action |
|-------------|--------|
| `Hello` / `HelloAck` | Complete handshake, spawn connection |
| `Input(event)` | `injector.inject(event)` |
| `FocusEnter` | Set controlled_by, warp cursor, flash screen |
| `FocusReclaim` | Return to Local, release grab |
| `LocateCursor` | Flash this screen so the user can find the cursor |
| `Ping(ts)` | Reply `Pong(ts)`, update heartbeat |
| `Pong(ts)` | Calculate RTT, update heartbeat |
| `ClipboardUpdate` | Queue write to clipboard (off the event loop), relay to other peers |
| `ClipboardBegin` / `ClipboardChunk` | Reassemble a chunked payload, then as above |
| `ScreenLayoutUpdate` | CRDT merge, persist, notify UI, relay if changed |
| `RestartRequest` | Re-exec daemon |
| `ShowDebugPanel` | Push `DaemonEvent::ShowDebugPanel` to UI |
| `FileOffer/Accept/Chunk/Complete` | File transfer state machine |

---

## Key Constants

| Constant | Value | Location |
|----------|-------|----------|
| Default port | 29800 | `config.rs` |
| Heartbeat interval | 2s | `main.rs` |
| Peer timeout | 6s | `connection.rs` |
| Edge poll interval | 16ms | `main.rs` |
| Edge deadzone | 5px | `edge.rs` |
| Edge debounce | 250ms | `main.rs` |
| Max wire frame | 10MB | `codec.rs` |
| File chunk size | 64KB | `transfer/sender.rs` |
| Reconnect delay | 3s | `main.rs` |
| UI reconnect delay | 3s | `ipc-bridge.ts` |
| SVG fixed scale | 7.5 | `ScreenArrangement.tsx` |
| Uniform screen size | 1920×1080 | `ScreenArrangement.tsx` |

## File Map

```
daemon/src/
├── main.rs                 # Coordinator: single tokio::select! loop
├── config.rs               # TOML config (<config dir>/)
├── net/
│   ├── mod.rs
│   ├── protocol.rs         # WireMessage enum (bincode)
│   ├── codec.rs            # Length-prefixed bincode codec
│   ├── connection.rs       # PeerConnectionHandle (reader/writer tasks)
│   ├── server.rs           # TLS server (accept inbound)
│   └── client.rs           # TLS client (connect outbound)
├── ipc/
│   ├── mod.rs              # IPC server (Unix socket, JSON)
│   ├── protocol.rs         # UiRequest / DaemonEvent enums
│   └── handler.rs          # RequestHandler (fallback handlers)
├── screen/
│   ├── arrangement.rs      # CRDT ScreenArrangement (per-screen LWW)
│   └── edge.rs             # Edge detection algorithm
├── input/
│   ├── types.rs            # InputEvent, Modifiers, MouseButton
│   ├── capture.rs          # InputCapture trait
│   ├── inject.rs           # InputInjector trait
│   ├── macos.rs            # macOS CGEventTap implementation
│   ├── linux.rs            # Linux evdev/uinput implementation
│   ├── windows.rs          # Windows SendInput implementation
│   ├── visual.rs           # flash_screen(), enlarge_cursor_briefly()
│   └── keymap.rs           # Keycode mapping utilities
├── discovery/
│   └── service.rs          # mDNS registration & browsing
├── security/
│   └── ...                 # Ed25519 self-signed TLS, TOFU
├── clipboard/
│   └── ...                 # Clipboard sync with echo suppression
├── transfer/
│   ├── sender.rs           # File transfer sender
│   ├── receiver.rs         # File transfer receiver
│   └── progress.rs         # Transfer progress tracking
└── group/
    └── ...                 # Group membership state

ui/src/
├── main/
│   ├── index.ts            # Electron main: window, IPC handlers, tray
│   ├── daemon-lifecycle.ts # Spawn/stop daemon process
│   ├── ipc-bridge.ts       # Unix socket ↔ Electron IPC bridge
│   └── tray.ts             # System tray
├── preload/
│   └── index.ts            # contextBridge: window.daemon API
└── renderer/
    ├── main.tsx            # React entry point
    ├── App.tsx             # Root layout component
    ├── styles.css          # Global styles (dark theme)
    ├── store/
    │   └── index.ts        # Zustand store (single source of truth)
    ├── types/
    │   └── index.ts        # TypeScript types matching Rust IPC protocol
    ├── hooks/
    │   ├── useDaemonConnection.ts  # Event routing → store updates
    │   ├── useDiscovery.ts         # Device polling (5s interval)
    │   └── useGroups.ts            # Group management actions
    └── components/
        ├── ScreenArrangement.tsx   # SVG drag-and-drop layout canvas
        ├── DeviceDetail.tsx        # Slide-out device info panel
        ├── AuthDialog.tsx          # TOFU fingerprint verification modal
        ├── DeviceList.tsx          # Peer list (unused in current layout)
        ├── FileTransfer.tsx        # Transfer progress (unused in current layout)
        ├── GroupPanel.tsx          # Group management (unused in current layout)
        └── Settings.tsx            # Local device info (unused in current layout)
```
