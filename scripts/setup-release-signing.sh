#!/usr/bin/env bash
# One-time setup for signed, notarised macOS releases: puts the five secrets
# the release workflow needs into the GitHub repo (docs/releasing.md).
#
# Apple splits this across Xcode, two websites and a keychain export, with no
# hint of what goes where. This does everything that does not need your
# signed-in Apple session, and walks you through the two steps that do:
#
#   1. a "Developer ID Application" certificate (Xcode, three clicks), and
#   2. an app-specific password (account.apple.com).
#
# The certificate is exported with a random password that is never shown, and
# the temporary file is deleted. Nothing is written to the repo.
#
# Usage: scripts/setup-release-signing.sh [owner/repo]
set -euo pipefail

REPO="${1:-travisdetert/openkb-kvm}"
say() { printf '\n==> %s\n' "$*"; }

command -v gh >/dev/null || { echo "needs the GitHub CLI (brew install gh) — then gh auth login" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "run 'gh auth login' first" >&2; exit 1; }

# --- team -------------------------------------------------------------------
say "Finding your Apple developer team (from Xcode)"
TEAMS="$(defaults read com.apple.dt.Xcode IDEProvisioningTeamByIdentifier 2>/dev/null || true)"
TEAM_ID="$(printf '%s' "$TEAMS" | awk '/isFreeProvisioningTeam = 0/{paid=1} /teamID =/{gsub(/[ ;"]/,"",$3); if (paid) {print $3; exit}}')"
if [[ -z "$TEAM_ID" ]]; then
    echo "No paid team found in Xcode. Sign in at Xcode → Settings → Accounts, then rerun." >&2
    exit 1
fi
echo "    team $TEAM_ID"
APPLE_ID="$(defaults read com.apple.dt.Xcode DVTDeveloperAccountManagerAppleIDLists 2>/dev/null | grep -oE '[[:alnum:]._%+-]+@[[:alnum:].-]+' | head -1 || true)"
if [[ -z "$APPLE_ID" ]]; then
    read -r -p "    Apple Account email: " APPLE_ID
fi
echo "    Apple Account $APPLE_ID"

# --- certificate ------------------------------------------------------------
if ! security find-identity -v -p codesigning | grep -q "Developer ID Application"; then
    say "Create the Developer ID certificate (Xcode — the only way Apple allows)"
    echo "    Xcode → Settings → Accounts → your team → Manage Certificates → + → Developer ID Application"
    open -a Xcode 2>/dev/null || true
    printf '    waiting for it to appear in your keychain'
    until security find-identity -v -p codesigning | grep -q "Developer ID Application"; do
        printf '.'; sleep 5
    done
    echo
fi
echo "    $(security find-identity -v -p codesigning | grep -o '"Developer ID Application[^"]*"' | head -1)"

say "Uploading the certificate (macOS will ask once to allow the keychain export)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
PW="$(openssl rand -base64 24)"
security export -k login.keychain-db -t identities -f pkcs12 -P "$PW" -o "$T/all.p12" >/dev/null
# The keychain exports every identity; keep only the Developer ID one and its key.
openssl pkcs12 -in "$T/all.p12" -passin "pass:$PW" -nodes -legacy 2>/dev/null > "$T/all.pem" \
    || openssl pkcs12 -in "$T/all.p12" -passin "pass:$PW" -nodes > "$T/all.pem"
python3 - "$T/all.pem" "$T/devid.pem" <<'PY'
import re, sys
pem = open(sys.argv[1]).read()
blocks = re.findall(r"(Bag Attributes.*?-----END [A-Z ]+-----)", pem, re.S)
key_id = lambda b: (re.search(r"localKeyID: ([0-9A-F ]+)", b) or [None, None])[1]
certs = [b for b in blocks if "Developer ID Application" in b and "BEGIN CERTIFICATE" in b]
ids = {key_id(b) for b in certs}
keys = [b for b in blocks if "PRIVATE KEY" in b and key_id(b) in ids]
if len(certs) != 1 or len(keys) != 1:
    sys.exit(f"expected one Developer ID certificate and its key, found {len(certs)} and {len(keys)}")
open(sys.argv[2], "w").write(certs[0] + "\n" + keys[0] + "\n")
PY
openssl pkcs12 -export -in "$T/devid.pem" -passout "pass:$PW" -legacy -out "$T/devid.p12" 2>/dev/null \
    || openssl pkcs12 -export -in "$T/devid.pem" -passout "pass:$PW" -out "$T/devid.p12"
base64 -i "$T/devid.p12" | gh secret set MAC_CSC_LINK -R "$REPO"
printf '%s' "$PW" | gh secret set MAC_CSC_KEY_PASSWORD -R "$REPO"
gh secret set APPLE_TEAM_ID -R "$REPO" --body "$TEAM_ID"
gh secret set APPLE_ID -R "$REPO" --body "$APPLE_ID"

# --- notarisation password ---------------------------------------------------
if ! gh secret list -R "$REPO" | grep -q '^APPLE_APP_SPECIFIC_PASSWORD'; then
    say "Create an app-specific password for notarisation"
    echo "    account.apple.com → Sign-In and Security → App-Specific Passwords → +"
    open "https://account.apple.com/account/manage" 2>/dev/null || true
    read -r -s -p "    Paste it here (not shown): " APP_PW; echo
    printf '%s' "$APP_PW" | gh secret set APPLE_APP_SPECIFIC_PASSWORD -R "$REPO"
fi

say "Secrets in $REPO"
gh secret list -R "$REPO"
missing=0
for s in MAC_CSC_LINK MAC_CSC_KEY_PASSWORD APPLE_ID APPLE_APP_SPECIFIC_PASSWORD APPLE_TEAM_ID; do
    gh secret list -R "$REPO" | grep -q "^$s" || { echo "    missing: $s"; missing=1; }
done
[[ $missing == 0 ]] && echo "    all five set — the next release build is signed and notarised"
