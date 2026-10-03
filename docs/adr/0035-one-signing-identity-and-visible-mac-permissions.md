# 35. One signing identity for local builds and releases; macOS permissions shown in the app

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**. Supersedes ADR 0013's choice of the
local identity wherever a Developer ID is available, and ADR 0027's "macOS
always reports granted".

## Context

The owner installed the v0.2.1 release on studio and macbook2019: "they aren't
allowing control but it looks like it's connected." Both daemons logged
*"Failed to create CGEventTap — waiting for permission"*.

macOS ties Accessibility and Input Monitoring to an app's signing identity: its
bundle ID plus, for a Developer ID, the team. Local installs were signed with
"OpenKB-KVM Local Signing" (ADR 0013) and the release with the Developer ID, so
to macOS they are two different apps. Every switch between a local build and a
release needed both grants again.

It was also invisible. macOS prompts only an app with no entry in the list. The
earlier build's entry was still listed and looked switched on, so the request
was silently refused: no prompt, a connected-looking app, and nothing in it
explaining why the mouse would not cross. The owner: "shouldn't it pop the new
request for perms?" and "that isn't that easy to figure out."

## Decision

1. **`install-app.sh` signs with the Developer ID when the Mac's keychain
   holds it**, like the release: hardened runtime, the release entitlements,
   and the bundled daemon signed explicitly. Local builds and releases are then
   one app to macOS, and the grants carry over both ways. The local identity,
   and then ad hoc, remain as fallbacks for a Mac without the Developer ID.
2. **macOS reports input-capture access like GNOME** (ADR 0027): `waiting`
   until the event tap exists, then `granted`. The app shows it at once, with
   the same notification, tray line and window banner. They name both
   permissions and the fix for a stale entry (remove it with –, add it again
   with +), and offer **Open System Settings**. `RequestCaptureAccess` on macOS
   opens the Accessibility pane.

## Consequences

- One grant per Mac, ever, wherever the Developer ID is in the keychain. A Mac
  without it (macbook2019 today) still alternates identities between local
  installs and releases, until the identity is imported there too.
- A Mac waiting for its permissions says so in its own window and
  notification, instead of only in the log.
