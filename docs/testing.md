# Testing

## Running Tests

```bash
# All daemon tests (unit + integration)
cargo test --manifest-path daemon/Cargo.toml

# Unit tests only (faster, no I/O)
cargo test --manifest-path daemon/Cargo.toml --lib

# Integration tests only
cargo test --manifest-path daemon/Cargo.toml --test '*'

# A specific integration test file
cargo test --manifest-path daemon/Cargo.toml --test ipc_integration

# UI tests
cd ui && npm test
```

## Unit Tests (202 tests)

Unit tests are embedded in source files via `#[cfg(test)] mod tests` blocks. They test pure logic without I/O.

| Module | Tests | What's Tested |
|--------|-------|---------------|
| `config.rs` | 13 | `update_saved_screens` (add/overwrite/preserve absent/CRDT metadata/empty), `apply_saved_screens` (restore/skip local/ignore absent/advance epoch), Config serde roundtrip, default values, missing optional fields, update-then-apply roundtrip |
| `ipc/protocol.rs` | 17 | JSON serde roundtrips for all `UiRequest` and `DaemonEvent` variants |
| `ipc/handler.rs` | 8 | RequestHandler Ping→Pong, GetStatus, GetDevices, SimulatePeer (add/disconnect), CreateGroup, status with connected peers, disconnect nonexistent peer |
| `net/protocol.rs` | 24 | Bincode roundtrips for all `WireMessage` variants (handshake, input, focus, heartbeat, file transfer, group, clipboard, screen, lifecycle) |
| `net/codec.rs` | 11 | Length-prefixed frame encoding/decoding, oversized frame rejection, incomplete frame handling, zero-length frame, exact 10MB boundary, corrupted payload, encode length prefix, multiple messages in buffer |
| `net/server.rs` | 8 | `parse_certs` (valid/empty/garbage PEM), `parse_key` (valid/empty/garbage PEM), `PeerServer::new` (valid certs, invalid cert) |
| `screen/arrangement.rs` | 25 | CRDT merge (higher/lower/same epoch, timestamp tie-break, writer_id tie-break, empty remote, idempotent, multiple screens), `set_screen` variants, `set_screens_from_ui` (atomic epoch, empty list, overwrites), `set_screen_from_saved` (metadata, counter advance/no-lower), `remote_wins` dedicated (all 7 comparison paths), remove |
| `screen/edge.rs` | 19 | Edge detection for all four edges, no-adjacent cases, entry point calculation for all edges, clamping to target bounds (x/y), gap tolerance, overlap handling, single screen, three screens nearest, cursor far outside |
| `input/types.rs` | 6 | InputEvent serialization, Modifiers default/equality, MouseButton variants |
| `input/keymap.rs` | 15 | macOS-to-evdev and evdev-to-macOS roundtrips, specific key mappings (letters, numbers, modifiers, function keys, arrows, navigation) |
| `group/state.rs` | 10 | Create/join/leave group, get missing, all_groups, lamport_clock initialization, join idempotency, leave nonexistent, unique IDs |
| `transfer/progress.rs` | 6 | TransferProgress new/update/percent/is_complete/zero_total |
| `transfer/sender.rs` | 5 | `prepare_file` (filename/size/hash, empty, nonexistent), `FileChunkReader` (small/large/empty files) |
| `transfer/receiver.rs` | 6 | `FileReceiver` write+finalize, multiple chunks, hash mismatch, size mismatch, empty file, bytes_written tracking |
| `security/auth.rs` | 10 | `is_known` (known/unknown/empty), `is_trusted` (trusted/untrusted/wrong fingerprint/unknown), in-memory insert/remove, TOML serde roundtrip |
| `security/cert.rs` | 6 | `compute_fingerprint` format (colon-separated uppercase hex, 32 pairs), deterministic, different inputs, empty, known SHA-256 value |
| `clipboard/mod.rs` | 8 | `hash_content` (deterministic, different inputs, empty, unicode, whitespace), `ClipboardWatcher::suppress_next` (sets hash, overwrites, initial zero) |

## Integration Tests

Integration tests are in `daemon/tests/` and test cross-module behavior including I/O.

### ipc_integration.rs (4 tests)

Tests the full IPC server over a real Unix socket:

- `test_ping_pong` — sends `Ping`, expects `Pong`
- `test_get_status` — sends `GetStatus`, validates `DaemonStatus` response fields
- `test_simulate_peer_appears_in_device_list` — uses `SimulatePeer` to add a fake peer, verifies it appears in `DeviceList`
- `test_multiple_peers` — adds multiple simulated peers, verifies all appear

Helper functions:
- `start_test_daemon()` — starts the IPC server in-process (no full daemon)
- `connect_and_send()` — connects to socket, sends request, reads response

### comprehensive_input.rs (5 tests)

