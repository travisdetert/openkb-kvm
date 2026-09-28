#!/bin/bash

# Comprehensive restart script for OpenKB-KVM
# Handles all cleanup and restart logic reliably

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "🔄 OpenKB-KVM Restart Script"
echo "=========================="

# Build the list of our own ancestor PIDs so a broad pattern can never match the
# shell that invoked this script. This is not hypothetical: the project lives in
# a path containing "openkb", so `pgrep -f openkb` matches the calling shell's
# own command line, and this script used to SIGKILL its own caller.
ancestor_pids() {
    local pid=$$
    while [[ -n "$pid" && "$pid" != "0" && "$pid" != "1" ]]; do
        echo "$pid"
        pid=$(ps -o ppid= -p "$pid" 2>/dev/null | tr -d ' ')
    done
}

# PIDs matching a pattern, excluding ourselves and every ancestor.
matching_pids() {
    local pattern="$1"
    local excluded
    excluded=$(ancestor_pids | paste -sd'|' -)
    pgrep -f "$pattern" 2>/dev/null | grep -Ev "^(${excluded})$" || true
}

# Function to kill processes by name/pattern
kill_processes() {
    local pattern="$1"
    local signal="${2:-TERM}"

    echo "🔍 Looking for processes matching: $pattern"

    # Find PIDs matching the pattern
    local pids=$(matching_pids "$pattern")
    
    if [[ -n "$pids" ]]; then
        echo "📝 Found PIDs: $pids"
        for pid in $pids; do
            echo "💀 Killing PID $pid with SIG$signal"
            kill "-$signal" "$pid" 2>/dev/null || true
        done
        
        # Wait a bit for graceful shutdown
        sleep 1
        
        # Check if any are still running
        local remaining=$(matching_pids "$pattern")
        if [[ -n "$remaining" ]]; then
            echo "⚠️  Some processes still running, force killing..."
            for pid in $remaining; do
                echo "💥 Force killing PID $pid"
                kill -KILL "$pid" 2>/dev/null || true
            done
        fi
    else
        echo "✅ No processes found matching: $pattern"
    fi
}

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

# Function to wait for processes to fully exit
wait_for_processes_to_exit() {
    local pattern="$1"
    local max_wait="${2:-10}"
    local count=0
    
    echo "⏳ Waiting for processes to exit (max ${max_wait}s)..."
    
    while [[ $count -lt $max_wait ]]; do
        local remaining=$(matching_pids "$pattern")
        if [[ -z "$remaining" ]]; then
            echo "✅ All processes have exited"
            return 0
        fi
        echo "⏳ Still waiting... ($((count + 1))s)"
        sleep 1
        ((count++))
    done
    
    echo "⚠️  Timeout waiting for processes to exit"
    return 1
}

# Function to check if ports are free
check_ports() {
    local port=29800
    
    echo "🔍 Checking if port $port is free..."
    
    if command -v lsof >/dev/null 2>&1; then
        local usage=$(lsof -i ":$port" -t 2>/dev/null || true)
        if [[ -n "$usage" ]]; then
            echo "⚠️  Port $port is in use by PIDs: $usage"
            for pid in $usage; do
                echo "💀 Killing process using port $port: PID $pid"
                kill -TERM "$pid" 2>/dev/null || true
            done
            sleep 2
        else
            echo "✅ Port $port is free"
        fi
    fi
}

# Main cleanup function
cleanup_all() {
    echo ""
    echo "🧹 Starting comprehensive cleanup..."
    
    # Kill all related processes. Every pattern names `openkb-kvm`: sibling
    # projects (openkb-desktop, …) run Electron and dev servers from paths that
    # also contain "openkb", and a looser pattern kills them too.
    kill_processes "electron.*openkb-kvm"
    kill_processes "openkb-kvm-daemon"
    kill_processes "vite.*openkb-kvm"

    # Wait for graceful shutdown
    wait_for_processes_to_exit "openkb-kvm" 5 || true

    # Force kill any remaining
    echo "💥 Force killing any remaining processes..."
    kill_processes "openkb-kvm-daemon" "KILL"
    kill_processes "electron.*openkb-kvm" "KILL"
    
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
        pgrep -f "openkb-kvm" -l || echo "No OpenKB-KVM processes found"
        echo ""
        echo "Socket files:"
        find /tmp /var/folders 2>/dev/null -name "*openkb*.sock" || echo "No socket files found"
        ;;
    "force")
        echo "💥 Force restart (skip graceful shutdown)..."
        kill_processes "openkb-kvm-daemon" "KILL"
        kill_processes "electron.*openkb-kvm" "KILL"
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