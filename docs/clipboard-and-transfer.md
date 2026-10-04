# Clipboard & File Transfer

## Clipboard Synchronization

Text and images are kept in sync across every connected machine, continuously
and in the background. Source: `daemon/src/clipboard/mod.rs`.

The design goal is that the user never thinks about it: no notifications, no
"pasting to…" messages, and — critically — **no clipboard work on the
edge-crossing path**. See `docs/adr/0003-background-clipboard-sync.md` for why.

### Two rules

1. **Nothing runs on the coordinator's event loop.** Reading, PNG encoding,
   decoding, hashing and writing the system clipboard all happen on dedicated
   threads. A large image must never be able to stall input forwarding.
2. **Change detection is native, not content polling.** Each OS has a cheap
   "did it change?" signal; content is only touched when the answer is yes.

### How it works

A copy is detected by the watcher and streamed to peers immediately. By the
time the user reaches a screen edge — hundreds of milliseconds later, at human
speed — the content is already there, so focus hand-off carries no clipboard
payload at all.

```mermaid
sequenceDiagram
    participant ClipA as Clipboard (A)
    participant WatchA as Watcher thread (A)
    participant CoordA as Coordinator (A)
    participant Net as TLS connection
    participant CoordB as Coordinator (B)
    participant WriteB as Writer thread (B)
    participant ClipB as Clipboard (B)

    ClipA->>WatchA: changeCount moves
    Note over WatchA: Read + PNG-encode<br/>(off the event loop)
    WatchA->>CoordA: ClipboardChangeEvent
    CoordA->>Net: one clipboard job per peer<br/>(writer cuts 16 KB frames as it sends)
    Net->>CoordB: Reassembled by ClipboardReassembly
    CoordB->>WriteB: queue_clipboard_write (returns immediately)
    Note over WriteB: Echo-suppress, PNG-decode,<br/>write (off the event loop)
    WriteB->>ClipB: set_image / set_text
```

### Chunking and the priority lane

Peer connections carry input and bulk payloads over one ordered TLS stream, so
a multi-megabyte clipboard image sent as a single frame would sit in front of
every subsequent keystroke. Two mechanisms prevent that:

- **Strict order per frame.** `PeerWriter` feeds the writer task from three
  sources and it re-decides before every frame: the priority lane (input,
  focus, heartbeat) first, then the clipboard job, then file-transfer bulk.
- **One clipboard job, latest wins.** A copy is handed to each peer's writer
  as a single shared payload (`ClipboardFrames`), cut into
  `CLIPBOARD_CHUNK_BYTES` frames only as they are sent — no queue of copies.
  A newer copy replaces the job mid-transfer, which cancels the old one: its
  `ClipboardBegin` supersedes the partial stream on the receiver.
- **Held during a handoff.** For 250 ms after focus moves to a peer, no
  clipboard or file data is sent to it (`hold_bulk`), so nothing bulky is in
  the way while the cursor arrives.
- **Small socket backlog.** `TCP_NOTSENT_LOWAT` (macOS, Linux) keeps at most
  16 KB unsent in the kernel. Without it the send buffer auto-tunes to
  megabytes, and a handoff written after it waits for all of that to drain —
  priority ordering only helps among frames not yet written. Windows has no
  equivalent option.

| Constant | Value | Meaning |
|----------|-------|---------|
| `CLIPBOARD_INLINE_MAX` | 32 KB | At or below this, sent inline in one `ClipboardUpdate` |
| `CLIPBOARD_CHUNK_BYTES` | 16 KB | Wire chunk size for streamed payloads (receivers accept any size) |
| `LAZY_CLIPBOARD_MIN` | 2 MB | From this size up a copy is offered, not sent (below) |
| `MAX_CLIPBOARD_BYTES` | 32 MB | Larger payloads are skipped, not truncated |

Handing a copy to the writers never blocks the coordinator: it replaces a
slot and wakes the writer task.

### Large copies: offered, then fetched at once

