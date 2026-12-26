#!/usr/bin/env bash
# Signs a local .app with the "Hamnava Dev" certificate, so macOS keeps its
# permissions across rebuilds. Usage: scripts/mac-dev-sign.sh <path to .app>
set -euo pipefail
app="${1:?usage: mac-dev-sign.sh <path to .app>}"
entitlements="$(dirname "$0")/../src-tauri/Entitlements.plist"

# No -v: it hides self-signed certificates that codesign can still use.
if [[ "$(security find-identity -p codesigning)" != *'"Hamnava Dev"'* ]]; then
  echo 'No "Hamnava Dev" certificate in the keychain (see docs/releasing.md).' >&2
  exit 1
fi
codesign --force --deep --options runtime --entitlements "$entitlements" --sign "Hamnava Dev" "$app"
codesign --verify --strict "$app"
