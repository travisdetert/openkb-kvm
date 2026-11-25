# OpenKB-KVM — Manual Test Plan

A hands-on acceptance plan for validating OpenKB-KVM across macOS, Linux, and
Windows with real hardware. Tests are grouped so you can stop after the core
matrix if time is short, or run everything for a release sign-off.

**Why control *direction* matters:** input **capture** runs on the controlling
machine and input **injection** runs on the controlled machine — they're
separate per-OS code paths. So "macOS → Windows" exercises *macOS capture +
Windows injection*, while "Windows → macOS" exercises *Windows capture (the
rewritten hooks) + macOS injection*. Both directions of every pair must be tested
to cover all six code paths.

Legend: `- [ ]` = check when it passes. **Expid** = what the step proves.

---

## 0. Setup

### 0.1 Machines

Fill in before starting:

| Label | OS / version | Hostname | How it runs OpenKB-KVM |
|-------|--------------|----------|------------------------|
| M-mac | macOS ___ | ___ | dev (`scripts/dev.sh`) or installed `.dmg` |
| L-lin | Linux ___ (X11) | ___ | dev or `.AppImage` / `.deb` |
| W-win | Windows ___ | ___ | installed (NSIS `.exe`) |

All machines must be on the **same LAN/subnet** with mDNS (UDP 5353) and TCP
**29800** allowed through local firewalls.

### 0.2 First-run permissions (do once per machine)

- [ ] **macOS** — System Settings → Privacy & Security → grant **Accessibility**
      *and* **Input Monitoring** to the app (or to your terminal/Electron in dev).
      **Expid:** without these, capture silently produces nothing.
- [ ] **Linux** — `sudo usermod -aG input "$USER"`, install
      `packaging/99-openkb-kvm.rules` to `/etc/udev/rules.d/`,
      `sudo udevadm control --reload-rules && sudo udevadm trigger`, then **log out
      and back in**. Confirm `ls -l /dev/uinput` is group `input`. X11 or
      Wayland both work; on **Wayland** the desktop asks to **Allow** input
      capture when the daemon starts — click it on that machine, or the machine
      can be controlled but cannot hand the cursor off (log:
      `Wayland: edge barriers armed` once allowed).
- [ ] **Windows** — no special permission. (If SmartScreen warns on an unsigned
      build, "More info → Run anyway".)

### 0.3 Watching logs (huge time-saver)

Every machine writes one unified log, rotated at 5 MB to `openkb-kvm.log.1`
(one old generation; harness ADR-0009). Tail it in a side terminal with `-F`,
which follows the file across a rotation:

- macOS/Linux: `tail -F "$TMPDIR/openkb-kvm.log"` (macOS) or
  `tail -F "$XDG_RUNTIME_DIR/openkb-kvm.log"` (Linux; `/tmp` only if that is unset).
- Windows: `Get-Content -Wait $env:TEMP\openkb-kvm.log`

The once-a-poll "Edge poll" status line is DEBUG; run the daemon with
`RUST_LOG=openkb_kvm_daemon=debug` to see it.

Look for `Connected to daemon`, `Peer connected`, `FocusEnter`, `Forwarding …`,
`Injecting …`, `not trusted`, `FocusReclaim`.

---

## 1. Single-machine smoke (run on EACH machine first)

- [ ] App launches; window opens; status shows **Connected to daemon**.
- [ ] The machine's own screen tile appears in the arrangement with the correct
      resolution.
- [ ] Log shows: IPC server listening, `Peer server listening on port 29800`,
      mDNS registered, TLS cert fingerprint printed.
- [ ] Quit and relaunch — no stale-socket/zombie errors; reconnects cleanly.

**Expid:** named-pipe IPC on Windows (WS1), Unix-socket IPC on mac/Linux, daemon
lifecycle, unified logging (WS6).

---

## 2. Discovery + TOFU pairing (security — do this before anything else)

Use **M-mac** and **L-lin** for the first pass; repeat for each new pair.

- [ ] Bring both machines online. Within a few seconds each shows the other as a
      **discovered** device. **Expid:** mDNS discovery cross-platform.
