# 15. A handoff arrives before anything else

Date: 2026-09-29

## Status

Accepted — **Implemented 2026-09-29** (f580b98). Measured before and after
below. The gamma-table flash is **superseded by [ADR 0017](0017-no-gamma-table-flash.md)**
(it left a display black); the rest stands.

## Context

Two complaints about crossing to another screen: the cursor shows up
noticeably after the arrival flash, and a large clipboard delays the move.
Before changing anything, each step of a crossing was given a timing mark
(`daemon/src/timing.rs`) and crossings studio → macbook2019 were driven
synthetically (`scripts/handoff-bench.py`), with a small clipboard and with a
fresh 26 MB one copied just before each crossing. Baseline, ms from the edge
hit:

| step | small clipboard | 26 MB in flight |
|---|---|---|
| handoff read on macbook2019 | 3–100 (Wi-Fi) | 4–42 |
| cursor placed + shown | +0.2 after read | +0.2 after read |
| flash starts | **+100 after cursor** | +100 after cursor |
| first forwarded move applied | **+100 after cursor** | +100 after cursor |

Findings:

- The receiving coordinator **slept 100 ms** after placing the cursor (to let
  the warp's own mouse events drain before arming reclaim detection). The flash
  and every forwarded move waited behind it, so the pointer sat frozen at the
  entry point and then jumped — perceived as the cursor arriving late.
- **studio never flashed.** `CGDisplayFade` returns error 1006 on macOS 26.
- A clipboard in flight delayed the handoff by up to ~40 ms: the writer finished
  the 64 KB chunk it was on, and then the handoff queued behind bulk bytes
  already in the kernel's send buffer, which priority ordering cannot reach.
- The focus-state UI notification (an awaited channel send) ran before the
  cursor was placed.

## Decision

On arrival, place and show the cursor and start the flash in the same instant,
and let nothing run before them.

- **No wait in the coordinator.** Reclaim detection is armed by a deadline
  (`RECLAIM_ARM_DELAY`, 100 ms) checked on the 16 ms tick, instead of a sleep.
  The UI notification moves after the flash starts.
- **Flash by gamma table.** Each display's transfer table is captured, blended
  towards white for the pulse (`CGSetDisplayTransferByTable`), and restored
  exactly. It needs no reservation, takes effect on the next refresh, and works
  where `CGDisplayFade` no longer does.
- **Clipboard cannot get in the way of a handoff.**
  - One latest-wins clipboard job per peer, cut into 16 KB frames as it is
    sent; a newer copy cancels the transfer in flight.
  - Clipboard and file data to a peer pause for 250 ms after focus moves to it.
  - `TCP_NOTSENT_LOWAT` caps the unsent bytes in the kernel at 16 KB (macOS,
    Linux), so priority frames overtake bulk at the socket too.

```mermaid
sequenceDiagram
    participant A as Controller
    participant B as Target
    A->>A: edge hit
    A->>B: FocusEnter (priority, ahead of all bulk)
    A->>A: hold clipboard to B for 250 ms
    B->>B: warp + show cursor
    B->>B: flash starts (same instant, own thread)
    B->>B: forwarded moves applied immediately
    B-->>B: +100 ms: arm reclaim detection (deadline)
```

### Result

Same benchmark after the change (f580b98 on studio and macbook2019), ms:

| step | before | after |
|---|---|---|
| flash start, after cursor placed | 100–102 | **0.2–11** (within one 60 Hz frame) |
| first forwarded move applied, after cursor placed | ~100 | **0.2–8** |
| studio flash on return | never (error 1006) | **1–4 after the cursor**, both displays |
| handoff read, crossing during a 26 MB transfer | 16–42 | 26 (one crossing landed mid-transfer; the transfer paused and finished after) |

The network hop itself (edge hit → read, 3–96 ms here) is Wi-Fi to
macbook2019 and is unchanged by this decision.

## Alternatives considered

- **Keep the sleep, flash first.** Rejected: the flash would lead the cursor,
  and moves would still freeze for 100 ms.
- **Drop the arming delay altogether.** Rejected: Linux and Windows have no
  movement grace period, so the warp's own events would reclaim at once.
- **A second TCP connection for bulk data.** Would separate the paths fully,
  but needs a second handshake and TOFU pairing per peer. The unsent-bytes cap
  gets most of the benefit on one connection.
- **Transfer large clipboards only on paste.** Deferred to its own decision:
  knowing when a paste happens needs either keystroke interception, which
  misses menu pastes and would silently paste stale content, or native lazy
  clipboards on each OS.

## Consequences

- **Positive:** the cursor is placed, shown and moving from the moment the
  handoff arrives, with the flash in the same instant; studio flashes again; a
  clipboard transfer can delay a handoff by at most about one 16 KB frame.
- **Accepted cost:** a clipboard copied just before a crossing reaches that
  peer up to 250 ms later.
- **Accepted cost:** gamma flashing briefly overrides the display's tables. If
  the daemon died mid-flash, macOS is documented to restore a process's gamma
  changes when it exits — not verified here.
- **Windows** has no unsent-bytes cap; its handoffs rely on frame ordering and
  the 250 ms hold alone.
