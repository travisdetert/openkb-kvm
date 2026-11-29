#!/usr/bin/env bash
# Build OpenKB-KVM from this checkout and install it as the machine's app
# (ADR 0012). Run on each machine; update a machine with `git pull` and this.
#
#   macOS: /Applications/OpenKB-KVM.app (ad-hoc signed)
#   Linux: ~/.local/share/openkb-kvm/app + a desktop entry
#
# Stops the dev build and any previously installed copy first, then launches
# the installed app. "Start at Login" is then a checkbox in the tray menu.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"
# shellcheck source=lib/ours.sh
source "$SCRIPT_DIR/lib/ours.sh"
cd "$PROJECT_ROOT"

OS="$(uname)"

# The oldest macOS the app's window (Electron) runs on: Electron's own
# LSMinimumSystemVersion. Checked against the built bundle below, so an Electron
# upgrade that raises it fails here instead of drifting.
MAC_APP_MIN="13.0"
# Older than that, the KVM still works — everything it does is the daemon — so
# install the daemon on its own instead of turning the Mac away (ADR 0058).
if [[ "$OS" == "Darwin" ]]; then
    MAC_VER="$(sw_vers -productVersion)"
    if [[ "$(printf '%s\n%s\n' "$MAC_APP_MIN" "$MAC_VER" | sort -t. -k1,1n -k2,2n -k3,3n | head -1)" != "$MAC_APP_MIN" ]]; then
        echo "macOS $MAC_VER is older than the app's window needs ($MAC_APP_MIN);"
        echo "installing the KVM without it (ADR 0058)."
        exec bash "$SCRIPT_DIR/install-headless.sh"
    fi
fi
LINUX_HOME="$HOME/.local/share/openkb-kvm"
step() { echo "==> [$1/6] $2"; }
# First of the given paths (globs allowed) that exists; empty if none.
first_existing() { local p; for p in "$@"; do [[ -e "$p" ]] && { echo "$p"; return; }; done; }