- [ ] On first connection, **both** machines pop a **fingerprint authorization
      dialog** showing the peer hostname + fingerprint.
- [ ] **Negative test (critical):** with the dialog still open / peer *not* yet
      accepted, drag your cursor toward the peer's screen edge. **Expected: the
      cursor does NOT cross and nothing is injected on the peer.** Log shows
      `not trusted` / `Ignoring … from untrusted peer`. **Expid:** TOFU is
      actually enforced (WS4) — the whole point.
- [ ] Both machines show **the same six-digit pairing code** (ADR 0041).
      Click **Codes match — Pair** on both. (Different codes = someone in
      between: Reject.)
- [ ] After accepting, the peer shows **connected** and edge-crossing now works.
- [ ] **Forget test:** open a paired peer's panel → **Forget device…** →
      confirm. It drops at once and, when it reconnects, asks to pair again.
- [ ] **Reject test:** on a third pairing (or after "forgetting" a peer), click
      **Reject** → connection drops, peer not controllable, log records the
      rejection.
- [ ] **Persistence:** quit and relaunch both machines. They reconnect **without**
      re-prompting (trust was saved to `known_peers.toml`). **Expid:** trust
      persistence.

---

## 3. Core KVM features

Run this whole section **once per control-direction** you care about (see the
matrix in §4). Here "**A**" = controller (your keyboard/mouse), "**B**" =
controlled. Arrange A and B side-by-side in the UI first and **Save**.

### 3.1 Edge crossing
- [ ] Move the cursor off the shared edge of A → it appears on B at the matching
      position; A's cursor hides. **Expid:** edge detection + grab + warp.
- [ ] Move back across the return edge → focus returns to A; cursor reappears.

### 3.2 Keyboard
- [ ] With focus on B, open a text field on B and type a sentence including
      **capitals, numbers, symbols** (`Hello, KVM 123 !@#`). Characters match.
- [ ] Modifier combos land: **Copy/Paste** (Cmd/Ctrl+C / +V), **Select-All**,
      arrow keys, Enter, Backspace, Tab.
- [ ] **Stuck-key check:** hold Shift, cross the edge mid-hold, release — no
      stuck modifier on either side.

### 3.3 Mouse
- [ ] Cursor on B moves smoothly in all directions (no drift/teleport).
      **Expid (Windows controller):** the rewritten `WM_MOUSEMOVE` delta math.
- [ ] Left / right / middle click work on B (open menus, select).
- [ ] Vertical scroll works on B; horizontal scroll if your device supports it.

