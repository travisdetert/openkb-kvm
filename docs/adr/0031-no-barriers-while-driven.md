# 31. No edge barriers while being driven, and a capture can never hold a machine

Date: 2026-10-02

## Status

Accepted — **Implemented 2026-10-02**.

## Context

On 2026-10-02, framework (GNOME, Wayland), driven from studio:

1. "I don't see the mouse moving." Its virtual pointer received 301 position
   updates in the window recorded, so injection worked, but the cursor did
   not move on screen.
2. Then framework **locked up**: its own keyboard and mouse reached nothing.
   It came back the moment the daemon exited. No evdev grab had been taken.
   That leaves the InputCapture session: while a capture is active, GNOME
   sends the machine's input to the capture client, not the desktop, and
   hides and freezes the cursor.
3. Stopping the daemon took about 30 s after "Shutting down…", holding that
   input the whole time.

The barriers (ADR 0007) exist to detect a crossing *out* of framework. Being
driven, it never decides a crossing, because the controller does (ADR 0022).
Yet the barriers stayed armed. Every entry lands at y = 6, beside the top
barrier, so the driven pointer kept tripping it. Each trip captured the
pointer, and so froze the visible cursor, until the release rule let it go.

The loop that releases captures also awaited portal calls with no time limit.
A capture whose release never completed had nothing to undo it. The rule
releasing any unclaimed capture within 400 ms runs in that same loop.

## Decision

1. **Barriers are off while this machine is being driven.** When the
   coordinator marks it driven, the session calls the portal's Disable; when
   control ends, Enable. Re-arming after a compositor-side disable happens only
   while barriers are meant to be on.
2. **Every portal call in the session loop is bounded** to 2 s.
3. **A capture can never outlive the session.** If a release fails or times
   out, or an unclaimed capture is still active 2 s after it began, the
   session is closed. Closing a session ends its capture. The app then offers
   to ask for access again (ADR 0027).
4. **Captures and releases are logged at INFO.** They are rare, and they are
   the events that explain this kind of failure.
5. **The daemon exits as soon as its shutdown cleanup is done**
   (`process::exit`), instead of waiting for threads blocked in reads. The OS
   then drops the portal connection, and any capture with it. Measured: 0.08 s
   after SIGTERM.

## Consequences

- The driven cursor moves freely to every edge of framework.
- The worst a stuck capture can now cost is about 2 s and an Allow click, not
  a machine you cannot use.
- Wedges are visible in the log the next time one happens.