**A paste never waits.** Copy and paste are silent: no window, no progress, no
app blocked on the network. Content is moved in the background as soon as it
is copied, so a paste only ever reads what is already on the machine.

A copy of 2 MB or more goes out as a `ClipboardOffer { id, kind, total_bytes,
hash }`; the receiver answers at once with `ClipboardRequest { id }`, and the
content streams back on the background lane (ADR 0015) as an ordinary
`ClipboardBegin` stream — the copying machine's *current* content, what was
copied last.

```mermaid
sequenceDiagram
    participant A as Copying machine
    participant B as Peer
    A->>B: ClipboardOffer { id, kind, total_bytes, hash }
    alt B already holds that hash
        B->>B: ignore (nothing to fetch)
    else
        B->>A: ClipboardRequest { id } (immediately)
        A->>B: ClipboardBegin + 16 KB chunks (background)
        B->>B: write to the system clipboard (writer thread)
    end
```

**The offer's hash prevents round trips.** A receiver that already holds
content with that hash ignores the offer; otherwise it records the hash as
expected (`EchoSuppressor::expect_hash`), so if the same bytes reach its
clipboard by another route they are an echo, not a new copy to offer back.
Measured without this: Universal Clipboard carried studio's 25.7 MB copy to
macbook2019 two seconds after our offer, macbook2019 offered it back as its
own, and studio replaced its original and fetched it — three transfers.

Transferring only on paste (ADR 0016) was built for macOS with clipboard
promises and removed (ADR 0019): a promised paste blocks the pasting app while
the data crosses the network, and it depended on macOS-specific behaviour —
including taking over the process's main thread, which broke cursor hiding.

### Reassembly and untrusted input

`ClipboardReassembly` rebuilds a chunked payload from one peer. Because the
sender is remote, every bound is checked against the declared size *before*
allocating: an over-limit `total_bytes` is refused outright, chunks must arrive
in sequence, the buffer may not overrun the declared size, and the final length
must match exactly. Text is validated as UTF-8 on the way out. A malformed
stream is dropped, not applied.

### Echo suppression

Writing peer content locally trips the local watcher, which would broadcast it
straight back. Before each write, the writer thread records a hash of the
content in an `EchoSuppressor`; when the watcher sees that hash it consumes the
entry and stays quiet.

The suppressor holds the **16 most recent** hashes, not one. With three or more
machines — or a quick burst of copies — a single slot gets overwritten before
the echo it was recording arrives, and the update then ping-pongs around the
mesh indefinitely. Entries are consumed on match, so a user genuinely
re-copying the same content is still broadcast.

**Images don't survive the clipboard byte for byte.** macOS hands a written image
back colour-converted, so the re-encoded PNG — and its hash — differ from what was
written. Hash matching alone let a copied screenshot circle the mesh about 25 times
a second, every lap a full PNG decode and encode on each machine; the daemons
pegged several cores and cursor forwarding stuttered behind them. So an image is
also treated as an echo when it has the **same dimensions** as an image this
machine wrote within the last **2 seconds** (`IMAGE_ECHO_WINDOW`). Text still
needs an exact match — it round-trips unchanged.

### Platform change detection

| Platform | Signal | Idle cost |
|----------|--------|-----------|
| macOS | `NSPasteboard.changeCount` polled at 16 ms | One `objc_msgSend` per tick |
| Windows | `GetClipboardSequenceNumber` polled at 16 ms | One syscall per tick |
| Linux (X11) | XFIXES `SelectionNotify` — event-driven | None; the thread blocks |
| Fallback | Content polling at 250 ms | Full read + encode per tick |

The fallback only runs when XFIXES is unavailable, and is deliberately slow:
without a cheap change check, every tick costs a full clipboard read and a PNG
encode when an image is on the clipboard.

### Coverage for peers that were offline

The watcher caches its most recent payload, already encoded for the wire. When
a peer connects, that cache is sent to it — so content copied while a machine
was offline still pastes correctly once it reconnects, with no re-read and no
re-encode.

