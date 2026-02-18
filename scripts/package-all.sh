#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

echo "==> Building daemon (release)..."
bash "$SCRIPT_DIR/build-daemon.sh"

echo "==> Building and packaging UI..."
cd "$PROJECT_ROOT/ui"
npm run build

echo "==> Done. Packaged application is in ui/dist/"
