# 18. Crossing out of a machine takes a push through the edge

Date: 2026-09-30

## Status

Accepted — **Implemented 2026-09-30**. Its exemption for returning to the
controller is **superseded by [ADR 0022](0022-calm-crossings.md)** (every exit
takes a push; none mid-drag).

## Context

Crossing to another machine grabs this machine's keyboard and mouse and sends
them there. From the person's seat, their own controls stop working. That is
the product when it is meant, and a fault when it is not.

It was not meant on 2026-09-30. studio is arranged above macbook2019. On
macbook2019, moving the pointer to the top edge — where the macOS menu bar is,
a routine motion — crossed to studio at once: macbook2019's cursor vanished,
its keyboard and trackpad drove studio (which has no arrival flash on macOS 26,
so nothing showed where they went), and for 23 seconds "nothing worked" until
studio was touched. The owner: *"that should NEVER happen."*

The crossing rule was only "pointer within 5 px of an edge with a neighbour",
plus a 250 ms debounce between transitions. Every edge is somewhere people
reach for: the menu bar at the top of a Mac, the Dock and taskbar at the
bottom, hot corners, window edges.

## Decision

A crossing *out of* this machine requires pushing through the edge, as Apple's
Universal Control does (`screen/push.rs`, `EdgePush`):

- after the pointer reaches an edge with a neighbour, **80 px** of further raw
  motion outward,
- over at least **150 ms** against the edge,
- and still moving outward when it crosses (within 60 ms).

The OS pins the pointer at the edge but keeps reporting raw motion, which is
what is counted. A flick to the menu bar, resting against an edge, or sliding
along it never crosses.

Leaving a driven machine back to the controller needs no push: that direction
returns control rather than taking it.

## Alternatives considered

- **Modifier to cross** (hold a key, like some KVMs). Rejected as the default:
  it makes every crossing a two-handed act; the push keeps crossings gestural.
- **Double-tap the edge** (Synergy's option). Rejected: easy to trigger by
  accident when aiming at a menu twice, and slow when meant.
- **Only exempt the menu bar.** Rejected: the Dock, taskbars and hot corners
  have the same problem, and a layout can put a neighbour on any edge.

## Consequences

- **Positive:** reaching for anything at a screen edge never takes this
  machine's controls away.
- **Accepted cost:** crossing takes a deliberate push, about 150–250 ms longer
  than before. The values are constants in `screen/push.rs`, covered by tests
  of the feel (deliberate push crosses; flick, rest and slide do not).
- **Wayland:** the portal captures the pointer at the barrier while the push
  is judged; an unclaimed capture is handed back after 400 ms (ADR 0007), so
  local control is never held longer than that.
- The escape hotkey (Ctrl+Option+Escape) still releases a grab at once.
