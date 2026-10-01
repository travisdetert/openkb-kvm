# 22. Calm crossings: no crossing mid-drag, a push on every exit, rings at the pointer

Date: 2026-10-01

## Status

Accepted — **Implemented 2026-10-01**. Supersedes ADR 0018's "leaving a driven
machine back to the controller needs no push", and the locate flash of
ADR 0020; the rest of both stands.

## Context

The owner: switching "gets unpredictable once in a while and gets INCREDIBLY
annoying … mouse is lost, screens flash and it's hard to tell where the mouse
is. It's like it jumps somewhere else." And: native screenshots (⌘⇧4) became
"incredibly annoying because you can't get to the edge of the screen".

A day of studio's log (147 crossing events) showed:

| What | Count |
|---|---|
| shake-to-locate fired (a 60 % white double flash on every display) | 35 |
| — of which within 4 s after a crossing | 19 |
| entered a machine and left it again within 0.6 s | 7 |
| hopped straight between the two machines below studio | 11 |

And a screenshot selection dragged to an edge is a push, so it crossed.

## Decision

1. **No crossing while a mouse button is held** — local edges and exits from
   a driven machine alike. A drag (screenshot selection, window, file, text)
   belongs to its screen. A held button is trusted for at most 30 s without a
   button event, so a lost button-up cannot block crossing for good
   (`DragGuard`).
2. **Every exit takes a push**, including back to the controller. Until the
   push is through, the virtual cursor is pinned at the edge like a wall, so a
   cursor that arrives 6 px from an edge no longer bounces back on a jitter.
3. **Shake-to-locate is ignored for 2 s after any crossing** — fast movement
   right after one is not a request to find the cursor.
4. **Show where the pointer is, not just which screen:** a ring closes in on
   the pointer (white with a dark outline, legible on any background). Arrival
   keeps the soft screen flash and adds a ring; locate is two larger rings on
   the pointer's display only, instead of a 60 % white flash on every display.
   On Wayland, where the app cannot read the pointer position, the soft flash
   alone.

## Consequences

- **Positive:** screenshots, window drags and selections reach the edge;
  arrivals stay put; flashes stop firing while the user looks for the
  pointer, and the cue marks the pointer itself.
- **Accepted cost:** returning to the controller now also takes the ~150 ms
  push.
- **Not changed:** the 11 hops between macbook2019 and framework follow the
  arrangement (they sit side by side under studio). If that does not match the
  desk, rearranging the screens is the fix, not code.
