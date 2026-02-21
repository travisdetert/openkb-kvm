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

echo "==> Starting Vite + Electron (daemon managed by Electron)..."
cd "$PROJECT_ROOT/ui"
exec npx vite
