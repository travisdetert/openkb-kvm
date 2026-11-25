# 53. A leak names itself: an allocation tripwire and a memory sampler

Date: 2026-11-24

## Status

Accepted. Implemented in `daemon/src/memwatch.rs`.

## Context

On 2026-11-23 the installed daemon (built 2026-11-20 from the current source)
was holding **1.47 GB** after three days. Nearly all of it was one anonymous
mapping of exactly 2 GiB + 4 KiB: a single buffer that had doubled its way up
and never shrunk. Sampled for two minutes it was flat, and none of it was in
swap, so it had grown in a burst some time earlier and was still referenced.

The machine has 15 GB of RAM; the daemon was the second-largest process on it,
during a week in which the kernel OOM killer fired twice.

Reading the code ruled out the obvious candidates — clipboard reassembly (capped
at 32 MB), the frame decoder (16 MB, reserved in steps), `read_line` buffers,
child-process output, the onboarding list, the Wayland input channel — without
finding the buffer. The daemon log rotates at 5 MB, which repeated
connect-refused warnings fill in about four hours, so the moment it grew was
long gone. A heap profiler would find it, but only if it is attached during a
burst that comes once every few days.

## Decision

The daemon watches its own memory, always, in release builds:

- **Allocation tripwire.** `#[global_allocator]` is `memwatch::Tripwire`, which
  forwards to `System`. Any single allocation or *growing* reallocation of
  64 MB or more writes `[memwatch] large …` with a backtrace to stderr, which the
  app already tees into `openkb-kvm.log`. A buffer doubling to 2 GiB crosses the
  threshold at 64, 128, 256 … MiB and so reports itself — with the code that grew
  it — five or six times. At most 32 reports per run; a thread-local guard keeps
  the allocations made while reporting from reporting themselves.
- **Release line tables.** `[profile.release] debug = "line-tables-only"`, so
  those backtraces carry `file:line`.
- **Resident sampler.** Every 60 s, `VmRSS` (Linux): an `INFO` line every 15
  minutes and a `WARN` the minute it grows by 64 MB, so a jump lines up with
  whatever else the log records at that time.

```mermaid
flowchart LR
  A[allocation] --> T{≥ 64 MB and growing?}
  T -- no --> S[System]
  T -- yes --> R[backtrace → stderr, ≤ 32/run] --> S
  M[sampler 60 s] --> J{+64 MB?} -- yes --> W[WARN]
  R & W --> L[(openkb-kvm.log)]
```

Rejected: a heap profiler (heaptrack, jemalloc profiling) attached on demand —
it needs to be running at the one moment that matters; a hard memory cap on the
daemon — it would turn a leak into a crash of the thing that controls the
keyboard, without saying where the leak is.

## Consequences

- The next burst names its allocation site in the log; the fix follows from
  that. This ADR does not fix the leak.
- Cost: one size comparison per allocation. Allocations of 64 MB are rare in
  this daemon (no legitimate path exceeds the 32 MB clipboard limit), so a
  report is itself a finding.
- The release binary is larger (line tables); speed is unchanged.
- Backtraces name functions and source lines, never data, so they cannot carry
  keystrokes or clipboard contents.
- The sampler is Linux-only for now; the tripwire runs on every platform.
- Proven by `memwatch::tests::a_large_allocation_is_reported`, which allocates
  through the real global allocator and checks the report.
