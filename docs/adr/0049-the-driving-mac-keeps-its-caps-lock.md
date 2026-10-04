# 49. The driving Mac keeps its own Caps Lock

Date: 2026-10-04

## Status

Accepted — **Implemented 2026-10-04**. Supersedes the consequence in ADR 0048
that the driving machine's Caps Lock flips too.

## Context

With Caps Lock a toggle (ADR 0048), pressing it while studio drove macbook2019
turned macbook2019's Caps Lock on, and also studio's own. The owner: "now
it's opposite on the source machine". macOS's HID system toggles the lock
before any event tap sees the key, so swallowing the key cannot prevent it.

## Decision

While a Mac is driving another machine, a Caps Lock press is forwarded, and
then this Mac's own lock is **put back** through the HID system
(`IOHIDSetModifierLockState`), about 30 ms later and off the tap thread.

That restore reaches event taps as a modifier event with keycode **255**,
measured with a listen-only tap on a Mac. `convert_event` discards modifier
events without a real modifier keycode, so the restore is never forwarded as
a second press, and no echo filtering is needed. The same holds on a driven
Mac, where its own toggle never reads as the local user reclaiming control.

Linux and Windows drivers need nothing: their capture keeps the key from the
local system, so the local lock never flips.

## Consequences

- Caps Lock belongs to the machine you are typing into. The keyboard in your
  hands keeps its state.
- The driving Mac's Caps Lock light may flicker for about 30 ms.
