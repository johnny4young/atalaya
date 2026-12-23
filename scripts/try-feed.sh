#!/bin/bash
# Signs invented packages with a key made for it, and checks the signature as the apps do.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/scripts" "$work/packaging" "$work/dist/release"
cp "$root/scripts/feed.sh" "$work/scripts/"
cp "$root/Cargo.toml" "$work/"
cd "$work"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
openssl genpkey -algorithm ed25519 -outform DER -out private
openssl pkey -inform DER -in private -pubout -outform DER -out public
tail -c 32 public | base64 > packaging/update-key.txt
UPDATE_KEY="$(tail -c 32 private | base64)"
export UPDATE_KEY
! scripts/feed.sh 2> /dev/null || { echo "it announced packages that are not there" >&2; exit 1; }
echo mac > "dist/release/Atalaya-$version-macos.dmg"
echo windows > "dist/release/Atalaya-$version-windows-x86_64-setup.exe"
scripts/feed.sh
for package in "macos Atalaya-$version-macos.dmg" "windows Atalaya-$version-windows-x86_64-setup.exe"; do
  sed -n 's/.*edSignature="\([^"]*\)".*/\1/p' "dist/release/appcast-${package%% *}.xml" | base64 --decode > signature
  openssl pkeyutl -verify -pubin -keyform DER -inkey public -rawin -in "dist/release/${package#* }" -sigfile signature
done
openssl genpkey -algorithm ed25519 -outform DER -out other
! UPDATE_KEY="$(tail -c 32 other | base64)" scripts/feed.sh --check 2> /dev/null || { echo "it took another key" >&2; exit 1; }
