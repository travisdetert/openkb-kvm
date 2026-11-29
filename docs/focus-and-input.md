# Focus & Input

The core function of OpenKB-KVM: detecting when the cursor reaches a screen edge, transferring focus to a remote peer, and forwarding keyboard/mouse input over the network.

## Focus Model

Two independent state variables track focus direction:

| Variable | Type | Meaning |
|----------|------|---------|
| `focus` | `Local \| Remote(machine_id)` | Where **we** are sending input |
| `controlled_by` | `Option<machine_id>` | Who is sending input **to us** |

These are independent — a machine can be `Remote(X)` (sending to X) and `controlled_by(Y)` (receiving from Y) simultaneously, enabling chain control across 3+ machines.

### Focus State Machine

```mermaid
stateDiagram-v2
    state "Focus State (outbound)" as Focus {
        FLocal: Local
        FRemote: Remote(peer_id)

        FLocal --> FRemote: edge hit -> grab + FocusEnter
        FRemote --> FLocal: FocusReclaim received
        FRemote --> FLocal: peer disconnected
        FRemote --> FLocal: heartbeat timeout (6s)
        FRemote --> FLocal: escape hotkey (watchdog)
    }

    state "Control State (inbound)" as Control {
        CNone: None
        CBy: controlled_by(peer_id)

        CNone --> CBy: receive FocusEnter
        CBy --> CNone: physical input detected -> send FocusReclaim
        CBy --> CNone: controller disconnects
    }
```

### Wire Messages

| Message | Direction | Purpose |
|---------|-----------|---------|
| `FocusEnter { x, y }` | Sender -> Receiver | Transfer focus with entry coordinates. Carries no clipboard payload — the clipboard syncs continuously in the background, so this path does no clipboard work at all |
| `FocusLeave` | Controller -> driven machine | The controller stopped driving it (focus came home or moved to another machine). The receiver clears `controlled_by`: it starts its own crossings again and puts back a matched cursor size. Sent since 2026-10-01; before that the driven machine believed it was driven until it was touched |
| `FocusReclaim` | Receiver -> Sender | Physical input detected, reclaim local control |
| `LocateCursor` | Controller -> Cursor owner | The user shook the mouse; flash that machine's screen |

Switcher gestures go only to the machine being driven, held open in the target's native combination for as long as the modifier is held — see [Cross-Platform Shortcut Translation](#cross-platform-shortcut-translation) and ADR 0011.

## Edge Detection

The coordinator polls cursor position every 16ms and checks whether the cursor has hit a screen edge adjacent to another machine's screen.

Source: `daemon/src/screen/edge.rs`

### Algorithm

```mermaid
flowchart TD
    A["Get cursor position (cx, cy)"] --> B{"Within 55px of\nlocal screen bounds?"}
    B -->|No| C[No action]
    B -->|Yes| D{"Within 5px deadzone\nof an edge?"}
    D -->|No| C
    D -->|Yes| E["Determine edge:\nLeft / Right / Top / Bottom"]
    E --> F["Find nearest screen\nin that direction"]
    F --> G{Adjacent screen found?}
    G -->|No| C
    G -->|Yes| H["Compute entry point\nin target's local coords"]
    H --> I["Return EdgeHit"]
    I --> J{"Pushed through?\n(EdgePush, ADR 0018)"}
    J -->|"No — resting, flicking,\nsliding along"| C
    J -->|"Yes"| K["Cross: grab + FocusEnter"]
```

**Touching an edge is not crossing it.** Crossing hands this machine's own
keyboard and mouse to another one — from the seat, the controls stop working —
so it has to be meant. After the pointer reaches an edge that has a neighbour,
it must keep being pushed outward (`screen/push.rs`): 50 px of raw motion, over
at least 100 ms, and still moving (within 30 ms) when it crosses — shortened
from 80 px / 150 ms / 60 ms on 2026-10-02 ([ADR 0034](adr/0034-quicker-push-through.md)). The OS pins the pointer at
the edge but keeps reporting motion, which is what is counted. A flick up to a
Mac's menu bar, resting against an edge, or sliding along one never crosses;
before this, with studio arranged above macbook2019, reaching macbook2019's
menu bar sent its keyboard and trackpad to studio. On Wayland the portal
captures the pointer at the barrier while the push is judged; an unclaimed
capture is handed back after 400 ms (`UNCLAIMED_TIMEOUT`), so it cannot strand.
**Every exit takes a push too, and nothing crosses mid-drag** (ADR 0022). While
any mouse button is held — a ⌘⇧4 screenshot selection, a window or file drag,
a text selection — no edge crosses, local or remote (`DragGuard`; a held button
is trusted for 30 s without a button event at most). Exits from a driven
machine, including back to the controller, need the same push; until then the
virtual cursor is pinned at the edge like a wall, so an arrival 6 px from an
edge no longer bounces straight back.

