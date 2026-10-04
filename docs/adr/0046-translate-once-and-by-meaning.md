# 46. Translate keystrokes once, on the sender, and by meaning

Date: 2026-10-04

## Status

Accepted — **Implemented 2026-10-04**. Extends ADR 0005 and ADR 0011.

## Context

Normalizing the platforms is the point of the app; the owner asked for an audit
of everyday shortcuts. Two problems:

1. **Translation ran twice.** The sender translated for the target
   (`input::translate`, ADR 0005). The receiver then ran `input::compat` over
   the result through the `openkb-core` table, assuming keys in the
   conventions of `config.source_model`: one per-machine setting, not the
   actual sender, defaulting to "macos". On a Mac the receiver pass was a
   no-op. On Linux it read the arriving Ctrl as a Mac's third modifier and
   turned it into Super, so **Cmd+C from a Mac landed on Linux as Super+C**.
   This hit copy, paste, undo and every accelerator in the table, whenever a
   Mac drove a Linux machine. A test of the real pipeline showed it
   (`meta: true` for Cmd+C → Linux).
2. **Editing and system keys follow neither the accelerator nor Alt.** The
   swap turned:
   - ⌘← (line start) into Ctrl+← (word left);
   - ⌥← (word left) into Alt+← (browser Back);
   - Ctrl+⌫ on Linux (delete a word) into ⌘⌫ on a Mac (delete the whole line);
   - ⌘Space (Spotlight) into Ctrl+Space (input method switch);
   - ⌘M (minimize) into Ctrl+M (Enter in a terminal).

## Decision

- **One translation, on the sender**, which knows both operating systems. The
  receiver-side pass is removed (`input::compat`, the daemon's `openkb-core`
  dependency, and `config.source_model`). The `openkb-core` crate stays in the
  tree, unused by the daemon.
- **A third layer of named actions** (`recognize_action` / `action_keystroke`
  / `route_tap`):
  - word, line and document moves;
  - delete word;
  - search, minimize, close window, screenshot.

  Each is sent as the target's native keystroke, as a tap that releases the
  modifiers the target holds from forwarding and restores them after. Where a
  target has no agnostic equivalent (minimize on Linux), nothing is sent.
- **Print ↔ F13** in the key map, so the screenshot key crosses.
- `tests/shortcut_pipeline.rs` replays key sequences into a model of the
  target's keyboard. With the action layer disabled, 10 of its 12 tests fail.

## Consequences

- Copy and paste work when a Mac drives Linux. Text navigation and deletion
  behave natively in both directions.
- **Known limit:** in a Linux terminal, Cmd+C arrives as Ctrl+C, an interrupt,
  not copy. Fixing it needs the target's focused application (X11 has it,
  Wayland does not); recorded, not done. ⌘⌫ still deletes a word on PCs.
  Scroll direction is unverified across machines.
