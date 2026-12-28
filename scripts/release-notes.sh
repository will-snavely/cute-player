#!/usr/bin/env bash
# Print one version's notes from CHANGELOG.md (its section, without the
# heading). Fails if there is no section for it.
#   scripts/release-notes.sh v0.2.0
set -euo pipefail
cd "$(dirname "$0")/.."
v="${1:?usage: scripts/release-notes.sh VERSION}"
v="${v#v}"
notes=$(awk -v head="## [$v]" '
  /^## / { if (on) exit; if (index($0, head) == 1) { on = 1; next } }
  /^\[[^]]*\]: / { next }  # the link list at the bottom
  on { print }
' CHANGELOG.md)
if [ -z "${notes//[[:space:]]/}" ]; then
  echo "CHANGELOG.md has no notes for $v" >&2
  exit 1
fi
printf '%s\n' "$notes"