**A push that does not cross says why.** Each of the reasons above used to be
silent, so "it won't switch" left nothing to read. When at least 50 px of
outward motion against a desktop edge ends without a crossing, the daemon logs
one INFO line (at most one per edge every 5 s, `screen/attempt.rs`):
`Pushed 720 px into the Right edge at (5200, 300) without crossing: <reason>`,
where the reason is one of: no screen is arranged beside this part of the
edge · a mouse button is held down · `<id>` is in the layout but not
connected · `<id>` is not paired with this machine · the push stopped before
it crossed.

### Constants

| Constant | Value | Purpose |
|----------|-------|---------|
| `DEADZONE_PX` | 5 px | Cursor must be within 5px of edge to trigger |
| Edge poll interval | 16 ms | ~60 Hz cursor position polling |
| Edge debounce | 250 ms | Minimum time between consecutive edge transitions |
| `PUSH_DISTANCE` / `PUSH_DWELL` / `STILL_PUSHING` | 50 px / 100 ms / 30 ms | Push-through needed to cross out of this machine (`screen/push.rs`, ADR 0034) |
| Early exit margin | 55 px | Skip detection if cursor is far from any edge |

### EdgeHit Result

```rust
struct EdgeHit {
    edge: ScreenEdge,           // Left, Right, Top, Bottom
    target_machine_id: String,  // Which peer's screen was hit
    entry_x: i32,               // Cursor position in target's local coords
    entry_y: i32,
}
```

The entry point is clamped to the target screen bounds so the cursor always lands inside the target.

### Adjacency Detection

Edge detection finds the nearest screen in the direction of the edge by comparing screen centres, rather than requiring pixel-perfect alignment, so small gaps between screens are tolerated. That screen counts **only across the part of the edge it actually faces**: the cursor's position along the edge must fall within the neighbour's extent, give or take `OVERLAP_TOLERANCE_PX` (32 px). Where nothing is directly across, a push **slides** onto the nearest point of a neighbour that really shares the edge — within 64 px of it and sharing at least 200 px (or half its length) — so screens of different sizes leave no dead stretch ([ADR 0029](adr/0029-slide-onto-the-nearest-neighbour.md)); a screen touching only a corner still leads nowhere (ADR 0010). The earlier rule let any screen in the direction count along the whole edge, which sent crossings into a neighbour's corner and let two barely-touching screens ping-pong control.

## Focus Transition Flow

```mermaid
sequenceDiagram
    participant Cap as Input Capture (A)
    participant CoordA as Coordinator (A)
    participant Net as TLS Connection
    participant CoordB as Coordinator (B)
    participant Inj as Input Injector (B)

    Cap->>CoordA: cursor at (1916, 500)
    CoordA->>CoordA: detect_edge_hit() -> Right edge, target=B
    CoordA->>CoordA: Check debounce (250ms since last transition)
    CoordA->>CoordA: Release all modifier keys on remote
    CoordA->>Net: FocusEnter { x, y }
    CoordA->>CoordA: hold clipboard/file data to B for 250 ms
    CoordA->>CoordA: focus = Remote(B)
    CoordA->>Cap: grab() — intercept all local input
    CoordA->>Inj: warp_cursor(center of local screen)

    Net->>CoordB: FocusEnter received
    CoordB->>Inj: warp_cursor(entry_x, entry_y) + show cursor
    CoordB->>CoordB: DaemonEvent::Flash{arrive} to the app (same instant, never waits)
    CoordB->>CoordB: controlled_by = Some(A); arm reclaim in 100 ms (deadline, not a wait)

    loop While focus = Remote(B)
        Cap->>CoordA: InputEvent (keyboard/mouse)
        CoordA->>Net: WireMessage::Input(event)
        Net->>CoordB: Input event received
        CoordB->>Inj: inject(event)
    end

    Note over Inj: User physically moves mouse on Machine B
    CoordB->>CoordB: Physical input detected (reclaim)
    CoordB->>Net: FocusReclaim
    Net->>CoordA: FocusReclaim received
    CoordA->>CoordA: focus = Local
    CoordA->>Cap: release() — resume local input
    CoordA->>CoordA: DaemonEvent::Flash{arrive} to the app
```

The arrival cue is a glow and a ring closing in on the pointer, on its
display only; `DaemonEvent::Flash` carries `at` (where the daemon placed the
cursor) for Wayland, where the app cannot read the pointer. A whole-screen
flash is only the fallback when neither knows
([ADR 0024](adr/0024-arrival-cue-at-the-pointer.md)).

**Arrival order is fixed: cursor, then flash, then everything else.** Nothing
runs between the coordinator deciding the handoff and the pointer being placed
and shown — no clipboard work, no UI notification, no waiting. The flash starts
on its own thread in the same instant. Reclaim detection still needs the warp's
own mouse events to drain first (Linux and Windows have no grace period for
them), so it is armed 100 ms later by a deadline on the 16 ms tick. That delay
used to be a `sleep` in the coordinator, which froze every forwarded move for
100 ms after each arrival: measured, the first move landed at +105 ms, together
with the flash. See [ADR 0015](adr/0015-handoff-arrives-first.md).

Timing marks (`stage=` log lines from `daemon/src/timing.rs`) record each step
of a crossing; `scripts/handoff-bench.py` drives crossings and
`scripts/handoff-timeline.mjs` merges the machines' logs into one timeline.