Tests the complete keyboard input pipeline:

- `test_realistic_typing_scenario` — full "Hello, World!" sequence with Shift modifiers for capitals and punctuation
- `test_problematic_key_combinations` — Ctrl+C, Ctrl+V, Cmd+A, Ctrl+Shift+Z (multi-modifier)
- `test_escape_hotkey_combinations` — verifies Ctrl+Option+Escape hotkey structure
- `test_critical_keys_wire_serialization` — roundtrip through bincode wire protocol
- `test_input_performance` — benchmark: serialize/deserialize 1000 input events

### input_daemon_integration.rs (5 tests)

Tests the daemon's input event routing logic:

- `test_daemon_input_routing` — routes KeyDown/KeyUp/ModifierChange through peer channels
- `test_focus_transition_events` — FocusEnter/FocusLeave wire message serialization
- `test_escape_hotkey_detection` — detects Ctrl+Option+Escape modifier combination
- `test_keyboard_shortcut_sequences` — Ctrl+C key sequences
- `test_high_frequency_input` — 50 rapid mouse move events through channels

### input_e2e.rs (5 tests)

End-to-end input forwarding tests:

- `test_input_forwarding_flow` — complete flow with keyboard, mouse, and scroll events through channels
- `test_common_keyboard_shortcuts` — Ctrl+C, Cmd+V, Ctrl+Shift+Z
- `test_input_edge_cases` — max u16 keycodes, max i32 mouse positions
- `test_modifier_preservation_through_wire` — all 4 modifiers survive bincode roundtrip
- `test_input_processing_performance` — 1000 events performance benchmark

### input_integration.rs (8 tests)

Platform-specific input injection tests:

- `test_input_event_serialization` — KeyDown, ModifierChange, MouseMove, ScrollWheel
- `test_macos_injector_basic_functionality` — macOS screen size detection
- `test_macos_injector_key_injection` — macOS key and modifier injection
- `test_linux_injector_basic_functionality` — Linux injection (may fail without permissions)
- `test_input_event_channel_flow` — async channel flow
- `test_modifier_combinations` — all modifier combinations
- `test_critical_key_mappings` — macOS-to-evdev keycode mappings
- Windows injector tests (conditional compilation)

### transfer_integration.rs (4 tests)

End-to-end file transfer tests using real temp files:

- `test_sender_receiver_roundtrip` — full prepare_file → chunk read → write_chunk → finalize cycle
- `test_sender_receiver_large_file_roundtrip` — 150KB file spanning 3+ chunks
- `test_sender_receiver_corruption_detected` — corrupted data triggers hash mismatch on finalize
- `test_sender_receiver_empty_file` — zero-byte file roundtrip

### windows_input.rs (10 tests)

Windows-specific tests (`#[cfg(target_os = "windows")]`):

- VK-to-macOS and macOS-to-VK roundtrip mappings
- Windows injector creation and key injection API
- Special key mappings (Return, Escape, Space, arrows)
- Modifier combinations
- Cross-platform event compatibility

## Peer Simulation Tool

Source: `scripts/simulate-peer.js`

A Node.js tool for testing the daemon's peer handling without a real second machine. Connects to the daemon's Unix socket and sends simulated peer events.

### Usage

```bash
# Add 3 simulated peers
node scripts/simulate-peer.js --count 3

# Add peers and disconnect after 10 seconds
node scripts/simulate-peer.js --count 2 --disconnect-after 10

# Interactive mode
node scripts/simulate-peer.js --interactive
```

### Predefined Peers

| Name | Hostname | Resolution |
|------|----------|------------|
| macbook-pro | Travis-MacBook-Pro.local | 2560x1600 |
| linux-desktop | dev-linux.local | 1920x1080 |
| windows-pc | DESKTOP-WIN11.local | 2560x1440 |
| imac-studio | iMac-Studio.local | 5120x2880 |
| dev-server | dev-server.local | 1920x1080 |

### Interactive Commands

| Command | Description |
|---------|-------------|
| `add [name]` | Add a predefined or random peer |
| `remove <id>` | Remove a simulated peer |
| `list` | List active simulated peers |
| `status` | Request daemon status |
| `devices` | Request device list |
| `events` | Toggle event logging |
| `quit` | Disconnect and exit |

## Test Strategy

- **Unit tests** focus on pure logic: serde roundtrips, CRDT merge rules, edge detection geometry, keycode mappings
- **Integration tests** test cross-module flows: IPC server over real sockets, input event routing through channels, wire protocol serialization chains
- **Platform tests** (macOS/Linux/Windows) are conditionally compiled and test OS-specific injector APIs
- **Performance tests** verify that input event processing can handle high-frequency streams (1000+ events)
- **No mocking**: tests use real channels, real sockets, and real serialization — only platform I/O is optionally skipped