# Run from a terminal outside the desktop session (e.g. over SSH), a Linux app
# would start without the session's display, D-Bus and Wayland variables.
if [[ "$OS" == "Linux" && -z "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]]; then
    set -a
    eval "$(systemctl --user show-environment | grep -E '^(XAUTHORITY|DISPLAY|WAYLAND_DISPLAY|XDG_SESSION_TYPE|XDG_CURRENT_DESKTOP|DBUS_SESSION_BUS_ADDRESS|XDG_RUNTIME_DIR)=')"
    set +a
fi

step 1 "Building the daemon (release)"
[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
# --locked: build exactly what Cargo.lock names, or fail (security plan 3.1).
cargo build --release --locked --manifest-path daemon/Cargo.toml 2>&1 | tail -1
mkdir -p ui/build/bin
cp target/release/openkb-kvm-daemon ui/build/bin/
chmod +x ui/build/bin/openkb-kvm-daemon

step 2 "Building and packaging the app"
# Dependencies may have changed with the pull. They are an npm workspace, so they
# install at the repository root, exactly as the root lockfile names them.
npm ci --no-audit --no-fund --loglevel error
cd ui
npx tsc --noEmit
npx vite build --logLevel warn
# --dir: an unpacked app is all a local install needs (no DMG/AppImage), and it
# skips the signing an identity-less machine cannot do.
# (ui/package.json pins Electron exactly: electron-builder reads the version
# from there, since Electron is installed in the workspace root, not ui/.)
#
# With a Developer ID in the keychain (macOS), electron-builder signs the bundle
# exactly as the release does (ADR 0035): every nested library inside-out, then
# the app — the hardened runtime refuses a library signed by anyone else, which
# is why a codesign --deep afterwards is not enough (it misses
# Electron Framework's libffmpeg.dylib, and the app dies at launch). Not
# notarised: Gatekeeper checks only downloaded apps.
# Show only electron-builder's progress lines. grep finding nothing is not a
# failure, but electron-builder failing is: under pipefail its status survives.
only() { grep -E "$1" || true; }
DEVID=""
if [[ "$OS" == "Darwin" ]]; then
    DEVID="$(security find-identity -v -p codesigning | grep -o '"Developer ID Application: [^"]*"' | head -1 | tr -d '"')"
fi
if [[ -n "$DEVID" ]]; then
    CSC_IDENTITY_AUTO_DISCOVERY=true CSC_NAME="${DEVID#Developer ID Application: }" npx electron-builder --dir 2>&1 \
        | only "packaging|building|signing|⨯|[Ee]rror"
else
    CSC_IDENTITY_AUTO_DISCOVERY=false npx electron-builder --dir 2>&1 \
        | only "packaging|building|⨯|[Ee]rror"
fi
cd "$PROJECT_ROOT"

step 3 "Stopping the dev build and any installed copy"
if [[ "$OS" == "Darwin" ]]; then
    # The window's minimum must still be the one this script decides by.
    BUILT_MIN="$(/usr/libexec/PlistBuddy -c "Print :LSMinimumSystemVersion" "$(first_existing ui/release/mac*/OpenKB-KVM.app)/Contents/Info.plist" 2>/dev/null || true)"
    if [[ -n "$BUILT_MIN" && "$BUILT_MIN" != "$MAC_APP_MIN" ]]; then
        echo "error: the app now needs macOS $BUILT_MIN; set MAC_APP_MIN in $0 to match" >&2
        exit 1
    fi
    # A Mac that ran headless and has since been upgraded: the app replaces the
    # agent, or the two would fight over the port and socket.
    if [[ -f "$HOME/Library/LaunchAgents/com.openkb.kvm.daemon.plist" ]]; then
        launchctl bootout "gui/$(id -u)/com.openkb.kvm.daemon" 2>/dev/null || true
        rm -f "$HOME/Library/LaunchAgents/com.openkb.kvm.daemon.plist"
        echo "    removed the headless daemon agent — the app runs the daemon now"
    fi
fi
stop_ours 5
if [[ "$OS" == "Darwin" ]]; then
    osascript -e 'if application "OpenKB-KVM" is running then tell application "OpenKB-KVM" to quit' >/dev/null 2>&1 || true
else
    # The installed app, found by its program path — never by name.
    for pid in $(ps -eo pid=,args= | awk -v d="$LINUX_HOME/app/" 'index($2, d) == 1 {print $1}'); do
        kill -TERM "$pid" 2>/dev/null || true
    done
fi
# Wait for every process of the installed copy — the app, not just its daemon.
# The app holds the single-instance lock: launched while the old one was still
# quitting, the new copy deferred to it and exited, and once the old one was
# gone nothing was running (seen on a Linux laptop, 2026-10-01).
installed_running() {
    if [[ "$OS" == "Darwin" ]]; then
        pgrep -f "/Applications/OpenKB-KVM.app/" >/dev/null
    else
        ps -eo args= | awk -v d="$LINUX_HOME/app/" 'index($1, d) == 1 {found=1} END {exit !found}'
    fi
}
for _ in $(seq 30); do
    installed_running || break
    sleep 0.5
done
if installed_running; then
    echo "warning: the previous copy is still running; the new one may not start" >&2
fi

# The permission check trusts only a daemon started after this point.
STOPPED_AT="$(date +%s)"

step 4 "Installing"
if [[ "$OS" == "Darwin" ]]; then
    APP="$(first_existing ui/release/mac*/OpenKB-KVM.app)"
    [[ -n "$APP" ]] || { echo "error: electron-builder produced no OpenKB-KVM.app" >&2; exit 1; }
    # electron-builder edits the bundle, which breaks Electron's own signature,
    # and Apple Silicon will not run an unsigned app. macOS ties Accessibility
    # and Input Monitoring to the signing identity, so the identity decides
    # whether the grants survive an update (ADR 0035):
    #
    #   1. Developer ID (when this Mac's keychain has it): the same identity as
    #      the released app, so local builds and releases share one set of
    #      grants — switching between them asks for nothing.
    #   2. "OpenKB-KVM Local Signing" (scripts/setup-signing.sh, ADR 0013):
    #      stable across local builds, but a different app from the release.
    #   3. Ad hoc: runs, but every install needs the grants again.
    LOCAL_ID="OpenKB-KVM Local Signing"
    if [[ -n "$DEVID" ]]; then
        # Signed while packaging (above). Refuse to install a bundle that
        # would not launch.
        codesign --verify --deep --strict "$APP" \
            || { echo "error: the signed bundle does not verify" >&2; exit 1; }
        # A valid signature from another team still kills the app at launch.
        TEAM="$(codesign -dv "$APP" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
        while IFS= read -r -d '' f; do
            file -b "$f" | grep -q "Mach-O" || continue
            t="$(codesign -dv "$f" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
            [[ "$t" == "$TEAM" ]] || { echo "error: $f is signed by team '${t:-none}', not $TEAM" >&2; exit 1; }
        done < <(find "$APP" -type f \( -name "*.dylib" -o -name "*.so" -o -name "*.node" -o -perm -u+x \) -print0)
        echo "    signed with \"$DEVID\" — same identity as the releases; permissions carry over both ways"
    else
        # First install on this Mac: create the local identity. It needs the
        # login keychain, which a non-interactive session (SSH) cannot write —
        # then fall back to ad hoc and say so.
        if ! security find-certificate -c "$LOCAL_ID" >/dev/null 2>&1; then
            bash "$SCRIPT_DIR/setup-signing.sh" || echo "    (could not create the signing identity from this session)"
        fi
        if security find-certificate -c "$LOCAL_ID" >/dev/null 2>&1; then
            codesign --force --deep --sign "$LOCAL_ID" "$APP"
            echo "    signed with \"$LOCAL_ID\" — permissions carry over between local builds,"
            echo "    but a released build is a different app to macOS (needs the grants once)"
        else
            codesign --force --deep --sign - "$APP"
            echo "    signed ad hoc — run scripts/setup-signing.sh once to keep permissions across updates"
        fi
    fi
    rm -rf /Applications/OpenKB-KVM.app
    ditto "$APP" /Applications/OpenKB-KVM.app
    echo "    /Applications/OpenKB-KVM.app"
else
    SRC="$(first_existing ui/release/linux-unpacked)"
    [[ -n "$SRC" ]] || { echo "error: electron-builder produced no linux-unpacked app" >&2; exit 1; }
    EXE_NAME="$(basename "$(find "$SRC" -maxdepth 1 -type f -perm -u+x ! -name '*.so*' ! -name 'chrome*' | head -1)")"
    rm -rf "$LINUX_HOME/app"
    mkdir -p "$LINUX_HOME" "$HOME/.local/share/applications"
    cp -a "$SRC" "$LINUX_HOME/app"
    cp ui/build/icons/512.png "$LINUX_HOME/icon.png"
    cat > "$HOME/.local/share/applications/openkb-kvm.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=OpenKB-KVM
Comment=Share one keyboard and mouse across machines
Exec="$LINUX_HOME/app/$EXE_NAME" --no-sandbox
Icon=$LINUX_HOME/icon.png
# Electron's Wayland app_id / X11 WM_CLASS comes from "desktopName" in
# ui/package.json; it must name this file, or GNOME cannot tie the window to
# it and shows a generic icon in the app switcher.
StartupWMClass=openkb-kvm
Categories=Utility;
Terminal=false
EOF
    # The GNOME Shell extension (ADR 0052): edge barriers without a consent
    # prompt at every start. GNOME loads a new extension at the next login on
    # Wayland; until then (and wherever it is absent) the portal is used.
    EXT_UUID="openkb-kvm@openkb.cloud"
    if command -v gnome-shell >/dev/null 2>&1; then
        EXT_DIR="$HOME/.local/share/gnome-shell/extensions/$EXT_UUID"
        rm -rf "$EXT_DIR"
        mkdir -p "$(dirname "$EXT_DIR")"
        cp -a "packaging/linux/gnome-shell-extension/$EXT_UUID" "$EXT_DIR"
        # Enabled through the setting, which works before the Shell has seen it.
        python3 - "$EXT_UUID" <<'PY' || true
import ast, subprocess, sys
uuid = sys.argv[1]
cur = subprocess.run(["gsettings", "get", "org.gnome.shell", "enabled-extensions"], capture_output=True, text=True).stdout.strip()
items = ast.literal_eval(cur.removeprefix("@as ")) if cur else []
if uuid not in items:
    items.append(uuid)
    subprocess.run(["gsettings", "set", "org.gnome.shell", "enabled-extensions", str(items)], check=True)
    print("    GNOME Shell extension installed — log out and back in once to load it")
else:
    print("    GNOME Shell extension updated — a code change loads at the next login")
PY
    fi
    # A Start-at-Login entry from an earlier install must follow the new path.
    AUTOSTART="$HOME/.config/autostart/openkb-kvm.desktop"
    if [[ -f "$AUTOSTART" ]]; then
        sed -i "s#^Exec=.*#Exec=\"$LINUX_HOME/app/$EXE_NAME\" --no-sandbox --hidden#" "$AUTOSTART"
    fi
    echo "    $LINUX_HOME/app/$EXE_NAME"
fi

step 5 "Launching"
if [[ "$OS" == "Darwin" ]]; then
    open -a /Applications/OpenKB-KVM.app
else
    # --no-sandbox: Chromium's sandbox needs a root-owned setuid helper (sudo on
    # every install) or unprivileged user namespaces, which Ubuntu's AppArmor
    # blocks. The app only ever shows its own bundled page (ADR 0012).
    setsid nohup "$LINUX_HOME/app/$EXE_NAME" --no-sandbox >/dev/null 2>&1 < /dev/null &
fi
step 6 "Checking input permission"
# The app asks macOS for what it needs and keeps retrying, so all that is left is
# a switch for the user to flip. Wait for it, and show them where.
if [[ "$OS" == "Darwin" ]]; then
    LOG="${TMPDIR:-/tmp}/openkb-kvm.log"
    # The running daemon's own lines: everything after its last "capture
    # starting". Comparing timestamps with the moment this script launched the
    # app missed a daemon that had already started (reported as ungranted on
    # both Macs while the tap was running fine).
    # (Found by line number: buffering the run in awk was quadratic, and on a
    # 23 MB log one check took 14 s — the wait ran out before it could succeed
    # and the installer asked for a permission that was already granted.)
    current_run() {
        local n
        n="$(grep -n "input capture starting" "$LOG" 2>/dev/null | tail -1 | cut -d: -f1)"
        [[ -n "$n" ]] && tail -n +"$n" "$LOG" | sed -E 's/\x1b\[[0-9;]*m//g'
    }
    # A daemon from the installed bundle that started after the old copy was
    # stopped — whoever launched it (the app, or a quitting app respawning it).
    # Otherwise the log's last run could still be the old daemon's.
    new_daemon() {
        local pid age
        # Any of them: an old daemon still exiting must not hide the new one.
        for pid in $(pgrep -f "/Applications/OpenKB-KVM.app/Contents/Resources/bin/openkb-kvm-daemon"); do
            # etime is [[dd-]hh:]mm:ss
            age="$(ps -o etime= -p "$pid" | awk -F'[-:]' '{n=NF; s=$n+60*$(n-1); if (n>=3) s+=3600*$(n-2); if (n==4) s+=86400*$1; print s}')"
            [[ -n "$age" ]] && (( $(date +%s) - age >= STOPPED_AT - 1 )) && return 0
        done
        return 1
    }
    # Not `current_run | grep -q`: grep stops at the first match, the writer
    # then dies of SIGPIPE, and with pipefail the match counts as a failure —
    # on any log big enough that sed was still writing.
    granted() { new_daemon && grep -q "CGEventTap created successfully" < <(current_run); }
    for _ in $(seq 20); do granted && break; sleep 1; done
    if granted; then
        echo "    ✓ input permission already granted"
    else
        echo "    macOS needs you to allow OpenKB-KVM to use the keyboard and mouse:"
        echo "      1. Accessibility     — turn OpenKB-KVM on"
        echo "      2. Input Monitoring  — turn OpenKB-KVM on"
        echo "    (It starts working the moment both are on — no restart.)"
        open "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility" || true
        for i in $(seq 300); do
            granted && break
            # Once Accessibility is sorted, move them on to Input Monitoring.
            if (( i == 45 )); then
                open "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent" || true
            fi
            sleep 2
        done
        if granted; then
            echo "    ✓ input permission granted"
        else
            echo "    ! still waiting — the app keeps retrying; grant it whenever you are ready"
        fi
    fi
elif [[ "${XDG_SESSION_TYPE:-}" == "wayland" ]]; then
    echo "    GNOME will ask to allow input capture — click Allow on this screen (every login)."
    echo "    The dialog can open behind other windows; the app shows a notification until it is answered."
fi

echo "Done. Turn on \"Start at Login\" from the tray menu."
