#!/usr/bin/env bash
set -euo pipefail
required=("LICENSE" "SECURITY.md" "CODEOWNERS" "docs/threat-model.md")
missing=0
for f in "${required[@]}"; do
  if [[ ! -s "$f" ]]; then
    echo "missing or empty required file: $f" >&2
    missing=1
  fi
done
exit "$missing"
