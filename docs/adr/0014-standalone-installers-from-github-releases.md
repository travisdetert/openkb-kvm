# 14. Ship standalone installers from GitHub Releases

Date: 2026-09-28

## Status

Accepted. Builds on [ADR 0012](0012-installed-tray-app-with-login-item.md);
[ADR 0013](0013-local-signing-identity.md) still applies to builds made from a
checkout.

## Context

Every machine in the desk is installed by `scripts/install-app.sh` from its own
git checkout. That needs Rust, Node, the repo and a build of several minutes on
each machine, which is fine for a development fleet and unreasonable for
anyone — or any new machine — that just wants the app.

A standalone install has to handle what the from-source path did by hand:

- **macOS permissions have to survive updates on every Mac, not one.** ADR 0013's
  per-Mac certificate makes a stable identity for *that* Mac. A downloaded app
  needs one identity that all Macs share, and Gatekeeper refuses a downloaded
  app that is not Developer ID-signed and notarised.
- **Linux injection needs `/dev/uinput`.** Until now `setup.sh` wrote a udev rule
  and put the user in the `input` group, then required a logout.
- The source lives in CodeCommit, which has no release hosting.

## Decision

A private GitHub repository mirrors the CodeCommit one (a second remote,
`github`; the machines keep pulling from `origin`). Its `release.yml` builds
standalone installers on every `v*` tag and attaches them to a GitHub Release:

```mermaid
flowchart LR
    T["git tag v0.2.0<br/>push to github"] --> W[release.yml]
    W --> MA["macOS arm64<br/>.dmg / .zip"]
    W --> MX["macOS x64<br/>.dmg / .zip<br/>(daemon cross-compiled)"]
    W --> L["Linux x64<br/>.deb / .AppImage<br/>(Ubuntu 22.04 glibc)"]
    W --> WI["Windows x64<br/>NSIS .exe"]
    MA & MX -->|"Developer ID sign + notarise<br/>when the secrets are set"| R[GitHub Release]
    L & WI --> R
```

- **The tag is the version.** `v0.2.0` becomes the app's version and appears in
  every file name (`OpenKB-KVM-0.2.0-mac-arm64.dmg`).
- **macOS:** signed with the owner's **Developer ID Application** certificate and
  notarised, from repository secrets, so the app opens on any Mac and its
  designated requirement is team-based
  (`anchor apple generic … certificate leaf[subject.OU] = <team>`). That is the
  same on every Mac and every release, so Accessibility and Input Monitoring are
  granted once per Mac and survive updates. Without the secrets the build is ad
  hoc and the workflow warns.
- **Linux:** the `.deb` is the installer. Its post-install adds
  `70-openkb-kvm-uinput.rules`, which tags `/dev/uinput` `uaccess` — the person
  logged in at the machine can inject input at once, with no group and no logout.
- **Nothing is published automatically.** A release happens only when someone
  pushes a tag; a manual run of the workflow builds the same installers as
  workflow artifacts, for checking packaging without releasing.

## Alternatives considered

- **Keep building from source on every machine.** Rejected as the only path: it
  is the requirement being removed. It stays for development (`install-app.sh`).
- **One universal macOS app.** Rejected: twice the download for every Mac, and
  electron-builder's universal merge needs every binary listed in both slices.
  Two per-architecture builds are simpler, and the Intel Mac in the desk takes
  the x64 one.
- **Grant physical keyboards and mice to the seat user too (X11 capture).**
  Rejected for the installer: it would let any program of that user read every
  keystroke. Wayland captures through the portal and needs nothing; X11 capture
  stays an explicit opt-in (`packaging/99-openkb-kvm.rules`, `setup.sh`).
- **Publishing from CodeCommit or S3.** Rejected: no release page, no per-asset
  downloads with `gh`, and a bucket to secure.

## Consequences

- **Positive:** a new machine needs only the installer. Mac grants survive every
  release on every Mac; on Linux the `.deb` finishes the permission setup itself.
- **Accepted cost — secrets in GitHub.** The Developer ID `.p12` and the notary
  credentials sit in the repository's Actions secrets. They are set by the owner
  in the GitHub settings page, never committed, and only the tag and manual
  workflows can read them.
- **Accepted cost — macOS Actions minutes.** In a private repository they count
  ten times against the free allowance; CI runs a macOS build on every push.
- **Accepted cost — first Developer ID install.** Moving a Mac from a locally
  signed build (ADR 0013) to the release build is a new identity to macOS; the two
  grants are given once more.
- **Not yet verified:** the Windows installer has never run on a Windows machine
  (the desk has none).
