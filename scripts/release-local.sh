#!/usr/bin/env bash
# Build the release installers locally — no GitHub Actions minutes (ADR 0033).
#
#   scripts/release-local.sh [version]      (default: the v* tag at HEAD)
#
# macOS arm64 + x64 are built here (on a Mac), signed with the Developer ID
# identity in the login keychain and notarised by Apple, then verified the way
# release.yml verifies them. Linux .deb + .AppImage are built natively on a
# Linux machine over SSH (RELEASE_LINUX_HOST — required), in a git
# worktree at the same commit, and copied back. Windows is not built
# (backlogged: no machine to test on).
#
# Everything lands in release/<version>/ with SHA256SUMS. Nothing is published:
# attaching the files to a GitHub Release is a separate, deliberate step.
#
# One-time, for notarisation: a notarytool keychain profile named okb-notary —
#   xcrun notarytool store-credentials okb-notary \
#     --apple-id <your Apple Account> --team-id <team id>
# (it asks for an app-specific password from account.apple.com).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
LINUX_HOST="${RELEASE_LINUX_HOST:-}"
[[ -n "$LINUX_HOST" ]] || { echo "set RELEASE_LINUX_HOST to a Linux machine you can reach over SSH (it builds the .deb and AppImage)" >&2; exit 1; }
PROFILE="${NOTARY_PROFILE:-okb-notary}"
step() { echo; echo "==> [$1/7] $2"; }
# Show only electron-builder's progress lines. grep finding nothing is not a
# failure, but electron-builder failing is: under pipefail its status survives.
only() { grep -E "$1" || true; }

TAG="$(git describe --tags --exact-match HEAD 2>/dev/null || true)"
VERSION="${1:-${TAG#v}}"
[[ -n "$VERSION" ]] || { echo "no version: pass one, or tag HEAD (git tag -a v0.2.0)" >&2; exit 1; }
[[ -z "$(git status --porcelain)" ]] || { echo "the tree has uncommitted changes — a release is built from a commit" >&2; exit 1; }
SHA="$(git rev-parse HEAD)"
OUT="$ROOT/release/$VERSION"
echo "OpenKB-KVM $VERSION at ${SHA:0:7} → $OUT"

