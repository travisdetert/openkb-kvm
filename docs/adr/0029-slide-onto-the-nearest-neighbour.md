# 29. Pushing through a dead part of an edge slides onto the neighbour

Date: 2026-10-02

## Status

Accepted — **Implemented 2026-10-02**. Supersedes ADR 0010's "elsewhere along
that edge … the cursor stops"; its rule that a neighbour touching only a corner
is not a neighbour stands.

## Context

Where screens of different sizes meet, part of an edge has nothing directly
across it. studio is 1440 tall; macbook2019 beside it is 1050. Under ADR 0010
the cursor stopped against studio's left edge anywhere below y = 1050. The
owner: "there's a dead area where screen sizes don't match, this causes the
mouse to not transition to macbook2019 … it makes it frustrating."

ADR 0010 made the edge stop because the old rule let any screen *in the edge's
direction* count. A screen sharing 48 px of edge captured the whole 1050 px
edge, and the cursor landed in its corner and bounced straight back. Two things
have changed since:
- the push-through of ADR 0022 now stops an entry near a corner from bouncing
  back on its own;
- the layout is consistent (ADR 0028), so "the neighbour" is the same screen
  from every machine.

## Decision

When nothing is directly across the point pushed through, the push **slides**
to the nearest point of a neighbour that really shares that edge:

- within `SLIDE_GAP_PX` (64 px) across the edge, and
- sharing at least `SLIDE_MIN_SHARED_PX` (200 px) of it, or half the
  neighbour's own length if that is shorter,

choosing the one nearest the cursor along the edge. The entry point is clamped
onto it, as before. It applies to local edges and to a driven screen's exits
(`resolve_remote_exit`). Push-through (ADR 0018/0022) still applies, so it
takes a deliberate push.

## Consequences

- No dead stretches along an edge two screens share: below macbook2019, a push
  left enters it at its bottom; anywhere along studio's bottom edge, a push down
  enters framework at its nearest point.
- A corner-only contact (ADR 0010's 48 px case) still leads nowhere.
- Where a desk is genuinely empty, nothing changes: no neighbour, no crossing.
