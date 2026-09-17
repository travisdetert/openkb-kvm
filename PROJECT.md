<!--
  PROJECT.md — the project charter. One scannable file that answers
  "what is this, and how do we know when it's done?"
  Keep it short. Update Status / Now / Next as work lands.
  Status values: Idea · Building · Usable · Done · Parked
-->
# OpenKB-KVM — Charter

**Status:** Building
**Updated:** 2026-09-16

## Goal
A software KVM switch that shares one keyboard and mouse across multiple
computers on the local network — move the cursor to a screen edge and input
follows to the next machine, with clipboard sync and drag-and-drop file
transfer. It's a from-scratch Rust alternative to Barrier/Synergy for people
who run several machines on one desk and want a self-hosted, encrypted, no-cloud
setup. Success is a packaged, signed app on macOS, Linux (X11), and Windows that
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
- [ ] Signed/notarized installers verified on a fresh machine of each OS
- [ ] Fresh-machine onboarding (permissions, first connect) validated end-to-end
- [ ] Groups feature completed (currently partial) or explicitly cut from v1
- [ ] Runs/builds from a fresh checkout (README documents how)
- [x] Security pass run; findings fixed or accepted (SECURITY.md) — TOFU auth
      bypass found and fixed (ADR 0002); semgrep clean; High-severity crate
      advisories cleared (dropped unused aws_lc_rs backend, bumped rustls-webpki)
- [ ] Notable decisions recorded (docs/adr/) — 0001 (ADR practice), 0002 (TLS/TOFU
      identity) done; Rust/Electron split, CRDT, IPC boundary still to backfill

## Now / Next
- **Now:** Cross-machine testing per `docs/manual-test-plan.md` — start with the
  §2 TOFU negative test (re-approval expected: fingerprints changed to DER-based
  in ADR 0002) and the §4 six-path capture/inject matrix. All machines must run
  the same build: the wire protocol changed incompatibly in ADR 0003 and again
  in ADR 0004. Shake-to-locate (§3.7) and cross-platform
  shortcut translation (§3.6) are both unverified on real hardware — §3.6's
  copy/paste check is the highest-value single test in the plan.
- **Next:** Verify signed/notarized installers on clean machines; finish or cut
  the partial groups feature; backfill remaining ADRs. (Remaining osv advisories
  are npm dev-tooling and two no-fix unmaintained-crate notices — see SECURITY.md.)
- **Later:** Wayland support (Linux currently X11-only); broader release channel.

## Links
Decisions: `docs/adr/` · Security: `SECURITY.md` · Usage: `README.md`
