#!/usr/bin/env bash
# Check that every manifest gives the same version (and that it is VERSION,
# if given: a release tag like v0.2.0 will do).
#   scripts/check-version.sh [VERSION]
set -euo pipefail
cd "$(dirname "$0")/.."
want="${1:-}"
want="${want#v}"
files=(crates/*/Cargo.toml app/src-tauri/Cargo.toml app/package.json app/src-tauri/tauri.conf.json)
bad=0
for f in "${files[@]}"; do
  case "$f" in
    *.toml) v=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$f" | head -1) ;;
    *.json) v=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$f" | head -1) ;;
  esac
  [ -n "$want" ] || want="$v"
  if [ "$v" != "$want" ]; then
    echo "$f has version ${v:-none}, not $want" >&2
    bad=1
  fi
done
if [ "$bad" = 0 ]; then
  echo "every manifest is at $want"
fi
exit "$bad"
