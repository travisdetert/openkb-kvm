# Scripts

All scripts are in the `scripts/` directory.

## dev.sh

Development startup script. Kills stale processes, cleans up, builds, and starts the app.

```bash
bash scripts/dev.sh
```

### What It Does

1. Kills any running `openkb-kvm-daemon` and Electron processes
2. Cleans up stale socket files (`/tmp/openkb-kvm.sock`) and PID files
3. Checks if `node_modules/` exists — runs `setup.sh` if not
4. Builds the daemon with `cargo build --manifest-path daemon/Cargo.toml`
5. Starts the Electron app with Vite dev server via `npx vite` in `ui/`
6. Press Ctrl+C to stop both daemon and UI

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
| `clean` | Kill processes, clean sockets/PIDs, free port 29800 |
| `status` | Show running processes, socket status, port usage |
| `force` | Force-kill all related processes with `SIGKILL` |

### Cleanup Functions

- `kill_processes()` — sends SIGTERM, waits, then SIGKILL to matching processes
- `cleanup_sockets()` — removes socket files from `/tmp` and `/var/folders`
- `cleanup_pid_files()` — removes `daemon.pid` from config directory
- `check_ports()` — checks if port 29800 is in use (via `lsof`), kills offending process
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
5. Output in `ui/dist/`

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

## simulate-peer.js

Node.js tool for testing peer handling without a second machine. See [Testing](testing.md#peer-simulation-tool) for details.

```bash
node scripts/simulate-peer.js --count 3
node scripts/simulate-peer.js --interactive
```
