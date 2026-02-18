#!/usr/bin/env bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$PROJECT_ROOT"

echo "=== OpenKB-KVM Setup ==="
echo ""

# Check for Rust.
if ! command -v cargo &> /dev/null; then
    echo "Rust not found. Installing via rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    source "$HOME/.cargo/env"
else
    echo "[ok] Rust $(rustc --version | cut -d' ' -f2)"
fi

# Check for Node.js.
if ! command -v node &> /dev/null; then
    echo ""
    echo "ERROR: Node.js is not installed."
    echo "Install it from https://nodejs.org/ or via your package manager:"
    echo "  macOS:  brew install node"
    echo "  Ubuntu: sudo apt install nodejs npm"
    exit 1
else
    echo "[ok] Node $(node --version)"
fi

# Install npm dependencies.
echo ""
echo "Installing npm dependencies..."
cd "$PROJECT_ROOT/ui"
npm install --no-audit --no-fund
cd "$PROJECT_ROOT"

# Build the daemon.
echo ""
echo "Building daemon..."
cargo build --manifest-path daemon/Cargo.toml

echo ""
echo "=== Setup complete ==="
echo ""
echo "To start:"
echo "  cd $PROJECT_ROOT"
echo "  bash scripts/dev.sh"
echo ""
echo "Or manually:"
echo "  Terminal 1: cargo run --manifest-path daemon/Cargo.toml"
echo "  Terminal 2: cd ui && npx vite"