### 3.4 Clipboard
- [ ] Copy text on A → paste on B. Then copy on B → paste on A (both directions).
- [ ] Copy an **image** on A → paste into an image-capable app on B.
- [ ] No echo loop (clipboard doesn't bounce/duplicate).

### 3.5 Focus reclaim (do NOT skip — new on Linux/Windows)
- [ ] While A controls B, **physically touch B's own keyboard or mouse**.
      **Expected:** focus immediately returns to A's local control; B's user
      regains their machine. Log on B shows `FocusReclaim`. **Expid:** WS3 (Linux)
      / WS2 (Windows) reclaim; already worked on macOS.

### 3.6 Cross-platform shortcuts (new — the disorienting-behavior fix)

Run these with **A and B on different platforms** — that is the only case the
translation affects. See ADR 0005.

- [ ] **Copy/paste across platforms (the big one).** With focus on B, select
      text and press the *controller's* copy shortcut — `Cmd+C` if you're on a
      Mac, `Ctrl+C` if you're on Windows/Linux. **Expected: it copies on B**,
      even though B uses the other modifier. Paste likewise. Before this change
      it did nothing.
- [ ] Same for **Select-All**, **Save**, and **Quit** — use the controller's own
      shortcut and expect the target's equivalent.
- [ ] **Alt/Option is unchanged:** a shortcut using Option on a Mac must arrive
      as Alt on the target, not as anything else.
- [ ] **App switcher goes everywhere.** Press the controller's app-switch combo
      (`Cmd+Tab` on macOS, `Alt+Tab` on Windows/Linux). **Expected: every
      connected machine switches app, each using its own native switcher** — the
      Mac uses Cmd+Tab, the PC uses Alt+Tab. Controller log shows
      `SwitchApp { .. } — sending to all N peer(s)`.
- [ ] **Shift reverses** the cycle on every machine.
- [ ] **Window cycling:** ``Cmd+` `` (macOS) / ``Alt+` `` (Linux). Windows has no
      equivalent and is **expected to be skipped** — the debug log says so. That
      is correct behavior, not a bug.
- [ ] **Overview:** `Ctrl+Up` (macOS Mission Control) ⇄ `Win+Tab` (Windows Task
      View). Linux is **expected to be skipped** (no desktop-agnostic binding).
- [ ] **Ctrl+Tab** cycles tabs on every machine. Note this fires often during
      normal work — if switching tabs everywhere turns out to be unwanted, say
      so and it's one line to drop.
- [ ] **Known gap to confirm, not fix:** while focus is on B, the switcher
      reaches every *peer* but **not the controller itself** (its input is
      grabbed). Verify that's what you see, and whether it bothers you.

### 3.7 Shake to locate (new — test on every OS)
- [ ] With focus **local**, shake the mouse briskly back and forth. **Expected:**
      your own screen flashes white twice within ~300ms. Log shows
      `Mouse shake detected — flashing local screen`.
- [ ] With focus on **B**, shake the mouse. **Expected: B's screen flashes, not
      A's** — the cursor is on B and that is the screen you are hunting. A's log
      shows `asking <B> to flash`; B's shows `LocateCursor from <A>`.
- [ ] **Click-through check (Linux/Windows):** shake, and while the flash is
      visible click something. The click must land on the app underneath — the
      overlay must never swallow it.
- [ ] **False-positive check:** work normally for a few minutes — drag a
      scrollbar, scrub a video timeline, sketch something. **The screen must not
      flash.** If it does, the thresholds in `daemon/src/input/shake.rs` need
      retuning; note what you were doing.
- [ ] **Repeat check:** keep shaking for several seconds. It should flash once,
      not continuously (2.5s refractory period).

To see the flash without shaking (useful when checking a fresh Linux box or a
machine with no compositor):
shake the mouse (the `locate_flash` example was removed with the daemon-drawn flash, ADR 0020)

### 3.8 Escape hotkey
- [ ] While controlling B, press **Ctrl+Alt+Esc** (macOS controller:
      **Ctrl+Option+Esc**). Focus releases back to local within ~1s.
      **Expid:** escape hotkey + watchdog.

### 3.9 File transfer
- [ ] Drag a small file onto B's tile in A's arrangement → transfer completes;
      file lands in B's Downloads; progress UI updates.
- [ ] Repeat with a **large** file (e.g. 100 MB+) → completes, hash verifies (no
      corruption error in log).

---

## 4. Per-pair control matrix (the important grid)

Run §3 for each direction below. Tick the ones relevant to your machines. The
**bold** cells exercise the brand-new code and are highest priority.

| Controller → Controlled | Capture path | Inject path | Done |
|-------------------------|--------------|-------------|:----:|
| macOS → Linux | macOS ✓ (known good) | Linux | [ ] |
| Linux → macOS | Linux | macOS ✓ | [ ] |
| **macOS → Windows** | macOS ✓ | **Windows injection** | [ ] |
| **Windows → macOS** | **Windows capture (rewritten)** | macOS ✓ | [ ] |
| **Linux → Windows** | Linux | **Windows injection** | [ ] |
| **Windows → Linux** | **Windows capture (rewritten)** | Linux | [ ] |

If you have 3 machines, also do a quick **3-way line** (mac–lin–win arranged
left-to-right): cross mac→lin→win and back, confirming the middle machine relays
focus correctly.

---

## 5. Robustness / edge cases

- [ ] **Peer drops mid-control:** while A controls B, kill B's app (or pull its
      network). Within a few seconds A's focus safely returns to local (watchdog
      safety timeout); no frozen cursor. On B's return, it reconnects.
