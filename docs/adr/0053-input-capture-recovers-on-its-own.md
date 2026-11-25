# 53. Input capture recovers on its own

Date: 2026-11-20

## Status

Accepted. Extends ADR 0027 (make the GNOME consent visible) and ADR 0052
(GNOME extension first).

## Context

On 2026-11-20 at 00:38 a display change on a GNOME 50 laptop made Mutter
destroy the daemon's InputCapture session (the portal logged
`Object does not exist at path /org/gnome/Mutter/InputCapture/Session/u1`).
The daemon tried to re-arm barriers on the vanished session, failed, ended the
session, and set access to `Unavailable`. Nothing ever started it again. The
UI posts a notification only for `waiting` and `declined`, so the only sign
was a quiet tray item. The machine could be driven but could not hand the
cursor on for 18 hours, until the app was restarted by hand.

The same dead end followed every other way a session ends after it was
granted: a stuck capture closed for safety, a failed Release, or the GNOME
Shell extension's connection closing. That extension (ADR 0052) is the path
with no session for Mutter to destroy, but it had never connected: it called
`Gio.SocketConnection.factory_create_connection`, which GJS does not expose.
GJS exposes it as `Gio.Socket.prototype.connection_factory_create_connection`
(checked on GNOME Shell 50.1, gjs 1.88). GNOME also disables extensions at
the lock screen unless they ask to stay, so even a working extension would
drop the barriers at every lock.

## Decision

```mermaid
stateDiagram-v2
    [*] --> Attempt
    Attempt --> Extension: extension answers Open()
    Attempt --> Portal: no extension, never connected this run
    Attempt --> Backoff: no extension, but it connected earlier this run
    Extension --> Backoff: connection closed
    Portal --> Declined: user dismissed the dialog
    Portal --> Backoff: session ended, or the portal failed
    Backoff --> Attempt: delay elapsed, or "ask again" clicked
    Declined --> Attempt: "ask again" clicked
```

1. **The daemon retries any capture that ends, unless the user declined.**
   The delay grows 2 s, 10 s, 1 min, then 5 min, and starts over after a
   session that lasted a minute or more. Waiting for the extension to come
   back is a cheap D-Bus call, so that retry is capped at 10 s. "Ask again"
   in the UI skips the wait. On GNOME 50 a portal retry shows a fresh Allow
   dialog, which already notifies (`waiting`, ADR 0027). Dismissing it is
   `declined`, which stops the retries, so the user can never be trapped in
   a loop of dialogs.
2. **Once the extension has connected, the daemon does not fall back to the
   portal in that run.** If the extension disappears, the shell is
   restarting or the extension is being updated. A portal fallback would
   show an Allow dialog for a gap that heals in seconds. A user who disables
   the extension restarts the app to use the portal.
3. **A new session starts in the right state.** Barriers stay off when a peer
   is already driving this machine (ADR 0031), and messages queued for the
   old session are dropped.
4. **The UI notifies when sharing stays lost.** If `unavailable` lasts 30 s,
   the app says input sharing stopped and that it keeps trying, and offers
   to try now. Shorter gaps, such as a retry in progress, stay quiet.
5. **The extension is fixed and stays enabled at the lock screen**
   (`session-modes: ["user", "unlock-dialog"]`), so locking the screen does
   not drop the connection and send the daemon into a retry at every
   unlock. (Whether a portal session survives a lock has not been checked.)

## Consequences

- A lost session heals with no restart. On GNOME 50 without the extension,
  healing still needs one click on Allow. With the extension it is silent.
- An unattended machine whose session is lost at night shows an Allow dialog
  until someone answers it. That is visible (tray, notification) instead of
  silently broken.
- With the extension enabled at the lock screen, a person at a locked
  machine can push the pointer to a peer and drive it. That peer's own lock
  still protects it. This is the same reach as walking over to the peer's
  keyboard, and the mirror of what ADR 0050 accepts (being driven at the
  lock screen).
- A daemon on a desktop with no portal at all retries every 5 minutes. Those
  attempts log at debug level after the first, to keep the log from filling.
- Fixing the extension does not take effect until the next login: GNOME
  loads extension code only at login on Wayland.
