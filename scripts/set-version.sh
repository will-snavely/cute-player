#!/usr/bin/env bash
# Set the version in every manifest (and the lock files): see RELEASING.md.
#   scripts/set-version.sh 0.2.0
set -euo pipefail
cd "$(dirname "$0")/.."
v="${1:?usage: scripts/set-version.sh VERSION}"
v="${v#v}"
if ! [[ "$v" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  # The Windows installer (MSI) takes only plain numbers.
  echo "a version is three numbers, like 0.2.0" >&2
  exit 1
fi
for f in crates/*/Cargo.toml app/src-tauri/Cargo.toml; do
  # The package's own version: the first `version = ` line, in [package].
  sed -i "0,/^version = \".*\"$/s//version = \"$v\"/" "$f"
done
sed -i "0,/^  \"version\": \".*\",$/s//  \"version\": \"$v\",/" app/src-tauri/tauri.conf.json
(cd app && npm version "$v" --no-git-tag-version --allow-same-version >/dev/null)
cargo update --workspace --quiet
scripts/check-version.sh "$v"
