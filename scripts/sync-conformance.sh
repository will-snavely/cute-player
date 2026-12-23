#!/usr/bin/env bash
# Copy cute's conformance cases into conformance/.
#   scripts/sync-conformance.sh [ref]      from GitHub (default: main)
#   CUTE_DIR=../cute scripts/sync-conformance.sh   from a local checkout
set -euo pipefail
cd "$(dirname "$0")/.."
ref="${1:-main}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if [ -n "${CUTE_DIR:-}" ]; then
  src="$CUTE_DIR"
  commit="$(git -C "$src" rev-parse HEAD)"
else
  git clone --quiet --depth 1 --branch "$ref" https://github.com/will-snavely/cute.git "$tmp/cute"
  src="$tmp/cute"
  commit="$(git -C "$src" rev-parse HEAD)"
fi

rm -f conformance/*.yaml
cp "$src"/conformance/*.yaml "$src"/conformance/README.md conformance/
echo "$commit" > conformance/SOURCE
echo "conformance/ now matches cute $commit ($(ls conformance/*.yaml | wc -l) cases)"
