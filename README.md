# OpenKB-KVM

Software KVM switch that lets you share a keyboard and mouse across multiple computers over the local network.

## Architecture

- **Daemon** (`daemon/`) — Rust service handling input capture/injection, mDNS discovery, peer-to-peer TLS connections, screen edge detection, clipboard sync, and file transfer.
- **UI** (`ui/`) — Electron + Vite frontend for configuration and status display, communicating with the daemon over a Unix domain socket (IPC).

## Prerequisites

- Rust toolchain (stable)
- Node.js 18+
- On Linux: `libevdev` headers (`sudo apt install libevdev-dev`)

## Setup

```bash
bash scripts/setup.sh
```

This installs Node dependencies and builds the daemon.

## Running (Development)

```bash
bash scripts/dev.sh
```

Starts the daemon and Electron UI together. Press Ctrl+C to stop both.

## Running Tests

```bash
# Daemon unit & integration tests
cargo test --manifest-path daemon/Cargo.toml

# UI (if applicable)
cd ui && npm test
```

## Project Structure

```
daemon/
  src/
    net/          # TLS networking, wire protocol, codec
    screen/       # Screen arrangement & edge detection
    input/        # Platform input capture & injection
    discovery/    # mDNS service discovery
    group/        # Group membership management
    transfer/     # File transfer (sender, receiver, progress)
    ipc/          # Unix socket IPC with the UI
    security/     # TLS certificates & peer auth
    clipboard/    # Clipboard synchronization
    config.rs     # Configuration
ui/
  src/            # Electron frontend
scripts/
  setup.sh        # One-time setup
  dev.sh          # Development launcher
```
