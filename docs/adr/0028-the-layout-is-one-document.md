# 28. The screen layout is one versioned document

Date: 2026-10-02

## Status

Accepted — **Implemented 2026-10-02**. Verified on the desk: after the
migration, macbook2019 adopted studio's copy (same epoch and timestamp,
higher writer), and all three machines' views agree in studio's coordinates.

## Context

The owner: "it doesn't look like the desktop layout is the same on all
machines". Converted into studio's coordinates, on 2026-10-02:

| Holder | studio | macbook2019 | framework |
|---|---|---|---|
| studio | (0, 0) | (−1680, 0) | (1600, 1440) |
| macbook2019 | (0, 0) | (−1680, 0) | **(0, 0)**, on top of studio |
| framework | (0, 0) | **(−80, 1440)**, beside framework | (1600, 1440) |

Each machine had itself and studio right, and the third machine wrong. So
framework's own left edge led straight to macbook2019. That is likely the
macbook2019↔framework hops counted on 2026-09-30.

The arrangement was a per-screen last-writer-wins CRDT: each screen's position
carried its own (epoch, timestamp, writer), and each machine stored positions
translated so that it sat at (0, 0). It could not stay consistent:

1. **A position means nothing alone; positions are relative.** Merging screen
   by screen can keep framework's position from one layout and macbook2019's
   from another.
2. **Positions moved without their version changing.** Restoring a screen on
   reconnect, auto-placement, a size change and re-pinning all rewrote x/y but
   kept the old (epoch, timestamp, writer). All three machines held the *same*
   version of every screen (epoch 452, ts …488) with *different* positions,
   and a tie keeps the local copy, so they could never converge.
3. **Translation trusted the sender's view.** A received layout was shifted by
   where the *sender* thought the receiver was, so one machine's error became
   another's.

## Decision

```mermaid
flowchart LR
    E[UI edit on any machine] -->|"whole layout, new version"| D[(Layout document<br/>version + positions,<br/>in the writer's coordinates)]
    D -->|"identical bytes"| P1[peer]
    D -->|"identical bytes"| P2[peer]
    D --> V["local view =<br/>positions − own position<br/>(+ auto-place screens it lacks)"]
    P1 -->|"older version"| S[send ours back]
```

1. **One document.** `Layout { version: (epoch, timestamp, writer), positions:
   machine → (x, y) }`, in the coordinates of whoever wrote it. It is stored
   (`config.toml` `layout`) and sent (`WireMessage::Layout`) verbatim, never
   translated. Two machines with the same version hold the same bytes.
2. **Newest version wins, whole.** A received layout replaces ours only if its
   version is newer (epoch, then timestamp, then writer id), and is relayed to
   the other peers. A peer that sends an *older* version is sent ours back, so
   any disagreement heals at the next exchange.
3. **Each machine derives its view.** It translates by its own position in the
   document, so it sits at (0, 0). Connected machines the document does not
   place are auto-placed in document coordinates: to the right of what it
   places, in machine-id order, so every machine places them the same way.
   Sizes stay per machine: each one measures its own and peers report theirs in
   Hello.
4. **An edit writes everything.** A UI edit produces a new version holding
   every screen the editor shows, plus the remembered positions of machines
   that are offline. Nothing else bumps the version. Restoring, reconnecting,
   resizing and auto-placing only change the derived view.
5. **Migration.** The first start builds a document from the old per-screen
   `saved_screens`: the highest epoch and timestamp found there, written by
   *this* machine. The three such documents differ only in writer, so the
   highest machine id wins everywhere. On this desk that is studio, whose copy
   was the correct one. `saved_screens` is then no longer written.

## Consequences

- Every machine shows the same layout, and edges lead to the same neighbours
  whichever machine's own mouse is used.
- One bad write can no longer survive a later good one: a whole new version
  replaces it.
- Wire change (a new message; `ScreenLayoutUpdate` is ignored): every peer
  updates together.
- Two people editing the layout at once means the later edit wins entirely,
  not a blend of the two. For one person's desk that is the right answer.
