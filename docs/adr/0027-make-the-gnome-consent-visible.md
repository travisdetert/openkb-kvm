# 27. Make GNOME's input-capture consent visible, and askable again

Date: 2026-10-01

## Status

Accepted — **Implemented 2026-10-01**.

## Context

On GNOME (Wayland), the daemon may capture this machine's keyboard and mouse
only after the user clicks **Allow** in the InputCapture portal's dialog. It
needs that capture to hand the cursor to a peer. GNOME 50's portal is version
1, which cannot remember the grant, so it asks at every start.

The owner: "why is the permissions window always hidden on framework, that's
annoying". The dialog opens without a parent window. The daemon has none, and
Electron on native Wayland cannot export its window's handle to lend one
(that needs `xdg-foreign`). So GNOME places the dialog behind whatever has
focus.

Until it is answered, the machine looks connected and can be driven, but no
crossing out of it ever fires. A dismissed dialog could only be brought back
by restarting the daemon.

We cannot raise another program's dialog. Running Electron under XWayland
would let us pass an `x11:` parent handle, but it costs crisp fractional
scaling, which is a worse everyday trade.

## Decision

1. **The daemon reports where consent stands**: `granted`, `waiting`,
   `declined` or `unavailable` (`DaemonEvent::CaptureAccess`, on every change
   and on `GetCaptureAccess`). Every platform other than GNOME/Wayland always
   reports `granted`.
2. **The app makes waiting impossible to miss:**
   - a desktop notification after 1.5 s of waiting (GNOME draws those on top),
     which opens the window;
   - a "⚠ Waiting for you to click Allow" line at the top of the tray menu;
   - a banner across the window.

   All three disappear the moment access is granted.
3. **Dismissal is recoverable.** `RequestCaptureAccess`, from the banner's
   "Ask again", the tray's "Allow Input Sharing…" or the notification, starts a
   new portal request. It does nothing while a request is already pending or
   granted, so a click can never stack a second dialog on the first.

## Consequences

- The cost of GNOME asking at every start is now a notification and a click,
  not a silently half-working machine.
- On portal v2+ (ADR 0007 follow-up, restore token), it asks once, and none of
  this shows after the first grant.
- The banner is never captured by the screenshot driver: it only appears on a
  GNOME session, and staging it elsewhere would be a fake.
