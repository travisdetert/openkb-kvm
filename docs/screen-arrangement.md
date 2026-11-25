# Screen Arrangement

The arrangement is **one versioned document** — `daemon/src/screen/layout.rs`,
[ADR 0028](adr/0028-the-layout-is-one-document.md). It replaced a per-screen
last-writer-wins CRDT that let machines disagree about the layout and never
converge (2026-10-02: each machine had itself and studio right and the third
machine wrong — framework's own left edge led to macbook2019).

## Data Model

```rust
struct Layout {
    version: LayoutVersion,                     // epoch, timestamp, writer — ordered in that order
    positions: BTreeMap<String, (i32, i32)>,    // machine id → top-left, in the WRITER's coordinates
}
```

Positions are relative to one another, so they only mean something together.
The document is stored (`config.toml` `layout`) and sent (`WireMessage::Layout`)
**verbatim** — never translated — so every machine holding a version holds the
same bytes. Sizes are not in it: each machine measures its own and peers report
theirs in `Hello`.

```mermaid
flowchart LR
    E[UI edit on any machine] -->|"whole layout, new version"| D[(Layout)]
    D -->|"identical bytes"| P[peers]
    D --> V["local view: positions − own position;<br/>unplaced or detached machines auto-placed"]
    P -->|"older version"| S[ours sent back]
```

## The local view

`Layout::view(local, present)` gives this machine's view of the connected
machines (`present`: id → size), which edge detection and crossings read
(`ScreenArrangement`, now just the derived view):

- this machine at (0, 0) — every position minus its own;
- machines the document places **joined to the desk**, where it places them.
  Joined means reachable side by side from the document's writer (or, if the
  writer is not connected, the lowest machine id): screens that overlap, or
  face each other with at most 64 px between them and part of a side shared
  (ADR 0056);
- every other connected machine — not placed, or placed away from the desk —
  **auto-placed in document coordinates**: to the right of the rightmost joined
  screen, top-aligned, in machine-id order. Every machine with the same
  document and the same peers places them identically.

A detached position stays in the document until the next UI edit, which
writes the auto-placed position (or wherever it is dragged) as a new version.
An edit also drops any empty machine id the document carries.

The view is re-derived (`apply_layout` in `main.rs`) at startup, on every peer
connect and disconnect, on a UI edit, and when a newer document arrives.
Nothing but a UI edit changes the document.

## Versions and sync

| Event | What happens |
|---|---|
| UI edit (`UpdateArrangement`) | `Layout::edited`: the edited positions (this machine's view coordinates, re-pinned so it stays at (0, 0)) plus the remembered positions of offline machines, as version epoch+1, now, this machine. Saved, applied, sent to every peer |
| Peer connects | Our document is sent to it |
| `Layout` received, newer | Adopted whole, saved, applied, relayed to the other peers |
| `Layout` received, older | Ours is sent back to the sender, so any disagreement heals at the next exchange |
| `ScreenLayoutUpdate` received | Ignored (the old per-screen format) |

Newer means a higher epoch, then a later timestamp, then a higher writer id —
a total order, so two machines always agree which of two documents wins.

## Migration

On the first start without `layout` in the config, `Layout::migrated` builds one
from the old `[[saved_screens]]` (stored in this machine's view coordinates):
the highest epoch and timestamp found, written by **this** machine. Machines
whose old copies disagree then hold documents that differ only in writer, so the
highest machine id's copy wins everywhere. `saved_screens` is no longer written.

## UI Integration

The React `ScreenArrangement` component renders screens as an SVG canvas with drag-and-drop:

1. User drags one or more screens
2. On drop, `snapGroupToEdges()` snaps to nearest edge alignment
3. Component calls `UpdateArrangement` with the new `ScreenRect` list
4. Daemon makes a new layout version, saves it, re-derives its view
5. Daemon sends `Layout` to all peers, which adopt it (newer) and notify their own UIs with `ArrangementUpdated`

### Edge Debounce Suppression

Several operations reset `last_edge_transition` to `Instant::now()` to suppress false edge detections for 250ms:

- `UpdateArrangement` from the UI (screens moved)
- A newer `Layout` adopted from a peer (arrangement changed)
- Peer connect (new screen added)
- `FocusEnter` received (we just became the active machine)
- `FocusReclaim` sent (local user reclaimed)
- Focus returned to local (any cause)

This prevents the cursor's current position from immediately triggering an edge hit after the arrangement shifts underneath it.

### Screen Grouping

Screens can be locked or unlocked in the UI:
- **Locked** (default): dragging one screen flood-fills adjacent locked screens and moves them as a group
- **Unlocked**: screen can be dragged independently

## Monitors within a machine (ADR 0043)

A machine's rectangle is the bounding box of its displays. Each machine also
reports its monitors, relative to that box (`PlatformAdapter::monitors`;
`WireMessage::Monitors` to paired peers; `ScreenRect.monitors` to the UI). The
arrangement view draws a multi-monitor machine as one panel per monitor inside
a faint case, so the area no monitor covers is visible. Monitors are drawing
only: edges and crossing still use the bounding box (and its sliding rules,
ADR 0029).
