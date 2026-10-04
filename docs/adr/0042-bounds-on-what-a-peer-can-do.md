# 42. Bounds on what a peer can do

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**.

## Context

The pre-production review (docs/security/pre-production-plan.md) found that,
even after authentication, a peer faced few limits:

- **M2:** a paired peer could take control right after the local user took it
  back, in a loop.
- **M3:** keys and buttons it held stayed held on this machine when control
  ended (only the driving side released them).
- **M5:** any host could hold handshakes open with no timeout or cap. The
  decoder reserved a frame's declared 16 MB before any of it arrived.
- **M6:** an unauthenticated mDNS advert reusing a connected peer's hostname
  dropped that connection, and could redirect reconnects.
- **M4:** file offers were unbounded per peer, received files were not
  quarantined, and right-to-left-override names passed.

## Decision

| Finding | What changes | Where |
|---|---|---|
| M2 | After a local reclaim, that peer is refused for 2 s. A refused hand-off is answered with `FocusReclaim`, so the peer releases its own input rather than forwarding into nothing. | `security::control` |
| M3 | The driven side tracks what it injected that is still down, and releases it whenever the peer stops driving: disconnect, reclaim, leave or forget. One check at the top of the coordinator loop covers every path. | `input::held` |
| M5 | Inbound TLS plus Hello must finish within 10 s. At most 4 unfinished handshakes per address and 32 in total, and an established connection frees its slot. The decoder reserves in steps of at most 64 KiB. | `net::server`, `net::codec` |
| M6 | Discovery never drops a live connection. Adverts never change a connected peer's addresses, and offline they are tried only after the known ones. | `net::discovery_addresses` |
| M4 | At most 4 concurrent offers per peer, no reused ids, and 1 GiB must stay free. macOS quarantine on received files. Invisible formatting characters are refused in names. Accept is sent only after the file exists. | `transfer::receiver` |

Each row has tests that perform the attack: `attack_slowloris`,
`a_giant_length_prefix_*`, `a_peer_cannot_reseize_*`,
`everything_still_down_is_released`, `a_spoofed_advert_cannot_redirect_*`,
`offers_are_bounded_*`, `invisible_format_characters_are_refused`, and
`received_files_are_quarantined_on_macos` (on a real file).

## Consequences

- Someone deliberately moving back across the edge within 2 s of touching
  this machine has to push again.
- Still open in the plan: an accept prompt for files (1.7), and lock-screen
  awareness plus a persistent "being controlled" indicator (1.4).
