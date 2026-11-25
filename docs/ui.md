# UI (Electron + React)

The UI is an Electron application with a React renderer, Zustand state management, and a Unix socket bridge to the daemon.

## Process Architecture

```mermaid
graph TB
    subgraph Electron["Electron Process"]
        Main["Main Process<br/>(index.ts)"]
        DL["daemon-lifecycle.ts"]
        IB["IpcBridge"]
        Tray["System Tray"]
        Preload["Preload Script<br/>(contextBridge)"]
    end

    subgraph Renderer["Renderer Process"]
        App["App.tsx"]
        Store["Zustand Store"]
        Hook["useDaemonConnection"]
        SA["ScreenArrangement"]
        DD["DeviceDetail"]
        Auth["AuthDialog"]
    end

    Main -->|spawns| DL
    Main -->|creates| IB
    Main -->|creates| Tray
    Main -->|Electron IPC| Preload
    Preload -->|contextBridge| Hook
    Hook -->|updates| Store
    Store -->|selectors| App
    App --> SA
    App --> DD
    App --> Auth
    IB -->|Unix socket| Daemon["Rust Daemon"]
```

## Main Process

Source: `ui/src/main/index.ts`

### Startup Sequence

1. `app.whenReady()` fires
2. `startDaemon()` — spawns daemon process, waits for socket
3. `createWindow()` — creates BrowserWindow (fullscreen, 1024x768 min)
4. `IpcBridge` connects to daemon Unix socket
5. `createTray()` — creates system tray icon

**Tray-first (ADR 0012).** Closing the window hides it on every platform; only
the tray's **Quit** exits. On macOS the Dock icon shows only while the window is
open (`LSUIElement` in the packaged app). A second launch focuses the running
copy (single-instance lock) instead of starting another daemon. The tray menu's
**Start at Login** checkbox reads and writes the OS setting directly
(`login-item.ts`: a macOS Login Item, or `~/.config/autostart/openkb-kvm.desktop`
on Linux) and is disabled in a dev build. A login launch (`--hidden`, or
`wasOpenedAtLogin` on macOS) starts in the tray with no window.

