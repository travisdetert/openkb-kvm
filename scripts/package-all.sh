#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

echo "==> Building daemon (release)..."
bash "$SCRIPT_DIR/build-daemon.sh"

echo "==> Staging daemon binary for Electron packaging..."
EXTRA_DIR="$PROJECT_ROOT/ui/build/bin"
mkdir -p "$EXTRA_DIR"
if [ -f "$PROJECT_ROOT/target/release/openkb-kvm-daemon.exe" ]; then
  cp "$PROJECT_ROOT/target/release/openkb-kvm-daemon.exe" "$EXTRA_DIR/"
else
  cp "$PROJECT_ROOT/target/release/openkb-kvm-daemon" "$EXTRA_DIR/"
  chmod +x "$EXTRA_DIR/openkb-kvm-daemon"
fi

echo "==> Building and packaging UI..."
cd "$PROJECT_ROOT/ui"
npm run build

echo "==> Done. Packaged application is in ui/release/"
