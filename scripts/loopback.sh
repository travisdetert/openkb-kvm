#!/usr/bin/env bash
#
# Run several isolated daemon instances on this one machine.
#
# Each instance gets its own config directory, so it has its own TLS identity,
# trust store and PID file — without that they share a certificate and the
# second one's kill_previous_instance() shuts down the first.
#
# This exercises discovery, TOFU pairing and the UI path. It does *not* tell you
# much about KVM behaviour: every instance captures input on the same desktop
# and reports the same screen geometry. For what actually goes on the wire,
# prefer the in-process tests (`cargo test --test cross_platform_input`).
# See docs/testing.md.
#
#   scripts/loopback.sh start [n]   # default 2
#   scripts/loopback.sh status
#   scripts/loopback.sh stop
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUNTIME="${TMPDIR:-/tmp}/openkb-kvm-loopback"
DAEMON="$REPO/target/debug/openkb-kvm-daemon"
BASE_PORT=29810

usage() { sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

instance_dir() { echo "$RUNTIME/instance-$1"; }

start() {
    local count="${1:-2}"

    if [[ ! -x "$DAEMON" ]]; then
        echo "Building the daemon first..."
        cargo build --manifest-path "$REPO/daemon/Cargo.toml"
    fi

    mkdir -p "$RUNTIME"
    for i in $(seq 1 "$count"); do
        local dir port
        dir="$(instance_dir "$i")"
        port=$((BASE_PORT + i))
        mkdir -p "$dir"

        if [[ -f "$dir/daemon.pid" ]] && kill -0 "$(cat "$dir/daemon.pid")" 2>/dev/null; then
            echo "instance $i already running (pid $(cat "$dir/daemon.pid"))"
            continue
        fi

        # Each instance is fully self-contained: config dir, port, IPC socket.
        RUST_LOG="${RUST_LOG:-openkb_kvm_daemon=debug,info}" \
        OPENKB_FAKE_OS="${OPENKB_FAKE_OS:-}" \
            "$DAEMON" \
            --config-dir "$dir" \
            --port "$port" \
            --socket "$dir/ipc.sock" \
            > "$dir/daemon.log" 2>&1 &

        echo "instance $i: port $port, dir $dir, log $dir/daemon.log"
    done

    sleep 2
    status
}

status() {
    local found=0
    shopt -s nullglob
    for dir in "$RUNTIME"/instance-*; do
        local pidfile="$dir/daemon.pid"
        [[ -f "$pidfile" ]] || continue
        local pid
        pid="$(cat "$pidfile")"
        if kill -0 "$pid" 2>/dev/null; then
            local fp
            fp=$(grep -o "fingerprint: [A-F0-9:]*" "$dir/daemon.log" 2>/dev/null | head -1 || true)
            echo "running  $(basename "$dir")  pid=$pid  ${fp:-no fingerprint yet}"
            found=$((found + 1))
        else
            echo "stale    $(basename "$dir")  (pid $pid gone)"
            rm -f "$pidfile"
        fi
    done
    [[ $found -eq 0 ]] && echo "no instances running"
    return 0
}

stop() {
    local stopped=0
    shopt -s nullglob
    for dir in "$RUNTIME"/instance-*; do
        local pidfile="$dir/daemon.pid"
        [[ -f "$pidfile" ]] || continue
        local pid
        pid="$(cat "$pidfile")"

        # Stop by recorded PID, never by name pattern: this project's own path
        # contains "openkb", so a pattern match would also hit the calling shell.
        if kill -0 "$pid" 2>/dev/null; then
            echo "stopping $(basename "$dir") (pid $pid)"
            kill -TERM "$pid" 2>/dev/null || true
            for _ in $(seq 1 20); do
                kill -0 "$pid" 2>/dev/null || break
                sleep 0.25
            done
            if kill -0 "$pid" 2>/dev/null; then
                echo "  did not exit on SIGTERM; forcing"
                kill -KILL "$pid" 2>/dev/null || true
            fi
            stopped=$((stopped + 1))
        fi
        rm -f "$pidfile" "$dir/ipc.sock"
    done
    echo "stopped $stopped instance(s)"
}

case "${1:-}" in
    start)  shift; start "${1:-2}" ;;
    stop)   stop ;;
    status) status ;;
    *)      usage; exit 1 ;;
esac