**Being controlled is never invisible** (security plan 1.4). While another
machine drives this one, the tray shows it: "◀ name" beside the icon in the
macOS menu bar, the tooltip, and a "Being controlled by …" line at the top of
the menu (`control-indicator.ts`, from the daemon's `ControlledBy` event). It
clears the moment control ends. No notification per crossing — crossings are
constant.

The **app icon** (dock, window, installers) is `ui/build/`, generated from the
`mark-connected` variant of the brand library, installed by
`scripts/build-icon.mjs` (ADR 0009). Packaged builds take it
from electron-builder's `build/` resources; running from source, the main
process sets it on the window and — on macOS — the dock.
6. Bridge forwards events between daemon and renderer

### Window Behavior

| Platform | Close Button | Quit |
|----------|-------------|------|
| macOS | Minimizes to tray (hides window) | Cmd+Q or tray menu "Quit" |
| Linux/Windows | Closes window, stops daemon, quits app | Close button |

On macOS, an `isQuitting` flag distinguishes between "close to tray" and "actually quit". The `before-quit` event sets this flag.

### Signal Handling

The main process registers handlers for clean shutdown on unexpected termination:

| Signal | Action |
|--------|--------|
| `SIGINT` | Disconnect IPC, stop daemon sync, exit 0 |
| `SIGTERM` | Disconnect IPC, stop daemon sync, exit 0 |
| `SIGHUP` | Disconnect IPC, stop daemon sync, exit 0 |
| `uncaughtException` | Log error, disconnect IPC, stop daemon sync, exit 1 |
| `unhandledRejection` | Log error, disconnect IPC, stop daemon sync, exit 1 |

### IPC Routing

```
Renderer -> ipcRenderer.invoke('daemon-request', req) -> Main -> IpcBridge.send(req) -> Daemon
Daemon -> IpcBridge.emit('event', parsed) -> Main -> webContents.send('daemon-event', event) -> Renderer
```

Two IPC channels from main to renderer:
- `daemon-event` — forwarded daemon events (JSON)
- `daemon-connection` — connection status changes (`{ connected: boolean }`)

## Daemon Lifecycle

Source: `ui/src/main/daemon-lifecycle.ts`

### Binary Resolution

| Mode | Path |
|------|------|
| Development | `<project_root>/target/debug/openkb-kvm-daemon` |
| Production | `<resources>/bin/openkb-kvm-daemon` |

Dev mode walks up from `ui/` to the project root to find the cargo build output.

### Isolated mode

`OPENKB_KVM_ISOLATED=<dir>` runs the app beside an installed copy without
touching it: the daemon gets `--socket <dir>/daemon.sock --config-dir
<dir>/config --port 29899 --no-discovery`, the app uses `<dir>/userData` for
its app data (where the single-instance lock lives), and no other daemon is
killed at startup. Without it, a dev launch stops every running
`openkb-kvm-daemon` — including the installed app's — and, sharing the
installed app's app-data folder, defers to it and exits. `npm run screenshots`
uses this (docs/scripts.md).

The flash overlays (ADR 0020) are created after the main window has loaded, so
the main window is always the app's first page.

On GNOME under Wayland the overlays live in a separate **X11 helper** process
instead (`ui/src/main/flash-helper.ts`, [ADR 0030](adr/0030-x11-overlay-helper-on-wayland.md)):
a native Wayland window cannot stay above others, so the cue played under the
focused window. The app re-runs itself with `--okb-flash-helper
--ozone-platform=x11` and sends each cue as a display index plus fractions of
that display (`flash-cue.ts`), so XWayland's scaled coordinates never matter.

### Startup Procedure

```mermaid
flowchart TD
    A["startDaemon()"] --> B{"Socket exists?"}
    B -->|Yes| C{"Socket alive?\n(test connect)"}
    C -->|Yes| D["Skip spawn\n(daemon already running)"]
    C -->|No| E["Stale socket"]
    B -->|No| E
    E --> F["pkill -f openkb-kvm-daemon"]
    F --> G["Wait 300ms"]
    G --> H{"Binary exists?"}
    H -->|No| I["Error (with dev/prod hint)"]
    H -->|Yes| J["Delete stale socket"]
    J --> K["spawn(daemon, [],\nRUST_LOG=openkb_kvm_daemon=info)"]
    K --> L["Pipe stdout/stderr\nto console"]
    L --> M["waitForSocket()\n(poll 200ms, timeout 5s)"]
    M --> N["Daemon ready"]
```

### Shutdown

**Async** (`stopDaemon`): sends `SIGTERM`, waits up to 3 seconds, then sends `SIGKILL` if still running.

**Sync** (`stopDaemonSync`): used in signal handlers where async is not possible. Sends `SIGTERM`, busy-waits up to 2 seconds, then sends `SIGKILL`.

### Constants

| Constant | Value |
|----------|-------|
| `SOCKET_WAIT_MS` | 5000 ms |
| `SOCKET_POLL_MS` | 200 ms |
| `RUST_LOG` default | `openkb_kvm_daemon=info` |
| Force-kill timeout | 3000 ms (async), 2000 ms (sync) |
| Stale cleanup delay | 300 ms |

## IPC Bridge

Source: `ui/src/main/ipc-bridge.ts`

Connects to the daemon's Unix socket with newline-delimited JSON.

### Features

- **Auto-reconnect**: on disconnect, retries every 3 seconds (fixed interval, no backoff)
- **Auto-status**: sends `GetStatus` immediately after connecting
- **Line buffering**: handles split TCP segments by accumulating partial lines in a buffer
- **Parse error resilience**: malformed JSON lines are logged and skipped

### Socket Path

Resolved in order: `$XDG_RUNTIME_DIR` > `/run/user/<uid>` (Linux only) > `os.tmpdir()`

Appended with `openkb-kvm.sock`.

## System Tray

Source: `ui/src/main/tray.ts`

- 22x22 px template icon (procedurally generated "K" shape)
- Template image adapts to macOS light/dark menu bar automatically
- Click: show and focus the main window
- Context menu: "Show Config" and "Quit"
- Destroyed on `before-quit`

## Preload Script

Source: `ui/src/preload/index.ts`

Exposes `window.daemon` API to the renderer via `contextBridge`:

```typescript
interface DaemonAPI {
  sendRequest(request: any): Promise<{ ok?: boolean; error?: string }>;
  getStatus(): Promise<{ connected: boolean }>;
  onDaemonEvent(callback: (event: any) => void): () => void;      // returns unsubscribe
  onConnectionChange(callback: (status) => void): () => void;      // returns unsubscribe
}
```

Both event listeners return unsubscribe functions for cleanup.

## Zustand Store

Source: `ui/src/renderer/store/index.ts`

Single store with all application state. Components read via selectors — no prop drilling.

| State | Type | Updated By |
|-------|------|-----------|
| `daemonConnected` | `boolean` | `daemon-connection` IPC |
| `status` | `DaemonStatus \| null` | `Status` event |
| `peers` | `Map<string, PeerInfo>` | `PeerDiscovered`, `PeerConnected`, `PeerDisconnected`, `PeerLost`, `DeviceList` |
| `screens` | `ScreenRect[]` | `ArrangementUpdated` |
| `transfers` | `Map<string, FileTransferProgress>` | `FileTransferProgress`, `FileTransferComplete` |
| `authRequests` | `AuthRequest[]` (`machine_id, hostname, fingerprint, pairing_code?, key_changed?`) | `PeerAuthRequest` |
| `focusState` | `string` | `FocusChanged` |
| `selectedDevice` | `string \| null` | Click on screen, `ShowDebugPanel` |
| `lastError` | `string \| null` | `Error` event |

## Event Routing Hook

Source: `ui/src/renderer/hooks/useDaemonConnection.ts`

The `useDaemonConnection` hook:
1. On mount, checks initial connection status
2. If connected, sends `GetStatus` and `GetDevices` requests
3. Subscribes to `daemon-connection` changes (re-sends `GetStatus` on reconnect)
4. Subscribes to `daemon-event` and routes each event type to the appropriate store action:

| DaemonEvent | Store Action |
|-------------|-------------|
| `Status` | `setStatus(payload)` |
| `PeerDiscovered` | `addPeer(payload)` |
| `PeerLost` | `updatePeer(id, { connected: false })` |
| `PeerConnected` | `addPeer({ ...payload, connected: true })` |
| `PeerDisconnected` | `updatePeer(id, { connected: false })` |
| `PeerAuthRequest` | `addAuthRequest(payload)` |
| `FileTransferProgress` | `updateTransfer(payload)` |
| `FileTransferComplete` | `removeTransfer(transfer_id)` |
| `Error` | `setError(message)` |
| `DeviceList` | `setPeers(devices)` |
| `ArrangementUpdated` | `setScreens(screens)` |
| `FocusChanged` | `setFocusState(focus)` |
| `ShowDebugPanel` | `setSelectedDevice(local machine_id)` |
| `Pong` | (no-op) |

## React Components

```
App
+-- <header> -- status bar (connection indicator, hostname)
+-- <div.main-content>
|   +-- ScreenArrangement -- SVG drag-and-drop layout canvas
|   +-- DeviceDetail -- slide-out right panel
+-- AuthDialog -- TOFU fingerprint verification modal (conditional)
```

### ScreenArrangement

Source: `ui/src/renderer/components/ScreenArrangement.tsx`

SVG canvas for arranging screens with drag-and-drop.

**Rendering:**
- Fixed-scale viewport: `FIXED_SCALE = 7.5` logical units per CSS pixel
- Screens render and snap at their **real** resolution. Positions are real desktop coordinates, so the drawing has to use real geometry — an earlier uniform `1920x1080` rendering snapped a screen flush against a 1920-wide box and then sent real widths, which overlapped any screen that wasn't exactly 1920 wide (a 2048-wide studio overlapped its neighbour by 128 px and the edge never crossed)
- Actual resolution (`realWidth x realHeight`) is displayed as a label
- Local screen labeled with hostname, remote screens with peer hostname

**Edge Indicators:**
- Orange lines drawn at pixel-perfect adjacencies between screens
- Thickness: `EDGE_THICKNESS = 20` logical pixels
- Dynamically computed from overlapping screen edges

**Focus Flash:**
- When `focusState` changes, the focused screen gets a `.focus-flash` CSS class for 600ms
- Provides visual feedback showing which screen has input focus

**Drag and Drop:**
- Click vs drag threshold: 5px movement
- Click (< 5px) selects the device (opens DeviceDetail panel)
- Drag (>= 5px) moves the screen(s)

**Screen Locking:**
- Each screen can be locked or unlocked via a toggle
- Lock icon shows current state

**Connected Group Drag:**
- Dragging a locked screen flood-fills all transitively adjacent locked screens
- Unlocked screens act as barriers (block adjacency traversal)
- The entire connected group moves together

**Snap to Edge:**
- On drop, `snapGroupToEdges()` snaps the group to the nearest edge of any non-group screen
- Sends `UpdateArrangement` IPC request with updated positions

### CaptureAccessBanner

Source: `ui/src/renderer/components/CaptureAccessBanner.tsx`, with
`ui/src/main/capture-access.ts` (notification + tray line). Shown on GNOME
until input capture is granted: while waiting it points at the dialog that may
be hidden behind other windows; after a dismissal it offers **Ask again**
(`RequestCaptureAccess`). Never shown where access is simply granted
([ADR 0027](adr/0027-make-the-gnome-consent-visible.md)). When access that was
granted stays lost for 30 s, one notification says sharing stopped and offers
to try now — once per loss, not per retry; shorter gaps are the daemon's own
retry healing them ([ADR 0053](adr/0053-input-capture-recovers-on-its-own.md)).

### DeviceDetail

Source: `ui/src/renderer/components/DeviceDetail.tsx`

Slide-out panel on the right side showing details for the selected device:

- **Header**: hostname, machine ID (truncated)
- **Connection**: address and status (remote peers only)
- **Resolution**: screen dimensions
- **Normalize machines** (this machine only, `Normalize.tsx`): *Match physical size* and *Match cursor size* switches, with this machine's measured density and cursor size ([ADR 0023](adr/0023-normalize-machines.md))
- **Pointer** (peers only): speed slider 0.5–2×, sent as `SetPointerSpeed` when released; the peer's density, and the factor motion to it is multiplied by
- **File Transfers**: inline progress bars for active transfers (filtered by selected device)
- **Debug**: "Show Debug Panel on All Peers" button (broadcasts `BroadcastShowDebugPanel`)

Closes when clicking outside or pressing the X button.

### AuthDialog

Source: `ui/src/renderer/components/AuthDialog.tsx`

Modal dialog for TOFU fingerprint verification. Appears when `authRequests` is non-empty. Shows peer hostname and fingerprint, with Accept/Reject buttons.

> **Note**: The accept/reject actions send `AcceptPeer`/`RejectPeer` IPC requests, but these are not yet handled by the coordinator (see [Security](security.md)).

### Other Components (built but unused)

| Component | Purpose |
|-----------|---------|
| `DeviceList` | Peer list with connection status |
| `FileTransfer` | Transfer progress display |
| `Settings` | Local device info |

These were part of an earlier UI layout and may be reintegrated in the future.

## Theme

Dark and light, both from one token layer: every colour in
`src/renderer/styles.css` is a CSS custom property on `:root`, and a theme is a
different set of values (hover and chip tints use `--tint-rgb`, white on dark and
black on light). The OS preference (`prefers-color-scheme`) decides by default.
The header's **Theme** button cycles System → Light → Dark; a forced choice
stamps `data-theme` on `<html>`, which beats the OS preference in both
directions. The choice is stored in `localStorage` (`okb.theme`) and applied by
an inline script in `index.html` before first paint. Body text meets WCAG AA
(4.5:1) on every background in both themes — the dark danger red was raised
from 3.6:1 on cards to 5.0:1.

## First run

With the daemon connected and no peer yet, the arrangement shows a hint
(`NoPeersHint`): peers appear by themselves once OpenKB-KVM runs on another
machine, and what to check if one does not (same network, the app running on
both, TCP 29800 and mDNS UDP 5353 open). It disappears when a peer appears.