### Modifier Key Release

### Modifier Key Release

When transitioning to `Remote` focus, all modifier keys are explicitly released on the remote machine via synthetic `KeyUp` events. This prevents stuck modifiers when a user holds a key while the cursor crosses an edge.

The released keycodes (macOS) are:

| Keycode | Key |
|---------|-----|
| 56 | Left Shift |
| 60 | Right Shift |
| 59 | Left Control |
| 62 | Right Control |
| 55 | Left Command |
| 54 | Right Command |
| 58 | Left Option |
| 61 | Right Option |

All are sent as `WireMessage::Input(KeyUp { keycode, modifiers: default })` immediately after `FocusEnter`.

### Escape Hotkey & Watchdog

The escape hotkey (Ctrl+Option+Escape) is detected at the input capture layer. On macOS, the `CGEventTap` callback recognizes this combination and calls `release()` on the capture, which stops intercepting local input. The grab is released at the OS level before the coordinator even knows.

The **watchdog** (1-second `tokio::time::interval`) detects this:

```mermaid
flowchart TD
    A["Watchdog tick (1s)"] --> B{"focus == Remote?"}
    B -->|No| Z[Done]
    B -->|Yes| C{"capture.is_grabbing()?"}
    C -->|Yes| D{"Target peer alive?\n(heartbeat < 6s)"}
    C -->|No| E["Grab was force-released\n(escape hotkey)"]
    E --> F["set_focus(Local)\nSuppress edge debounce"]
    D -->|Yes| Z
    D -->|No| G["Safety timeout:\npeer unreachable"]
    G --> H["set_focus(Local)\nrelease grab\nwarp cursor to center"]
```

The watchdog catches two failure modes:
1. **Escape hotkey**: the grab was released externally (capture reports `is_grabbing() == false` but coordinator still thinks `focus == Remote`)
2. **Dead peer**: the target peer stopped responding (heartbeat timeout > 6s) — releases grab, warps cursor to screen center to prevent immediate re-trigger

After either recovery, `last_edge_transition` is reset to suppress the 250ms edge debounce.

### Heartbeat Timeout Focus Recovery

When a peer times out (no heartbeat for > 6 seconds), the watchdog:

1. Sets `focus = Local`
2. Releases the input grab
3. Warps cursor to the center of the local screen
4. Removes the peer from `connections`
5. Removes the peer's screen from the arrangement
6. Broadcasts `PeerDisconnected` to the UI
7. If the peer is still in `discovered_addresses`, schedules a reconnect in 3 seconds

## Input Events

Source: `daemon/src/input/types.rs`

```rust
enum InputEvent {
    KeyDown { keycode: u16, modifiers: Modifiers },
    KeyUp { keycode: u16, modifiers: Modifiers },
    ModifierChange { modifiers: Modifiers },
    MouseMove { dx: i32, dy: i32 },           // Relative movement
    MouseMoveAbsolute { x: i32, y: i32 },     // Absolute position
    MouseButtonDown { button: MouseButton },
    MouseButtonUp { button: MouseButton },
    ScrollWheel { dx: i32, dy: i32 },   // whole notches
    ScrollSmooth { dx: i32, dy: i32 },  // points (trackpad), ADR 0026
}

struct Modifiers {
    shift: bool,
    control: bool,
    alt: bool,
    meta: bool,
}

enum MouseButton {
    Left, Right, Middle, Back, Forward,
}
```

## Input Capture

Source: `daemon/src/input/capture.rs`

The `InputCapture` trait abstracts platform-specific input interception:

```rust
trait InputCapture: Send {
    fn start(&mut self, tx: Sender<InputEvent>) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn grab(&mut self) -> Result<()>;      // Intercept all local input
    fn release(&mut self) -> Result<()>;   // Resume local input processing
    fn is_grabbing(&self) -> bool;
    fn set_receiving_remote(&self, receiving: bool);
    fn take_reclaim_rx(&mut self) -> Option<Receiver<()>>;
}
```

### macOS Implementation

Source: `daemon/src/input/macos.rs`

