# 12. Install as a tray app that starts at login

Date: 2026-09-28

## Status

Accepted

## Context

The KVM ran on all three machines as a development build started by hand
(`npm start`): a debug daemon, a Vite dev server and an Electron window per
machine. A reboot, a logout, or closing the window on Linux (which quit the app)
took the machine out of the desk until someone opened a terminal. A KVM is the
definition of a utility that should simply be there — the portfolio's standing
rule is that such apps are tray-first and start at login through the OS.

Things that change once the app is packaged rather than run from source:

- **It is its own permission identity on macOS.** Accessibility and Input
  Monitoring (to capture and inject input) and Local Network (to reach peers)
  must be granted to *OpenKB-KVM.app*, not to the terminal. Without an
  `NSLocalNetworkUsageDescription` macOS may silently deny LAN access instead of
  asking.
- **Launch at login can only be registered by a packaged app** — from a dev
  build it registers the Electron helper.
- **Linux AppImages need FUSE 2**, which Ubuntu 25.10 does not install, and a
  `.deb` needs root.

## Decision

The installed app is **tray-first**, and **starting at login is an OS-owned,
opt-in setting**:

```mermaid
flowchart TD
    L{How was it launched?} -->|"at login<br/>(wasOpenedAtLogin / --hidden)"| T[Tray only — no window]
    L -->|by the user| W[Window + tray]
    W -->|close window| T
    T -->|"tray: Show Config"| W
    T -->|"tray: Start at Login ☑"| O["macOS: SMAppService Login Item<br/>Linux: ~/.config/autostart entry"]
    O -->|read back from the OS| T
    T -->|"tray: Quit"| Q[Stop daemon, exit]
```

- Closing the window hides it on every platform; only **Quit** exits. On macOS
  the Dock icon shows only while the window is open (`LSUIElement` in the
  packaged app).
- The tray menu has a **Start at Login** checkbox. Its state is always read back
  from the OS (`app.getLoginItemSettings()`, or the autostart file on Linux) —
  never stored separately. In a development build it is disabled.
- A login launch shows no window: `wasOpenedAtLogin` on macOS, a `--hidden`
  argument on Linux and Windows.
- `scripts/install-app.sh` builds a release package **from the machine's own git
  checkout** and installs it: `/Applications/OpenKB-KVM.app` on macOS (ad-hoc
  re-signed, which Apple Silicon requires after electron-builder edits the
  bundle), the unpacked app under `~/.local/share/openkb-kvm` with a desktop
  entry on Linux. Updating a machine is `git pull` and the same script.
- The macOS bundle declares `NSLocalNetworkUsageDescription` and
  `NSBonjourServices` for `_openkb-kvm._tcp`, so the permission is asked for.

## Alternatives considered

- **A LaunchAgent / systemd user service for the daemon.** Rejected: the daemon
  needs the GUI session (the event tap on macOS, the portal on Wayland), and a
  LaunchAgent is invisible in System Settings → Login Items, where users look.
- **AppImage on Linux.** Rejected for installation: it needs FUSE 2. It stays a
  distribution target.
- **Self-enrol at login on first run.** Rejected by the portfolio rule: the user
  opts in.

## Consequences

- **Positive:** the desk survives reboots; closing a window no longer removes a
  machine; one command installs or updates a machine from git.
- **Accepted cost — permissions on every rebuild (macOS).** The app is ad-hoc
  signed, and macOS ties Accessibility and Input Monitoring grants to the
  signature, which changes with every build. Each reinstall needs those two
  re-granted. A stable signing identity would remove this; it is a follow-up.
- **Accepted cost — Allow at every login on framework** (ADR 0007): GNOME's
  InputCapture portal cannot yet remember the grant.
- **Accepted cost — no Chromium sandbox on Linux.** The installed app starts
  with `--no-sandbox`: Chromium's sandbox needs either a root-owned setuid
  `chrome-sandbox` (sudo on every install) or unprivileged user namespaces,
  which Ubuntu's AppArmor blocks, and without either the app aborts at launch.
  The renderer only ever loads the app's own bundled page — no remote content —
  so the sandbox guards little here. The dev build always ran this way.
- **Dev and installed builds conflict** — same config directory, socket and
  port. Stop one before starting the other (`scripts/restart.sh clean` stops
  only the dev build).
