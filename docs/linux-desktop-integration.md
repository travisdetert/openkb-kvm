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
    D->>D: socketpair(); keep one end
    D->>B: org.openkb.KVM.Shell1.Open(h: the other end)
    B->>E: Open() from :1.42, with the fd
    E->>E: caller pid → /proc/pid/exe == installed daemon?
    alt not the daemon
        E-->>D: error AccessDenied
    else the daemon
        E-->>D: reply: protocol version
        Note over D,E: from here: private socket only
        E->>D: zones (monitor rectangles), again on every monitor change
        D->>E: edges [left,right,top,bottom] · enabled(on) · release(x,y)
        E->>D: hit(x,y), once per press against an edge
    end
```

- **The gate is the caller's executable.** The extension asks the bus for
  the caller's process ID (`GetConnectionUnixProcessID`) and requires
  `/proc/<pid>/exe` to be the installed daemon
  (`~/.local/share/openkb-kvm/app/…/openkb-kvm-daemon` or the `.deb`'s
  `/opt/OpenKB-KVM/…`). A token alone would not do: a bus monitor could read
  it. *Known gap:* a process ID can be reused between the call and the check;
  `GetConnectionCredentials`' `ProcessFD` would close that and is not used
  yet.
- **One client.** A second `Open()` replaces the first connection (a daemon
  restart). Nothing else can hold the socket.
- **Messages** are newline-delimited JSON over the socket, small and
  versioned (`{"v":1,"t":...}`): `zones` and `hit` from the extension;
  `edges`, `enabled` (off while a peer drives this machine, ADR 0031) and
  `release` (put the pointer back at x, y) from the daemon. No keystrokes:
  forwarded input is still read from evdev.
- **Fallback.** If `Open()` fails or the name is absent, the daemon uses the
  portal path exactly as today — unless the extension already served this
  run (below).
- **Staying up** ([ADR 0053](adr/0053-input-capture-recovers-on-its-own.md)).
  The extension stays enabled at the lock screen (`session-modes: ["user",
  "unlock-dialog"]`), so locking does not drop the connection. If the
  connection closes anyway (a shell restart, an update), the daemon asks
  again every ≤ 10 s; it does not fall back to the portal, whose Allow
  dialog would answer a gap that heals in seconds.

## Milestones

1. **No prompt:** barriers through the extension. The daemon prefers it and
   falls back to the portal. *Correction (2026-11-20):* this was listed as
   verified on GNOME 50, but the extension had never connected — it called
   `Gio.SocketConnection.factory_create_connection`, which GJS does not
   expose (the call lives on the socket:
   `socket.connection_factory_create_connection()`). Fixed; the socket path
   is checked against GNOME Shell 50.1 / gjs 1.88. End to end it is
   verified only once the fixed extension has loaded at a login.
2. **No uinput grant:** injection through Mutter's virtual devices.
3. **No X11 helper:** the arrival and locate flash drawn by the extension.
4. **Drags:** start a native drag on the driven machine (cross-machine
   drag-and-drop).

## Installing

GNOME loads a new extension only at login on Wayland, so the first install
needs one log out and in. The extension ships in the `.deb` and AppImage
and is enabled by the installer. Publishing to extensions.gnome.org (reviewed)
is a separate, later decision.
