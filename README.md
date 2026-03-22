# OpenKB-KVM

Software KVM switch that lets you share a keyboard and mouse across multiple computers over the local network — like Barrier/Synergy, built from scratch in Rust.

## How It Works

Move your cursor to the edge of one screen and it appears on the next machine. Keyboard and mouse input follow seamlessly. Clipboard text syncs automatically. Files can be sent between machines with drag-and-drop.

All traffic is encrypted over TLS with Trust-On-First-Use authentication. Peers discover each other automatically via mDNS — no configuration needed for basic LAN use.

## Documentation

| Document | Description |
|----------|-------------|
| [Architecture](docs/architecture.md) | System overview, coordinator loop, state variables, data flow diagrams |
| [Flow Diagrams](docs/flows.md) | Mermaid sequence diagrams for all major interactions |
| [Networking](docs/networking.md) | TLS connections, wire protocol, codec, connection lifecycle, heartbeat, daemon lifecycle |
| [Discovery](docs/discovery.md) | mDNS service registration, browsing, stale cleanup |
| [Focus & Input](docs/focus-and-input.md) | Edge detection, focus state machine, input capture/injection, visual feedback, keymap, escape hotkey, watchdog |
| [Screen Arrangement](docs/screen-arrangement.md) | CRDT design, write paths, merge algorithm, coordinate transforms, persistence, overlap detection, pruning |
| [Clipboard & File Transfer](docs/clipboard-and-transfer.md) | Clipboard sync, echo suppression, file transfer protocol (not yet wired) |
| [Security](docs/security.md) | Ed25519 TLS certificates, TOFU authentication (partially implemented), known peers |
| [IPC Protocol](docs/ipc.md) | Unix socket JSON protocol, UiRequest/DaemonEvent reference, handler routing |
| [Configuration](docs/configuration.md) | Config file format, saved screens, paths, defaults, groups (partially implemented) |
| [UI](docs/ui.md) | Electron main process, daemon lifecycle, IPC bridge, system tray, Zustand store, React components |
| [Testing](docs/testing.md) | Unit tests (113), integration tests (37), simulation tool, test strategy |
| [Scripts](docs/scripts.md) | dev.sh, setup.sh, restart.sh, build, packaging |

## Architecture

- **Daemon** (`daemon/`) — Rust async service (single `tokio::select!` loop) handling input capture/injection, mDNS discovery, P2P TLS connections, screen edge detection, CRDT arrangement sync, clipboard sync, and file transfer.
- **UI** (`ui/`) — Electron + Vite + React + Zustand frontend for configuration and status display, communicating with the daemon over a Unix domain socket.

## Prerequisites

- Rust toolchain (stable)
- Node.js 18+
- On Linux: `libevdev` headers (`sudo apt install libevdev-dev`)

## Setup

```bash
bash scripts/setup.sh
```

## Running (Development)

```bash
bash scripts/dev.sh
```

Starts the daemon and Electron UI together. Press Ctrl+C to stop both.

## Running Tests

```bash
# All daemon tests (unit + integration)
cargo test --manifest-path daemon/Cargo.toml

# Unit tests only (faster)
cargo test --manifest-path daemon/Cargo.toml --lib

# Integration tests only
cargo test --manifest-path daemon/Cargo.toml --test '*'

# UI
cd ui && npm test
```

## Project Structure

```
daemon/
  src/
    main.rs       # Coordinator: single tokio::select! loop
    config.rs     # TOML configuration (~/.config/openkb-kvm/)
    net/          # TLS P2P networking, wire protocol (bincode), codec
    screen/       # Screen arrangement CRDT & edge detection
    input/        # Platform input capture & injection (macOS, Linux, Windows)
    discovery/    # mDNS service discovery (mdns-sd)
    group/        # Group membership management
    transfer/     # File transfer (sender, receiver, progress tracking)
    ipc/          # Unix socket JSON IPC with the UI
    security/     # TLS certificates (rcgen) & TOFU peer auth
    clipboard/    # Clipboard synchronization with echo suppression
  tests/          # Integration tests
ui/
  src/
    main/         # Electron main process, daemon lifecycle, IPC bridge
    preload/      # contextBridge: window.daemon API
    renderer/     # React + Zustand store + components
docs/             # Architecture & protocol documentation
scripts/
  setup.sh        # One-time setup
  dev.sh          # Development launcher
  restart.sh      # Clean restart helper (clean/status/force)
  build-daemon.sh # Release build
  package-all.sh  # Full packaging
```
