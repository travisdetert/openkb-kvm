# 3. Keep clipboard sync entirely off the focus-switching path

Date: 2026-08-06

## Status

Accepted

## Context

Clipboard sharing was implemented in two places at once:

- the `ClipboardWatcher` broadcast a `ClipboardUpdate` to every peer whenever
  local clipboard content changed; and
- the edge-crossing path read the clipboard again and attached it to the
  `FocusEnter` message.

The second path was the problem. `read_clipboard()` was a synchronous call made
from inside the coordinator's `tokio::select!` loop, and for an image it does a
pasteboard read, an RGBA conversion, and a full PNG encode. On a 4K screenshot
that is hundreds of milliseconds during which *nothing else in the daemon runs*:
no input forwarding, no heartbeat, no edge polling. The user experiences it as
the cursor freezing at the screen edge, precisely when they are waiting for it
to appear on the other machine. A code comment claimed the delay was "safe to
take here since cursor is already hidden" — it was not; hiding the cursor does
not make a stalled event loop invisible.

The work was also redundant: the watcher had already broadcast that exact
content to every peer within 250 ms of the copy. Every edge crossing paid to
re-read, re-encode, and re-transmit something the peer already had.

Three further defects shared the same root — treating a clipboard payload as if
it were a small, cheap value:

1. **Head-of-line blocking.** Each peer has one ordered TLS stream and one
   writer queue. A multi-megabyte image queued ahead of input events delayed
   every keystroke and mouse movement behind it.
2. **A large image disconnected the peer.** The encoder had no size check and
   the decoder treats an over-limit frame as a fatal stream error, so copying a
   big enough screenshot dropped the connection.
3. **Idle CPU burn off macOS.** The non-macOS watcher detected change by
   hashing the *encoded* result, so it re-read and re-PNG-encoded the clipboard
   every 250 ms for as long as an image sat on the clipboard.

The bar for this feature is that the user never questions it: no notifications,
no visible cost, correct content already waiting on the other machine.

## Decision

**Clipboard synchronisation is continuous and asynchronous. The focus hand-off
carries no clipboard payload.**

1. **`FocusEnter` drops its `clipboard` field.** The edge-crossing path does no
   clipboard work whatsoever. It grabs input, sets focus, warps the cursor, and
   sends a message that serialises to under 16 bytes (enforced by a test).
2. **All clipboard work happens on dedicated threads.** A watcher thread reads
   and encodes; a writer thread suppresses, decodes and writes.
   `queue_clipboard_write` returns immediately. The `PlatformAdapter` clipboard
   methods are non-blocking by contract.
3. **Two-lane connection writer.** `PeerWriter` routes latency-critical
   messages (input, focus, heartbeat) to a priority lane and bulk payloads
   (clipboard, file chunks) to a bulk lane. The writer task drains priority
   first via a `biased` `select!`.
4. **Chunked clipboard payloads.** Anything over 32 KB is streamed in 64 KB
   `ClipboardChunk` frames, so an input event's worst-case wait behind clipboard
   traffic is one chunk rather than one whole image.
5. **Native change detection.** macOS `NSPasteboard.changeCount` and Windows
   `GetClipboardSequenceNumber` are polled at 16 ms (both are a single cheap
   call); Linux/X11 uses event-driven XFIXES `SelectionNotify` and blocks when
   idle. Content polling survives only as a fallback.
6. **Bounded payloads.** `MAX_CLIPBOARD_BYTES` (32 MB) is enforced on send, on
   the declared size of an inbound stream before allocation, and by an
   encoder-side frame guard. Over-limit content is skipped, never truncated,
   and never fatal to the connection.
7. **Connect-time catch-up.** The watcher caches its last encoded payload; a
   newly connected peer is sent that cache, so a copy made while it was offline
   still pastes there.
8. **A 16-slot echo suppressor** replaces the single `AtomicU64`, which could be
   overwritten before the echo it was recording arrived — causing updates to
   ping-pong around a three-machine mesh.

```mermaid
flowchart LR
    subgraph Before["Before — clipboard on the switch path"]
        E1[Edge hit] --> R1["read_clipboard()<br/>PNG encode<br/><b>blocks the event loop</b>"]
        R1 --> S1["FocusEnter { x, y, clipboard }<br/>one huge frame"]
        S1 --> I1[Input queued behind it]
    end
    subgraph After["After — clipboard is already there"]
        C2[Copy detected] -.->|"watcher thread<br/>bulk lane, chunked"| P2[Peer has it]
        E2[Edge hit] --> S2["FocusEnter { x, y }<br/>&lt;16 bytes, priority lane"]
        S2 --> I2[Input flows immediately]
    end
```

## Consequences

**Good.** The edge crossing costs one tiny frame on the priority lane; clipboard
size no longer affects switching latency at all. Input can never queue behind
clipboard or file traffic. Idle CPU on Linux and Windows drops to nothing.
Oversized content degrades to "not shared" instead of "peer disconnected".
Images copied while a peer was offline still arrive.

**Costs and risks.**

- **The wire protocol changed incompatibly.** `FocusEnter` lost a field and
  three clipboard messages were added; all machines must run the same build.
  Acceptable pre-v1 — peers are self-hosted and updated together — but it means
  no mixed-version mesh.
- **A worst case remains where the clipboard is briefly stale**: copying and
  crossing the edge within roughly the sync window. The 16 ms detection interval
  makes this far smaller than the previous 250 ms poll, and human hand-to-edge
  time is an order of magnitude longer, but it is no longer *structurally*
  impossible the way an inline payload made it. This is the deliberate trade:
  a rare, small staleness window in exchange for never stalling the switch.
- **Bulk-lane back-pressure drops updates rather than blocking.** If a peer is
  far enough behind to fill a 1024-slot lane, its clipboard update is dropped.
  The next copy supersedes it, and stalling the coordinator would be worse.
- **Reassembly buffers hold up to `MAX_CLIPBOARD_BYTES` per peer** while a
  stream is in flight. Bounded, checked before allocation, and freed on
  completion, disconnect, or a superseding stream.
