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
| `screen_width` | u32 | `1920` | Local screen width in pixels |
| `screen_height` | u32 | `1080` | Local screen height in pixels |
| `saved_screens` | Array | `[]` | Persisted screen arrangement with CRDT metadata |
| `match_physical_size` | bool | `false` | Scale motion to each peer by its display density relative to ours ([ADR 0023](adr/0023-normalize-machines.md)) |
| `match_cursor_size` | bool | `false` | Peers we drive show their cursor at our physical cursor size, and put their own back after |
| `pointer_speed` | table | `{}` | Pointer speed per peer machine id, 0.5–2.0; an absent peer is 1.0 |

Two more files can appear in the config directory: `input-capture-restore-token`
(0600; GNOME's remembered input-capture grant, portal v2+ only) and
`cursor-size-restore` (the user's own cursor size while cursor matching has
changed it; restored and removed at the next start if the daemon died first).

### Socket Path Resolution

The default socket path is resolved in order:
1. `dirs::runtime_dir()` (e.g., `/run/user/<uid>/`)
2. `$TMPDIR`
3. `/tmp`

Appended with `openkb-kvm.sock`.

## Layout

`[layout]` holds the screen layout document ([ADR 0028](adr/0028-the-layout-is-one-document.md)):
`version` (`epoch`, `timestamp`, `writer`) and `positions` (machine id → `[x, y]`,
in the writer's coordinates). It is written by UI edits and by adopting a newer
version from a peer.

## Saved Screens (legacy)

Read once, on the first start without `[layout]`, to migrate; no longer written.
The `[[saved_screens]]` array stored screen positions with per-screen CRDT metadata.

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

## Groups (removed)

There are no groups. The machines that share a desk are the ones you have
paired (TOFU, see [security](security.md)); a partial "groups" feature that
would have labelled them a second way was removed (ADR 0021). An old config
file's `group_id` line is ignored.

