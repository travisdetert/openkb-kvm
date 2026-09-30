# 17. Do not flash by rewriting gamma tables

Date: 2026-09-30

## Status

Accepted — **Implemented 2026-09-30**. Supersedes the "flash by gamma table"
part of [ADR 0015](0015-handoff-arrives-first.md); the rest of 0015 stands.

## Context

ADR 0015 replaced `CGDisplayFade` — which macOS 26 rejects with error 1006, so
studio never flashed — with a flash drawn by stepping each display's gamma
table (`CGSetDisplayTransferByTable`) and writing the captured table back.

Within an hour of deploying it, one of studio's two displays went black and
stayed black until the owner reset its resolution in System Settings. The log
shows the shake detector firing the locate flash four times in two minutes just
before, so flashes could overlap, each writing back a table another had already
changed. The exact failing sequence was not reproduced. What is certain is that
a visual cue could leave a display unusable, with no automatic way back.

## Decision

The arrival and locate flashes go back to `CGDisplayFade`. The display server
owns a fade and always undoes it; nothing the daemon captures is written back.

## Consequences

- **Accepted cost:** studio (macOS 26) has no flash again, only the cursor
  enlargement. Machines where `CGDisplayFade` works keep the flash.
- The timing gains of ADR 0015 are unaffected: the flash still starts in the
  same instant as the cursor, where it runs at all.
- A replacement for macOS 26 must not modify display state that outlives the
  process on failure — an overlay window is the candidate, not gamma.
