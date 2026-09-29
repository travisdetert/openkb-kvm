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
LINUX_HOME="$HOME/.local/share/openkb-kvm"
step() { echo "==> [$1/5] $2"; }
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
cargo build --release --manifest-path daemon/Cargo.toml 2>&1 | tail -1
mkdir -p ui/build/bin
cp target/release/openkb-kvm-daemon ui/build/bin/
chmod +x ui/build/bin/openkb-kvm-daemon

step 2 "Building and packaging the app"
# Dependencies may have changed with the pull. They are an npm workspace, so they
# install at the repository root from the root lockfile.
npm install --no-audit --no-fund --loglevel error
cd ui
npx tsc --noEmit
npx vite build --logLevel warn
# --dir: an unpacked app is all a local install needs (no DMG/AppImage), and it
# skips the signing an identity-less machine cannot do.
# (ui/package.json pins Electron exactly: electron-builder reads the version
# from there, since Electron is installed in the workspace root, not ui/.)
CSC_IDENTITY_AUTO_DISCOVERY=false npx electron-builder --dir 2>&1 \
    | grep -E "packaging|building|⨯|[Ee]rror" || true
cd "$PROJECT_ROOT"

step 3 "Stopping the dev build and any installed copy"
stop_ours 5
if [[ "$OS" == "Darwin" ]]; then
    osascript -e 'if application "OpenKB-KVM" is running then tell application "OpenKB-KVM" to quit' >/dev/null 2>&1 || true
else
    # The installed app, found by its program path — never by name.
    for pid in $(ps -eo pid=,args= | awk -v d="$LINUX_HOME/app/" 'index($2, d) == 1 {print $1}'); do
        kill -TERM "$pid" 2>/dev/null || true
    done
fi
for _ in 1 2 3 4 5 6 7 8 9 10; do
    pgrep -f "Resources/bin/openkb-kvm-daemon|$LINUX_HOME/app/resources/bin/openkb-kvm-daemon" >/dev/null || break
    sleep 1
done

step 4 "Installing"
if [[ "$OS" == "Darwin" ]]; then
    APP="$(first_existing ui/release/mac*/OpenKB-KVM.app)"
    [[ -n "$APP" ]] || { echo "error: electron-builder produced no OpenKB-KVM.app" >&2; exit 1; }
    # electron-builder edits the bundle, which breaks Electron's own signature,
    # and Apple Silicon will not run an unsigned app. Sign with this Mac's local
    # identity when it has one (scripts/setup-signing.sh, ADR 0013): its identity
    # is stable, so macOS keeps Accessibility and Input Monitoring across
    # updates. Ad hoc otherwise — which works, but loses those grants each time.
    IDENTITY="OpenKB-KVM Local Signing"
    if security find-certificate -c "$IDENTITY" >/dev/null 2>&1; then
        codesign --force --deep --sign "$IDENTITY" "$APP"
        echo "    signed with \"$IDENTITY\" — permissions carry over"
    else
        codesign --force --deep --sign - "$APP"
        echo "    signed ad hoc — run scripts/setup-signing.sh once to keep permissions across updates"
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
Categories=Utility;
Terminal=false
EOF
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
echo "Done. Turn on \"Start at Login\" from the tray menu."
