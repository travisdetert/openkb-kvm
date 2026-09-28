#!/bin/bash

# Comprehensive restart script for OpenKB-KVM
# Handles all cleanup and restart logic reliably

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "🔄 OpenKB-KVM Restart Script"
echo "=========================="

# Process selection lives in one place: scripts/lib/ours.sh. It selects by
# program path, never by command-line pattern — see that file for why.
# shellcheck source=lib/ours.sh
source "$SCRIPT_DIR/lib/ours.sh"

# Function to clean up socket files
cleanup_sockets() {
    echo "🧹 Cleaning up socket files..."
    
    # Common socket locations
    local socket_patterns=(
        "/tmp/openkb-kvm.sock"
        # macOS per-user temp dirs are two levels deep
        # (/var/folders/x4/3y1wlt.../T/), so a single "*" never matches and the
        # socket silently survives a "clean".
        "/var/folders/*/*/T/openkb-kvm.sock"
        "${TMPDIR:-/tmp}/openkb-kvm.sock"
        "/run/user/*/openkb-kvm.sock"
        "$HOME/.cache/openkb-kvm.sock"
    )
    
    for pattern in "${socket_patterns[@]}"; do
        local sockets=$(ls $pattern 2>/dev/null || true)
        if [[ -n "$sockets" ]]; then
            for socket in $sockets; do
                echo "🗑️  Removing socket: $socket"
                rm -f "$socket"
            done
        fi
    done
}

# Function to clean up PID files
cleanup_pid_files() {
    echo "🧹 Cleaning up PID files..."
    
    local pid_locations=(
        "$HOME/.config/openkb-kvm/daemon.pid"
        "$HOME/.cache/openkb-kvm/daemon.pid"
        "/tmp/openkb-kvm-daemon.pid"
    )
    
    for pid_file in "${pid_locations[@]}"; do
        if [[ -f "$pid_file" ]]; then
            echo "🗑️  Removing PID file: $pid_file"
            rm -f "$pid_file"
        fi
    done
}

# Report what holds the peer port. Never signal it: the port can be held by
# anything, and only our_pids() may be stopped.
check_ports() {
    local port=29800
    echo "🔍 Checking if port $port is free..."
    if command -v lsof >/dev/null 2>&1; then
        local usage
        usage=$(lsof -i ":$port" -t 2>/dev/null || true)
        if [[ -n "$usage" ]]; then
            echo "⚠️  Port $port is still in use (not touched):"
            # shellcheck disable=SC2086
            describe_pids $usage
        else
            echo "✅ Port $port is free"
        fi
    fi
}

# Main cleanup function
cleanup_all() {
    echo ""
    echo "🧹 Starting comprehensive cleanup..."
    
    stop_ours 5

    # Clean up resources
    cleanup_sockets
    cleanup_pid_files
    check_ports
    
    echo "✅ Cleanup complete"
}

# Function to build if needed
ensure_built() {
    echo ""
    echo "🔨 Ensuring daemon is built..."
    
    cd "$PROJECT_ROOT"
    
    if [[ ! -f "target/debug/openkb-kvm-daemon" ]]; then
        echo "📦 Building daemon..."
        cargo build
    else
        echo "✅ Daemon binary exists"
    fi
}

# Function to start the app
start_app() {
    echo ""
    echo "🚀 Starting OpenKB-KVM..."
    
    cd "$PROJECT_ROOT"
    
    # Start in background so we can monitor
    npm run dev &
    local npm_pid=$!
    
    echo "📝 Started with PID: $npm_pid"
    
    # Wait a moment for startup
    sleep 3
    
    # Check if it's still running
    if kill -0 "$npm_pid" 2>/dev/null; then
        echo "✅ App started successfully"
        echo "💡 Use Ctrl+C to stop, or run this script again to restart"
        
        # Wait for the process
        wait "$npm_pid"
    else
        echo "❌ App failed to start"
        return 1
    fi
}

# Main execution
main() {
    echo "🔄 Restarting OpenKB-KVM..."
    echo ""
    
    # Always clean up first
    cleanup_all
    
    # Wait a moment after cleanup
    echo "⏳ Waiting for system to settle..."
    sleep 2
    
    # Ensure we have a built binary
    ensure_built
    
    # Start the app
    start_app
}

# Handle Ctrl+C gracefully
trap 'echo ""; echo "🛑 Restart cancelled"; exit 130' INT

# Parse command line arguments
case "${1:-}" in
    "clean")
        echo "🧹 Running cleanup only..."
        cleanup_all
        echo "✅ Cleanup complete. Run without arguments to start."
        ;;
    "status")
        echo "🔍 Checking process status..."
        echo ""
        echo "OpenKB-KVM processes:"
        pids=$(our_pids)
        if [[ -n "$pids" ]]; then
            # shellcheck disable=SC2086
            describe_pids $pids
        else
            echo "No OpenKB-KVM processes found"
        fi
        echo ""
        echo "Socket files:"
        find /tmp /var/folders 2>/dev/null -name "*openkb*.sock" || echo "No socket files found"
        ;;
    "force")
        echo "💥 Force restart (skip graceful shutdown)..."
        stop_ours 0
        cleanup_sockets
        cleanup_pid_files
        sleep 1
        ensure_built
        start_app
        ;;
    "")
        main
        ;;
    *)
        echo "Usage: $0 [clean|status|force]"
        echo "  clean  - Clean up processes and files only"
        echo "  status - Show current process status"
        echo "  force  - Force restart without graceful shutdown"
        echo "  (none) - Normal restart with cleanup"
        exit 1
        ;;
esac