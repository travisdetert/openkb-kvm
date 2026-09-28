# Screen Arrangement (CRDT)

The spatial layout of all screens across machines is managed by a per-screen Last-Write-Wins CRDT. This allows any peer to edit the arrangement and have changes converge across the mesh without coordination.

Source: `daemon/src/screen/arrangement.rs`

## Data Model

```rust
struct ScreenArrangement {
    screens: HashMap<String, ScreenPosition>,
    edit_epoch_counter: u64,
}

struct ScreenPosition {
    machine_id: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    edit_epoch: u64,    // 0 = auto-positioned, >0 = user-edited
    writer_id: String,  // Machine ID of the writer
    timestamp: u64,     // Wall-clock milliseconds
}
```

Each screen is keyed by `machine_id` in the `screens` map. The `edit_epoch_counter` is a local monotonic counter that only advances on user edits (never on auto-positioning or merges).

## Conflict Resolution

The CRDT uses a three-tier Last-Write-Wins rule to decide which version of a screen position to keep:

```
1. Higher edit_epoch wins
   (user edits always beat auto-positioning)

2. Same epoch -> higher timestamp wins
   (later edit takes precedence)

3. Same epoch + timestamp -> lexicographically higher writer_id wins
   (deterministic tie-breaker)
```

This means:
- Any user edit (`epoch > 0`) always overrides auto-positioning (`epoch = 0`), regardless of timestamp
- Among user edits, the most recent one wins
- In the rare case of simultaneous edits at the exact same millisecond, the machine with the lexicographically greater ID wins

## Write Paths

There are four ways a screen position gets written:

| Function | Caller | edit_epoch | Behavior |
|----------|--------|------------|----------|
| `set_screen()` | Auto-position on peer connect | 0 | Places screen adjacent to existing ones. Does not bump epoch counter. |
| `set_screen_from_ui()` | Single screen drag in UI | counter++ | Bumps the global epoch counter. Screen gets `epoch = new_counter`. |
| `set_screens_from_ui()` | Batch drag-and-drop | counter++ (once) | Atomic: all screens get the same epoch and timestamp. |
| `set_screen_from_saved()` | Config restore on startup | preserved | Restores full CRDT metadata from saved config. Advances counter if saved epoch is higher. |

### Epoch Semantics

```mermaid
flowchart LR
    subgraph "epoch = 0"
        Auto["Auto-positioned\n(placed on connect)"]
    end
    subgraph "epoch > 0"
        User["User-edited\n(dragged in UI)"]
        Saved["Restored from config\n(preserved epoch)"]
    end

    Auto -->|"User drags screen"| User
    User -->|"Daemon restarts"| Saved
    Saved -->|"User drags again"| User
```

Auto-positioned screens (epoch 0) are always overridden by user edits or saved positions. Once a screen has been manually positioned, it stays in the user-edited tier until all CRDT replicas agree.

## Merge Algorithm

When a `ScreenLayoutUpdate` is received from a peer, the merge proceeds as follows:

```mermaid
flowchart TD
    A["Receive ScreenLayoutUpdate\nfrom peer"] --> B["For each remote screen"]
    B --> C{"Screen exists locally?"}
    C -->|No| D["Insert new screen"]
    C -->|Yes| E{"remote_wins()?\n(epoch > timestamp > writer_id)"}
    E -->|Yes| F["Replace local with remote"]
    E -->|No| G["Keep local version"]
    D --> H["After all screens processed"]
    F --> H
    G --> H
    H --> I["Re-pin local screen at (0,0)\ntranslate all coordinates"]
    I --> J["Persist to config"]
    J --> K{"Did anything change?"}
    K -->|Yes| L["Relay to other peers\nNotify UI: ArrangementUpdated"]
    K -->|No| M["Skip relay (idempotent)"]
```

### Coordinate Transforms

Each machine pins its own screen at `(0, 0)`. When receiving a layout from a peer:

1. Find the local machine's screen in the remote's coordinate system
2. Calculate offset `(dx, dy)` between remote's position and `(0, 0)`
3. Transform all remote positions by subtracting `(dx, dy)`
4. Perform per-screen LWW merge
5. Re-pin local at `(0, 0)` by translating all coordinates again

