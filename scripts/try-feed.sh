#!/bin/bash
# Signs invented packages with a key made for it, and checks the signature as the apps do.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/scripts" "$work/packaging" "$work/dist/release"
cp "$root/scripts/feed.sh" "$root/scripts/ed25519.swift" "$work/scripts/"
cp "$root/Cargo.toml" "$work/"
cd "$work"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
# Any 32 bytes are a private half.
UPDATE_KEY="$(head -c 32 /dev/urandom | base64)"
export UPDATE_KEY
scripts/feed.sh --public > packaging/update-key.txt
# OpenSSL wants it after the name of its algorithm.
{ printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00'; base64 --decode < packaging/update-key.txt; } > public
! scripts/feed.sh 2> /dev/null || { echo "it announced packages that are not there" >&2; exit 1; }
echo mac > "dist/release/Atalaya-$version-macos.dmg"
echo windows > "dist/release/Atalaya-$version-windows-x86_64-setup.exe"
scripts/feed.sh
for package in "macos Atalaya-$version-macos.dmg" "windows Atalaya-$version-windows-x86_64-setup.exe"; do
  signature="$(sed -n 's/.*edSignature="\([^"]*\)".*/\1/p' "dist/release/appcast-${package%% *}.xml")"
  if [ "$(uname -s)" = Darwin ]; then
    scripts/ed25519.swift verify "dist/release/${package#* }" "$signature"
  else
    printf '%s' "$signature" | base64 --decode > signature
    openssl pkeyutl -verify -pubin -keyform DER -inkey public -rawin -in "dist/release/${package#* }" -sigfile signature
  fi
done
! UPDATE_KEY="$(head -c 32 /dev/urandom | base64)" scripts/feed.sh --check 2> /dev/null || { echo "it took another key" >&2; exit 1; }
