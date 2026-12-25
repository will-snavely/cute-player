#!/usr/bin/env bash
# Build for Windows from Linux/WSL (needs: sudo apt install mingw-w64).
#   scripts/build-windows.sh                  cute-player.exe (the command line)
#   scripts/build-windows.sh --app            the desktop app too (needs Node.js)
#   scripts/build-windows.sh [--app] /mnt/c/...   and copy the result there
set -euo pipefail
cd "$(dirname "$0")/.."
app=0
if [ "${1:-}" = "--app" ]; then
  app=1
  shift
fi
target=x86_64-pc-windows-gnu
rustup target add "$target" >/dev/null
# Luau (script cues) is C++: link its runtime into the exe, so it doesn't
# need mingw's libstdc++-6.dll beside it. (Luau's build doesn't watch this:
# a build made without it needs `cargo clean -p mlua-sys --release --target
# x86_64-pc-windows-gnu` once.)
export CXXSTDLIB_x86_64_pc_windows_gnu="static:-bundle=stdc++"
cargo build --release --target "$target" -p cute-player-cli
built=("target/$target/release/cute-player.exe")
if [ "$app" = 1 ]; then
  (cd app && { [ -d node_modules ] || npm install --no-audit --no-fund; } && npm run build)
  # custom-protocol: serve the built page from inside the exe, not the dev server.
  cargo build --release --target "$target" -p cute-player-app --features tauri/custom-protocol
  # Built with mingw, the app loads WebView2 through this DLL: keep it beside the exe.
  built+=("target/$target/release/cute-player-app.exe" "target/$target/release/WebView2Loader.dll")
fi
printf 'built %s\n' "${built[@]}"
if [ $# -ge 1 ]; then
  mkdir -p "$1"
  cp "${built[@]}" "$1/"
  echo "copied to $1"
fi
