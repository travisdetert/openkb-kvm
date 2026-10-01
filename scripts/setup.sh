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
elif ! node -e 'const [a,b]=process.versions.node.split(".").map(Number); process.exit(a>22||(a===22&&b>=12)?0:1)'; then
    # Electron 44 (the UI runtime) needs Node 22.12 or newer to install.
    echo ""
    echo "ERROR: Node $(node --version) is too old — OpenKB-KVM needs Node 22.12 or newer."
    echo "  macOS:  brew install node"
    echo "  Ubuntu: install Node 22 LTS from https://nodejs.org/ or NodeSource"
    exit 1
else
    echo "[ok] Node $(node --version)"
fi

# Linux-specific: set up uinput and input device permissions.
if [[ "$(uname)" == "Linux" ]]; then
    echo ""
    echo "Configuring Linux input permissions..."

    UDEV_RULE="/etc/udev/rules.d/99-openkb-kvm.rules"
    NEED_UDEV=false
    NEED_GROUP=false

    # Check if user is in 'input' group.
    if ! groups "$USER" 2>/dev/null | grep -qw input; then
        NEED_GROUP=true
    else
        echo "[ok] User '$USER' is in 'input' group"
    fi

    # Check if udev rule exists.
    if [[ ! -f "$UDEV_RULE" ]]; then
        NEED_UDEV=true
    else
        echo "[ok] udev rule exists at $UDEV_RULE"
    fi

    if $NEED_UDEV || $NEED_GROUP; then
        echo ""
        echo "Root permissions needed to configure input device access."
        echo "This will:"
        $NEED_GROUP && echo "  - Add user '$USER' to the 'input' group"
        $NEED_UDEV && echo "  - Create udev rule for /dev/uinput access"
        echo ""

        if $NEED_GROUP; then
            sudo usermod -aG input "$USER"
            echo "[ok] Added '$USER' to 'input' group"
        fi

        if $NEED_UDEV; then
            sudo tee "$UDEV_RULE" > /dev/null <<'UDEV'
# OpenKB-KVM: allow 'input' group access to uinput for virtual device creation
KERNEL=="uinput", MODE="0660", GROUP="input"
UDEV
            sudo udevadm control --reload-rules
            sudo udevadm trigger /dev/uinput 2>/dev/null || true
            echo "[ok] udev rule created at $UDEV_RULE"
        fi

        # Check if group change requires re-login.
        if $NEED_GROUP; then
            echo ""
            echo "NOTE: You must log out and back in (or reboot) for the 'input' group"
            echo "      membership to take effect. After that, the daemon can capture"
            echo "      and inject input without root."
        fi
    fi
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
