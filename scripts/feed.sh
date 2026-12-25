#!/bin/bash
# Writes in dist/release what the installed apps read to find a new version, with its packages
# signed. UPDATE_KEY is the private half of packaging/update-key.txt.
# With --check it only says whether both halves match, and with --public it shows the other half.
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -n "${UPDATE_KEY:-}" ] || { echo "no UPDATE_KEY: scripts/update-key.sh keeps it in the repository" >&2; exit 1; }
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 077
# OpenSSL wants each half after the name of its algorithm.
printf '\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20' > "$work/private"
printf '%s' "$UPDATE_KEY" | base64 --decode >> "$work/private"
[ "$(wc -c < "$work/private")" -eq 48 ] || { echo "UPDATE_KEY is not a key of Sparkle 2" >&2; exit 1; }
if [ "$(uname -s)" = Darwin ]; then
  half() { scripts/ed25519.swift public; }
  sign() { scripts/ed25519.swift sign "$1"; }
else
  half() { openssl pkey -inform DER -in "$work/private" -pubout -outform DER | tail -c 32 | base64; }
  sign() {
    openssl pkeyutl -sign -keyform DER -inkey "$work/private" -rawin -in "$1" -out "$work/signature"
    base64 < "$work/signature" | tr -d '\n'
  }
fi
own="$(half)"
[ "${1:-}" != --public ] || { echo "$own"; exit 0; }
public="$(tr -d '[:space:]' < packaging/update-key.txt)"
[ -n "$public" ] || { echo "packaging/update-key.txt is empty: scripts/update-key.sh writes it" >&2; exit 1; }
[ "$own" = "$public" ] || { echo "UPDATE_KEY is not the other half of packaging/update-key.txt" >&2; exit 1; }
[ "${1:-}" != --check ] || exit 0

feed() {
  local system="$1" file="$2" rest="$3" item="$4" signature
  [ -s "dist/release/$file" ] || { echo "no $file to announce" >&2; exit 1; }
  signature="$(sign "dist/release/$file")"
  cat > "dist/release/appcast-$system.xml" <<X
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
<channel>
<title>Atalaya</title>
<item>
<title>$version</title>
<pubDate>$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')</pubDate>
<sparkle:version>$version</sparkle:version>
<sparkle:shortVersionString>$version</sparkle:shortVersionString>
$item
<enclosure url="https://github.com/johnny4young/atalaya/releases/download/v$version/$file"
 length="$(($(wc -c < "dist/release/$file")))" type="application/octet-stream"
 sparkle:edSignature="$signature"$rest/>
</item>
</channel>
</rss>
X
}
feed macos "Atalaya-$version-macos.dmg" "" \
  "<sparkle:minimumSystemVersion>12.0</sparkle:minimumSystemVersion>"
feed windows "Atalaya-$version-windows-x86_64-setup.exe" \
  ' sparkle:os="windows-x64" sparkle:installerArguments="/SILENT /SP- /NOICONS /RELAUNCH=1"' ""
