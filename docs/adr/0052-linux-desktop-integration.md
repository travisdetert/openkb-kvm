# 52. Linux desktop integration: four paths, GNOME extension first

Date: 2026-10-05

## Status

Accepted. Paths 1 and 2 implemented; path 3, the GNOME extension, is in
progress; path 4 is not started.

## Context

Linux support depends on the desktop environment (the compositor), not on
the distro. Wayland closes X11's free-for-all: any app could read every key,
inject input, place windows anywhere. So a KVM needs consent-gated APIs, and
those are still maturing. The InputCapture portal works but asks the user to
Allow at every start on GNOME (version 1, no persistence; ADR 0007).
Injection uses uinput, under Wayland's model (ADR 0014). The arrival flash
needs an X11 helper. Drags are unproven. The owner asked how many variants
make this "reasonably supported".

## Decision

Four paths cover the vast majority of Linux desktops:

| Path | Covers | Status |
|---|---|---|
| 1. X11 | Mint (Cinnamon), Xfce, MATE, LXQt, any X11 session | done |
| 2. Portal baseline (InputCapture) | any Wayland desktop implementing it (GNOME 45+, KDE 6.1+, …) | done; the fallback everywhere |
| 3. **GNOME Shell extension** | Ubuntu, Fedora Workstation, Debian, RHEL | **next**: biggest single group, no prompts |
| 4. KDE integration (KWin) | Kubuntu, Fedora KDE, openSUSE, SteamOS | after GNOME |

wlroots compositors (Sway, Hyprland) are optional later. Distros only matter
for packaging: `.deb`, AppImage, and later `.rpm`. No Flatpak, whose sandbox
is incompatible with system-wide input.

The extension is an **optional fast path**. When it is present, the daemon
uses it; when it is absent or disabled, the daemon uses the portal. Design,
security and milestones: docs/linux-desktop-integration.md.

## Consequences

- GNOME users can drop the Allow-at-every-start prompt, and later the uinput
  grant and the X11 overlay helper.
- The extension runs with the compositor's full power, so its channel to the
  daemon must admit only the installed daemon and must never put input on the
  session bus (see the design).
- It must follow GNOME's release cadence (shell-version per release).
- Contributing InputCapture v2 persistence to xdg-desktop-portal-gnome stays
  worthwhile for users without the extension. That is an upstream submission,
  so it needs the owner's go-ahead.
