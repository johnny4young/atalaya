#!/bin/bash
# Checks on macOS that dist/Atalaya.app replaces itself with a newer version, and refuses one
# signed by someone else. It opens the app. The key, the address and the versions are invented.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
app="$work/Atalaya.app"
id="io.github.johnny4young.atalaya.try$$"
running=()
forget() {
  defaults delete "$id" 2> /dev/null || true
  rm -rf "$HOME/Library/Caches/$id" "$HOME/Library/HTTPStorages/$id"
}
# The bash of a Mac takes an empty list for a variable never set.
trap 'kill ${running[@]+"${running[@]}"} 2> /dev/null || true; forget; rm -rf "$work"' EXIT
fail() {
  echo "$1" >&2
  cat "$work/asked" "$work/said" >&2
  log show --last 5m --style compact --predicate 'process == "Autoupdate" OR subsystem CONTAINS "parkle"' | tail -n 40 >&2
  exit 1
}
port=8099
mkdir -p "$work/next/dist" "$work/next/scripts" "$work/next/packaging" "$work/home"
cp "$root"/scripts/{sign,disk,feed}.sh "$root/scripts/ed25519.swift" "$work/next/scripts/"
cp "$root/Cargo.toml" "$work/next/"
# Any 32 bytes are a private half.
UPDATE_KEY="$(head -c 32 /dev/urandom | base64)"
export UPDATE_KEY
"$work/next/scripts/feed.sh" --public > "$work/next/packaging/update-key.txt"

cp -R "$root/dist/Atalaya.app" "$app"
plist="$app/Contents/Info.plist"
plutil -replace CFBundleIdentifier -string "$id" "$plist"
plutil -replace SUPublicEDKey -string "$(cat "$work/next/packaging/update-key.txt")" "$plist"
plutil -replace SUFeedURL -string "http://localhost:$port/appcast-macos.xml" "$plist"
plutil -replace SUAutomaticallyUpdate -bool true "$plist"
plutil -replace NSAppTransportSecurity -json '{"NSAllowsLocalNetworking":true}' "$plist"
plutil -replace CFBundleVersion -string 0.0.1 "$plist"
"$root/scripts/sign.sh" - "$app" 2> /dev/null

# The next version, packed and announced by the scripts of a release.
cp -R "$app" "$work/next/dist/"
plutil -replace CFBundleVersion -string 99.0.0 "$work/next/dist/Atalaya.app/Contents/Info.plist"
"$root/scripts/sign.sh" - "$work/next/dist/Atalaya.app" 2> /dev/null
sed -i '' 's/^version = .*/version = "99.0.0"/' "$work/next/Cargo.toml"
"$work/next/scripts/disk.sh"
site="$work/next/dist/release"
echo none > "$site/Atalaya-99.0.0-windows-x86_64-setup.exe"
"$work/next/scripts/feed.sh"
sed -i '' "s,https://github.com/.*/,http://localhost:$port/," "$site/appcast-macos.xml"
python3 -m http.server "$port" --bind localhost --directory "$site" 2> "$work/asked" &
running+=($!)
: > "$work/said"
# The app asks as soon as it opens, and until the next day it does not ask again.
for _ in $(seq 60); do
  ! curl --silent --fail --output /dev/null "http://localhost:$port/appcast-macos.xml" || break
  sleep 1
done

# Opens the app, waits until it has the next version ready or refuses it, and closes it.
# Leaves in `found` the version there after.
update() {
  : > "$work/asked"
  ATALAYA_HOME="$work/home" "$app/Contents/MacOS/atalaya" > "$work/said" 2>&1 &
  local pid=$! tries=0
  running+=("$pid")
  until grep -q 'GET .*\.dmg.* 200' "$work/asked"; do
    sleep 1
    tries=$((tries + 1))
    [ "$tries" -lt 120 ] || fail "it did not download anything"
  done
  # It extracts and verifies with these two. Done when neither has run for a while.
  local quiet=0
  for _ in $(seq 180); do
    sleep 1
    quiet=$((quiet + 1))
    ! pgrep -qf "(hdiutil|gktool) .*$id" || quiet=0
    [ "$quiet" -lt 8 ] || break
  done
  kill "$pid"
  wait "$pid" 2> /dev/null || true
  # What replaces the app ends by itself, or was never there.
  for _ in $(seq 120); do
    sleep 1
    pgrep -qf "Autoupdate .*$id" || break
  done
  found="$(plutil -extract CFBundleVersion raw "$plist")"
}

mv "$site/Atalaya-99.0.0-macos.dmg" "$work/good.dmg"
{ cat "$work/good.dmg"; echo changed; } > "$site/Atalaya-99.0.0-macos.dmg"
update
[ "$found" = 0.0.1 ] || fail "it installed what nobody signed"
echo "refused the one with another signature"
forget
cp "$work/good.dmg" "$site/Atalaya-99.0.0-macos.dmg"
update
[ "$found" = 99.0.0 ] || fail "it stayed in $found"
codesign --verify --deep --strict "$app"
echo "updated itself"
