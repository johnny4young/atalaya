#!/bin/bash
# Makes the key that signs new versions, once, on the Mac of who publishes them. The private half
# stays in the Keychain and in the UPDATE_KEY secret of the repository, and is never shown; the
# public one goes to packaging/update-key.txt. Losing it leaves the installed apps without updates.
set -euo pipefail
cd "$(dirname "$0")/.."
keys="$(scripts/updater.sh)/bin/generate_keys"
# Installed apps only trust the key they came with, so another one never takes its place.
known="$(tr -d '[:space:]' < packaging/update-key.txt || true)"
if [ -n "$known" ] && [ "$("$keys" --account atalaya -p || true)" != "$known" ]; then
  echo "The Keychain of this Mac does not have the key of packaging/update-key.txt" >&2
  exit 1
fi
# It uses the key already there, if there is one.
"$keys" --account atalaya > /dev/null
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
"$keys" --account atalaya -x "$work/private" > /dev/null
gh secret set UPDATE_KEY --repo johnny4young/atalaya < "$work/private"
"$keys" --account atalaya -p > packaging/update-key.txt
echo "Commit packaging/update-key.txt"
