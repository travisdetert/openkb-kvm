# 51. Machines need no keyboard of their own

Date: 2026-10-05

## Status

**Proposed.** Not started. Recorded on 2026-10-05; the build-out is deliberately
deferred ("let's make an ADR for that, but not do that today").

## Context

The owner's goal: "the whole system is unified and a machine wouldn't even
require a keyboard after this app is installed". Today OpenKB-KVM drives a
machine only while someone is logged in and its screen is unlocked. The app
runs inside the user's session, and on macOS it injects input as software
events (`CGEventPost`). That falls short of the goal in several states:

| State of the driven machine | Today | Why |
|---|---|---|
| Logged in, unlocked | works | — |
| Lock screen | Linux: probably works (uinput is kernel-level). macOS: uncertain | macOS "secure input" ignores software events in password fields |
| Password prompts (sudo, admin dialogs, Secure Keyboard Entry) | macOS: likely blocked | same |
| Login window after a reboot | no | the app starts only after someone logs in |
| Windows sign-in / Ctrl+Alt+Del | no | the secure desktop needs a SYSTEM-level service |
| FileVault / BitLocker / LUKS pre-boot unlock | **no, and cannot** | no OS is running yet, so no software can receive input |

A test of the lock screens on each machine (type a password through the KVM)
is the first fact to establish before building.

## Decision (proposed)

Split each machine's install into two parts:

```mermaid
flowchart LR
    subgraph Session["User session (logged in)"]
        APP["OpenKB-KVM app<br/>UI · tray · pairing<br/>captures input when driving"]
    end
    subgraph System["System (from boot, before login)"]
        SVC["openkb-kvm service<br/>network listener · trust store<br/>receives input when driven"]
        VHID["Virtual HID keyboard + mouse<br/>(the OS sees hardware)"]
    end
    PEER["Paired machine<br/>(driving)"] -- "TLS 1.3, proven keys" --> SVC
    SVC --> VHID
    VHID --> OS["Login window · lock screen ·<br/>password prompts · desktop"]
    APP <-- "local channel, owner-only" --> SVC
```

- **A small system service** starts at boot, before login. It owns the network
  side of being *driven*, the trust store (moved to a system location only it
  can write), and virtual keyboard and mouse devices the OS treats as
  hardware. So input works at the login window, the lock screen and password
  prompts:
  - **Linux:** a systemd system service with uinput (what the app already
    uses), covering the GNOME lock screen and the GDM login window.
  - **macOS:** a LaunchDaemon with a DriverKit virtual HID keyboard and
    pointer. That needs Apple's virtual-HID entitlement (requested from
    Apple, which takes time, so request it first). The alternative is
    building on Karabiner's open-source, already-entitled
    DriverKit-VirtualHIDDevice. Either way it is a system extension the user
    approves once.
  - **Windows:** a SYSTEM service that injects on the secure desktop
    (`SendSAS` for Ctrl+Alt+Del), once there is hardware to test on.
- **The app stays in the user session.** It captures your keyboard and mouse
  when you drive another machine, and runs the UI, tray and pairing. It talks
  to the service over a local, owner-only channel (the ADR 0025 pattern).
- **Pre-boot disk unlock stays out of reach.** Nothing runs before the OS. The
  honest answers are typing it once per boot on a real keyboard, or macOS's
  `fdesetup authrestart` for a planned reboot.

## Consequences

- A machine can sit with no keyboard of its own, from boot onward, except for
  pre-boot disk unlock.
- **Security weighs more.** A service that types into login screens is the
  most valuable target the project has. It must stay small and single-purpose,
  enforce pairing itself (not trust the app), and keep the trust store out of
  the user's reach. The pre-production plan's work (ADRs 0038, 0041, 0042) is
  its foundation, and it needs its own threat model before it ships.
- Installers gain privileged steps: a system service, and on macOS a system
  extension approval. Uninstall must remove them cleanly (plan 3.8).
- Order when picked up:
  1. The lock-screen test.
  2. A design doc with the threat model.
  3. Linux (fastest proof).
  4. macOS (entitlement first).
  5. Windows.
