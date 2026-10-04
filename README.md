# OpenKB-KVM

Software KVM switch that lets you share a keyboard and mouse across multiple computers over the local network — like Barrier/Synergy, built from scratch in Rust.

| Dark | Light |
|---|---|
| ![OpenKB-KVM on first run, dark theme](docs/screenshots/main-no-peers-dark.png) | ![OpenKB-KVM on first run, light theme](docs/screenshots/main-no-peers-light.png) |

| Pairing: both machines show the same code | A paired device, with Forget device |
|---|---|
| ![Pairing dialog with a six-digit code](docs/screenshots/pairing-dark.png) | ![A paired device's panel](docs/screenshots/paired-device-panel-light.png) |

*Regenerate with `npm run screenshots` and `npm run screenshots:pairing` (see [docs/scripts.md](docs/scripts.md#screenshots)).*

## How It Works

Push your cursor through the edge of one screen and it appears on the next machine — a deliberate push, so reaching for a menu bar never sends your keyboard away. Keyboard and mouse input follow, a soft glow and a ring close in on the cursor where it lands, and the machine you left hides its cursor. Clipboard text and images sync silently in the background, so a paste never waits. Files can be sent between machines with drag-and-drop.

All traffic is encrypted over TLS 1.3, and every peer proves it holds its key. The first time two machines meet, both show the same six-digit pairing code — if the codes differ, someone is in between — and **input is never forwarded to or injected from an unpaired peer**. Security posture and open work: [SECURITY.md](SECURITY.md). Peers discover each other automatically via mDNS — no configuration needed for basic LAN use.

## Platform Support

| Capability | macOS | Linux (X11) | Windows |
|------------|:-----:|:-----------:|:-------:|
| Keyboard/mouse capture & injection | ✅ | ✅ | ✅ |
| Edge crossing & screen arrangement | ✅ | ✅ | ✅ |
| Clipboard sync | ✅ | ✅ | ✅ |
| Focus reclaim (touch local input to take back control) | ✅ | ✅ | ✅ |
| File transfer | ✅ | ✅ | ✅ |
| Daemon ↔ UI IPC | Unix socket | Unix socket | named pipe |
| Arrival / locate cue at the pointer (drawn by the app) | ✅ | ✅ | ✅ |

The arrival and locate cues are drawn at the pointer by the app's own overlay windows on every OS (ADR 0020, ADR 0024); on Wayland, where the app cannot read the pointer, the daemon tells it where it placed the cursor.
Linux works on both X11 and Wayland. On Wayland, edges are detected through the
desktop's **InputCapture portal** (GNOME 45+, KDE Plasma 6.1+), which asks you to
**Allow** input capture each time the daemon starts — see
[ADR 0007](docs/adr/0007-wayland-edges-via-input-capture-portal.md).

## First-Run Permissions

- **macOS** — grant the app **Accessibility** and **Input Monitoring** in
  *System Settings → Privacy & Security* (required to capture and inject input).
- **Linux** — the `.deb` grants the logged-in user `/dev/uinput` for injection.
  Wayland captures through the desktop portal (click **Allow**); X11 capture also
  needs the `input` group and `packaging/99-openkb-kvm.rules`, which
  `scripts/setup.sh` installs. Log out and back in for group membership to apply.
- **Windows** — no special permissions; the low-level input hooks run without
  administrator rights.

## Documentation

| Document | Description |
|----------|-------------|
| [Architecture](docs/architecture.md) | System overview, coordinator loop, state variables, data flow diagrams |
| [Flow Diagrams](docs/flows.md) | Mermaid sequence diagrams for all major interactions |
| [Networking](docs/networking.md) | TLS connections, wire protocol, codec, connection lifecycle, heartbeat, daemon lifecycle |
| [Discovery](docs/discovery.md) | mDNS service registration, browsing, stale cleanup |
| [Focus & Input](docs/focus-and-input.md) | Edge detection, focus state machine, input capture/injection, visual feedback, keymap, escape hotkey, watchdog |
| [Screen Arrangement](docs/screen-arrangement.md) | The layout document: versions, the derived local view, auto-placement, sync, migration |
| [Clipboard & File Transfer](docs/clipboard-and-transfer.md) | Clipboard sync, echo suppression, file transfer protocol |
| [Security](docs/security.md) | Ed25519 TLS certificates, enforced TOFU authentication, known peers |
| [IPC Protocol](docs/ipc.md) | Unix-socket / named-pipe JSON protocol, UiRequest/DaemonEvent reference, handler routing |
| [Configuration](docs/configuration.md) | Config file format, saved screens, paths, defaults |
| [UI](docs/ui.md) | Electron main process, daemon lifecycle, IPC bridge, system tray, Zustand store, React components |
| [Testing](docs/testing.md) | 500+ daemon unit + integration tests, UI store tests (Vitest), simulation tool, test strategy |
| [Releasing and installing](docs/releasing.md) | Standalone installers, GitHub Releases, signing secrets |
| [Scripts](docs/scripts.md) | dev.sh, setup.sh, restart.sh, build, packaging |

## Architecture

- **Daemon** (`daemon/`) — Rust async service (single `tokio::select!` loop) handling input capture/injection, mDNS discovery, P2P TLS connections, screen edge detection, layout sync, clipboard sync, and file transfer.
- **UI** (`ui/`) — Electron + Vite + React + Zustand frontend for configuration and status display, communicating with the daemon over a Unix domain socket (a named pipe on Windows).

## Prerequisites

- Rust toolchain (stable)
- Node.js 22.12+ (Electron 44 requires it)
- On Linux: xcb headers for clipboard support
  (`sudo apt install libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev`)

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
npm test --workspace ui
```

## Installing

Download the installer for each machine from the GitHub Release — no repo, Rust
or Node needed. See [Releasing and installing](docs/releasing.md) for the files,
the per-OS steps, and how a release is cut.

## Building Installers

```bash
# Install this checkout as the machine's app (development fleet)
bash scripts/install-app.sh

# Local: produces a per-OS installer in ui/release/
npm run package
```

CI builds and tests the daemon and UI on macOS, Linux, and Windows for every push
(`.github/workflows/ci.yml`). Pushing a `vX.Y.Z` tag to the GitHub mirror runs
`.github/workflows/release.yml`, which packages macOS arm64 and x64 (`.dmg`/`.zip`),
Linux (`.deb`/`.AppImage`) and Windows (NSIS `.exe`) and attaches them to a GitHub
Release. The Mac builds are Developer ID-signed and notarised when the signing
secrets are set — see [docs/releasing.md](docs/releasing.md) and
[ADR 0014](docs/adr/0014-standalone-installers-from-github-releases.md).

## Project Structure

```
daemon/
  src/
    main.rs       # Coordinator: single tokio::select! loop
    config.rs     # TOML configuration (<config dir>/)
    net/          # TLS P2P networking, wire protocol (bincode), codec
    screen/       # Screen layout document & edge detection
    input/        # Platform input capture & injection (macOS, Linux, Windows)
    discovery/    # mDNS service discovery (mdns-sd)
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
