# 10. Cross only where screens meet

Date: 2026-09-28

## Status

Accepted — **Implemented 2026-09-28**. Partly superseded by
[ADR 0029](0029-slide-onto-the-nearest-neighbour.md): a push through a part of
the edge with nothing across now slides onto a neighbour that shares the edge;
the corner-only rule stands.

## Context

Edge detection was deliberately generous: any screen *in the direction* of the
edge the cursor hit counted as its neighbour, whatever part of the edge the
cursor was on, and the entry point was clamped onto that screen. The intent was
to forgive a sloppy arrangement — two screens dragged slightly out of line would
still connect.

With three machines it did the opposite of forgiving. macbook2019 sits under
studio, and its left edge overlaps framework by only 48 px, but its whole
1050 px left edge counted as leading to framework. Every left move on
macbook2019 landed in framework's bottom-right corner, 6 px above framework's
bottom edge, and the next downward move carried it straight back: control
ping-ponged between the two machines several times a second. Once the machine
holding the mouse began deciding hops onto a third machine (commit 721e9f1),
the same rule decided those too.

## Decision

A neighbour counts only across the part of an edge it actually faces: the
cursor's position along the edge must fall within the neighbour's extent, with
`OVERLAP_TOLERANCE_PX` (32 px) of slack for screens dragged slightly out of
line. Elsewhere along that edge there is nothing across, and the cursor stops,
as it does against the edge of a desktop. This applies both to local edge hits
and, through `resolve_remote_exit`, to a controller's virtual cursor.

## Alternatives considered

- **Keep the generous rule and fix the layout instead.** Rejected: the layout
  the user built is reasonable. The rule turned an ordinary partial overlap into
  a trap, and nothing in the UI shows where an edge actually leads.
- **Require exact, pixel-perfect overlap.** Rejected: the arrangement UI snaps,
  but a hand-dragged screen can still sit a few pixels out of line, and those
  users would find a dead edge. 32 px of slack covers that without reaching
  across a real gap.
- **Take the nearest neighbour but never enter a corner.** Rejected as a
  special case of the real rule. Overlap is the property that matters, and it
  is what macOS itself, Synergy and Barrier all use.

## Consequences

- **Positive:** a crossing lands where the screens actually meet, never
  teleports to a corner, and cannot oscillate between two screens that barely
  touch.
- **Accepted cost:** parts of an edge with no screen across them are now walls.
  A user with mismatched screen heights must line up the part they cross, as on
  any multi-display setup. The arrangement view's edge indicators already draw
  exactly where screens meet.
- **Tests changed:** the two clamping tests that asserted a crossing far outside
  the target's extent now assert that no crossing happens there, and check the
  clamping inside the slack band instead.