- Uses `CGEventTapCreate` to intercept system-level input events
- **Hiding the cursor while driving another machine.** macOS ignores `CGDisplayHideCursor` from a background process, so the controlling Mac's own cursor stayed on screen and it was hard to tell which cursor was live. At capture start the daemon sets the window-server connection property `SetsCursorInBackground` (`allow_background_cursor_hiding`), as Barrier, Synergy and Deskflow do — undocumented, looked up at runtime, logged if missing. Hides are counted by macOS and the grab re-hides every 16 ms, so `apply_cursor` counts them and undoes every one on release
- **The tap callback never blocks.** macOS holds every click and keystroke on the machine while it runs, and disables a tap that is too slow ("disabled by timeout"; the daemon re-enables it). It hands events on with `try_send` — an event is dropped, and counted, if the coordinator is 1024 behind — and it does not log on hot paths. A `tap-health` thread reports timeouts, drops and the slowest callback every 5 s when there were any (`CGEventTap health …` in the log). It used `blocking_send`, and macbook2019 lost keyboard and mouse for seconds at a time
- Requires the `foreign_types_shared::ForeignType` trait for `CGEvent::from_ptr`
- Scroll events use raw FFI (`CGEventCreateScrollWheelEvent`) since the safe API doesn't expose scroll creation
- Scrolling travels as `ScrollWheel` (whole notches, from a wheel) or `ScrollSmooth` (points, from a trackpad or Magic Mouse — `IsContinuous`); macOS injects them as line and pixel units, Linux/Windows as high-resolution wheel units at 50 points per notch (`input/scroll.rs`, [ADR 0026](adr/0026-scroll-in-points-and-notches.md))
- `FlagsChanged` events (modifier-only key presses) are converted to `KeyDown`/`KeyUp` based on the modifier state delta. One without a modifier keycode (54–63) is dropped: it is macOS re-announcing the modifier state (it sends one, untagged, after an injected modifier), not a key — read as "A released" it reclaimed focus mid-shortcut
- On injection, a held modifier (Command, Shift, Option, Control) is posted as `FlagsChanged` with the post-change flags, as a keyboard sends it. Posted as a key-down, macOS never saw Command held, so the app switcher committed on every Tab and holding Command to walk the list only flipped between two apps
- `set_receiving_remote(true)` enables physical input detection — any local mouse/keyboard event triggers a reclaim signal; for the first 500 ms after control arrives, pointer **movement** does not count (`reclaims()`): placing the arriving cursor is a warp, and macOS reports that jump as an untagged mouse move — on macbook2019 about 250 ms later — which bounced control straight back. Keys and clicks still reclaim at once
- **Multiple displays:** the adapter treats every active display as one desktop — the union of their bounds (`desktop_bounds()`), pinned at (0, 0) in the arrangement — and offsets cursor reads and warps by the union's origin. Only the desktop's outer edges cross; the seam between two local displays is interior. It is measured at startup, so add or remove a display, then restart the app. Displays of different sizes leave corners of that box no display covers — studio's 1080-tall monitor beside its 1152-tall main one can never put the cursor on the box's bottom edge — so a cursor against an *outer* edge of its display (one no other local display continues past) is reported on the box's matching edge (`project_to_desktop_edge()`); without that, a machine placed below the shorter monitor was unreachable. Before this only the main display counted, and on studio the seam to its second monitor was treated as the edge: slow pushes crossed there, fast ones slid onto the second monitor.
- **Who decides a crossing:** the machine holding the physical mouse, always. While it drives a peer it tracks a virtual cursor on that peer's screen; when that cursor leaves, `screen::edge::resolve_remote_exit()` asks the same question a local edge hit would (the same neighbour rule, ADR 0010/0029): back to this machine at the matching point, **on to a third machine** directly, or — where nothing lies beyond — against a wall. A machine being driven never starts a crossing of its own. Before this, every exit returned home whichever edge it left through, and the driven machine's own edge poll raced the controller, ping-ponging focus between them.
- **Warp artefact:** macOS reports a `CGWarpMouseCursorPosition` jump in the delta fields of the *next* mouse event. The coordinator warps to the screen centre the moment it grabs, so that jump used to be forwarded as the first move of every crossing — the peer's virtual cursor left its screen at once and control bounced straight back. `warp_cursor()` records any warp made while grabbed, and the capture subtracts it from the first mouse event that actually carries it (`strip_warp()`, unit-tested)

### Linux Implementation

Source: `daemon/src/input/linux.rs`

- Uses `libevdev` for capture and `uinput` for injection
- Requires `libevdev-dev` headers at build time
- **X11 session:** the edge poll reads the pointer with `QueryPointer` and places
  it with `WarpPointer`.
