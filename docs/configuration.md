# Configuration

All configuration is stored in TOML format. The daemon creates default config files on first run.

Source: `daemon/src/config.rs`

## File Locations

> **Where this actually is.** The daemon resolves one config directory and puts
> everything in it. It is **not** `~/.config` on every platform:
>
> | OS | Config directory |
> |----|------------------|
> | macOS | `~/Library/Application Support/openkb-kvm/` |
> | Linux | `~/.config/openkb-kvm/` |
> | Windows | `%APPDATA%\openkb-kvm\` |
>
> Override it with `--config-dir <path>` or `OPENKB_CONFIG_DIR`, which is how
> several daemons run on one machine with separate identities.

| File | Purpose |
|------|---------|
| `<config dir>/config.toml` | Main daemon configuration |
| `<config dir>/cert.pem` | TLS certificate (see [Security](security.md)) |
| `<config dir>/key.pem` | TLS private key (see [Security](security.md)) |
| `<config dir>/known_peers.toml` | Trusted peer fingerprints (see [Security](security.md)) |

The directory is resolved once per process by `config::config_dir()`, which honours `--config-dir` and `OPENKB_CONFIG_DIR` before falling back to `dirs::config_dir()`. Note `dirs::config_dir()` is `~/Library/Application Support` on macOS, **not** `~/.config`.

## config.toml

### Full Example

```toml
machine_id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890"
listen_port = 29800
ipc_socket_path = "/tmp/openkb-kvm.sock"
screen_width = 2560
screen_height = 1440

# Optional: group membership
group_id = "550e8400-e29b-41d4-a716-446655440000"

# Saved screen positions (one entry per peer)
[[saved_screens]]
machine_id = "peer-abc-123"
x = 2560
y = 0
width = 1920
height = 1080
edit_epoch = 3
writer_id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890"
timestamp = 1709123456789

[[saved_screens]]
machine_id = "peer-def-456"
x = -1920
y = 0
width = 1920
height = 1080
edit_epoch = 1
writer_id = "peer-def-456"
timestamp = 1709123400000
```

### Fields

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `machine_id` | String | Random UUID v4 | Unique identifier for this machine, generated on first run |
| `listen_port` | u16 | `29800` | TCP port for TLS peer connections |
| `ipc_socket_path` | String | `$TMPDIR/openkb-kvm.sock` | Unix socket path for UI communication |
| `group_id` | UUID (optional) | none | Group this machine belongs to |
| `screen_width` | u32 | `1920` | Local screen width in pixels |
| `screen_height` | u32 | `1080` | Local screen height in pixels |
| `saved_screens` | Array | `[]` | Persisted screen arrangement with CRDT metadata |

### Socket Path Resolution

The default socket path is resolved in order:
1. `dirs::runtime_dir()` (e.g., `/run/user/<uid>/`)
2. `$TMPDIR`
3. `/tmp`

Appended with `openkb-kvm.sock`.

## Saved Screens

The `[[saved_screens]]` array stores screen positions with full CRDT metadata so that layouts survive daemon restarts and temporary peer disconnects.

### Fields

| Field | Type | Description |
|-------|------|-------------|
| `machine_id` | String | Peer's machine UUID |
| `x` | i32 | X coordinate in the arrangement |
| `y` | i32 | Y coordinate in the arrangement |
| `width` | u32 | Screen width in pixels |
| `height` | u32 | Screen height in pixels |
| `edit_epoch` | u64 | CRDT epoch (0 = auto, >0 = user-edited) |
| `writer_id` | String | Machine ID that last wrote this position |
| `timestamp` | u64 | Wall-clock milliseconds when position was set |

### Save Behavior

`Config::update_saved_screens(arrangement)`:

```mermaid
flowchart TD
    A[Current saved_screens] --> B["Drain into HashMap\nby machine_id"]
    C[Current arrangement.screens] --> D["Overwrite entries\nin HashMap"]
    B --> D
    D --> E["Collect back into\nsaved_screens Vec"]
```

- Screens present in the arrangement overwrite their saved entry
- Screens **not** in the arrangement (offline peers) are preserved
- This means a peer that disconnects temporarily keeps its saved position

### Restore Behavior

`Config::apply_saved_screens(arrangement)`:

- Iterates saved screens and applies them to the arrangement via `set_screen_from_saved()`
- **Skips the local machine** — the local screen is always pinned at `(0, 0)`
- **Ignores absent peers** — if a saved screen's machine_id isn't in the arrangement, it's skipped
- If a saved screen's `edit_epoch` exceeds the arrangement's `edit_epoch_counter`, the counter is advanced

## Config API

```rust
struct Config {
    machine_id: String,
    listen_port: u16,
    ipc_socket_path: String,
    group_id: Option<Uuid>,
    screen_width: u32,
    screen_height: u32,
    saved_screens: Vec<SavedScreen>,
}

impl Config {
    fn load() -> Result<Self>           // Load from disk or create default
    fn save(&self) -> Result<()>        // Write to disk
    fn update_saved_screens(&mut self, arrangement: &ScreenArrangement)
    fn apply_saved_screens(&self, arrangement: &mut ScreenArrangement)
}
```

`Config::load()` creates the config directory and a default config file if they don't exist. The `machine_id` is a random UUID v4 generated once and persisted.

## Groups

> **Status: Partially implemented.** The `GroupManager` state, IPC messages (`CreateGroup`, `JoinGroup`, `LeaveGroup`), and wire messages (`GroupJoin`, `GroupLeave`, `GroupMemberList`) are all defined. The `RequestHandler` has a stub `CreateGroup` handler that generates a UUID and broadcasts `GroupUpdated`. However, the coordinator does not handle `GroupJoin`/`GroupLeave`/`GroupMemberList` wire messages from peers — they are logged as unhandled. Group membership is not persisted or synced across the mesh.

Source: `daemon/src/group/state.rs`

Group membership is managed in-memory by `GroupManager`:

```rust
struct GroupManager {
    groups: HashMap<Uuid, GroupState>,
}

struct GroupState {
    id: Uuid,
    name: String,
    members: Vec<String>,
    lamport_clock: u64,
}
```

| Method | Description |
|--------|-------------|
| `create_group(name)` | Creates a new group with a random UUID |
| `join_group(id, name)` | Joins a group, creating it if it doesn't exist |
| `leave_group(id)` | Removes the group from local state |
| `get_group(id)` | Returns group state if it exists |
| `all_groups()` | Returns all known groups |

Group changes are broadcast to peers via `GroupJoin`, `GroupLeave`, and `GroupMemberList` wire messages. The `group_id` is also included in mDNS service properties and the `Hello` handshake message.
