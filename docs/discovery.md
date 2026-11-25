# Discovery

Peers find each other automatically on the local network using mDNS (multicast DNS) via the `mdns-sd` crate. No manual configuration is required for LAN discovery.

The crate is pinned at **0.21 or later**: 0.11 let its record-timer heap grow without bound under mDNS traffic, which memwatch traced to a 2 GiB buffer ([ADR 0055](adr/0055-upgrade-mdns-sd-for-its-timer-leak.md)). Resolved addresses arrive as `ScopedIp` and are ranked as plain `IpAddr`s; since 0.17 peers also advertise loopback, which ranking drops.

Source: `daemon/src/discovery/service.rs`

## Service Registration

Each daemon registers an mDNS service on startup:

| Field | Value |
|-------|-------|
| Service type | `_openkb-kvm._tcp.local.` |
| Instance name | `openkb-{machine_id[..8]}` (first 8 chars of UUID) |
| Port | Configured listen port (default 29800) |

### TXT Properties

| Property | Description |
|----------|-------------|
| `machine_id` | Full UUID identifying this machine |
| `hostname` | Local hostname |

The service record's **host** is `openkb-<first 12 of machine_id>.local.`
(`service_host_name()`), never the machine's own name. It used to be the first
label of the hostname — `framework.local.` — which avahi and Bonjour already
publish for the machine; the duplicate claim made avahi rename framework to
`framework-2.local` the moment the app started, so `framework.local` stopped
resolving, and studio gained an invented `studio.local`. Peers connect by the
record's addresses and display the `hostname` TXT property, so the host name
is never shown or dialled.

## Service Browsing

The daemon continuously browses for `_openkb-kvm._tcp.local.` services on the network. When a service is resolved, the following processing occurs:

```mermaid
flowchart TD
    A[mDNS service resolved] --> B{Has machine_id property?}
    B -->|No| C[Skip]
    B -->|Yes| D{Same as local machine_id?}
    D -->|Yes| C
    D -->|No| E[Rank every advertised address<br/>drop link-local / loopback]
    E --> F[Build DiscoveredPeer]
    F --> G[Send DiscoveryEvent::Found]
```

### Filtering

- Services without a `machine_id` TXT property are ignored
- Services matching the local `machine_id` are filtered out (no self-discovery)
- **Every** advertised address is kept, ranked by `rank_addresses()`: private
  IPv4, other IPv4, global IPv6, then ULA IPv6. Link-local (`fe80::`, no scope id
  in mDNS) and loopback are dropped. A peer with no usable address is skipped.
- Ranking matters because mDNS hands over an unordered set that includes dead
  addresses — macOS keeps advertising a *deprecated* ULA prefix long after the
  router stopped routing it. Taking whichever address came out first used to
  land on it at random and hang the connection.

## Discovery Events

```rust
enum DiscoveryEvent {
    Found(DiscoveredPeer),
    Lost(String),          // machine_id
}

struct DiscoveredPeer {
    machine_id: String,
    hostname: String,
    addresses: Vec<String>, // "ip:port" / "[v6]:port", best first
}
```

### Event Flow

```mermaid
sequenceDiagram
    participant D1 as Daemon A
    participant mDNS as mDNS (LAN)
    participant D2 as Daemon B

    D1->>mDNS: Register _openkb-kvm._tcp.local.
    D2->>mDNS: Register _openkb-kvm._tcp.local.
    D2->>mDNS: Browse _openkb-kvm._tcp.local.
    mDNS-->>D2: Resolved: Daemon A (host, port, machine_id)
    D2->>D2: DiscoveryEvent::Found(DiscoveredPeer)
    D2->>D1: TCP connect + TLS handshake

    Note over D1,D2: Connection established

    D1--xmDNS: Service unregistered (shutdown)
    mDNS-->>D2: Service removed
    D2->>D2: DiscoveryEvent::Lost(machine_id)
```

## Stale Entry Cleanup

A discovery updates **only where a machine can be reached**. Its connection
state and screen size come from the live connection, and a record without a
`hostname` TXT property keeps the name already known (never the mDNS host name
`openkb-<id>.local`). Until 2026-10-02, every mDNS refresh re-inserted a peer as
disconnected with a 0x0 screen, and the UI replaced its entry with that. Every
window then showed no machine connected and redrew screens at a fallback size,
overlapping. The UI now merges discovery into what it knows
(`notePeerDiscovered`).

If the same hostname is discovered with a different `machine_id` (e.g., after a daemon reinstall), old entries for that hostname are pruned from the peer list. This prevents ghost peers from accumulating.

## Coordinator Integration

The coordinator receives `DiscoveryEvent` values on a channel and:

1. **Found**: stores the peer's ranked addresses in `discovered_addresses`, triggers auto-connect if not already connected or connecting
2. **Lost**: removes from `discovered_addresses`; if the peer is still connected, the connection remains until it naturally drops (heartbeat timeout or error)

Auto-connect only fires if:
- The peer is not already in the `connections` map
- The peer is not already in the `connecting` set (handshake in progress)

Every dial goes through `net::client::Dialer`, which reports a failure as
`PeerEvent::ConnectFailed` so the `connecting` guard is always cleared. A retry
sweep in the watchdog re-dials any discovered-but-disconnected peer every 10 s,
so a failed attempt never waits on an mDNS re-announcement.
