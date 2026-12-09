# Scripts

All scripts are in the `scripts/` directory.

## dev.sh

Development startup script. Stops this project's stale processes, cleans up, builds, and starts the app.

```bash
bash scripts/dev.sh
```

### What It Does

1. Stops any running OpenKB-KVM daemon and this project's Electron/Vite processes (see [Which processes are ours](#which-processes-are-ours))
2. Cleans up stale socket files (`/tmp/openkb-kvm.sock`) and PID files
3. Checks if `node_modules/` exists — runs `setup.sh` if not
4. Clears `target/debug` if it is over 10 GB, because Cargo never deletes superseded build output. Set `OPENKB_KVM_DEBUG_LIMIT_GB` (whole number) to change the limit
5. Builds the daemon with `cargo build --manifest-path daemon/Cargo.toml`
6. Starts the Electron app with Vite dev server via `npx vite` in `ui/`
7. Press Ctrl+C to stop both daemon and UI

The limit covers `target/debug` only. Release builds and the `cross-check.sh` targets live elsewhere in `target/`; `cargo clean` clears everything.

Dev builds carry line tables, not full debug info, to keep `target/` small. To inspect variables in a debugger, build with `CARGO_PROFILE_DEV_DEBUG=full`.

## setup.sh

One-time setup for a fresh clone.

```bash
bash scripts/setup.sh
```

### What It Does

1. Checks for Rust toolchain — installs via `rustup` if missing
2. Checks for Node.js — fails with instructions if missing
3. **Linux only**: configures `uinput` kernel module and adds user to `input` group (required for evdev capture/injection)
4. Installs npm dependencies in `ui/`
5. Builds the daemon with `cargo build --manifest-path daemon/Cargo.toml`
6. Prints next steps

## restart.sh

Process management and cleanup utility with subcommands.

```bash
bash scripts/restart.sh [subcommand]
```

### Subcommands

| Subcommand | Description |
|------------|-------------|
| *(none)* | Full restart: clean everything, rebuild daemon, start app |
| `clean` | Stop our processes, clean sockets/PIDs, report what holds port 29800 |
| `status` | Show running processes, socket status, port usage |
| `force` | Stop our processes without the grace period (SIGKILL), then start |

### Cleanup Functions

- `stop_ours()` (from `scripts/lib/ours.sh`) — SIGTERM to our processes, waits, then SIGKILL to whichever of *ours* remain
- `cleanup_sockets()` — removes socket files from `/tmp` and `/var/folders`
- `cleanup_pid_files()` — removes `daemon.pid` from config directory
- `check_ports()` — reports what holds port 29800 (via `lsof`). It never signals it: the holder may be anything.
- `wait_for_processes_to_exit()` — polls with timeout for process termination

## build-daemon.sh

Release build for the daemon binary.

```bash
bash scripts/build-daemon.sh
```

Runs `cargo build --release --manifest-path daemon/Cargo.toml` and prints the output binary path.

## package-all.sh

Full packaging for distribution.

```bash
bash scripts/package-all.sh
```

### What It Does

1. Runs `build-daemon.sh` for a release build
2. Copies the daemon binary to `ui/build/bin/openkb-kvm-daemon`
3. Makes the binary executable
4. Runs `npm run build` in `ui/` to package the Electron app
5. Output in `ui/release/` (installers named `OpenKB-KVM-<version>-<os>-<arch>.<ext>`; release builds: [releasing.md](releasing.md))

## cross-check.sh

Compile-checks the daemon for Linux and Windows from a macOS dev box, so the
per-OS platform adapters can't silently break between real cross-machine tests.

```bash
bash scripts/cross-check.sh
```

### What It Does

1. Writes a `zig cc` shim to `$TMPDIR` that strips the `--target=` flag cc-rs
   injects (zig rejects the Rust triple and wants `-target x86_64-linux-gnu`)
2. `cargo check --target x86_64-unknown-linux-gnu --all-targets` using zig as
   the C compiler, archiver, and linker
3. `cargo check --target x86_64-pc-windows-gnu --all-targets` using mingw-w64

### Requirements

```bash
brew install mingw-w64 zig
rustup target add x86_64-pc-windows-gnu x86_64-unknown-linux-gnu
```

This checks **compilation only**. Input capture and injection are per-OS system
APIs that still have to be exercised on real hardware — see the
[manual test plan](manual-test-plan.md).

