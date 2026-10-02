# 32. Corners: barriers only where an edge leads, the edge that leads wins, park off the edge

Date: 2026-10-02

## Status

Accepted — **Implemented 2026-10-02**. Builds on ADR 0031.

## Context

The owner confirmed framework's trouble was "the corner". Its log (02:44):

- At 02:44:29 a driven session ended with framework's pointer at (15, 0), the
  top-left corner, sitting on the top barrier once barriers were re-armed.
- At 02:44:31 the next arrival moved it, and the pointer was captured at that
  barrier.

Three ways a corner went wrong:

1. **Edge choice.** `detect_edge_hit` took the first edge the cursor was
   against, with left/right before top/bottom. At framework's top-left corner
   that is the left edge, which leads nowhere, though studio is above.
2. **Parking.** A driven pointer is left where the controller's cursor exited,
   which is by definition on an edge.
3. **Dead edges.** Every edge got a barrier, including edges with no
   neighbour. A barrier there can only capture: a push into a dead corner was
   captured, released 1 px inside after 400 ms, and captured again for as long
   as the push lasted. The cursor felt stuck.

## Decision

1. At a corner, each edge the cursor is against is tried, and the first that
   leads somewhere wins.
2. When control of a Wayland machine ends, a driven pointer within 8 px of an
   edge is moved 8 px inside before the barriers are re-armed.
3. Barriers are armed only on edges that lead to another machine somewhere
   along them, `[left, right, top, bottom]`. The coordinator works this out
   from the derived layout (probing every 16 px with the crossing rule), and
   updates it whenever the layout or the set of connected machines changes.

4. **Re-arming disables the session around it.** GNOME's portal rejects
   SetPointerBarriers on an enabled session ("Session already enabled"), and
   the rejected set replaces the old one, leaving no barriers at all. That
   happened to the first crossing-edges update, and had been silently breaking
   re-arming after a display change. Re-arming is now Disable, set, Enable. A
   Disabled signal within 1 s of our own Disable is taken as its echo, so it
   cannot loop.

## Consequences

- framework, with studio only above it, has one barrier (top), not four. Its
  other edges and corners can no longer capture the pointer.
- A push up into the top-left corner crosses to studio.
