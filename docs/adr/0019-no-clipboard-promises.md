# 19. Copy and paste never wait: no clipboard promises

Date: 2026-09-30

## Status

Accepted — **Implemented 2026-09-30**. Supersedes the transfer-on-paste part
of [ADR 0016](0016-large-clipboards-transfer-on-paste.md). Its offer/request
messages and the content hash stay; receivers now request at once.

## Context

ADR 0016 moved large clipboards only when pasted, using macOS clipboard
promises: the paste asked our provider, which fetched the data from the peer
while the pasting app waited.

In use, the owner saw pastes lock up and a "copy to machine" progress UI, and
set the rule: *"copy/paste should NEVER be a visible operation that blocks
moving on with the next thing."* A promise is exactly that — a paste that waits
on the network. It also cost more than it saved:

- It depended on macOS behaviour found only by experiment (the provider is
  asked on the main thread alone), so the coordinator had to leave the main
  thread — which broke cursor hiding: the controlling Mac's cursor stayed
  visible after a crossing.
- Universal Clipboard, Apple's own lazy clipboard sync, fought it: the same
  copy crossed the network three times, and its "Pasting from…" window is the
  visible, blocking behaviour the owner rejected.
- The owner's direction is to rely on macOS-specific mechanisms as little as
  possible.

## Decision

Every copy moves in the background, eagerly, as soon as it is copied —
chunked, latest-wins, held back during handoffs (ADR 0015), paired peers only.
A paste reads only what is already local, so it never waits and never shows
anything.

Large copies still go out as a `ClipboardOffer` carrying the content hash; the
receiver ignores content it already holds and otherwise requests it
immediately. The macOS promise code, the main-thread run loop and the
Objective-C dependencies are removed; the coordinator runs on the main thread
again.

## Consequences

- **Positive:** pastes are instant and silent; no macOS clipboard internals;
  cursor hiding works again with plain calls.
- **Accepted cost:** every large copy crosses to every paired machine whether
  or not it is pasted (up to 32 MB), as before ADR 0016. It is paced so that
  it never delays input or a handoff.
- **Recommended:** turn off Handoff between the Macs (System Settings →
  General → AirDrop & Handoff). Universal Clipboard otherwise runs a second,
  blocking, visible sync of the same clipboards.
