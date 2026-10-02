# 30. On GNOME/Wayland, the cue is drawn by an X11 helper process

Date: 2026-10-02

## Status

Accepted.

## Context

The owner: "i don't see any mouse animations on transition on framework".
framework's log showed every arrival playing (`stage=flash_start overlay
kind=arrive … at=828,6`). The cue was drawn, just not where anyone could see
it.

The app runs as a native Wayland client. Wayland has no always-on-top for
ordinary clients, and GNOME ignores where a client asks to place its windows. A
window shown without taking focus (`showInactive`, so the cue never steals the
keyboard) is stacked **below** the focused window. The overlay therefore
played under whatever the user was working in.

Options:
- **layer-shell:** GNOME does not implement it.
- **Show the overlay with focus:** steals the keyboard at every crossing, at
  the exact moment the user starts typing on the new machine.
- **Run the whole app under XWayland:** blurry at framework's 133 % scaling,
  for everything, all the time.
- **A GNOME Shell extension:** a second thing to install and keep working
  across GNOME releases.
- **A small X11 process for the overlay only.** GNOME honours "keep above" and
  placement for X11 windows.

## Decision

On a Wayland session on Linux, the app starts a **helper**: the same binary,
run again with `--okb-flash-helper --ozone-platform=x11`. Under XWayland it
holds only the overlay windows (always on top, click-through, never focused)
and plays the cues the main app writes to its stdin, one JSON line each.

- **Positions** travel as a display index plus fractions of that display
  (`flash-cue.ts`), because XWayland's coordinates are the logical ones scaled
  up (framework: 1440×900 logical, 2880×1800 under X11). Neither process has
  to know the other's scale.
- **Lifecycle:** the helper has its own profile directory, takes no
  single-instance lock, starts no daemon and tees no log. Its output is tagged
  `[flash-helper]` in the main log. It exits when its stdin closes, which
  happens when the app quits. If it dies, cues fall back to the main process
  (invisible on Wayland, but harmless).
- **Elsewhere** (macOS, X11 sessions, Windows) nothing changes: the overlay
  stays in the main process.

## Consequences

- framework shows the same glow and ring as the Macs, above every window.
- One more process on GNOME/Wayland, idle except while a cue plays.
- It relies on XWayland, which GNOME runs on demand. Without XWayland the
  helper fails to start and the cue stays invisible, as it was before.