## install-app.sh

Builds the app from this checkout and installs it as the machine's OpenKB-KVM
(ADR 0012). Updating a machine is `git pull` followed by this script.

```bash
bash scripts/install-app.sh
```

1. Builds the release daemon and stages it into the app bundle.
2. Packages the app with electron-builder (unpacked, into `ui/release/`).
3. Stops the dev build (`stop_ours`) and any installed copy (macOS: a Quit;
   Linux: the app found by its install path), and waits until **every** process
   of the installed copy has exited — not just its daemon. The app holds the
   single-instance lock; launched while the old one was still quitting, the new
   copy deferred to it and exited, leaving nothing running.
4. Installs — macOS: `/Applications/OpenKB-KVM.app`, re-signed ad hoc; Linux:
   `~/.local/share/openkb-kvm/app` plus a desktop entry, and an existing
   Start-at-Login entry is pointed at the new path.
5. Launches it. Run over SSH on Linux, it borrows the desktop session's
   environment so the app reaches the display and the portal.
6. **Checks input permission (macOS).** The app itself asks macOS for
   Accessibility and Input Monitoring on launch (so the system prompt appears
   and the app is already listed) and keeps retrying until they are on — no
   restart. The script waits, opens the right System Settings pane if the
   permission is missing, and finishes with ✓ once input works. On an update
   where the permission is already held it just confirms and moves on. "Input
   works" means the running daemon started after the old copy was stopped and
   its latest run in the log created the event tap — not a timestamp compared
   with the launch, which missed a daemon started a moment early and reported
   a working Mac as ungranted. On the first install it also creates the Mac's
   signing identity (`setup-signing.sh`) so the grant is never needed again.

**On a Mac older than the app's window allows** (macOS 13, Electron's minimum),
the script installs the KVM without its window instead of refusing the machine
(ADR 0058). It hands over to `install-headless.sh`, which builds the daemon,
signs it with the Mac's local identity, and installs it as a launchd agent
(`~/Library/LaunchAgents/com.openkb.kvm.daemon.plist`) that starts at login and
restarts on a crash. The daemon writes `$TMPDIR/openkb-kvm.log` itself, rotated
at 5 MB (`--log-file`). Grant **openkb-kvm-daemon** Accessibility and Input
Monitoring once, at that Mac's screen, then arrange its screen from any other
machine's app. To pair a new machine with it (there's no window to show the dialog), run
`"$HOME/Library/Application Support/OpenKB-KVM/openkb-kvm-daemon" pair` on the
headless Mac, from its Terminal or `ssh -t`. For each machine asking to pair, type
the six-digit code that machine shows on its own screen. Only the matching code pairs
it; the terminal never shows the code itself. Updating over SSH needs a terminal (`ssh -t`): the login keychain is
locked to codesign in an SSH session, so the script unlocks it with the Mac's
password, and without a terminal it stops before touching the running daemon
rather than re-sign ad hoc and lose the grants. To stop it: `launchctl bootout gui/$(id -u)/com.openkb.kvm.daemon`.
When the Mac is later upgraded, the next run installs the app and removes the agent.

Turn on starting at login from the tray menu, or from the command line:
`open -n -a OpenKB-KVM --args --login-item=on` (macOS — `-n` so the flag
reaches the running copy) or `~/.local/share/openkb-kvm/app/<exe> --login-item=on` (Linux).

On macOS the app is signed with this Mac's local identity when it has one, so
Accessibility and Input Monitoring survive updates; without one it is signed ad
hoc and **both grants are lost on every install**. Create the identity once per
Mac with `scripts/setup-signing.sh` (ADR 0013).


**Signing (ADR 0035):** with a *Developer ID Application* identity in the
keychain, electron-builder signs the app with it while packaging, exactly as releases are (every nested library inside-out; the installer then refuses a bundle with any file from another team), so local installs
and releases share one set of macOS permissions. Otherwise it uses "OpenKB-KVM
Local Signing" (ADR 0013), and then ad hoc.
## setup-signing.sh

One-time, per Mac: creates a self-signed code-signing certificate, "OpenKB-KVM
Local Signing", in the login keychain, so `install-app.sh` can give the app an
identity that stays the same across builds (ADR 0013). It is not added to any
trust store and never leaves the machine. Safe to re-run.

