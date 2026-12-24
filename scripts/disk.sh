#!/bin/bash
# Packs dist/Atalaya.app into a .dmg in dist/release. It compiles nothing.
# SIGN_IDENTITY signs both, and NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER notarize.
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app="dist/Atalaya.app"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Asks Apple about a file, and says why when the answer is no.
notarize() {
  local key=(--key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER")
  local answer="$work/answer.json"
  xcrun notarytool submit "$1" "${key[@]}" --wait --timeout 30m --output-format json > "$answer" || true
  [ "$(plutil -extract status raw "$answer" 2> /dev/null)" != Accepted ] || return 0
  cat "$answer" >&2
  local id
  id="$(plutil -extract id raw "$answer" 2> /dev/null)" && xcrun notarytool log "$id" "${key[@]}" >&2
  echo "Apple did not notarize ${1##*/}" >&2
  return 1
}

if [ -n "${SIGN_IDENTITY:-}" ]; then
  scripts/sign.sh "$SIGN_IDENTITY" "$app"
  # The app carries its own answer: an update takes it out of the .dmg, and may open offline.
  ditto -c -k --keepParent "$app" "$work/Atalaya.zip"
  notarize "$work/Atalaya.zip"
  xcrun stapler staple "$app"
fi
codesign --verify --deep --strict "$app"
mkdir "$work/disk"
cp -R "$app" "$work/disk/"
ln -s /Applications "$work/disk/Applications"
mkdir -p dist/release
dmg="dist/release/Atalaya-$version-macos.dmg"
hdiutil create -quiet -ov -volname Atalaya -srcfolder "$work/disk" -format UDZO "$dmg"
if [ -n "${SIGN_IDENTITY:-}" ]; then
  codesign --timestamp --sign "$SIGN_IDENTITY" "$dmg"
  notarize "$dmg"
  xcrun stapler staple "$dmg"
fi
