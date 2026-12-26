#!/usr/bin/env bash
# Runs the steps of .github/workflows/ci.yml on this machine and prints a
# summary. Keeps going after a failure. Pass step names to run only those.
# Written for bash 3.2, which macOS ships.
set -uo pipefail
cd "$(dirname "$0")/../.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
logs="$PWD/.ci-logs"
mkdir -p "$logs"
rm -f "$logs"/*.log
only=" $* "
summary=""
failed=0

step() {
  local name=$1 dir=$2 start status
  shift 2
  if [[ "$only" != "  " && "$only" != *" $name "* ]]; then return; fi
  echo "running $name ..."
  start=$SECONDS
  if (cd "$dir" && "$@") >"$logs/$name.log" 2>&1; then
    status=pass
  else
    status=FAIL
    failed=1
  fi
  summary+=$(printf '%-16s %s  %ss' "$name" "$status" "$((SECONDS - start))")$'\n'
}

app=apps/hamnava-desktop
step npm-ci "$app" npm ci
step frontend-build "$app" npm run build
step frontend-test "$app" npm test
step fmt . cargo fmt --all -- --check
step clippy . cargo clippy --all-targets --all-features --keep-going -- -D warnings
step check . cargo check --workspace --all-targets
step mcp-server . cargo build -p hamnava-mcp --features test-server --bin fake-mcp-server
step test . cargo test --workspace --all-features --no-fail-fast
step required-files . bash tools/ci/check_required_files.sh

echo
uname -sm
git log -1 --format='%h %s'
printf '%s' "$summary"
if [[ -f "$logs/test.log" ]]; then
  awk '/^test result/ { p += $4; f += $6; i += $8 }
    END { printf "rust tests: %d passed, %d failed, %d ignored\n", p, f, i }' "$logs/test.log"
fi
if [[ $failed -ne 0 ]]; then
  echo
  echo "First errors (full logs in .ci-logs/):"
  grep -hE '^test .*FAILED|^error|panicked at|FAIL |command not found' "$logs"/*.log | sort -u | head -40
fi
exit "$failed"
