# Clipboard & File Transfer

## Clipboard Synchronization

Clipboard content is automatically synced between machines on focus transitions and on change detection.

Source: `daemon/src/clipboard/mod.rs`

### How It Works

Clipboard sync happens in two ways:

1. **On focus transfer**: when `FocusEnter` is sent, the current clipboard text is included in the message. The receiving machine writes it to its local clipboard immediately.

2. **On change detection**: the `ClipboardWatcher` polls for clipboard changes and broadcasts `ClipboardUpdate` wire messages to all connected peers.

```mermaid
sequenceDiagram
    participant ClipA as Clipboard (A)
    participant WatchA as ClipboardWatcher (A)
    participant CoordA as Coordinator (A)
    participant Net as TLS Connection
    participant CoordB as Coordinator (B)
    participant ClipB as Clipboard (B)

    ClipA->>WatchA: Content changed (poll detects)
    WatchA->>CoordA: ClipboardChangeEvent { content }
    CoordA->>Net: ClipboardUpdate { content }
    Net->>CoordB: ClipboardUpdate received
    CoordB->>CoordB: suppress_next(content)
    CoordB->>ClipB: write_text(content)
    Note over ClipB,WatchA: Echo suppression prevents re-broadcast
```

### Echo Suppression

Without suppression, writing peer clipboard content locally would trigger the watcher to broadcast it back, creating an infinite loop. The suppression mechanism:

1. Before writing peer content locally, call `suppress_next(content)` — this stores a hash of the content
2. The watcher's next poll detects the change but compares the content hash against the suppressed hash
3. If they match, the change is suppressed (not broadcast) and the suppressed hash is cleared
4. If they don't match (user changed clipboard independently), the change is broadcast normally

Hash computation uses `std::collections::hash_map::DefaultHasher` stored in an `AtomicU64` for lock-free access between the watcher thread and the coordinator. The suppression is single-shot — after one match, the suppressed hash is cleared. There is no time window; suppression is purely hash-based and consumed on the next matching poll.

### Platform-Specific Polling

**macOS**:
- Uses `NSPasteboard.changeCount` via Objective-C FFI (`objc_msgSend`)
- Polls change count every 250ms (cheap — avoids reading clipboard contents)
- Only reads actual clipboard text when the count changes

**Other platforms**:
- Polls `clipboard.get_text()` every 250ms
- Compares content hash to detect changes

### Filtering

- Empty clipboard content is ignored
- `ContentNotAvailable` errors are treated as empty (returns `None`)
- Unchanged content (same hash as last read) is skipped

### ClipboardManager API

```rust
struct ClipboardManager {
    clipboard: Mutex<arboard::Clipboard>,
}

impl ClipboardManager {
    fn new() -> Result<Self>
    fn read_text(&self) -> Result<Option<String>>
    fn write_text(&self, text: &str) -> Result<()>
}
```

Uses the `arboard` crate for cross-platform clipboard access, wrapped in a `Mutex` for thread safety.

### Mesh Propagation

```mermaid
graph LR
    A["Machine A\nclipboard changes"] -->|ClipboardUpdate| B["Machine B"]
    A -->|ClipboardUpdate| C["Machine C"]
    B -.->|"suppressed\n(echo)"| C
    C -.->|"suppressed\n(echo)"| B
```

Each machine broadcasts clipboard changes to all connected peers. Echo suppression on the receiving end prevents re-broadcast of content that was just written from a peer.

---

## File Transfer

> **Status: Not yet wired into the coordinator.** The wire messages (`FileOffer`, `FileAccept`, `FileReject`, `FileChunk`, `FileComplete`), sender (`FileChunkReader`), receiver (`FileReceiver`), and progress tracker (`TransferProgress`) are all implemented, but the coordinator's `tokio::select!` loop does not yet handle these messages. The UI components for transfer progress are built and ready. Unhandled wire messages are logged as `debug!("Unhandled message...")`.

Files can be sent between peers using an offer/accept/reject flow over the existing TLS connection. Transfers are chunked and integrity-verified.

### Transfer Flow

```mermaid
sequenceDiagram
    participant UI as UI (Sender)
    participant S as Sender Daemon
    participant R as Receiver Daemon

    UI->>S: SendFile { peer_id, path }
    S->>S: prepare_file(path)
    Note over S: Read file, compute SHA-256

    S->>R: FileOffer { transfer_id, filename, size, sha256 }
    R->>R: Prompt user / auto-accept

    alt Accepted
        R->>S: FileAccept { transfer_id }
        R->>R: Create FileReceiver (open file, init hasher)

        loop 64 KB chunks
            S->>R: FileChunk { transfer_id, offset, data }
            R->>R: write_chunk(data)
            R->>R: Update SHA-256 hasher
            Note over R: Track TransferProgress
        end

        S->>R: FileComplete { transfer_id }
        R->>R: finalize()
        Note over R: Verify SHA-256 and size match

    else Rejected
        R->>S: FileReject { transfer_id }
    end
```

### Wire Messages

| Message | Direction | Fields |
|---------|-----------|--------|
| `FileOffer` | Sender -> Receiver | `transfer_id`, `filename`, `size`, `sha256` |
| `FileAccept` | Receiver -> Sender | `transfer_id` |
| `FileReject` | Receiver -> Sender | `transfer_id` |
| `FileChunk` | Sender -> Receiver | `transfer_id`, `offset`, `data: Vec<u8>` |
| `FileComplete` | Sender -> Receiver | `transfer_id` |

### Sender

Source: `daemon/src/transfer/sender.rs`

**File preparation** (`prepare_file`):
- Reads the file and computes a SHA-256 hash in a streaming pass
- Returns `(filename, size, sha256_hex)`

**Chunk reading** (`FileChunkReader`):
- Reads the file in 64 KB chunks
- Tracks current offset for potential resume support
- `next_chunk()` returns `(offset, data)` or `None` when the file is fully read

| Constant | Value |
|----------|-------|
| `CHUNK_SIZE` | 64 KB (64 * 1024 bytes) |

### Receiver

Source: `daemon/src/transfer/receiver.rs`

```rust
struct FileReceiver {
    file: File,
    path: PathBuf,
    expected_size: u64,
    expected_hash: String,
    hasher: Sha256,
    bytes_written: u64,
}
```

- Created with expected size and hash from the `FileOffer`
- `write_chunk(data)`: writes data to file and updates the incremental SHA-256 hasher
- `finalize()`: computes final hash and verifies it matches the expected hash; also verifies file size. Returns an error on mismatch.

### Progress Tracking

Source: `daemon/src/transfer/progress.rs`

```rust
struct TransferProgress {
    transfer_id: String,
    filename: String,
    bytes_transferred: u64,
    bytes_total: u64,
}
```

- `update(bytes)`: accumulates `bytes_transferred`
- `percent()`: returns `(transferred / total) * 100.0` (returns 100.0 if total is 0)
- `is_complete()`: true when `bytes_transferred >= bytes_total`

Progress is reported to the UI via `DaemonEvent::FileTransferProgress` messages during transfer, and `DaemonEvent::FileTransferComplete` when done.
