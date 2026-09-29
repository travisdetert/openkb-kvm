#!/usr/bin/env bash
# One-time, per Mac: create a local code-signing identity for OpenKB-KVM (ADR 0013).
#
# macOS ties Accessibility and Input Monitoring grants to an app's signature. An
# ad-hoc signature changes with every build, so every update lost both grants.
# Signing with a fixed self-signed identity keeps the app's designated
# requirement — its identity to macOS — the same across builds.
#
# The certificate lives only in this Mac's login keychain. It is not added to
# any trust store: it vouches for nothing to anyone else, it only names the app.
# Safe to re-run: an existing identity is left as it is.
set -euo pipefail

NAME="OpenKB-KVM Local Signing"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

if [[ "$(uname)" != "Darwin" ]]; then
    echo "Only needed on macOS."; exit 0
fi
if security find-certificate -c "$NAME" "$KEYCHAIN" >/dev/null 2>&1; then
    echo "\"$NAME\" already exists in the login keychain — nothing to do."
    exit 0
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# A throwaway passphrase only protects the .p12 between these two commands.
PASS="$(openssl rand -hex 16)"

echo "==> [1/2] Creating a self-signed code-signing certificate"
cat > "$WORK/cert.cnf" <<EOF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -config "$WORK/cert.cnf" -keyout "$WORK/key.pem" -out "$WORK/cert.pem" 2>/dev/null
# macOS's `security` reads only the older PKCS#12 algorithms; OpenSSL 3 writes
# newer ones by default ("MAC verification failed"), so name the old ones.
openssl pkcs12 -export -inkey "$WORK/key.pem" -in "$WORK/cert.pem" \
    -name "$NAME" -out "$WORK/id.p12" -passout "pass:$PASS" \
    -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 2>/dev/null

echo "==> [2/2] Importing it into the login keychain (codesign may use it)"
security import "$WORK/id.p12" -k "$KEYCHAIN" -P "$PASS" -T /usr/bin/codesign >/dev/null

# Permission records made for an ad-hoc build hold that build's code hash, and
# re-adding the app in System Settings does not replace all of them (tccd keeps
# the stale PostEvent requirement). Clear this app's records so the next grant
# binds to the new, stable identity.
tccutil reset All com.openkb.kvm >/dev/null 2>&1 || true

echo "Done. The first signing may ask to let codesign use the key — choose Always Allow."
echo "Then install (scripts/install-app.sh) and grant Accessibility + Input Monitoring once."
