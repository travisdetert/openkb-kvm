#!/usr/bin/env bash
# Compile-check the daemon for Linux and Windows from a macOS dev box.
#
# This checks *compilation only*. Input capture and injection still have to be
# exercised on real hardware — see docs/manual-test-plan.md.
#
# Requires: brew install mingw-w64 zig
#           rustup target add x86_64-pc-windows-gnu x86_64-unknown-linux-gnu
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="$REPO/daemon/Cargo.toml"
SHIM_DIR="${TMPDIR:-/tmp}/openkb-kvm-crossshim"
mkdir -p "$SHIM_DIR"

# cc-rs passes the Rust triple as `--target=x86_64-unknown-linux-gnu`, which zig
# rejects (it wants `-target x86_64-linux-gnu`). Strip the flag and supply our own.
cat > "$SHIM_DIR/zigcc" <<'EOF'
#!/usr/bin/env bash
args=()
for a in "$@"; do
  case "$a" in --target=*) ;; *) args+=("$a") ;; esac
done
exec zig cc -target x86_64-linux-gnu "${args[@]}"
EOF
cat > "$SHIM_DIR/zigar" <<'EOF'
#!/usr/bin/env bash
exec zig ar "$@"
EOF
chmod +x "$SHIM_DIR/zigcc" "$SHIM_DIR/zigar"

echo "==> Linux (x86_64-unknown-linux-gnu)"
CC_x86_64_unknown_linux_gnu="$SHIM_DIR/zigcc" \
AR_x86_64_unknown_linux_gnu="$SHIM_DIR/zigar" \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$SHIM_DIR/zigcc" \
  cargo check --manifest-path "$MANIFEST" --target x86_64-unknown-linux-gnu --all-targets

echo "==> Windows (x86_64-pc-windows-gnu)"
CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc \
AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar \
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo check --manifest-path "$MANIFEST" --target x86_64-pc-windows-gnu --all-targets

echo "==> Both targets compile."
