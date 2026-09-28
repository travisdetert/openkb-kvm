# 7. Detect edges on Wayland with the InputCapture portal

Date: 2026-09-27

## Status

Accepted

## Context

The Linux adapter found the cursor with X11: `QueryPointer` for the 16 ms edge
poll, `WarpPointer` to place the cursor, the root window for the screen size.
The README said so plainly — "Linux targets X11; Wayland is not yet supported."

That stopped being a caveat when the framework laptop was upgraded to Ubuntu
25.10. GNOME 49 **has no X11 session at all** — logging into Xorg is no longer
an option — and under Wayland those calls go to Xwayland, which only knows where
the pointer is while it is over an X11 window. Anywhere else the position is
stale, so the edge poll never fires and a warp does nothing. The machine could
join the mesh but never hand the cursor off, and a cursor handed *to* it
appeared wherever it happened to be.

Wayland deliberately gives clients no global pointer position and no warp. The
sanctioned route is the `org.freedesktop.portal.InputCapture` portal: the client
registers **pointer barriers** along screen edges, the compositor fires
`Activated` (with the barrier and the cursor position) when the pointer hits
one and freezes it there, and `Release` hands the pointer back — optionally at a
position the client chooses.

A spike on the framework laptop (GNOME 49, portal version 1) confirmed all three
properties before any code was written: barriers on the left and right edges
activated at `(0, 13)` and `(1920, 500)`, and a `Release` at `(500, 500)` put
the pointer back at y = 500.

## Decision

On a Wayland session, the Linux adapter will **detect edges with InputCapture
barriers** and **return the cursor with `Release`**, and will **place an
arriving cursor with an absolute-axis uinput device**. Everything else stays as
it is: evdev still reads the physical input that gets forwarded, and the
relative uinput device still injects a peer's input.

```mermaid
sequenceDiagram
    participant U as User's mouse
    participant M as GNOME (Mutter)
    participant A as Linux adapter
    participant C as Coordinator (main.rs)
    participant P as Peer

    Note over A,M: startup: CreateSession → consent dialog → GetZones → SetPointerBarriers → ConnectToEIS → Enable
    U->>M: pushes pointer into right edge
    M->>A: Activated(activation_id, barrier, cursor_position)
    A-->>C: cursor_position() now reports the edge point
    C->>A: grab() (evdev EVIOCGRAB) + FocusEnter to peer
    C->>P: forwarded input (read from evdev)
    P-->>C: cursor exits peer screen
    C->>A: release() then warp_cursor(x, y)
    A->>M: Release(activation_id, cursor_position = (x, y))
    Note over A: no warp within 50 ms (e.g. peer timed out) →<br/>Release just inside the edge it hit
```

The coordinator is unchanged. The adapter keeps the same contract it has on X11:
`cursor_position()` reports where the pointer is *when that is known*, which on
Wayland is exactly the moment it is pinned against a barrier; otherwise it
returns an error and the poll skips the tick. The X11 path stays for X11
sessions, and is chosen at startup from `XDG_SESSION_TYPE` / `WAYLAND_DISPLAY`.

Three rules keep the pointer from ever being stranded in a capture:

1. **An activation nobody claims is released.** If the coordinator hasn't called
   `grab()` within 400 ms — the edge has no peer, or the 250 ms transition
   debounce swallowed it — the adapter releases the pointer one pixel inside
   the edge it hit.
2. **An activation while a peer is driving us is released at once.** Injected
   motion can hit a barrier; the controlling peer tracks our cursor virtually
   and decides the crossing, not us.
3. **`release()` always releases.** It waits 50 ms for the coordinator's
   `warp_cursor(x, y)` to supply the destination, and falls back to the edge
   point if none comes.

## Alternatives considered

- **Log framework into an X11 session.** GNOME 49 removed it. The only X11
  session left on the machine is a custom desktop shell, and "your KVM only
  works if you change desktops" is not seamless.
- **Estimate the pointer from evdev deltas.** evdev sees raw device counts, not
  the compositor's accelerated pointer, so the estimate drifts within seconds.
  It would cross at the wrong place or not at all — worse than not crossing.
- **Receive the captured input through libei as well.** That is the complete
  portal design (Deskflow does it), but evdev already reads every physical event
  regardless of the compositor, and the existing capture, grab, reclaim and
  keymap code is tested. Only *where the pointer is* was broken, so only that is
  replaced. The EIS socket is still opened (the portal requires it before
  `Enable`) and simply held.
- **The RemoteDesktop portal for placing the cursor.** Absolute motion there
  requires a ScreenCast stream and a second consent dialog. A uinput device with
  absolute axes needs neither and uses the `input` group access we already have.

## Consequences

- **Positive:** the framework laptop can start a crossing and receive one, with
  no X11 anywhere. No compositor-specific API: any desktop that implements
  InputCapture (GNOME 45+, KDE Plasma 6.1+) works.
- **Accepted cost — a consent dialog on every daemon start.** GNOME 49 ships
  InputCapture version 1, which has no way to remember the grant. Someone must
  click **Allow** on the framework laptop each time the daemon starts, which in
  practice is once per login. Portal version 2 adds a restore token that removes
  the prompt; adopting it is a follow-up once a GNOME release offers it, since
  it cannot be tested before then.
- **Accepted cost — a dead edge pauses the pointer.** Barriers go on every
  outer edge, including ones with no peer beyond them, so pushing into an empty
  edge freezes the pointer for up to 400 ms before it is released. Setting
  barriers only where the arrangement has a neighbour would remove this, at the
  price of re-registering barriers on every arrangement change.
- **Follow-ups:** until the dialog is answered — or if it is denied — the
  daemon logs it, and the machine still works as a receiver; it just cannot
  start a crossing. Surfacing that state in the UI (rather than only the log) is
  a follow-up.
- **Verified 2026-09-27** on the framework laptop (GNOME 49) against studio:
  a right-edge barrier at (1920, 400) handed focus to studio, studio's reclaim
  returned it with the pointer released at (1918, 400), and a push into the
  peerless left edge was released at (1, 700) after 404 ms.
