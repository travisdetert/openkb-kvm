# 55. Upgrade mdns-sd to fix its timer leak

Date: 2026-11-24

## Status

Accepted. Follows ADR 0054 (a leak names itself).

## Context

On 2026-11-25 at 00:53 UTC the memwatch tripwire (ADR 0054) caught one buffer
on the framework doubling 32 → 64 → 128 MiB, while resident memory jumped
from 44 to 187 MiB in a minute. Every frame of the backtrace was inside
`mdns-sd` 0.11.5, on its own daemon thread: `add_timer`
(`service_daemon.rs:1071`), called from the response handler (1760).

Reading 0.11.5 explains the growth:

- **Push.** Every received response pushes two timers (expire, refresh) for
  every answer record, including records already cached
  (`handle_response`, 1717–1760). A peer advertising 20 addresses adds about
  50 timers per response.
- **Pop.** The run loop pops at most **one** timer per pass, and only once it
  has passed (`run`, 517–521). Expire times sit up to 75 minutes out.
- **No shrink.** The heap is a `BinaryHeap` over a `Vec`, which doubles and
  never gives memory back. That matches ADR 0054's 2 GiB anonymous mapping
  (≈ 268 M eight-byte entries).
- **Whole-LAN input.** 0.11.5 caches, and times, every mDNS response on the
  network, not only `_openkb-kvm._tcp`.

Upstream fixed this in 0.13.6 (2025-04-07): "remove expired timers and skip
DNS datagrams that are not for us" (#338). Version 0.21 drains every expired
timer per pass (`pop_timers_till`). It also rate-limits responses per record
per interface (RFC 6762 §6, 0.20).

What caused that particular burst (on the order of 200,000 timer pushes a
second) is **unknown**. The log that would show it was on `/run/user`, which
was cleared at the next logout. The upgrade removes the drain bottleneck
whatever the trigger was.

## Decision

Upgrade `mdns-sd` from 0.11.5 to 0.21 (0.21.7 at the time of writing), the
current line, not the minimum 0.13.6. That brings the later fixes for
container bridges, interfaces that are down, and address tracking that the
fleet's Docker and IPv6-privacy-address machines exercise.

Our only adaptation: resolved addresses are now `ScopedIp` and are converted
to `IpAddr` before ranking.

## Consequences

- The timer heap is bounded by live records, not by traffic volume.
- Loopback interfaces are enabled by default since 0.17, so peers advertise
  `127.0.0.1` too. `rank_addresses` already drops loopback.
- Mixed fleets (0.11 and 0.21 during a rollout) interoperate, since both speak
  standard mDNS.
- memwatch stays on: if a buffer grows again, the tripwire names it.
