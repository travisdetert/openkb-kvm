# 48. Caps Lock is a toggle, not a held key

Date: 2026-10-04

## Status

Accepted — **Implemented 2026-10-04**.

## Context

"CAPS LOCK ON MACBOOK2019 FAILED." Two causes:

1. A Mac reports Caps Lock as "on" on one press and "off" on the next, with no
   release. It crossed as key-down, then key-up a whole press later. The driven
   machine treated it as **held**, so the stuck-key release (ADR 0042, M3)
   "released" it when the cursor left, undoing it. macbook2019's log showed
   "Released 1 key(s)/button(s) still held when control ended".
2. On a Mac receiver, the injected Caps Lock was a modifier event whose flags
   could never say "on". And macOS does not change the real lock state from a
   synthetic key event anyway.

## Decision

- **On the wire a Caps Lock key-down is one press, a toggle; a key-up means
  nothing.**
  - The macOS sender sends a key-down for every Caps Lock change.
  - Linux and Windows send their real press and release; the release is
    ignored downstream.
- **Receivers:**
  - Linux and Windows inject a full press and release, which toggles natively.
  - macOS flips the real lock state through the HID system
    (`IOHIDSetModifierLockState`). That was checked on a Mac first, toggling
    and restoring with no extra permission.
- **The stuck-key tracker never treats Caps Lock as held** (`input::held`).

## Consequences

- Caps Lock works when driving a Mac, and survives the cursor leaving.
- Pressing Caps Lock while driving toggles the driving machine's own Caps Lock
  too, because the HID system handles the lock before any event tap sees it.
  Syncing the lock *state* between machines is a possible later step.
