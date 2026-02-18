# OpenKB-KVM Flow Diagrams

## 1. Peer Discovery & Connection

```mermaid
sequenceDiagram
    participant D1 as Daemon A
    participant mDNS as mDNS (LAN)
    participant D2 as Daemon B

    Note over D1: Start: generate/load TLS cert,<br/>compute SHA-256 fingerprint

    D1->>mDNS: Register _openkb-kvm._tcp.local.<br/>(machine_id, port, group_id)
    D2->>mDNS: Register _openkb-kvm._tcp.local.
    D2->>mDNS: Browse _openkb-kvm._tcp.local.
    mDNS-->>D2: Resolved: Daemon A (host, port, machine_id)
    D2->>D1: TCP connect (set nodelay)
    D1-->>D2: Accept connection

    D2->>D1: Hello {machine_id, hostname,<br/>screen_width, screen_height,<br/>cert_fingerprint, group_id}
    D1->>D2: HelloAck {machine_id, hostname,<br/>screen_width, screen_height,<br/>cert_fingerprint}

    loop Heartbeat (every few seconds)
        D1->>D2: Ping(timestamp)
        D2->>D1: Pong(timestamp)
    end

    Note over D1,D2: Connection alive if last<br/>heartbeat < 6 seconds ago
```

## 2. Input Forwarding & Focus Switch

```mermaid
flowchart TD
    A[Cursor moves on Machine A] --> B{detect_edge_hit}
    B -->|Cursor in center| C[No action]
    B -->|Within 5px of edge| D{Adjacent screen<br/>on that edge?}
    D -->|No| C
    D -->|Yes| E[Compute entry point<br/>on target screen]

    E --> F[Send FocusEnter to Machine B<br/>with entry coords + clipboard]
    F --> G[Grab local input]
    G --> H[Forward Input events<br/>to Machine B]

    H --> I{Edge hit detected<br/>on Machine B?}
    I -->|No| H
    I -->|Yes, back to A| J[Send FocusLeave]
    J --> K[Release local input grab]
```

```mermaid
sequenceDiagram
    participant Cap as Input Capture (A)
    participant Edge as Edge Detector
    participant Net as Network
    participant Inj as Input Injector (B)

    Cap->>Edge: cursor at (1916, 500)
    Edge->>Edge: x >= 1920 - 5 → Right edge
    Edge->>Edge: Find adjacent screen on right
    Edge-->>Net: EdgeHit {Right, "machineB", entry_x, entry_y}

    Net->>Inj: FocusEnter {x, y, clipboard_text}
    Inj->>Inj: warp_cursor(x, y)

    Cap->>Cap: grab() — intercept all local input
    loop While controlling remote
        Cap->>Net: Input(MouseMove {dx, dy})
        Net->>Inj: inject(MouseMove {dx, dy})
        Cap->>Net: Input(KeyDown {keycode, modifiers})
        Net->>Inj: inject(KeyDown {keycode, modifiers})
    end

    Note over Cap: Cursor hits edge back to local
    Cap->>Net: FocusLeave
    Cap->>Cap: release() — resume local input
```

## 3. File Transfer

```mermaid
sequenceDiagram
    participant UI as UI (Sender)
    participant S as Sender Daemon
    participant R as Receiver Daemon

    UI->>S: SendFile {peer_id, path}
    S->>S: prepare_file(path)<br/>Read file, compute SHA-256

    S->>R: FileOffer {transfer_id, filename,<br/>size, sha256}
    R->>R: Prompt user / auto-accept

    alt Accepted
        R->>S: FileAccept {transfer_id}
        R->>R: Create FileReceiver<br/>(open file, init hasher)

        loop 64KB chunks
            S->>R: FileChunk {transfer_id, offset, data}
            R->>R: write_chunk(data)<br/>update SHA-256 hasher
            Note over R: Track TransferProgress<br/>(bytes_transferred / bytes_total)
        end

        S->>R: FileComplete {transfer_id}
        R->>R: finalize()<br/>Verify SHA-256 & size match

    else Rejected
        R->>S: FileReject {transfer_id}
    end
```

## 4. IPC (UI ↔ Daemon)

```mermaid
sequenceDiagram
    participant UI as Electron UI
    participant Sock as Unix Socket
    participant IPC as IPC Server
    participant H as RequestHandler
    participant BC as Broadcast Channel

    UI->>Sock: connect(socket_path)
    Sock-->>UI: connected
    UI->>IPC: GetStatus (JSON + newline)
    IPC->>H: handle(GetStatus)
    H->>BC: DaemonStatus {machine_id,<br/>hostname, connected_peers}
    BC-->>IPC: broadcast to all clients
    IPC-->>UI: Status event (JSON + newline)

    Note over UI,IPC: Newline-delimited JSON protocol

    par UI sends requests
        UI->>IPC: CreateGroup {name}
        IPC->>H: handle(CreateGroup)
        H->>BC: GroupUpdated {id, name, members}
    and Daemon pushes events
        Note over H: Peer discovered via mDNS
        H->>BC: PeerDiscovered {machine_id, hostname}
        BC-->>IPC: broadcast
        IPC-->>UI: PeerDiscovered event
    end

    UI->>IPC: AcceptPeer {machine_id, fingerprint}
    Note over H: TOFU — trust on first use

    opt Disconnect
        UI--xSock: socket close
        UI->>UI: schedule reconnect (3s)
    end
```

## 5. Daemon Startup & Main Loop

```mermaid
flowchart TD
    A[Load Config<br/>machine_id, port, socket_path] --> B[Create channels<br/>ui_request, broadcast]
    B --> C[Spawn IPC Server<br/>bind Unix socket]
    C --> D[Create RequestHandler]
    D --> E{tokio::select!}

    E -->|UI request received| F[handler.handle request]
    F --> E
    E -->|Ctrl+C| G[Clean up socket file]
    G --> H[Exit]
```

## 6. Screen Arrangement & Merge

```mermaid
flowchart LR
    subgraph Local [Local Arrangement clock=2]
        L1["Screen A (0,0)"]
        L2["Screen B (1920,0)"]
    end

    subgraph Remote [Remote Arrangement clock=5]
        R1["Screen A (0,0)"]
        R2["Screen C (1920,0)"]
    end

    Remote -->|"merge(): remote clock 5 > local clock 2"| Result

    subgraph Result [Merged Arrangement clock=5]
        M1["Screen A (0,0)"]
        M2["Screen C (1920,0)"]
    end
```
