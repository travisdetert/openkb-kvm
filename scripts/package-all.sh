#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

echo "==> Building daemon (release)..."
bash "$SCRIPT_DIR/build-daemon.sh"

echo "==> Staging daemon binary for Electron packaging..."
DAEMON_BIN="$PROJECT_ROOT/target/release/openkb-kvm-daemon"
EXTRA_DIR="$PROJECT_ROOT/ui/build/bin"
mkdir -p "$EXTRA_DIR"
cp "$DAEMON_BIN" "$EXTRA_DIR/"
chmod +x "$EXTRA_DIR/openkb-kvm-daemon"

echo "==> Building and packaging UI..."
cd "$PROJECT_ROOT/ui"
npm run build

echo "==> Done. Packaged application is in ui/dist/"
