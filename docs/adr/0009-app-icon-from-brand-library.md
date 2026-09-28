# 9. Take the app icon from the brand library

Date: 2026-09-27

## Status

Accepted — **Implemented 2026-09-27**. Supersedes [ADR 0008](0008-app-icon-generated-from-brand-geometry.md).

## Context

ADR 0008 drew the "connected" icon here, from the brand geometry, because
`openkb-logo` held only recolours of one mark and its ADR-0007 sends app-specific
derivatives to their consumers.

The composition turned out not to be app-specific: *one pointer spanning several
machines* is a sign any multi-device tool in the family can use. It moved into the
library as `mark-connected` (openkb-logo ADR-0013), which also formalised the
small-size rule this repo had improvised: the reduced form now starts below a floor
**computed from the geometry** (42.5 px), where ADR 0008 had picked 24 px by eye.

## Decision

We take the icon from the library. `scripts/build-icon.mjs` now copies
`mark-connected` from `vendor/brand/dist` (every PNG size, `.icns`, `.ico`, the full
and reduced SVG masters) into `ui/build/`. Nothing is drawn in this repo.

## Alternatives considered

- **Keep drawing it here alongside the library copy.** Rejected: two definitions of
  the same icon is the drift the library exists to prevent.
- **Reference `vendor/brand/dist` directly from electron-builder and the main
  process.** Rejected: every checkout would then need the submodule initialised just
  to run the app. Copying keeps the committed `ui/build/` self-sufficient.

## Consequences

- **Positive:** a change to the mark or the composition reaches this app with
  `git submodule update --remote vendor/brand` and one run of the script; no
  drawing code to keep in step.
- **Changed output:** 32 px now uses the reduced form (the library's computed floor
  is 42.5 px), so the 32 px PNG, `.icns` and `.ico` differ from ADR 0008's build.
  Every other size is byte-identical.
- **Unchanged:** outputs remain committed; running or packaging needs neither the
  submodule nor any tools.
