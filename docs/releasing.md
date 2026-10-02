# Releasing and installing

Standalone installers are built by `.github/workflows/release.yml` on the
private GitHub mirror and attached to a GitHub Release
([ADR 0014](adr/0014-standalone-installers-from-github-releases.md)). Installing
one needs no repo, Rust or Node.

```mermaid
sequenceDiagram
    participant Dev as You (studio)
    participant CC as CodeCommit (origin)
    participant GH as GitHub (github)
    participant WF as release.yml
    Dev->>CC: git push origin main
    Dev->>GH: git push github main
    Dev->>GH: git push github v0.2.0
    GH->>WF: tag v0.2.0
    WF->>WF: build 4 targets, sign + notarise Macs
    WF->>GH: Release v0.2.0 with installers
    Dev->>GH: gh release download v0.2.0
```

## Cutting a release

```bash
git push origin main && git push github main
git tag v0.2.0 && git push github v0.2.0     # the tag is the version
gh run watch --repo travisdetert/openkb-kvm   # ~15 min
```

To check packaging without releasing, run the workflow by hand
(`gh workflow run release.yml --repo travisdetert/openkb-kvm`); the installers
appear as workflow artifacts instead.

## One-time: macOS signing secrets

The Mac builds are signed and notarised only when these repository secrets exist
(GitHub → the repo → Settings → Secrets and variables → Actions). They never go
in the repo.

**Run `scripts/setup-release-signing.sh`.** It sets all five. You do only the two
steps Apple keeps behind your signed-in session, and it tells you when:

1. Xcode → Settings → Accounts → your team → Manage Certificates → **+** →
   **Developer ID Application**. The script waits for the certificate, exports
   it with a random password that is never shown, uploads it, and deletes the
   file. macOS asks once to allow the keychain export.
2. account.apple.com → Sign-In and Security → App-Specific Passwords → **+**.
   Paste it at the script's hidden prompt.

The team ID comes from Xcode, and the Apple Account email from Xcode or a
prompt. A paid membership is required: an *Apple Development* certificate (free
accounts have one) cannot sign for distribution.

What the script sets, for reference:

| Secret | What |
|---|---|
| `MAC_CSC_LINK` | base64 of a **Developer ID Application** certificate exported with its key as `.p12` |
| `MAC_CSC_KEY_PASSWORD` | the password chosen when exporting the `.p12` |
| `APPLE_ID` | the Apple Account email of the developer team |
| `APPLE_APP_SPECIFIC_PASSWORD` | from account.apple.com → Sign-In and Security → App-Specific Passwords |
| `APPLE_TEAM_ID` | the 10-character team ID (developer.apple.com → Membership) |


The workflow's "Verify macOS bundle" step prints the designated requirement and
runs `spctl --assess`; a signed build shows `source=Notarized Developer ID`.

## Installing

| OS | File | Install |
|---|---|---|
| macOS (Apple Silicon) | `OpenKB-KVM-<v>-mac-arm64.dmg` | Open, drag to Applications |
| macOS (Intel) | `OpenKB-KVM-<v>-mac-x64.dmg` | Open, drag to Applications |
| Linux (Debian/Ubuntu) | `OpenKB-KVM-<v>-linux-amd64.deb` | `sudo apt install ./OpenKB-KVM-<v>-linux-amd64.deb` |
| Linux (other) | `OpenKB-KVM-<v>-linux-x86_64.AppImage` | needs FUSE 2; see below |
| Windows | `OpenKB-KVM-<v>-win-x64.exe` | Run it (not yet tested on real hardware) |

Download from the command line: `gh release download v0.2.0 --repo
travisdetert/openkb-kvm --pattern '*mac-arm64.dmg'`.

After installing:

- **macOS** — on first launch the app asks for **Accessibility** and **Input
  Monitoring** and opens the right settings pane; it starts working the moment
  both are on. With a Developer ID build this is once per Mac, ever. Turn on
  **Start at Login** from the tray menu.
- **Linux** — the `.deb` sets up `/dev/uinput` access for whoever is logged in
  at the machine. On Wayland, click **Allow** on the input-capture dialog each
  time the app starts (ADR 0007). On X11, capture also needs the physical input
  devices: install `packaging/99-openkb-kvm.rules` and join the `input` group
  (`scripts/setup.sh`) — deliberately not done by the installer, since it lets
  any of your programs read the keyboard. The AppImage does none of this.
- **Every machine** — pair the machines from the app (TOFU, see
  [security](security.md)) and drag the screens into place.
