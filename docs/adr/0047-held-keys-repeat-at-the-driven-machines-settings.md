# 47. Held keys repeat at the driven machine's own settings

Date: 2026-10-04

## Status

Accepted — **Implemented 2026-10-04**.

## Context

Repeating a held key depended on who was driving:
- A Mac forwarded its own auto-repeats.
- Linux dropped them, expecting the target to repeat.
- The target's behaviour varied: Linux repeats any held key, injected ones
  included; macOS and Windows repeat only hardware keys.

So holding Backspace on a Linux machine driving a Mac deleted **one**
character, as did holding an arrow key. And a Mac driving a Linux machine
repeated at Linux's rate, while a Mac driving a Mac repeated at the *driver's*
rate. Found by the shortcut audit; the owner: "I've not tried typing that much".

## Decision

A held key repeats at the **driven** machine's own repeat settings, as if the
keyboard were plugged into it.

- **Senders never forward auto-repeat.** On macOS the tap still swallows
  those events while driving but doesn't send them. On Windows a key-down for
  a key already down isn't sent. Linux (evdev, Wayland) already behaved this
  way.
- **Receivers whose OS doesn't repeat injected keys** repeat held keys in the
  coordinator (`input::repeat::Repeater`, a pure state machine driven by the
  existing 16 ms tick), at that machine's own settings
  (`PlatformAdapter::key_repeat`):
  - macOS from `NSEvent.keyRepeatDelay` / `keyRepeatInterval`;
  - Windows from `SPI_GETKEYBOARDDELAY` / `SPEED`.

  Linux returns `None`, because its compositor or X server already repeats.
- Only the newest non-modifier key repeats. A modifier changed mid-hold
  carries into the repeats. Release, a new key, control ending or a hand-over
  stops it. There's no burst after a stall. A lost key-up stops after 60 s.

## Consequences

- Typing feels like the machine's own keyboard in every direction, at the
  speed its owner set.
- Repeats are paced by a 16 ms tick, so intervals are accurate to about a
  frame, finer than any OS repeat setting.
- The Windows paths compile but have not run on hardware.
