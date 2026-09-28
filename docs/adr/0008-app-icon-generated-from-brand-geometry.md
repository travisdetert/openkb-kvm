# 8. Generate the app icon from the brand geometry

Date: 2026-09-27

## Status

Superseded by [ADR 0009](0009-app-icon-from-brand-library.md) — the composition moved into `openkb-logo` as `mark-connected`. (Was: Accepted — Implemented 2026-09-27.)

## Context

The app had no icon: packaged builds would ship Electron's default, and running
from source showed it in the dock and window. The icon should be the OpenKB mark
and say what this app is for — one pointer shared across several machines.

The mark lives in `openkb-logo` as a single vector master (`src/geometry.mjs`),
recovered from the original raster by measurement. That repo's rule is that
derived artwork is **generated from the master, never traced** — a traced
derivative is a fork nothing detects when the geometry moves — and that a
derivative which is not itself a brand variant lives in the project that uses
it, vendoring the logo repo as a submodule (openkb-logo ADR-0006, ADR-0007).

## Decision

We will vendor `openkb-logo` at `vendor/brand` and generate the icon with
`scripts/build-icon.mjs`: the mark, with a node on each of its three outer tips
(both wing ends and the tail) joined by a link arc beneath it. The generated
files are committed to `ui/build/`, so a checkout runs and packages without the
submodule or the rendering tools.

Below 32 px the mark's stroke lands sub-pixel and the drawing smears, so the
16–24 px sizes use a simplified master — the mark's solid silhouette plus the
three nodes — following the logo repo's rule to drop detail rather than fake it
(openkb-logo ADR-0011).

```mermaid
flowchart LR
    G[vendor/brand<br/>src/geometry.mjs] --> S[scripts/build-icon.mjs]
    S --> A[ui/build/icon.svg<br/>32 px and up]
    S --> B[ui/build/icon-small.svg<br/>16–24 px]
    A & B --> P[icons/16…1024.png<br/>icon.png · icon.ico · icon.icns]
    P --> EB[electron-builder<br/>packaged app]
    P --> DEV[main process<br/>dev dock + window icon]
```

## Alternatives considered

- **Add a "connected" variant to `openkb-logo` itself.** Rejected: that repo
  holds colour variants of one mark and is deliberately narrow; a composition
  specific to one app is exactly the kind of derivative its ADR-0007 moved out.
- **Copy the geometry into this repo.** Rejected: the copy silently diverges the
  first time the master is corrected.
- **Draw the icon by hand in a graphics tool.** Rejected: not reproducible, and
  it is a trace by another name.
- **Three linked copies of the mark** (the mesh, literally). Rejected after
  rendering: at 32 px each mark is a few pixels and the icon reads as noise.

## Consequences

- **Positive:** the icon follows the mark — a geometry fix in `openkb-logo`
  reaches this app with `git submodule update --remote vendor/brand` and one
  run of the script.
- **Accepted cost:** regenerating needs the submodule (`git submodule update
  --init`) plus `rsvg-convert` and ImageMagick, and `iconutil` for the `.icns`
  (macOS only). Running or packaging the app needs none of them.
- **Follow-ups:** the tray icon is still drawn in code (`ui/src/main/tray.ts`)
  and is not derived from the mark.
