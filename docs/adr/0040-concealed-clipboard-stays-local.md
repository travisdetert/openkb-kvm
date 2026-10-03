# 40. Concealed clipboard content stays local; clears propagate

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03** (macOS verified on a real pasteboard;
Windows and X11 compile-checked).

## Context

The review (docs/security/pre-production-plan.md, **H4, High**) found two
problems. Every clipboard change went to every paired peer, including
passwords copied from a password manager. And when the manager cleared the
clipboard after its timeout, the clear was dropped (an empty read was
ignored), so peers kept the password indefinitely and in their clipboard
history tools.

Password managers mark such copies precisely so that sync tools leave them
alone:

- macOS: `org.nspasteboard.ConcealedType` and `TransientType` (nspasteboard.org)
- Windows: `ExcludeClipboardContentFromMonitorProcessing`
- KDE, and KeePassXC on any X11 desktop: `x-kde-passwordManagerHint`

## Decision

Before reading the clipboard, each platform's `marker()` reports one of three
states:

| State | What it means | How it's detected |
|---|---|---|
| **Concealed** | a password manager's copy | macOS: the pasteboard's types · Windows: the registered exclusion format · X11: the CLIPBOARD owner's TARGETS, with a bounded 200 ms wait |
| **Empty** | nothing on the clipboard | macOS: no types · Windows: no formats · X11: no owner |
| **Normal** | anything else | — |

`to_share` (pure, unit-tested) decides what to send:

- **Concealed:** the content is **never read**, and nothing of it is sent.
- **Concealed or Empty:** peers are sent a **clear**, so what we shared earlier
  does not outlive its source. A clear is empty text on the wire, so older
  peers apply it too. The receiver calls `clipboard.clear()`.
- A clear is not cached as "current content", so a newly connected peer is not
  wiped on connect.

## Consequences

- Passwords from managers that mark their copies stay on the machine where
  they were copied.
- A manager that does **not** mark its copies is still synced. But its timed
  clear now reaches peers, which bounds the exposure.
- Copying something that is neither text nor an image (e.g. a file in Finder)
  is still Normal and still ignored, as before. Only a truly empty clipboard
  clears peers.