- **Wayland session** (`XDG_SESSION_TYPE=wayland`), source
  `daemon/src/input/wayland.rs`, ADR 0007: Wayland exposes no global pointer
  position and no warp, so the adapter
  - asks the InputCapture portal for capture. GNOME shows an **Allow** dialog;
    our daemon has no window to parent it to, so it opens unattached and can
    sit behind other windows. Portal **version 2** can remember the grant:
    `CreateSession2` + `Start` with `persist_mode = 2` and a single-use
    `restore_token` (kept 0600 in the config dir as
    `input-capture-restore-token`) — Allow once, then restored silently at
    every start. The daemon uses it whenever the portal reports v2; GNOME 50
    on framework (xdg-desktop-portal 1.21) reports v1, so there it still asks
    at every start. The app makes the wait visible — notification, tray line,
    window banner — and offers "Ask again" after a dismissal
    ([ADR 0027](adr/0027-make-the-gnome-consent-visible.md));
  - prefers the **OpenKB-KVM GNOME Shell extension** when it answers: the
    same barriers with no dialog at all, and nothing for Mutter to tear down
    ([ADR 0052](adr/0052-linux-desktop-integration.md),
    [design](linux-desktop-integration.md));
  - **recovers on its own** ([ADR 0053](adr/0053-input-capture-recovers-on-its-own.md)):
    whenever a session ends — Mutter destroyed it on a display change, a stuck
    capture was closed, the extension went away — the capture task tries again
    after 2 s, 10 s, 1 min, then every 5 min (starting over after a session
    that lasted a minute). Only dismissing the dialog stops it. Once the
    extension has served a run, its absence is waited out (every ≤ 10 s)
    rather than answered with a portal dialog;
  - registers **pointer barriers** on the desktop's outer edges through the
    InputCapture portal — switched **off while a peer drives this machine**
    (the controller decides every exit, and a driven pointer tripping a
    barrier was captured, freezing the cursor); every portal call is bounded
    to 2 s, and a capture that outlives its release closes the session, so it
    can never hold the machine's input ([ADR 0031](adr/0031-no-barriers-while-driven.md));
    barriers go only on edges that lead to another machine, a driven pointer is
    parked 8 px inside when control ends, and at a corner the edge that leads
    somewhere wins ([ADR 0032](adr/0032-corners.md)); `cursor_position()` reports the pinned position only
    while the pointer is held against one, which is exactly when the edge poll
    needs it, and errors otherwise;
  - returns the pointer with the portal's `Release(cursor_position)` — at the
    `warp_cursor()` target the coordinator supplies right after `release()`, or
    just inside the edge if none arrives within 50 ms;
  - places an **arriving** cursor with a second uinput device,
    `OpenKB-KVM Virtual Pointer`, that has absolute axes spanning the desktop;
  - releases an activation nobody claims within 400 ms (an edge with no peer)
    and one that fires while a peer is driving us.

  - while a peer drives this machine, applies each forwarded move to its own copy
    of the pointer and **places it absolutely** (`step_driven()`), rather than
    injecting relative motion — relative motion went through GNOME's pointer
    acceleration a second time, so the real pointer drifted from the
    controller's virtual cursor and crossings fired with the pointer elsewhere.
    Same on X11, via WarpPointer.

  Evdev still reads the physical input that gets forwarded. The portal asks the
  user to **Allow** capture at every daemon start (portal v1 cannot remember it).

### Windows Implementation

Source: `daemon/src/input/windows.rs`

- Uses `SendInput` API for injection
- Low-level keyboard/mouse hooks for capture

## Input Injection

Source: `daemon/src/input/inject.rs`

The `InputInjector` trait abstracts platform-specific input synthesis:

```rust
trait InputInjector: Send {
    fn inject(&self, event: &InputEvent) -> Result<()>;
    fn warp_cursor(&self, x: i32, y: i32) -> Result<()>;
    fn cursor_position(&self) -> Result<(i32, i32)>;
    fn screen_size(&self) -> Result<(u32, u32)>;
}
```

## Keycode Mapping

Source: `daemon/src/input/keymap.rs`

Input events use platform-native keycodes on the wire. When forwarding between different platforms, keycodes are translated:

```rust
fn macos_to_evdev(macos: u16) -> Option<u16>
fn evdev_to_macos(evdev: u16) -> Option<u16>
```

### Coverage

