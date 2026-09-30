# 20. The app draws the flash, not the daemon

Date: 2026-09-30

## Status

Accepted — **Implemented 2026-09-30**. Supersedes the flash mechanisms of
ADR 0004 (locate), ADR 0015 and ADR 0017 (arrival).

## Context

The arrival and locate flashes were drawn by the daemon with each OS's own
tools, and every one of them failed somewhere:

- macOS `CGDisplayFade`: rejected by macOS 26 (error 1006) — studio never
  flashed.
- macOS gamma tables (ADR 0015): left one of studio's displays black until the
  owner reset its resolution (ADR 0017).
- macOS cursor enlargement: a private SkyLight call that any update may remove.
- An AppKit overlay was started and dropped before it landed: more of the same
  dependence.
- Linux: an X11 window, so nothing at all on Wayland (framework).
- Windows: a separate layered-window implementation.

The owner's direction: rely on macOS — and OS-specific drawing generally — as
little as possible; the flash belongs in our own app.

## Decision

The daemon sends the UI app `DaemonEvent::Flash { kind: arrive | locate }`
(never waiting; a full channel drops the flash rather than delay the cursor).
The app keeps one transparent, click-through, always-on-top window per
display, shown only for the pulse, and plays the pulse as a CSS animation
(`ui/src/main/flash-overlay.ts`). The daemon's per-OS flash code, the cursor
enlargement and the `locate_flash` example are removed.

## Consequences

- **Positive:** one implementation for all three OSes, including Wayland; no
  display state is ever changed, so a failure cannot leave a screen unusable;
  studio flashes again.
- **Accepted cost:** the flash starts a millisecond or two after the cursor
  (a local socket hop), where it used to start in the daemon. The cursor itself
  is still placed first.
- **Accepted cost:** no cursor enlargement anywhere.
- **Wayland:** an app cannot choose which output a window opens on, so a
  multi-display Wayland machine may flash only one display.
- The flash only runs while the app runs — which it does, as a tray app
  started at login (ADR 0012).
