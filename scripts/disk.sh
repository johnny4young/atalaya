#!/bin/bash
# Packs dist/Atalaya.app into a .dmg in dist/release. It compiles nothing.
# SIGN_IDENTITY signs both, and NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER notarize.
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app="dist/Atalaya.app"
[ -z "${SIGN_IDENTITY:-}" ] || codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
codesign --verify --strict "$app"
disk="$(mktemp -d)"
trap 'rm -rf "$disk"' EXIT
cp -R "$app" "$disk/"
ln -s /Applications "$disk/Applications"
mkdir -p dist/release
dmg="dist/release/Atalaya-$version-macos.dmg"
hdiutil create -quiet -ov -volname Atalaya -srcfolder "$disk" -format UDZO "$dmg"
if [ -n "${SIGN_IDENTITY:-}" ]; then
  codesign --timestamp --sign "$SIGN_IDENTITY" "$dmg"
  xcrun notarytool submit "$dmg" --wait --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER"
  xcrun stapler staple "$dmg"
fi
