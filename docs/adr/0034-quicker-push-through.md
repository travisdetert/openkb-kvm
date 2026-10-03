# 34. A quicker push-through: 100 ms and 50 points

Date: 2026-10-02

## Status

Accepted — **Implemented 2026-10-02**. Supersedes the numbers in ADR 0018 (and
ADR 0022, which applies them to every exit); the push-through itself stands.

## Context

The owner: "can we shorten the delay on switching a little? it would feel a
little more natural."

A crossing needed the pointer against the edge for 150 ms, 80 points of
outward motion, and motion within 60 ms of the crossing. The limits exist so
that a flick up to the menu bar does not send the keyboard away (ADR 0018). The
reference flick decelerates into the edge and stops 56 ms after reaching it.

## Decision

- Dwell **100 ms** (was 150).
- Distance **50 points** (was 80).
- Still pushing within **30 ms** of the crossing (was 60).

The last is what keeps the menu bar safe at the shorter dwell. With 60 ms, the
reference flick (last motion at 56 ms) would still have counted as pushing at
100 ms (44 ms later). With 30 ms it does not. A real push reports motion every
~8 ms, so it passes easily.

## Consequences

- A deliberate push crosses about a third sooner: at ~100 ms rather than
  ~150 ms after reaching the edge.
- The menu-bar flick still never crosses. That is tested at both the old and
  the tighter margin (`screen/push.rs`).
- If it feels too eager, the three constants are the knob.
