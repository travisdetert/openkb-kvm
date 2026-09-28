# 5. Translate keyboard shortcuts by intent, not by key position

Date: 2026-09-16

## Status

Accepted. Points 3 and 4 (broadcast to every machine; the self-contained
burst) superseded by [ADR 0011](0011-switcher-held-on-the-driven-machine.md).

## Context

Forwarded keyboard shortcuts behaved badly enough across platforms to be
described as disorienting, and the reason is structural rather than a bug in any
one place.

The wire protocol carries *positional* keys: a macOS keycode plus a `Modifiers`
struct of `shift/control/alt/meta`. Each injector maps those back to physical
equivalents — `meta` becomes Command on macOS, the Windows key on Windows, Super
on Linux. Position is preserved perfectly.

Position is the wrong thing to preserve. What a user means by a shortcut is not
"the key left of the space bar", it is *copy*, or *switch app* — and those live
on different modifiers per platform:

| Pressed on | Forwarded as | Arrives on the target as |
|---|---|---|
| macOS `Cmd+C` (copy) | meta+C | Windows `Win+C` — not copy |
| Windows `Ctrl+C` (copy) | control+C | macOS `Ctrl+C` — not copy |
| macOS `Cmd+Tab` (switch app) | meta+Tab | Windows `Win+Tab` — Task View |
| Windows `Alt+Tab` (switch app) | alt+Tab | macOS `Option+Tab` — nothing |

So every primary shortcut — copy, paste, save, select-all, quit — was broken
whenever the controller and target were different platforms. The manual test
plan listed "Copy/Paste across machines" as an expected behaviour that could
not have been passing.

The daemon also could not have fixed this if it wanted to: `Hello`/`HelloAck`
exchanged machine id, hostname, screen size and certificate fingerprint, but
**not the peer's OS**. The correct output differs per target, so the sender has
to know what it is sending to.

A second requirement arrived alongside: the app switcher should act on *every*
connected machine at once, not only the one holding focus.

## Decision

**Shortcuts are translated by meaning, using the peer's OS, in two layers.**

0. **`Hello`/`HelloAck` gain an `os` field.** Everything below depends on it. An
   unrecognised value is `PeerOs::Unknown`, which disables translation rather
   than guessing — the same behaviour as before this ADR.

1. **The accelerator swap.** macOS puts the primary shortcut modifier on
   Command; Windows and Linux put it on Control. Crossing between those families
   swaps `meta` and `control`, so `Cmd+C` ⇄ `Ctrl+C`. The modifier's *own*
   keycode is swapped too, since holding Command also arrives as an ordinary
   KeyDown. This matches what Synergy and Barrier do, and it is what makes
   ordinary shortcuts work at all. Alt/Option is never swapped — it means the
   same thing on both families.

2. **Named gestures.** Application and window switching does **not** follow the
   accelerator — it is Command on macOS but **Alt** on Windows and Linux — so
   the swap alone still produces the wrong combination. `SwitchApp`,
   `CycleWindow`, `Overview` and `SwitchTab` are recognised by meaning on the
   controller and re-emitted as the target's own native combination.

3. **Gestures go to every connected machine**, each in its own native
   combination, rather than only to the machine holding focus.

4. **A gesture is sent as a self-contained burst** — stale accelerators
   released, modifiers down, key down, key up, modifiers up. Mirroring a *held*
   modifier across N machines and hoping each switcher opens, cycles and commits
   in step is not something we can make reliable; pressing and releasing the
   whole combination on each machine is. The burst releases the accelerator the
   controller is still physically holding, because that modifier was already
   forwarded before the gesture key arrived — without it, a Mac holding Command
   turns the peer's `Alt+Tab` into `Ctrl+Alt+Tab`.

Translation is a pure function of (keystroke, source OS, target OS), so all six
controller→target pairs are unit-tested without a second machine.

```mermaid
flowchart TD
    K[Keystroke on controller] --> G{"Named gesture?<br/>(Cmd+Tab, Alt+Tab, …)"}
    G -->|yes| B["Broadcast to ALL peers<br/>each in its native combo"]
    G -->|no| F{Focus remote?}
    F -->|no| N[Handled locally by the OS]
    F -->|yes| A["Accelerator swap for that peer's OS<br/>Cmd+C ⇄ Ctrl+C"]
    A --> S[Forward to the focused peer]
```

## Consequences

**Good.** Copy, paste, save and every other accelerator now mean the same thing
on the target as they did under the user's fingers — which is the difference
between a usable cross-platform KVM and a disorienting one. One app-switch
gesture acts on the whole desk. The switcher lands on each machine's real native
combination rather than on whatever key happened to be in the same position.

**Costs and risks.**

- **The wire protocol changed incompatibly again** (third time pre-v1: ADRs 0003,
  0004, and now the `os` field). All machines must run the same build.
- **Some gestures have no equivalent** and are deliberately skipped rather than
  approximated: Windows has no same-application window cycling, and X11 has no
  desktop-agnostic overview binding (GNOME uses a bare Super press, KDE a
  configurable key). Skipping is visible in the debug log; inventing a
  near-miss combination would be worse than doing nothing.
- **The local machine does not participate while focus is remote.** Its input is
  grabbed and swallowed, so a broadcast switcher reaches every peer but not the
  controller itself. Making it symmetric means injecting into ourselves while
  grabbing, which is risky enough that it wants a real multi-machine test first.
- **Ctrl+Tab is now broadcast**, on request. It fires far more often than the
  other gestures during ordinary work, so if switching tabs on every machine
  turns out to be unwanted, it is one arm of `recognize()` to remove.
- **The accelerator swap is a whole-system decision, not per-application.** A Mac
  user with a remapped keyboard, or an app with unusual bindings, gets the swap
  anyway. There is no per-app exception mechanism and this ADR does not add one.
