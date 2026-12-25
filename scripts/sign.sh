#!/bin/bash
# Signs an app and the updater inside it. Usage: scripts/sign.sh <identity> <app>
# The identity `-` is none: it runs on this Mac, and others ask before opening it.
set -euo pipefail
identity="$1"
app="$2"
options=(--force --sign "$identity")
[ "$identity" = "-" ] || options+=(--options runtime --timestamp)
sparkle="$app/Contents/Frameworks/Sparkle.framework"
# From the inside out: each signature covers the ones before.
if [ -d "$sparkle" ]; then
  codesign "${options[@]}" "$sparkle/Versions/B/Autoupdate"
  codesign "${options[@]}" "$sparkle/Versions/B/Updater.app"
  codesign "${options[@]}" "$sparkle"
fi
codesign "${options[@]}" "$app"
codesign --verify --deep --strict "$app"