- [ ] **UI ↔ daemon resilience:** kill the daemon while the UI is open → UI shows
      disconnected and **reconnects with backoff** when the daemon returns
      (WS5). Kill the UI → daemon keeps running; reopening UI reconnects.
- [ ] **Arrangement persistence:** rearrange tiles, Save, restart both → layout
      restored; edges still line up.
- [ ] **Sleep/wake:** sleep B, wake it → rediscovers/reconnects; control still
      works (re-accept only if certs changed).
- [ ] **Two controllers:** from A cross to B; separately have C try to cross to B
      — only the active controller's input reaches B (no phantom input).
- [ ] **Multi-monitor host:** if any machine has 2+ displays, confirm edge
      crossing uses the correct physical edge.

---

## 6. Packaging / install acceptance (release gate)

For each OS, install the **packaged artifact** (not the dev build) on a clean-ish
machine:

- [ ] **macOS** `.dmg`: drag to Applications, launch. If notarized, no Gatekeeper
      block; if unsigned, right-click → Open works. App spawns its bundled daemon
      (no "binary not found").
- [ ] **Windows** NSIS `.exe`: installs, launches, daemon starts, UI connects over
      the named pipe.
- [ ] **Linux** `.deb`: installs the uinput rule (`/etc/udev/rules.d/70-openkb-kvm-uinput.rules`) and injection works with no group change; `.AppImage`: run on a machine with the udev rule +
      `input` group; capture/inject work.
- [ ] Run one full §3 pass using only installed builds (no dev servers) to confirm
      the bundled daemon path + permissions all work in the shipped form.

---

## Appendix — troubleshooting cheatsheet

| Symptom | Likely cause / check |
|---------|----------------------|
| UI stuck "connecting to daemon" | Daemon crashed or socket/pipe mismatch — check the unified log for `IPC server listening on …` vs the UI's `Connecting to daemon at …`. |
| Peer discovered but won't connect | TCP 29800 blocked by firewall; or one side never accepted the TOFU prompt. (An IPv4-only listener used to cause this on IPv6 networks — fixed in ADR 0006; the log line should read `IPv4 + IPv6`.) |
| Cursor crosses but nothing types/clicks on target | Injection permission/path issue on the **controlled** machine (macOS Accessibility, Linux `/dev/uinput` perms). |
| Typing/moving from a machine does nothing on others | Capture permission on the **controlling** machine (macOS Input Monitoring; Linux `input` group; Windows: check log for `Windows hooks installed`). |
| Can't take my own machine back | Focus reclaim — confirm you're touching the *controlled* machine's own input; check log for `FocusReclaim`. |
| Input reaches a peer you didn't accept | **Report immediately** — this is a TOFU enforcement failure. |
| Linux/Wayland machine can be controlled but never hands the cursor off | The input-capture dialog was never answered. The log stops at `Wayland: requesting input capture`. If no dialog is visible, GNOME's portal can be wedged on an earlier, invisible one: `systemctl --user restart xdg-desktop-portal-gnome xdg-desktop-portal`, then restart the daemon. If it worked earlier and stopped, look for `trying input capture again in …s`: the daemon retries by itself (ADR 0053) and a fresh Allow dialog should appear. |
| Peers take minutes to reconnect after a restart | Should not happen any more: each address gets 3 s and the retry sweep re-dials every 10 s. The log line `Connect to … failed:` lists every address tried and why; it appears once per failure streak, then every 10 minutes as `still failing`. |
| Cursor jumps to a peer while still on a *second* monitor, or slides onto a second monitor instead of crossing | On macOS the KVM treats every display as one desktop (the union of their bounds), so only the desktop's outer edges cross — restart the app after adding or removing a display. The startup log line `Desktop: WxH at (x, y) across N display(s)` shows what it sees. |

**Log locations** (all private to the user, 0600): macOS `"$TMPDIR/openkb-kvm.log"`, Linux `"$XDG_RUNTIME_DIR/openkb-kvm.log"`,
Windows `%TEMP%\openkb-kvm.log` (plus `.log.1`, the previous 5 MB). Daemon-only logs also print to its stdout (dev:
visible in the `scripts/dev.sh` terminal, tagged `[daemon]`).
