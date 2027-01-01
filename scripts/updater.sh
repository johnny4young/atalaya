#!/bin/bash
# Leaves in dist/updater what installs new versions, and says where:
#   macOS    Sparkle, with its tools
#   Windows  WinSparkle (from Git Bash)
set -euo pipefail
cd "$(dirname "$0")/.."
case "$(uname -s)" in
  Darwin)
    name="Sparkle-2.11.2"
    url="https://github.com/sparkle-project/Sparkle/releases/download/2.11.2/$name.tar.xz"
    sum="5bf1bedbee125ed4de7fa2499969976ba5bd8e2a5bd0c2e3a6ad8757178ac528"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    name="WinSparkle-0.9.4"
    url="https://github.com/vslavik/winsparkle/releases/download/v0.9.4/$name.zip"
    sum="6037df37fc263bd1650a1c4949681a9d40ffe991d01f35892a406cb5d103c976"
    ;;
  *) echo "no updater for $(uname -s)" >&2; exit 1 ;;
esac
folder="dist/updater/$name"
if [ ! -d "$folder" ]; then
  mkdir -p dist/updater
  file="dist/updater/${url##*/}"
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 --output "$file" "$url"
  if command -v sha256sum > /dev/null; then found="$(sha256sum "$file")"; else found="$(shasum -a 256 "$file")"; fi
  [ "${found%% *}" = "$sum" ] || { rm -f "$file"; echo "$file is not the one expected" >&2; exit 1; }
  # Under another name until it is whole.
  rm -rf "$folder.part"
  mkdir "$folder.part"
  case "$file" in
    *.zip) 7z x -bso0 "-o$folder.part" "$file" ;;
    *) tar -xf "$file" -C "$folder.part" ;;
  esac
  # The zip has a folder inside.
  [ ! -d "$folder.part/$name" ] || { mv "$folder.part/$name" "$folder.inner"; rm -rf "$folder.part"; mv "$folder.inner" "$folder.part"; }
  mv "$folder.part" "$folder"
  for old in "dist/updater/${name%%-*}"-*; do
    [ "$old" = "$folder" ] || [ ! -d "$old" ] || rm -rf "$old"
  done
  rm "$file"
fi
echo "$folder"
