# 11. The app switcher belongs to the machine being driven, and is held open

Date: 2026-09-28

## Status

Accepted — **Implemented 2026-09-28**. Supersedes points 3 and 4 of
[ADR 0005](0005-translate-shortcuts-by-intent.md); its translation by intent
(the `os` field, the accelerator swap, named gestures) stands.

## Context

ADR 0005 sent switcher gestures (Cmd+Tab, Alt+Tab and friends) to **every**
connected machine, each as a **self-contained burst**: release the stale
accelerators, press the native modifiers, press and release the key, release the
modifiers. Its reasoning was that mirroring a *held* modifier across several
machines could not be made reliable.

In use, with three machines, both halves were wrong:

- **The switcher looked suppressed.** A switcher is a held interaction — hold
  Command, tap Tab to walk the list, release to pick. The burst opened and
  committed the switcher on every tap, so on macbook2019 it flashed and
  vanished, and only the most recent app was ever reachable.
- **Everything else switched too.** Pressing Cmd+Tab while working on studio
  also flipped apps on both laptops.

The user's requirement, stated when asked: *when on a connected machine and
using that command there should be a switcher* — on that machine.

## Decision

A switcher gesture acts **only on the machine that holds the cursor**, and is
**held open for as long as the user holds its modifier**:

- **Local focus:** not intercepted at all. The OS runs its own switcher.
- **Remote, same family** (Mac driving a Mac; Windows and Linux among
  themselves): the keys are forwarded as they are. The target already holds its
  native modifier, so its switcher behaves exactly as if typed locally.
- **Remote, across families** (Mac ↔ Windows/Linux): a `HeldGesture` opens the
  switcher — release the modifier ordinary forwarding put down (Command arrives
  on Linux as Control), press and hold the native one (Alt) — then every further
  Tab is a single step, and releasing the controller's modifier commits by
  releasing the native one.
- **No equivalent on the target:** nothing is sent (as in ADR 0005).

Only the driven machine is involved, so the reliability concern that motivated
the burst — keeping N switchers in step — no longer exists.

## Alternatives considered

- **Keep broadcasting, but hold the switcher on the focused machine.** Rejected
  by the user: the other machines switching was itself part of the problem.
- **Keep the burst, only for the focused machine.** Rejected: the burst is what
  made the switcher unusable — you cannot walk past the most recent app.

## Consequences

- **Positive:** the switcher behaves as it does locally on every target, and
  nothing happens on machines you are not using.
- **Tests:** a simulation drives all nine controller → target pairs across macOS,
  Windows and Linux, asserting the target holds exactly its native switcher
  modifier at every Tab and nothing is left down afterwards. There is no Windows
  machine in the fleet; this simulation, plus the Windows injector deriving its
  modifier state from each event's flags, is what covers it.
- **Removed:** `gesture_burst`, `gesture_plan` and the broadcast, with the tests
  that pinned them.
