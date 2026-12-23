#!/bin/bash
# Builds dist/Atalaya.app. Usage: scripts/bundle.sh [board.json]
# A board given here is what the app shows the first time, before GitHub answers.
set -euo pipefail
cd "$(dirname "$0")/.."
data="${1:-}"
[ -z "$data" ] || [ -s "$data" ] || { echo "no data at $data" >&2; exit 1; }
cargo build --release --package atalaya
target="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
app="dist/Atalaya.app"
mkdir -p "$app/Contents/MacOS"
# A new file instead of an overwrite: macOS kills a running app whose signed binary changes.
rm -f "$app/Contents/MacOS/atalaya"
cp "$target/release/atalaya" "$app/Contents/MacOS/atalaya"
rm -rf "$app/Contents/Resources"
mkdir -p "$app/Contents/Resources"
if [ -n "$data" ]; then
  cp "$data" "$app/Contents/Resources/board.json"
  # Texts and pictures live next to the board.
  for part in details images; do
    [ ! -d "$(dirname "$data")/$part" ] || cp -R "$(dirname "$data")/$part" "$app/Contents/Resources/$part"
  done
fi
cat > "$app/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Atalaya</string>
<key>CFBundleIdentifier</key><string>io.github.johnny4young.atalaya</string>
<key>CFBundleExecutable</key><string>atalaya</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
codesign --force --sign - "$app"
echo "$app"
