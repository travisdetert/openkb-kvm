# 43. Show each machine's monitors

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**.

## Context

A machine is one rectangle in the arrangement: the bounding box of its
displays. studio, with a 2560×1440 main display and a 1920×1080 one beside it,
appeared as a single 4480×1440 screen. Nothing showed that it has two monitors,
or that the corner below the shorter one is covered by no display at all. That
corner is why some pushes slide along an edge (ADR 0029). The owner: "let's
make it more obvious that one machine has 2 screens if possible".

## Decision

- **Each platform reports its monitors** relative to its screen's top-left
  (`PlatformAdapter::monitors`, normalized by `screen::monitors::normalize`):
  - macOS from its active displays;
  - GNOME from Mutter's logical layout;
  - anything else as one monitor covering the screen.
- **Peers exchange them** in a new `WireMessage::Monitors`, sent after every
  handshake. Like everything else from an unpaired peer, it is dropped until
  pairing. A peer's list is checked before use (`accept_from_peer`: at most
  16, sane coordinates, inside the screen size it announced); otherwise the
  machine is drawn as one screen.
- **The UI** draws a machine with two or more monitors as a faint case with one
  panel per monitor, each labelled with its resolution:
  - an area no monitor covers stays visibly empty;
  - the name sits on the largest monitor;
  - "N displays" replaces the single resolution.

  Machines with one monitor look as before (`monitorLayout.ts`).

## Consequences

- studio reads as two displays on every machine's arrangement. The screenshots
  show it from the real hardware.
- A 0.2.x peer cannot decode `Monitors`, so mixed versions should all be
  upgraded. A versioned protocol is plan item 2.1.
- Monitors are read at startup. Plugging in or removing a display shows after
  the daemon restarts.
