#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$PROJECT_ROOT"

# ── Kill stale processes from previous runs ──────────────────────────
echo "==> Cleaning up stale processes..."

# Kill any running daemon instances.
pkill -f 'openkb-kvm-daemon' 2>/dev/null && echo "    Killed stale daemon" || true

# Kill this project's Electron UI. The pattern names `openkb-kvm` explicitly:
# sibling projects (openkb-desktop, …) run Electron from paths that also contain
# "openkb", and a looser pattern kills them too.
pkill -f 'electron.*openkb-kvm' 2>/dev/null && echo "    Killed stale electron" || true

# Brief pause to let processes exit.
sleep 0.5

# Force-kill anything that didn't exit gracefully.
pkill -9 -f 'openkb-kvm-daemon' 2>/dev/null || true
pkill -9 -f 'electron.*openkb-kvm' 2>/dev/null || true

# Clean up stale socket (match daemon's socket path logic).
if [ -n "$XDG_RUNTIME_DIR" ]; then
    SOCK="$XDG_RUNTIME_DIR/openkb-kvm.sock"
elif [ -d "/run/user/$(id -u)" ]; then
    SOCK="/run/user/$(id -u)/openkb-kvm.sock"
else
    SOCK="${TMPDIR:-/tmp}/openkb-kvm.sock"
fi
rm -f "$SOCK"

# Clean up stale PID file.
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/openkb-kvm/daemon.pid"

# ── Dependencies ─────────────────────────────────────────────────────
if [ ! -d "ui/node_modules" ]; then
    echo "Node modules not found. Running setup first..."
    bash "$SCRIPT_DIR/setup.sh"
fi

# ── Build daemon ─────────────────────────────────────────────────────
echo "==> Building daemon..."
cargo build --manifest-path daemon/Cargo.toml

echo "==> Starting Vite + Electron (daemon managed by Electron)..."
cd "$PROJECT_ROOT/ui"
exec npx vite
