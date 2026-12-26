#!/usr/bin/env bash
# Stage 0 of the macOS port: checks the Mac's toolchain, then builds the
# frontend and type-checks the workspace. Run from anywhere in the checkout.
set -euo pipefail

if [ "$(uname)" != "Darwin" ]; then
  echo "Run this on the Mac." >&2
  exit 1
fi

missing=0
need() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "MISSING: $1   ->   $2"
    missing=1
  fi
}
if ! xcode-select -p >/dev/null 2>&1; then
  echo "MISSING: Xcode Command Line Tools   ->   xcode-select --install"
  missing=1
fi
need cargo "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
need node "brew install node@22"
need cmake "brew install cmake"
need gh "brew install gh"
if [ "$missing" -ne 0 ]; then
  echo "Install the tools above, open a new terminal, and run this again."
  exit 1
fi

echo "== Machine =="
sw_vers
echo "arch: $(uname -m)"
rustc --version
echo "node $(node --version)   (needs 22 or newer)"
cmake --version | head -n 1
df -h "$HOME" | tail -n 1

if ! security find-identity -v -p codesigning | grep -q "Hamnava Dev"; then
  echo "NOTE: no 'Hamnava Dev' code-signing certificate yet (plan Task 1, Step 3)."
fi

root="$(git rev-parse --show-toplevel)"
echo "== Frontend =="
cd "$root/apps/hamnava-desktop"
npm ci
npm run build
echo "== Rust workspace =="
cd "$root"
cargo check --workspace --all-targets

echo
echo "OK. Next:"
echo "  1. cd apps/hamnava-desktop && npm run tauri -- dev    (first launch; note what breaks)"
echo "  2. cd tools/mac-spike && cargo run                     (the five checks)"
echo "  3. Record the results"
