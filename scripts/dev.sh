#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$PROJECT_ROOT"

# Check if deps are installed.
if [ ! -d "ui/node_modules" ]; then
    echo "Node modules not found. Running setup first..."
    bash "$SCRIPT_DIR/setup.sh"
fi

# Build daemon if needed.
if [ ! -f "target/debug/openkb-kvm-daemon" ]; then
    echo "==> Building daemon..."
    cargo build --manifest-path daemon/Cargo.toml
fi

# Clean up stale socket (match daemon's socket path logic).
if [ -n "$XDG_RUNTIME_DIR" ]; then
    SOCK="$XDG_RUNTIME_DIR/openkb-kvm.sock"
elif [ -d "/run/user/$(id -u)" ]; then
    SOCK="/run/user/$(id -u)/openkb-kvm.sock"
else
    SOCK="${TMPDIR:-/tmp}/openkb-kvm.sock"
fi
rm -f "$SOCK"

echo "==> Starting daemon..."
RUST_LOG=openkb_kvm_daemon=info cargo run --manifest-path daemon/Cargo.toml &
DAEMON_PID=$!

# Wait for socket to appear.
for i in $(seq 1 10); do
    [ -S "$SOCK" ] && break
    sleep 0.5
done

if [ ! -S "$SOCK" ]; then
    echo "ERROR: Daemon socket not found after 5s. Check daemon logs."
    kill $DAEMON_PID 2>/dev/null
    exit 1
fi

echo "==> Daemon ready (PID $DAEMON_PID)"
echo "==> Starting Electron UI..."
cd "$PROJECT_ROOT/ui"
npx vite &
UI_PID=$!

echo ""
echo "==> OpenKB-KVM running"
echo "    Daemon PID: $DAEMON_PID"
echo "    UI PID:     $UI_PID"
echo "    Press Ctrl+C to stop"
echo ""

cleanup() {
    echo ""
    echo "==> Shutting down..."
    kill $UI_PID 2>/dev/null
    kill $DAEMON_PID 2>/dev/null
    rm -f "$SOCK"
    wait 2>/dev/null
    echo "==> Done."
}
trap cleanup EXIT INT TERM

wait
