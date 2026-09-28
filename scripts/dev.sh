#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$PROJECT_ROOT"

# ── Stop stale processes from previous runs ──────────────────────────
# Only processes this project owns, selected by program path — never by
# command-line pattern (scripts/lib/ours.sh explains why).
echo "==> Cleaning up stale processes..."
# shellcheck source=lib/ours.sh
source "$SCRIPT_DIR/lib/ours.sh"
stop_ours 3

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
