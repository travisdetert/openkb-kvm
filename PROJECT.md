<!--
  PROJECT.md — the project charter. One scannable file that answers
  "what is this, and how do we know when it's done?"
  Keep it short. Update Status / Now / Next as work lands.
  Status values: Idea · Building · Usable · Done · Parked
-->
# OpenKB-KVM — Charter

**Status:** Usable
**Updated:** 2026-11-28

## Goal
A software KVM switch that shares one keyboard and mouse across multiple
computers on the local network — move the cursor to a screen edge and input
follows to the next machine, with clipboard sync and drag-and-drop file
transfer. It's a from-scratch Rust alternative to Barrier/Synergy for people
who run several machines on one desk and want a self-hosted, encrypted, no-cloud
setup. **It exists to keep old hardware useful**: a machine its vendor stopped
updating is still a good extra screen, so an old OS version is never a reason to
turn a machine away. Install whatever that OS can run, and say what was left out
(ADR 0058). Success is a packaged, signed app on macOS, Linux (X11 and Wayland), and Windows that
a new user installs, grants permissions, and uses across machines with zero
manual configuration on a trusted LAN.

## Definition of Done
v1 is done when all of these are true.
- [x] Edge crossing forwards keyboard/mouse to peer machines (all three OSes)
- [x] Peers discover each other over mDNS with no manual config
- [x] All peer traffic is TLS-encrypted with enforced TOFU peer authentication
- [x] Clipboard text/image sync and drag-and-drop file transfer work
- [x] Daemon ↔ Electron UI over Unix socket / named pipe
- [x] CI builds and tests the daemon and UI on macOS, Linux, and Windows
- [ ] Signed/notarized installers verified on a fresh machine of each OS —
      `release.yml` builds macOS arm64/x64, Linux .deb/.AppImage and Windows
      (green 2026-09-29). **Mac builds signed and notarised since 2026-10-02**
      (run 36960811728: Developer ID, `source=Notarized Developer ID`, ticket
      stapled, hardened runtime, launches); left: install on a fresh machine of
      each OS. Windows never run on hardware
- [ ] Fresh-machine onboarding (permissions, first connect) validated end-to-end
- [x] Groups feature completed or explicitly cut from v1 — cut and removed
      2026-09-30: pairing already defines the desk (ADR 0021)
- [x] Runs/builds from a fresh checkout (README documents how) — verified
      2026-09-30: clone from GitHub, `scripts/setup.sh`, all daemon (693) and UI
      tests pass, typecheck clean, `npm run package` builds the .dmg
- [x] Security pass run; findings fixed or accepted (SECURITY.md) — TOFU auth
      bypass found and fixed (ADR 0002); semgrep clean; High-severity crate
      advisories cleared (dropped unused aws_lc_rs backend, bumped rustls-webpki);
      2026-09-29: clipboard reached unpaired peers (High, fixed), rustls
      RUSTSEC-2026-0285 (Medium, bumped to 0.23.45); 2026-09-30: Electron
      22 → 44.5.1 (EOL runtime, 38 advisories) and build tooling updated — npm
      advisories 143 → 2 (Medium, vitest dev-only, fix needs vitest 4);
      2026-11-26: Electron 44.9.1, rustls/webpki/tokio patched, vitest 4;
      signed builds use the lockfiles (`--locked`, `npm ci`, plan 3.1)
- [x] Notable decisions recorded as they are made (docs/adr/) — 0001–0021.
      The original architecture (Rust/Electron split, CRDT arrangement, IPC
      boundary) is not backfilled: per the portfolio rule a retrospective batch
      manufactures plausible history, so each gets an ADR when that area is
      next changed or argued with (decided 2026-09-30)

## Now / Next
- **Now:** Daily use on the three-machine desk (studio + macbook2019 on macOS,
  framework on Ubuntu 26.04 Wayland), all on the same build from `main`.
  2026-09-29/30 landed: push-through edges (ADR 0018), handoff arrives before
  anything else (ADR 0015), silent background clipboard with trust gating
  (ADR 0019), the app draws the flash on every OS (ADR 0020), the controlling
  Mac hides its cursor, and the mDNS name clash that renamed framework.
  2026-10-01: media keys follow focus; normalized machines (ADR 0023) —
  framework reports its logical 1440×900 (it reported XWayland's 2880×1800,
  so the cursor crossed it at half speed), plus pointer speed per machine and
  opt-in physical-size and cursor-size matching; driven machines are now told
  when they stop being driven (`FocusLeave`). Only the app can use the
  daemon's control socket (ADR 0025: per-launch token over stdin, 0600 + uid
  check, Electron fuses off, page CSP); cut-off transfers leave no files.