- Letters A-Z
- Numbers 0-9
- Punctuation and symbols
- Modifiers: Shift, Control, Alt/Option, Meta/Command (left and right variants)
- Function keys: F1-F12, and F13 ↔ Print Screen (where a Mac keyboard puts a PC's Print key; ADR 0046)
- Arrow keys, Home, End, Page Up, Page Down, Insert ↔ Help
- Keypad: digits, decimal point, + − × ÷ =, Enter, and Clear ↔ NumLock (ADR 0057).
  A Mac keypad has no NumLock, so its digits always mean digits. A Linux
  receiver with NumLock off types the top-row digit instead of the keypad key
  (which it would read as End, Down, …); a Linux sender with NumLock off sends
  the navigation key printed under the digit. NumLock is read from the
  keyboard LEDs in `/sys/class/leds/*::numlock`. Windows applies NumLock
  itself, and a numpad virtual key always types its digit.
- Whitespace: Return, Tab, Space, Delete, Escape

### Example Mappings

| Key | macOS Keycode | evdev Keycode |
|-----|---------------|---------------|
| A | 0 | 30 |
| Escape | 53 | 1 |
| Return | 36 | 28 |
| Left Command | 55 | 125 (LEFT_META) |
| Left Option | 58 | 56 (LEFT_ALT) |

Unmapped keycodes return `None` — the event is silently dropped on the receiving end.

## Cross-Platform Shortcut Translation

Source: `daemon/src/input/translate.rs` (ADR 0005)

The wire protocol carries **positional** keys — a macOS keycode plus
`shift/control/alt/meta` — and each injector maps those back to physical
equivalents. Preserving position is the wrong thing to preserve: what a user
means by a shortcut is *copy* or *switch app*, and those sit on different
modifiers per platform.

| Pressed on | Naively forwarded as | Would arrive as |
|---|---|---|
| macOS `Cmd+C` | meta+C | Windows `Win+C` — not copy |
| Windows `Ctrl+C` | control+C | macOS `Ctrl+C` — not copy |
| macOS `Cmd+Tab` | meta+Tab | Windows `Win+Tab` — Task View |
| Windows `Alt+Tab` | alt+Tab | macOS `Option+Tab` — nothing |

Translation happens **once, on the controller**, per target, using the peer's
OS from the handshake (`Hello`/`HelloAck` carry an `os` field; an unknown value
disables translation rather than guessing). The receiver injects what arrives
as is. Until 2026-10-04 a second, receiver-side pass (`input::compat`, through
the `openkb-core` table) re-translated it as if it were still a Mac's keys, so
**Cmd+C from a Mac arrived on Linux as Super+C** — copy, paste, undo and every
other accelerator in that table, whenever a Mac drove a Linux machine (ADR 0046;
`tests/shortcut_pipeline.rs`).

### Layer 1 — the accelerator swap

macOS puts the primary shortcut modifier on Command; Windows and Linux put it on
Control. Crossing between those families swaps `meta` and `control`, so `Cmd+C`
becomes `Ctrl+C` and back. The modifier's own keycode is swapped too, since
holding Command also arrives as an ordinary KeyDown. **Alt/Option is never
swapped** — it means the same thing on both families.

### Layer 2 — named gestures

App and window switching does *not* follow the accelerator (Command on macOS,
**Alt** on Windows/Linux), so the swap alone still gets it wrong. These are
recognised by meaning and re-emitted as the target's native combination:

| Gesture | macOS | Windows | Linux/X11 |
|---------|-------|---------|-----------|
| `SwitchApp` | `Cmd+Tab` | `Alt+Tab` | `Alt+Tab` |
| `CycleWindow` | ``Cmd+` `` | — (none) | ``Alt+` `` |
| `Overview` | `Ctrl+Up` (Mission Control) | `Win+Tab` (Task View) | — (none) |
| `SwitchTab` | `Ctrl+Tab` | `Ctrl+Tab` | `Ctrl+Tab` |

Shift adds reverse cycling. Where a platform has no equivalent the gesture is
**skipped with a debug log**, never approximated — Windows has no
same-application window cycling, and X11 has no desktop-agnostic overview
binding.

### The switcher belongs to the machine being driven (ADR 0011)

A switcher gesture acts only where the cursor is, and stays **held open** for as
long as the user holds its modifier — hold Command, tap Tab to walk the list,
release to pick, exactly as on a single machine.

```mermaid
flowchart TD
    K[Keystroke on controller] --> F{Focus remote?}
    F -->|no| N[Not intercepted —<br/>the local OS runs its switcher]
    F -->|yes| R{"route_gesture()"}
    R -->|not a gesture| A["Accelerator swap, forward"]
    R -->|Forward: target already<br/>holds its native modifier| A
    R -->|Open: different family| O["HeldGesture.open():<br/>release translated accelerator,<br/>hold native modifier, first step"]
    O --> T["each further Tab → step()"]
    T --> C["modifier released → close()"]
    R -->|Drop: no equivalent| X[Send nothing]
```

A Mac driving a Mac forwards the keys untouched. A Mac driving Linux or Windows
lets go of the Control that Command was forwarded as, holds Alt, and turns each
Tab into one step. Every controller → target pair across the three platforms is
simulated in `tests/cross_platform_input.rs`.

This replaced a broadcast to every machine as a self-contained burst, which
opened and closed the switcher on each tap (it looked suppressed; only the most
recent app was reachable) and switched apps on machines nobody was using.

### Layer 3 — text navigation and system actions (ADR 0046)

The accelerator swap gets editing keys wrong: they follow neither the
accelerator nor Alt. These are recognised by meaning (`recognize_action`) and
sent as the target's own keystroke (`action_keystroke`). Shift passes through
for selection.

| Action | macOS | Windows / Linux |
|---|---|---|
| Word left / right | ⌥← / ⌥→ | Ctrl+← / Ctrl+→ |
| Line start / end | ⌘← / ⌘→ | Home / End |
| Document start / end | ⌘↑ / ⌘↓ | Ctrl+Home / Ctrl+End |
| Delete word back / forward | ⌥⌫ / ⌥⌦ | Ctrl+⌫ / Ctrl+Del |
| Search | ⌘Space (Spotlight) | a bare Super / Win press |
| Minimize | ⌘M | Windows: Win+↓ · Linux: — (desktops disagree; never Ctrl+M, Enter in a terminal) |
| Close window | ⌘W | Alt+F4 |
| Screenshot (screen / area) | ⌘⇧3 / ⌘⇧4 | Print / Shift+Print (Windows area: Win+Shift+S) |

They are **taps** (`route_tap`): the driven machine is already holding the
translated modifiers — each modifier key is forwarded as it goes down — so the
tap releases the ones the native keystroke does not want, presses the ones it
does, taps the key, and puts the held ones back (the user is still holding
them). The key's release is swallowed. Autorepeat sends a tap per repeat.
`tests/shortcut_pipeline.rs` replays real key sequences into a model of the
target's keyboard and checks the chord actually held when the key lands — so a
modifier left held (Ctrl turning Home into Ctrl+Home) fails as surely as a
wrong key.

**Known limit — terminals on Linux.** A Linux terminal copies with
Ctrl+**Shift**+C; Cmd+C from a Mac arrives as Ctrl+C, which interrupts the
running program instead. Doing better needs to know the focused application on
the target — possible on X11, not exposed on Wayland — and is not done.

**Not changed:** ⌘⌫ (delete to line start) has no single PC keystroke; it
still arrives as Ctrl+⌫, deleting a word — the smaller mistake. Scroll
direction ("natural" scrolling) is each OS's own setting and is unverified
across machines.

## Scroll Direction

The scrolling hand's own device setting wins: a device scrolls the way that
hand expects from it, whatever machine is on the other end.

- **From a Mac:** macOS applies its scroll-direction setting before the tap
  sees the event, so a Mac sends its own direction.
- **From Linux:** libinput applies the device's natural-scroll setting
  (touchpad and mouse separately) before capture.
- **Into Linux:** scrolling arrives through the virtual *mouse*, so GNOME applies
  its **mouse** natural-scroll setting — off by default, so the sender's direction
  passes through unchanged.

**Unverified:** a Mac with natural scrolling *on* (macOS's default) receiving
scroll from Linux. If macOS also inverts injected scroll events, they would come
out reversed. The machines this was checked on all have it off (2026-10-04).

## Key Repeat (ADR 0047)

A held key repeats at the **driven machine's own** repeat settings, whoever is
driving — as a keyboard plugged into it would.

| Side | What it does |
|---|---|
| Sender (any OS) | never forwards auto-repeat: macOS's `KEYBOARD_EVENT_AUTOREPEAT` events, Windows' repeated key-downs and evdev value-2 events are swallowed while driving but not sent; Wayland capture never sees repeats |
| Receiver: Linux | nothing to do — the compositor (Wayland) or X server repeats any held key, injected ones included |
| Receiver: macOS, Windows | these repeat only hardware keys, so the coordinator repeats held keys itself (`input::repeat::Repeater`, on the 16 ms tick) at this machine's settings — `NSEvent.keyRepeatDelay`/`keyRepeatInterval`; the Keyboard control panel's delay and speed (`PlatformAdapter::key_repeat`) |

Only the newest non-modifier key repeats; Shift pressed mid-hold carries into
the repeats; release, another key, or control ending stops it; after a stall
the next repeat is one interval away (no burst); a lost key-up stops after 60 s.
Until 2026-10-04 holding Backspace on a Linux machine driving a Mac deleted one
character — Linux dropped repeats expecting the target to repeat, and macOS
does not repeat injected keys.

## Caps Lock (ADR 0048)

Caps Lock is a **toggle**, not a held key. On the wire a `KeyDown` of keycode
57 means one press — toggle — and a `KeyUp` means nothing.

| Side | What it does |
|---|---|
| Sender: macOS | every Caps Lock change is one press (macOS reports "on" on one press and "off" on the next, with no release) |
| Sender: Linux / Windows | a real press and release — the release is ignored downstream |
| Receiver: Linux / Windows | injects a full press and release, which toggles natively |
| Receiver: macOS | flips the real lock state through the HID system (`IOHIDSetModifierLockState`) — a synthetic key event cannot change it on macOS |

It is never "held" (`input::held`), so control ending does not release — and
undo — it. Until 2026-10-04 a Mac's Caps Lock crossed as down-then-up a press
later: the driven machine treated it as held, released it when the cursor left,
and an injected Caps Lock never turned a Mac's Caps Lock on at all.

**The driving Mac keeps its own Caps Lock** (ADR 0049). macOS's HID system
toggles the local lock before any event tap sees the key, so while driving the
press is forwarded and this Mac's lock is put back ~30 ms later (off the tap
thread). That restore reaches taps as a modifier event with keycode 255
(measured), which capture discards — so it is never forwarded as a second
press, and on a driven Mac the same is true of its own toggle (it does not
read as the local user reclaiming). Linux and Windows drivers never flip
locally: capture keeps the key from their system.

## Media Keys

Play/pause, next/previous track, volume up/down, mute and brightness follow
focus like any other key: while this machine drives another one, they act on
the machine being driven and not here. They were never forwarded before
2026-10-01 — each OS delivers them outside its normal key events, and only
key, mouse and scroll events were captured.

| OS | Captured from | Injected as |
|---|---|---|
| macOS | system-defined events (type 14, subtype 8), decoded through `NSEvent` `data1` — added to the tap's mask; swallowed while grabbing | the same, posted with the injection tag |
| Linux | evdev `KEY_PLAYPAUSE`, `KEY_NEXTSONG`, `KEY_VOLUMEUP`, … (repeats sent as further presses, so a held volume key keeps going) | the same codes on the uinput keyboard |
| Windows | `VK_MEDIA_*` / `VK_VOLUME_*` in the keyboard hook | `SendInput` with the same virtual keys; Windows has no brightness key, so those are dropped |

They travel as `InputEvent::MediaKey { key, down }` with a platform-neutral
`MediaKey`; the native codes are mapped in `input/media.rs` (tested both ways
for every key). An Apple keyboard's next/previous keys send `NX_KEYTYPE_FAST`
/ `REWIND`; both those and `NEXT`/`PREVIOUS` are recognised.

## Normalizing the Machines

[ADR 0023](adr/0023-normalize-machines.md). Every machine reports its desktop in
**logical points**, the unit its windows are laid out in. On GNOME under
Wayland, the size comes from Mutter's `DisplayConfig`
(`platform/gnome_display.rs`), because XWayland's root window is the logical
desktop scaled up (framework: 1440×900 at 133 %, reported as 2880×1800 before
2026-10-01). The absolute pointer's axis range is the same logical size.

Motion to a driven machine passes through `normalize::MotionScaler` on the
controller *before* the virtual cursor is updated, so the cursor and the
forwarded event agree:

```mermaid
flowchart LR
    M[captured dx,dy] --> S[x pointer_speed for the peer]
    S --> P{match_physical_size}
    P -- on --> R[x peer pt/mm ÷ own pt/mm<br/>clamped 0.25–4]
    P -- off --> C
    R --> C[carry the fraction]
    C --> V[virtual cursor] & F[forwarded MouseMove]
```

After connecting, each side sends `WireMessage::DisplayInfo` for its main
display:

| OS | points per mm | cursor points |
|---|---|---|
| macOS | `CGDisplayScreenSize` of the main display | 24 × the SkyLight cursor scale |
| GNOME | primary logical monitor width ÷ EDID width (`/sys/class/drm/*/edid`) | `org.gnome.desktop.interface cursor-size` |
| Windows | not measured (ratio 1) | not measured |

**Cursor matching:** while a peer whose `DisplayInfo` asks for it drives this
machine, the coordinator sets the cursor scale to *controller cursor mm ×
own pt/mm ÷ own cursor points*. It puts the user's own size back as soon as
control ends, and on Ctrl+C or SIGTERM. macOS uses `CGSSetCursorScale`
(session only). GNOME rewrites `cursor-size`, which persists, so the user's
own value is saved to `cursor-size-restore` first and put back at the next
start if the daemon died mid-change.

## Shake to Locate

Source: `daemon/src/input/shake.rs`; the flash itself: `ui/src/main/flash-overlay.ts`

Finding the pointer across several machines is the problem this gesture solves:
the cursor may not be on the display you are looking at, and on Linux and
Windows there is no built-in equivalent of macOS's shake-to-find. The daemon
already sees every mouse delta on the controlling machine and already knows
which machine owns the cursor, so it can provide the gesture uniformly.

**The flash happens where the cursor is, not where the keyboard is.** That is
the whole point — you are hunting for the pointer, so the screen that lights up
has to be the one it is on.

```mermaid
flowchart LR
    M[Mouse deltas] --> D{"ShakeDetector<br/>4 reversals · 50px legs · 600ms"}
    D -->|no| X[ignored]
    D -->|yes| F{Who owns the cursor?}
    F -->|Local| L["DaemonEvent::Flash{locate}<br/>app flashes this screen"]
    F -->|"Remote(peer)"| S["send LocateCursor<br/>(priority lane)"]
    S --> R["peer: DaemonEvent::Flash{locate}<br/>its app flashes that screen"]
```

### Detection

Ignored for 2 s after any crossing (`SHAKE_QUIET_AFTER_CROSSING`): a day's log
showed 19 of 35 shakes firing within 4 s of a crossing, flashing whole screens
just as the user looked for the pointer.

A shake is **four direction reversals, each ending a leg of at least 50px, all
within a 600ms window**. Horizontal and vertical reversals both count, so a
diagonal scribble works. A pause over 250ms ends the gesture, and after firing
there is a 2.5s refractory period so a shake that continues past recognition
flashes only once.

The thresholds are tuned against false positives: an unwanted flash interrupts
someone who is working, while a missed shake costs a repeat of the gesture.
Scrubbing a timeline, sketching, and fine positioning each fail at least one of
the three conditions.

### The flash, on every OS

The daemon draws nothing. On arrival it sends the UI app
`DaemonEvent::Flash { kind: "arrive" }` (a locate sends `"locate"`), without
waiting — a full channel drops the flash rather than delay the cursor. The app
(`ui/src/main/flash-overlay.ts`) keeps one transparent, click-through,
always-on-top window per display, shown only for the pulse, and plays the
pulse as a CSS animation. One implementation for macOS, Linux and Windows
([ADR 0020](adr/0020-the-app-draws-the-flash.md)).

| Kind | Cue | Used for |
|---|---|---|
| `arrive` | soft flash on every display (15 % white, 250 ms) **and** a ring closing in on the pointer | focus arrived on this machine |
| `locate` | two larger rings closing in on the pointer, on its display only | shake-to-locate |

The rings show *where* the pointer is, not just which screen (ADR 0022): white
with a dark outline, legible on any background. On Wayland the app cannot read
the pointer position, so there both cues are the soft flash alone.

It replaced per-OS code in the daemon that kept breaking: `CGDisplayFade`
(rejected by macOS 26 with error 1006 — studio never flashed), a gamma-table
flash (left a display black, ADR 0017), an X11 window (nothing on Wayland), a
layered window on Windows, and a private macOS call that enlarged the cursor.
The overlay changes no display state; if anything fails, its windows go away
with the app. On Wayland an app cannot choose which output a window opens on,
so there a multi-display machine may flash only one display.

To see it, shake the mouse (or cross to a machine).

