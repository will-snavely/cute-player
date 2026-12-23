#!/usr/bin/env bash
# Build cute-player.exe for Windows from Linux/WSL (needs: sudo apt install mingw-w64).
#   scripts/build-windows.sh               build it
#   scripts/build-windows.sh /mnt/c/...    build it and copy it there
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
rustup target add "$target" >/dev/null
cargo build --release --target "$target" -p cute-player-cli
exe="target/$target/release/cute-player.exe"
echo "built $exe"
if [ $# -ge 1 ]; then
  mkdir -p "$1"
  cp "$exe" "$1/"
  echo "copied to $1"
fi
