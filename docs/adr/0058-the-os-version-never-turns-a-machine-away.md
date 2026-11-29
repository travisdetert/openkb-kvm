# 58. The OS version never turns a machine away

Date: 2026-11-28

## Status

Accepted. **Implemented — 2026-11-28** for macOS (`scripts/install-headless.sh`,
chosen by `scripts/install-app.sh`; daemon `--log-file`).

## Context

The app's window is Electron 44, which needs macOS 13. The 2013 iMac on the
owner's desk runs macOS 10.15 Catalina. The installer treated that as
"unsupported", but the KVM works there: the daemon (input capture and
injection, TLS peers, clipboard, edge crossing) has run on that iMac since
2026-10-31, launched by hand from a Terminal window, and drives the studio Mac
across the edge. Only the window can't run. Turning the machine away for it was
the platform's limit passed on to the user, not a limit of the product.

The owner's words: "this incompatibility nonsense because of os version
nonsense needs to end (in general)." And: "this is the entire point of this app … to be
able to use old hardware for ancillary screens." Old hardware isn't an edge
case to tolerate. It is who the product is for.

The hand-launched daemon also fell short of an install. Its launcher lived in
`/tmp`, which macOS cleans, so it vanished after about three weeks. It needed a
Terminal window to hold its permissions, its log grew without bound (7.8 MB),
and it did not survive a reboot.

## Decision

**Whatever the OS can run gets installed.** Only the parts it truly can't run
are left out, and the installer says what was left out and why. It never
refuses the machine.

On macOS, `install-app.sh` compares the OS with the window's minimum
(`MAC_APP_MIN`, checked against the built bundle's `LSMinimumSystemVersion`, so
an Electron upgrade can't quietly drift from it). Below that minimum it runs
`install-headless.sh`:

```mermaid
flowchart TD
    A[install-app.sh] --> B{macOS ≥ window's minimum?}
    B -- yes --> C[Build + install OpenKB-KVM.app<br/>removes any headless agent]
    B -- no --> D[install-headless.sh]
    D --> E[Build daemon, sign with the<br/>Mac's local identity, ADR 0013]
    E --> F["~/Library/LaunchAgents/com.openkb.kvm.daemon.plist<br/>RunAtLoad · KeepAlive on failure · Aqua session"]
    F --> G["daemon --log-file $TMPDIR/openkb-kvm.log<br/>rotated at 5 MB"]
    G --> H[Daemon asks for Accessibility +<br/>Input Monitoring itself]
```

- **A LaunchAgent, not a Login Item.** The global rule prefers a Login Item for
  GUI utilities, and reserves a LaunchAgent for headless work. This is headless
  work: no window, no tray, nothing to draw.
- **The daemon writes its own rotating log** (`--log-file`), because the app
  isn't there to rotate it. The file and bound are the same as the app's, so
  the same tools read it.
- **The binary is its own permission identity** (`com.openkb.kvm.daemon`). The
  grants are asked for once, at the Mac's own screen, and survive updates when
  the Mac has the local signing identity.
- **Configured from the other machines.** The screen arrangement is shared by
  every peer, so any other machine's app arranges this one.

## Consequences

- Any Mac the daemon builds for gets the KVM. Rust's macOS targets go back to
  10.12 on Intel.
- A Mac without a window has no on-screen pairing confirmation. A peer that is
  already paired works. Pairing a *new* peer from a headless Mac still means
  sending `AcceptPeer` over its control socket by hand. A small pairing command
  (`openkb-kvm-daemon pair`, which shows the six-digit code and asks y/n) is the
  follow-on that removes that step.
- A Mac upgraded past the minimum gets the app on its next install, and the
  installer removes the agent so the two don't contend for the port.
- The same rule binds Linux and Windows when they hit a version floor: install
  what runs, and say what was left out.
- Not done: an older Electron build to give old Macs a window. Electron 32 (the
  last for 10.15) is end-of-life with known Chromium advisories, and maintaining
  two Electron lines for a window costs more than the window is worth.
