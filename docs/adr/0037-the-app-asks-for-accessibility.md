# 37. The app asks for Accessibility, so macOS lists it

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**. Amends ADR 0036.

## Context

ADR 0036 had the daemon clear a stale entry and request access, so that macOS
would show its dialog and list the app. On studio (macOS 26) it did. On
macbook2019 (macOS 15.8), TCC's log shows the entries deleted and then no new
entry and no prompt. System Settings opened on an empty list, and the owner had
to add the app by hand: "i don't want to have to add the app explicitly is the
point", and "this behavior needs to be automated".

The daemon is a windowless child process. The app, the process with the window,
is what macOS attributes the daemon's access to, and what it lists. The same
log showed that **Accessibility alone** was enough: the event tap started two
seconds after that switch, with Input Monitoring untouched.

## Decision

- The Electron main process calls
  `systemPreferences.isTrustedAccessibilityClient(true)`
  (`AXIsProcessTrustedWithOptions` with the prompt option). It does so once per
  launch, 1.5s after the daemon first reports `waiting`, so that the daemon's
  startup clearing cannot erase the new entry. It also does so on every **Open
  System Settings** click. macOS shows its dialog and lists OpenKB-KVM, switched
  off.
- The daemon keeps ADR 0036's clearing of stale entries for permissions it
  lacks.
- Every notice now names Accessibility only.

## Consequences

- The intended flow on every macOS version: a dialog, then **Open System
  Settings**, then one switch that is already listed.
- Verified only on the machine where the daemon's own request failed
  (macbook2019, macOS 15.8), by clearing its grant and relaunching.
