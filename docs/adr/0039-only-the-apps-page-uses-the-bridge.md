# 39. Only the app's own page may use the daemon bridge

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**. Extends ADR 0025.

## Context

ADR 0025 made the daemon's socket usable only by the app. The review
(docs/security/pre-production-plan.md, **H1, High**) found a way around it:
the packaged app loaded whatever URL `VITE_DEV_SERVER_URL` named, and opened
DevTools.

So any program running as the user could launch OpenKB-KVM on its own page.
That page gets the preload's authenticated bridge, so it can pair a machine or
send a file. It also runs inside the app macOS granted Accessibility to. This
is the "borrow the grant" route a KVM must not offer. Nothing blocked
navigation or new windows, and the IPC handlers did not check which page was
calling.

## Decision

`ui/src/main/page-trust.ts` (pure, unit-tested):

- `pageToLoad`: the dev server only when `!app.isPackaged`. The packaged app
  always loads its bundled `dist/index.html`.
- `isAppPage`: the bundled page's exact file path, or in development the dev
  server's origin.

The window denies `will-navigate` to anything else and denies every new
window. Both IPC handlers (`daemon-request`, `daemon-status`) refuse a sender
frame that is not the app's page.

## Consequences

- An environment variable can no longer turn the signed app into a host for
  someone else's page.
- Still open: the asar-integrity and only-load-from-asar fuses (plan M12),
  which would stop an attacker who can edit a user-owned install from
  patching the bundle itself.
