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
trap 'kill "${running[@]}" 2> /dev/null || true; forget; rm -rf "$work"' EXIT
port=8099
mkdir -p "$work/next/dist" "$work/next/scripts" "$work/next/packaging" "$work/home"
openssl genpkey -algorithm ed25519 -outform DER -out "$work/private"
UPDATE_KEY="$(tail -c 32 "$work/private" | base64)"
export UPDATE_KEY
openssl pkey -inform DER -in "$work/private" -pubout -outform DER | tail -c 32 | base64 > "$work/next/packaging/update-key.txt"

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
cp "$root"/scripts/{sign,disk,feed}.sh "$work/next/scripts/"
cp "$root/Cargo.toml" "$work/next/"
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

# Opens the app, gives it time to download, closes it and says which version is there after.
update() {
  : > "$work/asked"
  ATALAYA_HOME="$work/home" "$app/Contents/MacOS/atalaya" > "$work/said" 2>&1 &
  local pid=$! tries=0
  running+=("$pid")
  until grep -q 'GET .*\.dmg.* 200' "$work/asked"; do
    sleep 1
    tries=$((tries + 1))
    [ "$tries" -lt 40 ] || { echo "it did not download anything" >&2; cat "$work/asked" "$work/said" >&2; exit 1; }
  done
  # Extracting and verifying.
  sleep 8
  kill "$pid"
  wait "$pid" 2> /dev/null || true
  for _ in $(seq 15); do
    sleep 1
    [ "$(plutil -extract CFBundleVersion raw "$plist" 2> /dev/null)" != 99.0.0 ] || break
  done
  plutil -extract CFBundleVersion raw "$plist"
}

mv "$site/Atalaya-99.0.0-macos.dmg" "$work/good.dmg"
{ cat "$work/good.dmg"; echo changed; } > "$site/Atalaya-99.0.0-macos.dmg"
[ "$(update)" = 0.0.1 ] || { echo "it installed what nobody signed" >&2; exit 1; }
echo "refused the one with another signature"
forget
cp "$work/good.dmg" "$site/Atalaya-99.0.0-macos.dmg"
found="$(update)"
[ "$found" = 99.0.0 ] || { echo "it stayed in $found" >&2; exit 1; }
codesign --verify --deep --strict "$app"
echo "updated itself"
