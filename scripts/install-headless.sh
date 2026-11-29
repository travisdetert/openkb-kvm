#!/usr/bin/env bash
# Install OpenKB-KVM without its window, for a Mac too old for the app (ADR 0058).
#
# The app's window is Electron, which needs a newer macOS than the KVM itself.
# Everything that shares the keyboard, mouse and clipboard is the daemon, which
# runs on far older systems. So on such a Mac this installs the daemon on its
# own, as a per-user launchd agent: it starts at login, restarts if it crashes,
# and needs no Terminal window. Arrange its screen from any other machine's app
# (the arrangement is shared by every peer).
#
# Normally run by scripts/install-app.sh, which decides. Update the same way as
# any machine: `git pull` and scripts/install-app.sh.
#
#   binary:  ~/Library/Application Support/OpenKB-KVM/openkb-kvm-daemon
#   agent:   ~/Library/LaunchAgents/com.openkb.kvm.daemon.plist
#   log:     $TMPDIR/openkb-kvm.log (rotated at 5 MB, like the app's)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"
# shellcheck source=lib/ours.sh
source "$SCRIPT_DIR/lib/ours.sh"
cd "$PROJECT_ROOT"

[[ "$(uname)" == "Darwin" ]] || { echo "error: headless install is for macOS" >&2; exit 1; }

LABEL="com.openkb.kvm.daemon"
DEST="$HOME/Library/Application Support/OpenKB-KVM"
BIN="$DEST/openkb-kvm-daemon"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
# The per-user temporary directory, also from an SSH session (where TMPDIR may
# be unset) — the same file the app logs to, so every tool finds it.
LOG="$(getconf DARWIN_USER_TEMP_DIR)openkb-kvm.log"
DOMAIN="gui/$(id -u)"
LOCAL_ID="OpenKB-KVM Local Signing"
step() { echo "==> [$1/5] $2"; }

step 1 "Building the daemon (release)"
[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
# --locked: build exactly what Cargo.lock names, or fail (security plan 3.1).
cargo build --release --locked --manifest-path daemon/Cargo.toml 2>&1 | tail -1

step 2 "Stopping any running daemon"
# A loaded agent first, or launchd restarts what we stop.
launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
stop_ours 5

step 3 "Installing and signing"
mkdir -p "$DEST" "$(dirname "$PLIST")"
rm -f "$BIN"
cp target/release/openkb-kvm-daemon "$BIN"
chmod 755 "$BIN"
# macOS ties Accessibility and Input Monitoring to the signature. A fixed
# identity keeps the grants across updates (ADR 0013); ad hoc loses them on
# every build. The identifier names the daemon, apart from the app's bundle.
if ! security find-certificate -c "$LOCAL_ID" >/dev/null 2>&1; then
    bash "$SCRIPT_DIR/setup-signing.sh" || echo "    (could not create the signing identity from this session)"
fi
if security find-certificate -c "$LOCAL_ID" >/dev/null 2>&1 \
    && codesign --force --sign "$LOCAL_ID" --identifier "$LABEL" "$BIN" 2>/dev/null; then
    echo "    signed with \"$LOCAL_ID\" — permissions carry over between updates"
else
    codesign --force --sign - --identifier "$LABEL" "$BIN"
    echo "    signed ad hoc — every update needs the permissions again."
    echo "    Run scripts/setup-signing.sh once from Terminal on this Mac to fix that."
fi

# KeepAlive only on failure: the daemon's own restart re-executes itself and
# exits 0, and AbandonProcessGroup lets that successor outlive the old process
# instead of launchd killing it as part of the job.
# stderr catches only what comes before logging starts, and panics.
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>$LABEL</string>
    <key>ProgramArguments</key>
    <array>
        <string>$BIN</string>
        <string>--log-file</string>
        <string>$LOG</string>
    </array>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key>
    <dict><key>SuccessfulExit</key><false/></dict>
    <key>AbandonProcessGroup</key><true/>
    <key>LimitLoadToSessionType</key><string>Aqua</string>
    <key>ProcessType</key><string>Interactive</string>
    <key>StandardErrorPath</key><string>$DEST/stderr.log</string>
</dict>
</plist>
EOF
plutil -lint "$PLIST" >/dev/null
echo "    $BIN"
echo "    $PLIST"

step 4 "Starting"
STARTED_AT="$(date +%s)"
launchctl bootstrap "$DOMAIN" "$PLIST"
for _ in $(seq 20); do
    PID="$(launchctl list | awk -v l="$LABEL" '$3 == l && $1 != "-" {print $1}')"
    [[ -n "$PID" ]] && break
    sleep 0.5
done
[[ -n "${PID:-}" ]] || { echo "error: launchd did not start the daemon; see $DEST/stderr.log" >&2; exit 1; }
echo "    running (pid $PID), log: $LOG"

step 5 "Checking input permission"
# This run's lines: everything after the last "capture starting".
current_run() {
    local n
    n="$(grep -n "input capture starting" "$LOG" 2>/dev/null | tail -1 | cut -d: -f1)"
    [[ -n "$n" ]] && tail -n +"$n" "$LOG"
}
fresh_log() { [[ -f "$LOG" ]] && (( $(stat -f %m "$LOG") >= STARTED_AT - 1 )); }
granted() { fresh_log && grep -q "CGEventTap created successfully" < <(current_run); }
for _ in $(seq 20); do granted && break; sleep 1; done
if granted; then
    echo "    ✓ input permission already granted"
else
    echo "    macOS needs you to allow openkb-kvm-daemon, on this Mac's screen:"
    echo "      1. Accessibility     — turn openkb-kvm-daemon on"
    echo "      2. Input Monitoring  — turn openkb-kvm-daemon on"
    echo "    (It starts working the moment both are on — no restart.)"
    open "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility" || true
    for i in $(seq 300); do
        granted && break
        if (( i == 45 )); then
            open "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent" || true
        fi
        sleep 2
    done
    if granted; then
        echo "    ✓ input permission granted"
    else
        echo "    ! still waiting — the daemon keeps retrying; grant it whenever you are ready"
    fi
fi

echo "Done. It starts at every login. Arrange this screen from another machine's app."
