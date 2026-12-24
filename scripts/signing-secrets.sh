#!/bin/bash
# Keeps in the repository what signs and notarizes the macOS app, from the Mac that has the
# Developer ID. Nothing is shown. Usage: scripts/signing-secrets.sh <key.p8> <issuer id> [key id]
# All come from App Store Connect > Users and Access > Integrations; the key id is only needed
# when the file is no longer called AuthKey_<key id>.p8. Run it again with a new certificate or key.
set -euo pipefail
{ [ $# -eq 2 ] || [ $# -eq 3 ]; } && [ -s "$1" ] || { sed -n '2,5s/^# //p' "$0" >&2; exit 1; }
key="$1"
issuer="$2"
key_id="$(basename "$key" .p8)"
key_id="${3:-${key_id#AuthKey_}}"
[[ "$key_id" =~ ^[A-Z0-9]{10}$ ]] || { echo "\"$key_id\" is not a key id: give the 10 characters App Store Connect shows for the key, after the issuer id" >&2; exit 1; }
repo="johnny4young/atalaya"
umask 077
work="$(mktemp -d)"
trap 'security delete-keychain "$work/one.keychain-db" 2> /dev/null || true; rm -rf "$work"' EXIT

echo "Asking Apple whether the key works"
xcrun notarytool history --key "$key" --key-id "$key_id" --issuer "$issuer" > /dev/null

own="$(security default-keychain -d user | tr -d ' "')"
valid="$(security find-identity -v -p codesigning "$own" | sed -n 's/^.*) \([0-9A-F]\{40\}\) "\(Developer ID Application: .*\)"$/\1 \2/p')"
[ -n "$valid" ] && [ "$(wc -l <<< "$valid")" -eq 1 ] || { echo "There must be one valid Developer ID Application: ${valid:-none}" >&2; exit 1; }
hash="${valid%% *}"
identity="${valid#* }"

echo "Taking out $identity; macOS asks for the password of this Mac for each key"
password="$(openssl rand -hex 24)"
security export -k "$own" -t identities -f pkcs12 -P "$password" -o "$work/all.p12" > /dev/null
# That takes every identity of the Mac: a keychain of its own leaves only this one.
one="$work/one.keychain-db"
security create-keychain -p "$password" "$one"
security unlock-keychain -p "$password" "$one"
security import "$work/all.p12" -k "$one" -P "$password" -A > /dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$one" > /dev/null
for other in $(security find-identity "$one" | sed -n 's/^.*) \([0-9A-F]\{40\}\) .*/\1/p' | sort -u); do
  [ "$other" = "$hash" ] || security delete-identity -Z "$other" "$one" > /dev/null
done
left="$(security find-identity "$one" | sed -n 's/^.*) \([0-9A-F]\{40\}\) .*/\1/p' | sort -u)"
[ "$left" = "$hash" ] || { echo "The certificate did not come out alone" >&2; exit 1; }
security export -k "$one" -t identities -f pkcs12 -P "$password" -o "$work/one.p12" > /dev/null

base64 < "$work/one.p12" | gh secret set MACOS_CERTIFICATE_P12 --repo "$repo"
printf %s "$password" | gh secret set MACOS_CERTIFICATE_PASSWORD --repo "$repo"
printf %s "$identity" | gh secret set MACOS_CODE_SIGN_IDENTITY --repo "$repo"
base64 < "$key" | gh secret set MACOS_NOTARY_KEY_P8 --repo "$repo"
printf %s "$key_id" | gh secret set MACOS_NOTARY_KEY_ID --repo "$repo"
printf %s "$issuer" | gh secret set MACOS_NOTARY_KEY_ISSUER_ID --repo "$repo"
security find-certificate -c "$identity" -p "$one" | openssl x509 -noout -enddate | sed 's/notAfter=/The certificate is valid until /'
