# Discovery

Peers find each other automatically on the local network using mDNS (multicast DNS) via the `mdns-sd` crate. No manual configuration is required for LAN discovery.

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
| `group_id` | Group UUID (only if machine belongs to a group) |

The hostname is normalized to end with `.local.` for mDNS compatibility.

## Service Browsing

The daemon continuously browses for `_openkb-kvm._tcp.local.` services on the network. When a service is resolved, the following processing occurs:

```mermaid
flowchart TD
    A[mDNS service resolved] --> B{Has machine_id property?}
    B -->|No| C[Skip]
    B -->|Yes| D{Same as local machine_id?}
    D -->|Yes| C
    D -->|No| E[Extract first address from service]
    E --> F[Build DiscoveredPeer]
    F --> G[Send DiscoveryEvent::Found]
```

### Filtering

- Services without a `machine_id` TXT property are ignored
- Services matching the local `machine_id` are filtered out (no self-discovery)
- Only the first address from the service's address list is used

## Discovery Events

```rust
enum DiscoveryEvent {
    Found(DiscoveredPeer),
    Lost(String),          // machine_id
}

struct DiscoveredPeer {
    machine_id: String,
    hostname: String,
    address: String,       // "ip:port"
    port: u16,
    group_id: Option<Uuid>,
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

If the same hostname is discovered with a different `machine_id` (e.g., after a daemon reinstall), old entries for that hostname are pruned from the peer list. This prevents ghost peers from accumulating.

## Coordinator Integration

The coordinator receives `DiscoveryEvent` values on a channel and:

1. **Found**: adds peer to `discovered_addresses` map, triggers auto-connect if not already connected or connecting
2. **Lost**: removes from `discovered_addresses`; if the peer is still connected, the connection remains until it naturally drops (heartbeat timeout or error)

Auto-connect only fires if:
- The peer is not already in the `connections` map
- The peer is not already in the `connecting` set (handshake in progress)
