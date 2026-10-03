# 36. Re-prompt for missing Mac permissions instead of sending people to find them

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**. Builds on ADR 0035.

## Context

ADR 0035 made a Mac waiting for Accessibility and Input Monitoring say so, and
told the user to remove the stale OpenKB-KVM entry and add the app back. The
owner: "it's annoying to have to do this. can we do the 'helper thing' where
apps open preferences to that section to enable it? having to do this manually
just doesn't feel polished."

macOS shows its own dialog ("… would like to control this computer", with a
button to open System Settings) only to an app with no entry. The stale entry
of an earlier signature is what suppressed it.

## Decision

At startup, for each permission the app does **not** hold (by
`CGPreflightPostEventAccess` / `CGPreflightListenEventAccess`), the daemon:

1. clears this app's entry for **that permission only**
   (`tccutil reset Accessibility|PostEvent|ListenEvent com.openkb.kvm`, fixed
   arguments), so a working grant is never touched;
2. requests it (`CGRequestPostEventAccess` / `CGRequestListenEventAccess`), so
   macOS shows its standard dialog, which opens the right pane with
   OpenKB-KVM already listed and leaves one switch to flip.

The window's **Open System Settings** opens whichever pane is still missing.

## Consequences

- Granting is the stock macOS flow: a dialog, a button, a switch. Nobody hunts
  for a stale entry.
- A permission the user denied is asked for again at the next launch, which is
  what someone who launches a KVM wants.
- If `tccutil` is unavailable or refuses, the app falls back to ADR 0035's
  in-app instructions.