This ensures every machine sees the same relative arrangement but with itself as the origin.

### Merge Properties

- **Idempotent**: merging the same update twice produces no change
- **Convergent**: all replicas converge to the same state given the same set of updates
- **Relay gating**: updates are only relayed to other peers if the merge actually changed something, preventing broadcast storms
- **Unmentioned screens preserved**: if the remote update doesn't include a screen that exists locally, the local version is kept (important for peers that haven't seen all machines)
- **UI edits move screens, never resize them**: `set_screens_from_ui` keeps any size already known for a screen and takes the UI's only for a screen it has never held. The UI once sent a 1920×1080 placeholder for a peer whose status hadn't arrived, which replaced macbook2019's real 1680×1050.
- **Only placement merges, never size**: when a remote record wins, its `x`/`y` and CRDT metadata are taken but the `width`/`height` already known locally are kept. A screen's size is measured by the machine that owns it (this daemon for its own screen, the peer's `Hello` for a peer), so a copy relayed by anyone else can only be as good or stale. A size is taken from a merge only for a screen seen for the first time. Before this rule, a size saved during a run that measured wrong (1920×1080 on a 1920×1200 panel) outranked the fresh measurement on every restart.

## Persistence

Screen positions persist to `<config dir>/config.toml` as `[[saved_screens]]` entries with full CRDT metadata.

Source: `daemon/src/config.rs`

```toml
[[saved_screens]]
machine_id = "abc-123"
x = 1920
y = 0
width = 2560
height = 1440
edit_epoch = 3
writer_id = "def-456"
timestamp = 1709123456789
```

### Save Behavior (`update_saved_screens`)

- Screens in the current arrangement overwrite their saved entry
- Saved entries for peers **not** in the current arrangement are preserved
- This means layouts survive daemon restarts and temporary disconnects

### Restore Behavior (`apply_saved_screens`)

- On startup, saved positions are applied to any screens already in the arrangement
- The local machine's screen is **never** moved (always pinned at `(0, 0)`)
- Screens for peers not yet connected are ignored (they'll be auto-positioned on connect, then the saved position may win via CRDT merge)
- If a saved epoch is higher than the current counter, the counter advances to match

## UI Integration

The React `ScreenArrangement` component renders screens as an SVG canvas with drag-and-drop:

1. User drags one or more screens
2. On drop, `snapGroupToEdges()` snaps to nearest edge alignment
3. Component calls `UpdateArrangement` IPC request with new `ScreenRect` list
4. Daemon calls `set_screens_from_ui()` (atomic batch, one epoch bump)
5. Daemon persists to config
6. Daemon broadcasts `ScreenLayoutUpdate` to all peers
7. Peers merge, persist, and notify their own UIs with `ArrangementUpdated`

### Overlap Detection on Restore

When a peer connects and has a saved position, the coordinator checks if restoring that position would overlap the local screen. If the saved rectangle intersects the local screen's bounds, the saved position is discarded and the peer is auto-positioned to the right instead.

### Stale Screen Pruning

After a CRDT merge from a peer, the coordinator prunes screens whose `machine_id` is unknown — i.e., not the local machine and not in the current `connections` map. This removes ghost entries from peers that regenerated their UUID/config.

### Edge Debounce Suppression

Several operations reset `last_edge_transition` to `Instant::now()` to suppress false edge detections for 250ms:

- `UpdateArrangement` from the UI (screens moved)
- `ScreenLayoutUpdate` merge from a peer (arrangement changed)
- Peer connect (new screen added)
- `FocusEnter` received (we just became the active machine)
- `FocusReclaim` sent (local user reclaimed)
- Focus returned to local (any cause)

This prevents the cursor's current position from immediately triggering an edge hit after the arrangement shifts underneath it.

### Screen Grouping

Screens can be locked or unlocked in the UI:
- **Locked** (default): dragging one screen flood-fills adjacent locked screens and moves them as a group
- **Unlocked**: screen can be dragged independently
