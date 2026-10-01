# 26. Scroll travels in notches from a wheel and in points from a trackpad

Date: 2026-10-01

## Status

Accepted — **Implemented 2026-10-01**.

## Context

The owner: "the scroll speed on macbook2019 is unusably slow", driven from
studio, whose pointing device is a Magic Trackpad.

Two faults compounded:

1. macOS captured scrolling as **line** deltas (`DeltaAxis1/2`). It injected
   them with unit `0`, which is `kCGScrollEventUnitPixel`; the comment beside
   it said "line". So one wheel notch scrolled the driven Mac by one pixel.
2. A trackpad scrolls continuously. Its line deltas are rounded, and mostly 0
   for a slow two-finger drag, so even with the unit fixed most of the motion
   would never leave studio. The real motion is in the point deltas
   (`PointDeltaAxis1/2`).

Linux (`REL_WHEEL`) and Windows (`WHEEL_DELTA`) count whole notches, so
`ScrollWheel` on the wire means notches.

## Decision

```mermaid
flowchart LR
    W[wheel mouse] -->|notches| SW[ScrollWheel]
    T[trackpad / Magic Mouse] -->|points| SS[ScrollSmooth]
    SW --> M1[macOS: line units]
    SS --> M2[macOS: pixel units]
    SW --> L[Linux / Windows: 120 hi-res units per notch]
    SS -->|"points × 120 / 50, carried"| L
```

1. **Two scroll events.** `ScrollWheel` stays whole notches. A new
   `ScrollSmooth`, appended to `InputEvent`, carries points from any
   continuous device (macOS: `IsContinuous` set).
2. **macOS injects** notches as line units and points as pixel units.
3. **Linux and Windows inject in high resolution**, 120 units per notch:
   Linux `REL_WHEEL_HI_RES` / `REL_HWHEEL_HI_RES`, now advertised by the
   uinput device; Windows wheel data in 1/120 notch. Smooth scrolling converts
   at **50 points per notch**, about three lines in GNOME and Windows apps. The
   remainder is carried as exact integers, so slow scrolling adds up. Linux
   also sends the legacy notch axis whenever a whole notch accumulates, as
   kernel drivers do.

## Consequences

- Mac to Mac, a trackpad scroll arrives point for point, including the
  momentum that macOS keeps generating after the fingers lift.
- 50 points per notch is a judgement, not a measurement. If scrolling into
  framework feels fast or slow, that constant is the knob.
- Wire change: every peer updates together.
- Windows: written and compiled, never run (see the backlog in `PROJECT.md`).
