# 56. A screen placed away from the desk is placed beside it

Date: 2026-11-24

## Status

Accepted — **Implemented 2026-11-24**. Refines ADR 0028 (the layout is one
document): the document format and sync are unchanged; only how each machine
derives its view from it.

## Context

The owner, 2026-11-24: "I see imac connected! but I don't see any connected
devices in the ui", then "we need to resolve the screen layout issue. it's
getting lost here".

All three machines held the same layout document (version epoch 463, written
by studio), as ADR 0028 intends. That document came from the migration of the
old per-screen `saved_screens`, and it carried a February entry, written by the
imac itself, at **(87624, 877)**: about 83,000 px right of the rest of the desk
(studio 0–4480, framework below it, the dead macbook2019 to the left). It also
carried a screen with an empty machine id.

Because the document *placed* the imac, ADR 0028's auto-placement never
applied, and nothing since had made a new version. The window's canvas is a
fixed-scale view centred on the middle of all screens; with one screen 87k px
out, that middle (x ≈ 45,000) is far from every screen, so the canvas showed
none of them. There was no way to drag the screen back, because none was on
the canvas.

What wrote 87624 in February is **unknown**; that log is gone. The per-screen
merge that ADR 0028 replaced moved positions without changing their version,
which is a plausible source, but it is not shown.

## Decision

```mermaid
flowchart LR
    D[(Layout document)] --> P["placed screens<br/>that are connected"]
    P --> G{"joined to the writer's screen,<br/>side by side?"}
    G -->|yes| K[keep the document's position]
    G -->|no| A["auto-place: right of the<br/>rightmost joined screen"]
    U["connected, not placed"] --> A
```

1. When deriving the view, a placed screen counts only if it is **joined to the
   desk**: reachable, screen by screen, from the document's writer (or the
   lowest machine id present when the writer is not connected), where two
   screens are joined if they overlap, or face each other across a side with at
   most 64 px between them (the gap edge crossings already slide over) and part
   of that side shared. A corner alone does not join.
2. Any other connected screen is auto-placed exactly as an unplaced one is
   (ADR 0028 §3), to the right of the joined screens. The rule uses only the
   document and the connected sizes, so every machine derives the same view.
3. The document is not rewritten. The next UI edit records whatever the window
   shows (the auto-placed position, or wherever the screen is dragged) as a new
   version, and drops an empty machine id.

## Consequences

- A bad or stale position can no longer hide a connected screen from the
  window or from edge crossings; it shows up beside the desk, ready to drag.
- Screens that touch are untouched, so no deliberate layout moves.
- A screen joined to the desk *only through a machine that is offline* is
  treated as detached until that machine returns (it reappears beside the
  desk). Acceptable: it is reachable and visible either way, and the document
  still holds its real place.
- The view still differs from the document until someone edits the layout; the
  stored document keeps the stale entry until then.
