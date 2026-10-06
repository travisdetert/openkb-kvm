# Linux desktop integration

Decision: ADR 0052. This page holds the design of path 3, the **GNOME Shell
extension**.

## Why an extension

GNOME Shell *is* the compositor, and an extension is JavaScript running
inside it. It can do what the portal does, without a per-start prompt:
- pointer barriers at the screen edges (`Meta.Barrier`, `Layout.PressureBarrier`,
  the same machinery Ubuntu's dock uses);
- the exact pointer position (`global.get_pointer()`);
- a full input grab while driving another machine (`Main.pushModal`, the
  stage's `captured-event`).

Later milestones add:
- injection through Mutter's virtual devices
  (`seat.create_virtual_device()`), replacing uinput;
- drawing the arrival flash, replacing the X11 helper;
- starting drags.

## The channel, and why it is not D-Bus signals

Input carries keystrokes, passwords included. On the session bus, any
process of the same user can become a monitor and read all traffic. So input
**never travels on the bus**:

```mermaid
sequenceDiagram
    participant D as openkb-kvm daemon
    participant B as Session bus
    participant E as Extension (in gnome-shell)
    D->>B: org.openkb.KVM.Shell1.Open()
    B->>E: Open() from :1.42
    E->>E: caller pid → /proc/pid/exe == installed daemon?
    alt not the daemon
        E-->>D: error AccessDenied
    else the daemon
        E->>E: socketpair(); keep one end
        E-->>D: reply carries the other end (Unix fd)
        Note over D,E: from here: private socket only
        D->>E: SetEdges / Capture(on|off) / Warp(x,y)
        E->>D: EdgeHit · Motion · Button · Key · Scroll
    end
```

- **The gate is the caller's executable.** The extension asks the bus for
  the caller's process (`GetConnectionCredentials`: `ProcessFD` when the bus
  offers it, else `ProcessID`) and requires `/proc/<pid>/exe` to be the
  installed daemon (`~/.local/share/openkb-kvm/app/…/openkb-kvm-daemon` or
  the `.deb`'s `/opt/OpenKB-KVM/…`). A token alone would not do: a bus
  monitor could read it.
- **One client.** A second `Open()` replaces the first connection (a daemon
  restart). Nothing else can hold the socket.
- **Messages** are newline-delimited JSON over the socket, small and
  versioned (`{"v":1,...}`).
  - Daemon → extension: `SetEdges` (barrier segments with directions),
    `Capture` (grab on/off), `Warp`.
  - Extension → daemon: `EdgeHit` (point and edge), and while capturing,
    `Motion` (dx, dy), `Button`, `Key` (evdev code, pressed) and `Scroll`.
- **Fallback.** If `Open()` fails or the name is absent, the daemon uses the
  portal path exactly as today.

## Milestones

1. **No prompt:** barriers and capture through the extension. The daemon
   prefers it and falls back to the portal. Verified on GNOME 50.
2. **No uinput grant:** injection through Mutter's virtual devices.
3. **No X11 helper:** the arrival and locate flash drawn by the extension.
4. **Drags:** start a native drag on the driven machine (cross-machine
   drag-and-drop).

## Installing

GNOME loads a new extension only at login on Wayland, so the first install
needs one log out and in. The extension ships in the `.deb` and AppImage
and is enabled by the installer. Publishing to extensions.gnome.org (reviewed)
is a separate, later decision.