# --- preflight -----------------------------------------------------------------
step 1 "Preflight"
IDENTITY="$(security find-identity -v -p codesigning | grep -o '"Developer ID Application: [^"]*"' | head -1 | tr -d '"')"
[[ -n "$IDENTITY" ]] || { echo "no Developer ID Application identity in the keychain — scripts/setup-release-signing.sh" >&2; exit 1; }
echo "    signing as: $IDENTITY"
NOTARIZE=1
if ! xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null 2>&1; then
    NOTARIZE=0
    echo "    ! no notarytool profile '$PROFILE': builds will be signed but NOT notarised"
    echo "      (see the header of this script for the one-time command)"
fi
ssh -o ConnectTimeout=10 -o HostKeyAlias="$LINUX_HOST" "$LINUX_HOST" true \
    || { echo "cannot reach $LINUX_HOST for the Linux build (RELEASE_LINUX_HOST)" >&2; exit 1; }
git ls-remote --exit-code origin "$SHA" >/dev/null 2>&1 || git branch -r --contains "$SHA" | grep -q origin/ \
    || { echo "push ${SHA:0:7} first: the Linux build checks it out from origin" >&2; exit 1; }
rm -rf "$OUT" ui/release
mkdir -p "$OUT"

# --- renderer, once ---------------------------------------------------------------
step 2 "Typecheck and bundle the UI"
(cd ui && npx tsc --noEmit && npx vite build --logLevel warn)

# --- macOS ---------------------------------------------------------------------
mac_build() {
    local arch="$1" target="$2"
    cargo build --release --locked --manifest-path daemon/Cargo.toml --target "$target" 2>&1 | tail -1
    mkdir -p ui/build/bin
    cp "target/$target/release/openkb-kvm-daemon" ui/build/bin/
    chmod +x ui/build/bin/openkb-kvm-daemon
    local env=(CSC_IDENTITY_AUTO_DISCOVERY=true "CSC_NAME=${IDENTITY#Developer ID Application: }")
    if [[ $NOTARIZE == 1 ]]; then
        # The profile name alone: naming the login keychain's path made notarytool
        # miss the profile, which current macOS keeps outside that file.
        env+=("APPLE_KEYCHAIN_PROFILE=$PROFILE")
    fi
    (cd ui && env "${env[@]}" npx electron-builder --mac "--$arch" --publish never \
        -c.extraMetadata.version="$VERSION" 2>&1 | only "signing|notariz|building|⨯|[Ee]rror")
}
step 3 "macOS arm64 (build, sign, notarise)"
mac_build arm64 aarch64-apple-darwin
step 4 "macOS x64 (build, sign, notarise)"
mac_build x64 x86_64-apple-darwin

step 5 "Verify the Mac bundles"
for app in ui/release/mac-arm64/OpenKB-KVM.app ui/release/mac/OpenKB-KVM.app; do
    echo "    $app"
    echo "      daemon: $(lipo -archs "$app/Contents/Resources/bin/openkb-kvm-daemon")  app: $(lipo -archs "$app/Contents/MacOS/OpenKB-KVM")"
    codesign --verify --deep --strict "$app"
    echo "      $(codesign -dv --verbose=2 "$app" 2>&1 | grep -E '^Authority=Developer ID Application')"
    if [[ $NOTARIZE == 1 ]]; then
        spctl --assess --type execute -vv "$app" 2>&1 | grep -E "source=" | sed 's/^/      /'
        xcrun stapler validate "$app" >/dev/null && echo "      ticket stapled"
    fi
done
cp ui/release/*.dmg ui/release/*.zip "$OUT/"

# --- Linux, natively, at the same commit ------------------------------------------
step 6 "Linux .deb + .AppImage on $LINUX_HOST"
REMOTE_DIR="/tmp/okb-release-$VERSION"
ssh -o HostKeyAlias="$LINUX_HOST" "$LINUX_HOST" bash -s -- "$SHA" "$VERSION" "$REMOTE_DIR" <<'REMOTE'
set -euo pipefail
SHA="$1" VERSION="$2" DIR="$3"
only() { grep -E "$1" || true; }
[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
cd ~/Sites/openkb-kvm
git fetch -q origin
git worktree remove --force "$DIR" 2>/dev/null || rm -rf "$DIR"
git worktree add -q --detach "$DIR" "$SHA"
cd "$DIR"
# Share the checkout's compile cache: a release build from scratch is minutes.
export CARGO_TARGET_DIR="$HOME/Sites/openkb-kvm/target/release-worktree"
cargo build --release --locked --manifest-path daemon/Cargo.toml 2>&1 | tail -1
mkdir -p ui/build/bin
cp "$CARGO_TARGET_DIR/release/openkb-kvm-daemon" ui/build/bin/
npm ci --no-audit --no-fund --loglevel error
cd ui
npx tsc --noEmit && npx vite build --logLevel warn
npx electron-builder --linux deb AppImage --x64 --publish never -c.extraMetadata.version="$VERSION" 2>&1 \
    | only "building|⨯|[Ee]rror"
ls release/*.deb release/*.AppImage
REMOTE
scp -q -o HostKeyAlias="$LINUX_HOST" "$LINUX_HOST:$REMOTE_DIR/ui/release/*.deb" "$LINUX_HOST:$REMOTE_DIR/ui/release/*.AppImage" "$OUT/"
ssh -o HostKeyAlias="$LINUX_HOST" "$LINUX_HOST" "cd ~/Sites/openkb-kvm && git worktree remove --force '$REMOTE_DIR'" || true

# --- checksums -------------------------------------------------------------------
step 7 "Checksums"
(cd "$OUT" && shasum -a 256 -- * | grep -v SHA256SUMS > SHA256SUMS)
ls -lh "$OUT" | awk 'NR>1 {print "    " $5 "  " $9}'
[[ $NOTARIZE == 1 ]] || echo "    ! Mac builds are signed but not notarised (no '$PROFILE' profile)"
echo "Done: $OUT"