- **Released:** [`v0.2.1`](https://github.com/travisdetert/openkb-kvm/releases/tag/v0.2.1)
  (2026-10-02) — macOS arm64/x64 signed + notarised, Linux .deb/.AppImage,
  built locally with `scripts/release-local.sh` (ADR 0033; GitHub Actions
  minutes ran out). No Windows build.
- **Security (2026-10-03):** pre-production review found a Critical (TLS
  handshake signatures unverified, so peers can be impersonated) and a High
  (the packaged app honours `VITE_DEV_SERVER_URL`). Plan and exit criteria:
  `docs/security/pre-production-plan.md`. Phase 0 → v0.2.2.
- **Next:** install v0.2.1 on a fresh machine of each OS (the last DoD item);
  decide framework's install (repo build vs `.deb`).
- **Known limits:** GNOME asks to Allow input capture on every app start
  (ADR 0007); with Handoff on, Apple's Universal Clipboard runs a second,
  blocking clipboard sync between the Macs — turning Handoff off is advised.

## Backlog

**Machines need no keyboard of their own — proposed, deferred (owner, 2026-10-05).**
A system service with virtual HID keyboard/mouse so a machine can be driven at
its login window, lock screen and password prompts, from boot — everything but
pre-boot disk unlock. Design and order: ADR 0051. First step when picked up: test
typing a password into each machine's lock screen through the KVM.

**Touchscreen on framework — backlogged (owner, 2026-10-03).** framework's screen is a
touchscreen. A touch on it is *local input*: while another machine drives framework, a
touch should reclaim focus exactly as a key press or a mouse move does
(`docs/focus-and-input.md`, reclaim; Linux capture is libevdev in
`daemon/src/input/linux.rs`, which watches keyboard and pointer devices, not touch).
Touch is never forwarded to another machine. openkb-desktop's side (a touch mode for the
app on framework) is its BACKLOG 166.


**Roles in the layout document — decided, not started (owner, 2026-10-01).** The layout
document (ADR 0028) gains `roles: address → [role]` beside `positions`, where the address
is a machine id or `machine/monitor key`. Roles say what each machine and screen is *for*
(media, messages, terminal, preview…). openkb-desktop's Workstations routes what is
opened to the screen whose role matches. One map of the desk:
`openkb-claude-harness/docs/adr/0010-one-desk-document-holds-layout-and-roles.md`. A role
edit is a new whole-document version, like a move. Gets its own ADR here, extending 0028,
when the field lands; older peers must tolerate the new field.

**Windows — low priority (owner, 2026-10-01).** It compiles and CI packages it,
but it has never run on hardware, and there is no Windows machine on the desk.
Parked until there is one:
- First run on real hardware: capture, injection, edges, clipboard, the tray.
- Media keys (`input/windows.rs`) — written, never exercised.
- Normalization: report display density and cursor size (now a ratio of 1,
  no cursor matching — ADR 0023).
- Control pipe: restrict it to the current user with a DACL (the token already
  guards it — ADR 0025).
- Fresh-machine onboarding and signed installer for Windows (the DoD items
  above, Windows part).

**Trackpad-smooth scrolling on Linux — parked (owner, 2026-10-01: "not that
bad").** Scrolling into framework from studio's Magic Trackpad works but feels
stepped next to Mac-to-Mac. Measured on framework's virtual device (2026-10-01,
synthetic trackpad scroll driven from studio):
- Delivery is not the problem: an event every 13 ms median, p90 15 ms, worst
  26 ms, no stalls over 40 ms, 7 of 74 arriving in bursts.
- Resolution is not the problem: steps of 7 high-res units (1/17 notch), totals
  exact (529 points in, 1269 units out at 50 points per notch, ADR 0026).
- The cause is the device type. Our uinput device is a mouse wheel, and GNOME
  hands its scrolling to apps as wheel input. Apps then step or animate per
  notch, and none get touchpad-style pixel scrolling with momentum, which only
  comes from a touchpad (`axis_source = finger`). No tuning of the
  points-per-notch constant fixes that.
- If we pick it up: emulate through GNOME's RemoteDesktop portal (libei)
  instead of uinput. It takes smooth scroll deltas plus a scroll-stop, which is
  what kinetic scrolling needs, and would also retire the uinput udev rule. The
  costs: an architecture change (needs an ADR), and a second consent dialog,
  though RemoteDesktop v2 may remember its grant. **Prototype first**: confirm
  that mutter delivers libei scroll deltas to apps as finger/continuous before
  committing.
- Unrelated, also seen: framework's Wi-Fi has power save on. Sparse pings took
  60–290 ms there, against mostly 2–5 ms for macbook2019. A continuous stream
  keeps the radio awake, so scrolling and dragging are unaffected, but the
  first movement after a pause can lag. `nmcli` can turn it off per connection
  (`802-11-wireless.powersave 2`) if that is ever noticed.

## Links
Decisions: `docs/adr/` · Security: `SECURITY.md` · Usage: `README.md`
