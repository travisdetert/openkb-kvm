# 4. Shake the mouse to flash the screen the cursor is on

Date: 2026-09-16

## Status

Accepted

## Context

The problem this project creates for itself is losing the pointer. On a single
machine the cursor is somewhere on one display. Across three machines and five
displays it can be anywhere, and — unlike a single-machine setup — *the screen
you are looking at may not be the screen it is on*. Scanning for it is the most
common small annoyance of using a software KVM daily.

macOS has a built-in shake-to-find gesture. Linux and Windows have nothing
comparable: Windows offers only "show pointer location when I press CTRL",
which is off by default and draws a ripple at a location you must already be
looking at. So the platform that needs the feature least is the only one that
ships it.

Even on macOS, the built-in gesture is wrong for this setup. It is handled by
the OS on the machine physically attached to the mouse — which, while you are
controlling a peer, is not the machine the cursor is on. It would flash the
wrong screen.

The daemon is in an unusually good position to fix this. It already receives
every mouse delta on the controlling machine, whether focus is local or remote,
and it is the only component that knows which machine currently owns the
cursor.

## Decision

**Shaking the mouse flashes the screen that currently owns the cursor.**

1. **Detection is platform-agnostic and lives in the coordinator.**
   `input::shake::ShakeDetector` consumes mouse deltas and is side-effect free,
   so its thresholds are unit-tested without a mouse. It sits on the controller,
   which is where the shaken mouse is.
2. **A shake is four direction reversals, each ending a leg of at least 50px,
   all inside a 600ms window.** Both axes count, so a diagonal scribble works. A
   250ms pause ends the gesture; a 2.5s refractory period stops a continuing
   shake from flashing repeatedly.
3. **The flash is routed to the cursor's owner.** Local focus flashes locally;
   remote focus sends a new `LocateCursor` wire message to that peer, which
   flashes itself. The message is latency-critical and travels the priority lane
   added in ADR 0003.
4. **Each OS gets a real full-screen flash**, behind one `PlatformAdapter::
   locate_cursor()` method: `CGDisplayFade` on macOS, a click-through layered
   window on Windows, an override-redirect window with an XFIXES empty input
   region on X11. All are non-blocking and run on their own thread.
5. **`cargo run --example locate_flash`** triggers the flash directly, because
   whether it *looks* right is a human judgement that varies per OS and, on
   Linux, per compositor.

```mermaid
flowchart LR
    M[Mouse deltas on controller] --> D{ShakeDetector}
    D -->|not a shake| X[ignored]
    D -->|shake| F{Cursor owner?}
    F -->|Local| L[Flash this screen]
    F -->|Remote| S[LocateCursor → peer]
    S --> R[Peer flashes its screen]
```

## Consequences

**Good.** The gesture works identically on all three platforms, and it flashes
the correct screen in a multi-machine setup, which the OS-native gesture
structurally cannot. Detection costs one branch per mouse delta on movement the
daemon was already handling. The wire message is a unit variant, so it adds
nothing to the connection's steady-state cost.

**Costs and risks.**

- **False positives are possible and are the real risk.** Thresholds were chosen
  against plausible adversarial movement (timeline scrubbing, sketching, slider
  dragging) rather than measured against real usage, because no usage data
  exists yet. They are constants in one file precisely so they can be retuned
  once the gesture has been lived with. If it fires during normal work, that is
  a tuning bug, not an argument against the feature.
- **The wire protocol gains a message.** Same pre-v1 position as ADR 0003: all
  machines run the same build, so this is not a compatibility event.
- **The flash is best-effort on Linux.** Without a compositor there is no alpha
  blend and the pulse is opaque white. It still locates the cursor, but it is
  more intrusive than the other two platforms. Kept short for that reason.
- **macOS now has two overlapping gestures** — the OS one and ours. Ours flashes
  the right screen; the OS one may also fire and enlarge the cursor locally.
  They are not harmful together, and disabling a system preference on the user's
  behalf would be worse than the overlap.
- **Detection only runs while the daemon sees deltas.** If input capture is not
  permitted (macOS Input Monitoring, Linux `input` group), the gesture silently
  does nothing — the same failure mode, and the same fix, as edge crossing.
