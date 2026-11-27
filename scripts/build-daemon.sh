#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

echo "==> Building daemon (release)..."
cargo build --manifest-path "$PROJECT_ROOT/daemon/Cargo.toml" --release --locked

echo "==> Binary: $PROJECT_ROOT/target/release/openkb-kvm-daemon"
