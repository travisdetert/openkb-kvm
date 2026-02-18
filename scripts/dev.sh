#!/usr/bin/env bash
set -e

# Development script: starts the Rust daemon and Electron UI concurrently.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

echo "==> Building daemon..."
cargo build --manifest-path "$PROJECT_ROOT/daemon/Cargo.toml"

echo "==> Starting daemon in background..."
RUST_LOG=openkb_kvm_daemon=debug cargo run --manifest-path "$PROJECT_ROOT/daemon/Cargo.toml" &
DAEMON_PID=$!
echo "    Daemon PID: $DAEMON_PID"

# Give the daemon a moment to start.
sleep 1

echo "==> Starting UI..."
cd "$PROJECT_ROOT/ui"
npm run dev &
UI_PID=$!
echo "    UI PID: $UI_PID"

# Clean up on exit.
cleanup() {
    echo ""
    echo "==> Shutting down..."
    kill $UI_PID 2>/dev/null || true
    kill $DAEMON_PID 2>/dev/null || true
    wait
    echo "==> Done."
}
trap cleanup EXIT INT TERM

# Wait for either process to exit.
wait
