# 6. Bind the peer listener dual-stack, explicitly

Date: 2026-09-17

## Status

Accepted

## Context

Two daemons on the same machine discovered each other over mDNS, auto-connected,
and every attempt failed with `Connection refused`. They never paired.

The listener bound `0.0.0.0`, which is IPv4 only. mDNS advertises **every**
address an interface has, and on an IPv6-enabled network — this one is
`2600:1700:dbd4::/64` — the addresses it hands out are IPv6. So peers dialled
IPv6 and the kernel refused, because nothing was listening there.

Two things made this worse than an ordinary bug:

- **It presents as a firewall problem.** "Peer discovered but won't connect" was
  already a row in the manual test plan's troubleshooting table, attributed to
  a blocked TCP port. Anyone hitting this would go and inspect their firewall,
  find nothing, and have no next move.
- **It is invisible to every test we had.** All of them connect over
  `127.0.0.1`, which works perfectly. The bug only appears when something
  chooses the address for you, which is exactly what discovery does.

It surfaced the first time two real daemons were run on one machine — which had
been impossible until ADR 0005's config-directory work, because they would have
shared a certificate and killed each other over one PID file.

## Decision

**The peer listener binds `[::]` with `IPV6_V6ONLY` explicitly disabled**, so a
single socket accepts both families.

1. **The flag is set, never inherited.** Its default differs per platform:
   Windows defaults it *on* (IPv6 only), Linux and macOS usually off. Inheriting
   it would give a listener that works on two of the three targets — the exact
   class of failure this project keeps meeting. `socket2` is used to set it
   before bind; it was already in the dependency tree via tokio, so this adds no
   new supply-chain surface.
2. **IPv4-only is the fallback, not the default.** If the dual-stack bind fails
   — IPv6 disabled at the OS level — the daemon binds `0.0.0.0` and logs a
   warning naming the consequence, rather than failing to start.
3. **IPv4 clients are reported by their IPv4 address.** A v4 peer arriving on a
   dual-stack socket appears as `::ffff:192.168.1.5`. That address is logged,
   shown in the UI and stored against the peer, so left mapped the same machine
   would look like two different peers depending on which family it happened to
   arrive on. `normalize_peer_addr` unmaps it.

## Consequences

**Good.** Peers pair over whichever family discovery gives them. Verified with
two local instances: full TLS handshake over IPv6, certificate fingerprints
exchanged, both sides correctly reporting the peer as untrusted and awaiting
authorization — where before there were zero connections and two refusals.

**Costs and risks.**

- **`SO_REUSEADDR` is now set**, so a restart doesn't have to wait out
  `TIME_WAIT`. It also means a second daemon on the same port fails later (at
  accept time) rather than immediately at bind, which is a slightly worse error
  to diagnose.
- **The regression test needs IPv6 on the host.** It checks for IPv6 loopback
  independently before connecting, so a host without it skips rather than fails.
  That split matters: a naive version would have *skipped* on the old broken
  code and passed green on the bug it exists to catch.
- **This was only ever going to be found by running two real daemons.** The
  in-process harness cannot catch it, because it dials a literal address. Worth
  remembering when deciding what the loopback workflow is for — its value is
  precisely the code paths that choose things for you.
- **IPv6 link-local addresses carry a scope id** (`fe80::…%en0`). Those work
  here, but nothing tests them, and a multi-interface machine is where they get
  interesting.