### Filtering

Before anything is read, `marker()` classifies the clipboard (ADR 0040):

```mermaid
flowchart TD
    C[Clipboard changed] --> M{marker}
    M -->|Concealed: password manager| X[Not read · peers sent a clear]
    M -->|Empty| E[Peers sent a clear]
    M -->|Normal| R[Read text / image]
    R -->|unsupported type| I[Ignored]
    R --> H{Same hash as last?}
    X --> H
    E --> H
    H -->|yes| S[Skip]
    H -->|no| P[Send to paired peers]
```

- **Concealed** content — `org.nspasteboard.ConcealedType`/`TransientType`
  (macOS), `ExcludeClipboardContentFromMonitorProcessing` (Windows),
  `x-kde-passwordManagerHint` (X11) — is never read or sent
- **A cleared clipboard clears peers**: a clear is empty text on the wire, and
  the receiver empties its clipboard. Until 2026-10-03 an empty clipboard was
  ignored, so a password manager's timed clear never reached peers
- A clear is not cached as current content, so a peer that connects later is
  not wiped
- Unchanged content (same hash as the last read) is skipped
- Payloads over `MAX_CLIPBOARD_BYTES` are skipped rather than truncated — a
  partial image on the peer's clipboard is worse than leaving the old content

### Mesh propagation

```mermaid
graph LR
    A["Machine A<br/>clipboard changes"] -->|"ClipboardBegin + chunks"| B["Machine B"]
    A -->|"ClipboardBegin + chunks"| C["Machine C"]
    B -->|"writes locally<br/>never forwards"| BC[("B's clipboard")]
    C -->|"writes locally<br/>never forwards"| CC[("C's clipboard")]
```

The machine where the copy happens sends it to **every** connected peer, and a
receiver only writes it locally — it **never forwards** it. Peers form a full
mesh (every daemon auto-connects to every other), so direct delivery reaches
everyone.

Receivers used to relay content to every peer except the sender, on the belief
that echo suppression would stop it looping. It could not: suppression guards
the local clipboard *watcher*, while the relay fired on receipt. With three
machines the relay was a cycle — a 250 KB screenshot went round about 25 times a
second, pegging the daemons and stalling cursor forwarding behind it.

---

## File Transfer

**Status: wired.** The UI's `SendFile` request offers a file; a *paired* peer
accepts automatically into its download folder (`download_dir`), and the
transfer is chunked and verified by SHA-256 and size.

**Receiving is defensive** (`transfer/receiver.rs`), because every field of an
offer comes from the network:
- only from paired peers (deny-by-default gate, docs/security.md), and only the
  peer that made the offer may send its chunks or complete it;
- the filename is reduced to a plain name (`safe_file_name`): `../../.zshrc`
  becomes `.zshrc` in the download folder, absolute paths and either separator
  are stripped, `.`/`..`/control characters refused. Before 2026-10-01 the name
  was joined as given — any peer could write anywhere in the account;
- an existing file is never replaced (`a (1).txt`, …);
- at most `MAX_FILE_BYTES` (4 GiB), and never more than the declared size;
- a transfer that fails its hash or size check, or a write, leaves no file;
- **bounded per peer** (`check_offer`, ADR 0042): at most
  `MAX_ACTIVE_PER_PEER` (4) at once, no reused transfer id, and only if the
  disk keeps `FREE_SPACE_MARGIN` (1 GiB) free after everything in flight;
- names with invisible formatting characters are refused — a right-to-left
  override makes `photo‮gpj.command` look like a `.jpg`;
- **quarantined on macOS** (`com.apple.quarantine`), so Gatekeeper checks a
  received file before it can run, like a download;
- the accept is sent only once the receiving file exists (it used to precede
  it, so a failure meant accept-then-reject).

Still automatic: a paired peer's offer is accepted without a prompt (plan
1.7, open).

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