## setup-release-signing.sh

One-time setup for signed, notarised **release** builds: puts the five secrets
the release workflow needs into the GitHub repo. It does everything except the
two steps Apple keeps behind your signed-in session — creating the Developer ID
certificate in Xcode, and an app-specific password — and waits for you at each.
Not to be confused with `setup-signing.sh`, which makes a local identity for
`install-app.sh`. See [Releasing](releasing.md#one-time-macos-signing-secrets).

## build-icon.mjs

Installs the app icon — `mark-connected` from the brand library at
`vendor/brand` (ADR 0009). It only copies; the library draws every size.

```bash
git submodule update --init vendor/brand     # once per checkout
git submodule update --remote vendor/brand   # to take a newer brand
node scripts/build-icon.mjs
```

Writes `ui/build/icon.svg`, `ui/build/icon-small.svg` (the reduced form the
library uses below its computed detail floor), `ui/build/icons/{16…1024}.png`,
`icon.png`, `icon.ico` and `icon.icns`. The outputs are committed; running or
packaging the app needs neither the submodule nor any tools.

## simulate-peer.js

Node.js tool for testing peer handling without a second machine. See [Testing](testing.md#peer-simulation-tool) for details.

It needs a **debug daemon started by hand**: release builds do not have the
`SimulatePeer` request, and the app's daemon takes its IPC token privately from
the app (ADR 0025). A hand-started daemon writes its token to
`<config dir>/ipc-token`, which the script presents. Point it at another daemon
with `OPENKB_SOCKET` / `OPENKB_CONFIG_DIR`.

```bash
cargo run --manifest-path daemon/Cargo.toml -- --socket "$TMPDIR/okb-dev.sock" --config-dir /tmp/okb-dev --no-discovery --port 29896 &
OPENKB_SOCKET="$TMPDIR/okb-dev.sock" OPENKB_CONFIG_DIR=/tmp/okb-dev node scripts/simulate-peer.js --count 3
```

## Which processes are ours

`scripts/lib/ours.sh` is the only place the scripts decide what to stop, and it
selects by **program path**, never by a command-line pattern. A process is ours
only if:

- its executable is named exactly `openkb-kvm-daemon`, or
- its executable — or the script `node` is running — lives under this project's
  `node_modules/`, at the repository root or in `ui/` (Electron, electron-vite,
  Vite). They resolve from the **root** one; matching only `ui/` left every old UI
  running across restarts.

The calling shell and its ancestors are always excluded. `restart.sh status`
prints exactly this selection, so you can see what a `clean` would stop.

🔴 **Why:** the scripts used to use `pgrep -f` patterns (`openkb`,
`electron.*openkb`, `node.*dev`). A pattern matches the whole command line, and
unrelated processes on these machines contain "openkb" in theirs: sibling
Electron apps under `~/Sites/openkb-*`, and **mysqld**, whose
`--log-error=<host>.openkb.cloud.err` names the machine. A "clean restart" of the
KVM SIGKILLed mysqld (it recovered cleanly, but it must never happen). Don't add
a pattern-based kill back.

## screenshots

`npm run screenshots` regenerates `docs/screenshots/` from the real app. It
builds the dev daemon and the UI, then runs the shared driver
(`../openkb-claude-harness/scripts/screenshots/capture.mjs`, Playwright's
Electron launcher via the `playwright-core` dev dependency) against the shots
in `screenshots.config.mjs`.

The app runs **isolated** (`OPENKB_KVM_ISOLATED=<dir>`): its own daemon on a
private socket, config directory, app-data folder and port 29899, with
discovery off, and it kills no other daemon. So it never disturbs the KVM
running on the machine — a normal dev launch stops every running daemon and
shares the installed app's app-data folder (and its single-instance lock). The
capture is the honest first-run state: this machine's screens, no peers.

A populated arrangement is not captured: it needs other machines, and a staged
one would be a fake.

`npm run screenshots:pairing` (`screenshots.pairing.config.mjs`) captures the
pairing dialog and a paired device's panel from a **real** pairing. While it
runs, a second dev daemon starts with its own temporary config, TLS identity,
socket and port 29898, and dials the isolated app. The dialog shows the
genuine code computed from the two real certificates. Both temporary config
directories are wiped first, so each run starts unpaired, and the second
daemon is stopped when the capture exits.

