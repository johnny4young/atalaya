#!/bin/bash
# Builds dist/Atalaya.app for this Mac. Usage: scripts/bundle.sh [board.json]
# A board given here is what the app shows the first time, before GitHub answers.
# With UNIVERSAL=1 it runs on Apple Silicon and Intel, and with UPDATES=1 it installs new versions.
set -euo pipefail
cd "$(dirname "$0")/.."
data="${1:-}"
[ -z "$data" ] || [ -s "$data" ] || { echo "no data at $data" >&2; exit 1; }
target="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app="dist/Atalaya.app"
mkdir -p "$app/Contents/MacOS"
# A new file instead of an overwrite: macOS kills a running app whose signed binary changes.
rm -f "$app/Contents/MacOS/atalaya"
if [ -n "${UNIVERSAL:-}" ]; then
  built=()
  for arch in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --locked --release --package atalaya --target "$arch"
    built+=("$target/$arch/release/atalaya")
  done
  lipo -create "${built[@]}" -output "$app/Contents/MacOS/atalaya"
else
  cargo build --locked --release --package atalaya
  cp "$target/release/atalaya" "$app/Contents/MacOS/atalaya"
fi
rm -rf "$app/Contents/Resources"
mkdir -p "$app/Contents/Resources"
cp assets/atalaya.icns LICENSE "$app/Contents/Resources/"
[ ! -s dist/THIRD-PARTY.html ] || cp dist/THIRD-PARTY.html "$app/Contents/Resources/"
if [ -n "$data" ]; then
  cp "$data" "$app/Contents/Resources/board.json"
  # Texts and pictures live next to the board.
  for part in details images; do
    [ ! -d "$(dirname "$data")/$part" ] || cp -R "$(dirname "$data")/$part" "$app/Contents/Resources/$part"
  done
fi
rm -rf "$app/Contents/Frameworks"
updates=""
if [ -n "${UPDATES:-}" ]; then
  key="$(tr -d '[:space:]' < packaging/update-key.txt)"
  sparkle="$(scripts/updater.sh)"
  mkdir "$app/Contents/Frameworks"
  cp -R "$sparkle/Sparkle.framework" "$app/Contents/Frameworks/"
  cp "$sparkle/LICENSE" "$app/Contents/Resources/LICENSE-Sparkle"
  # Its services are for apps in a sandbox, and the headers for compiling.
  for part in XPCServices Headers PrivateHeaders Modules; do
    rm -rf "$app/Contents/Frameworks/Sparkle.framework/$part" "$app/Contents/Frameworks/Sparkle.framework/Versions/B/$part"
  done
  updates="<key>SUFeedURL</key><string>https://github.com/johnny4young/atalaya/releases/latest/download/appcast-macos.xml</string>
<key>SUPublicEDKey</key><string>$key</string>
<key>SUEnableAutomaticChecks</key><true/>
<key>SUVerifyUpdateBeforeExtraction</key><true/>"
fi
# Sparkle stops reading at a hyphen, and takes 0.1.0-rc.1 for 0.1.0.
cat > "$app/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Atalaya</string>
<key>CFBundleIdentifier</key><string>io.github.johnny4young.atalaya</string>
<key>CFBundleExecutable</key><string>atalaya</string>
<key>CFBundleIconFile</key><string>atalaya</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>${version/-/}</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>CFBundleDevelopmentRegion</key><string>en</string>
<key>CFBundleLocalizations</key><array><string>en</string><string>es</string></array>
<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
<key>NSHighResolutionCapable</key><true/>
$updates
</dict></plist>
P
scripts/sign.sh - "$app"
echo "$app"
