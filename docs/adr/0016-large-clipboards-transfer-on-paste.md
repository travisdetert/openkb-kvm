# 16. Large clipboards transfer on paste, through native lazy clipboards

Date: 2026-09-29

## Status

Accepted — chosen by the owner over shortcut interception (2026-09-29).
**Stages 1–2 implemented 2026-09-29.** Transfer-on-paste (the promises) is
**superseded by [ADR 0019](0019-no-clipboard-promises.md)** (2026-09-30): a
paste must never wait. The offer/request messages and content hash remain.

## Context

Every copy is streamed to every peer as soon as it happens (ADR 0015 keeps that
traffic out of a handoff's way). For a 26 MB copy that is 26 MB per peer on
every copy, most of it never pasted. The owner wants: over a size threshold,
send only a notice that a clipboard is available, and transfer the content when
it is actually pasted.

Knowing *when* a paste happens is the hard part. Two ways were weighed:

- **Intercept the paste shortcut** (Cmd/Ctrl+V): fetch, then let the key
  through. Misses menu, right-click and drag pastes, which would silently paste
  the *previous* clipboard — a wrong result with no warning.
- **Native lazy clipboard:** put a *promise* on the system clipboard; the OS
  asks the owner for the data at the moment any app reads it. This is how
  Apple's Universal Clipboard works, and how X11 selections, Wayland data
  sources and Windows delayed rendering work too.

A spike on macOS 26 (a Swift program offering an `NSPasteboardItem` with a
data provider, then `pbpaste`) established:

1. **macOS only calls the provider on the owning process's main thread.**
   Offered from a background thread's run loop, it was never called — `pbpaste`
   hung ~19 s and got nothing. From the main thread it worked, and a provider
   that took 1.5 s to "fetch" still delivered (5 MB).
2. **Any reader triggers the fetch.** The provider ran before `pbpaste` asked,
   triggered by the next clipboard reader (the daemon's own watcher reads on
   every change). Clipboard managers and Universal Clipboard read eagerly too.

## Decision

Large clipboards (over `LAZY_CLIPBOARD_MIN`, 2 MB) are offered, not sent:

```mermaid
sequenceDiagram
    participant A as Copying machine
    participant B as Peer
    participant App as App on B
    A->>B: ClipboardOffer { id, kind, total_bytes }
    B->>B: put a promise on the system clipboard (nothing transferred)
    Note over App: user pastes (any way)
    App->>B: OS asks the promise for its data
    B->>A: ClipboardRequest { id }
    A->>B: ClipboardBegin + chunks (background lane, ADR 0015)
    B->>App: data (the paste completes)
```

- **Wire:** `ClipboardOffer { id, kind, total_bytes, hash }` and
  `ClipboardRequest { id }`; the content itself reuses the existing
  `ClipboardBegin`/`ClipboardChunk` stream. A newer copy supersedes an offer;
  a request that races a newer copy is answered with the current content —
  what the person copied last.
- **The offer carries the content hash.** A receiver already holding that
  content ignores the offer, and one that later sees it arrive by another
  route treats it as an echo. Added after the first end-to-end test, where
  Universal Clipboard delivered studio's copy to macbook2019 two seconds after
  our offer and the copy went round the mesh three times.
- **Copying side:** keeps the content (already cached by the watcher) and
  streams it on request, through the same background clipboard job.
- **macOS receiving side:** the daemon's main thread runs the macOS run loop
  and owns the promises; the async runtime moves to a background thread. The
  provider asks the coordinator for the content and waits (bounded) for it.
  The watcher ignores changes that are its own promises, or its own read would
  fetch every offer at once.
- **Linux and Windows receiving side, until their promise is built:** request
  immediately on offer (eager, same as today plus one round trip).
- Small clipboards stay eager: they cost little and paste instantly.

## Alternatives considered

- **Shortcut interception.** Rejected by the owner: silent stale pastes from
  menus and drag-and-drop.
- **Eager for everyone (today).** Rejected: sends every large copy to every
  peer whether or not it is pasted.
- **A pull-only protocol with no system promise** (fetch when the clipboard is
  read by our own watcher). Not possible: nothing tells the daemon about a
  read except the promise mechanism itself.

## Consequences

- **Positive:** a large copy costs one small message per peer until someone
  pastes it; pasting any way (menu, drag, shortcut) gets the right content.
- **Accepted cost:** the first paste of a large clipboard waits for the
  transfer (about 0.5–1 s for 26 MB over Wi-Fi) while the app shows it busy.
- **Accepted cost:** clipboard managers and Universal Clipboard read eagerly,
  so with them running a large copy still transfers at once. Turning off
  Handoff between the Macs avoids that and a second, competing sync.
- **Wire change:** peers must be updated together; an old daemon rejects the
  new messages.
- **Staged:** (1) protocol + copying side + eager fallback everywhere;
  (2) macOS promises; (3) Linux (X11 selection owner, Wayland data source);
  (4) Windows delayed rendering. Each stage ships working on its own.
