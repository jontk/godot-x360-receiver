#!/usr/bin/env bash
# Builds the GDExtension and copies it into the addon.
# Usage: scripts/build.sh [debug|release]   (default: release)
set -euo pipefail
cd "$(dirname "$0")/.."
profile="${1:-release}"
# Strip local absolute paths (home dir, checkout) from panic messages in the
# binary, since bin/ is committed.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME/.cargo/registry/src=crates --remap-path-prefix=$HOME/.rustup=rustup --remap-path-prefix=$PWD=."
case "$profile" in
  release) cargo build -p x360w-godot --release ;;
  debug)   cargo build -p x360w-godot ;;
  *) echo "usage: $0 [debug|release]" >&2; exit 2 ;;
esac
dir="target/$profile"
mkdir -p addons/x360_receiver/bin
cp "$dir/libx360w_godot.dylib" addons/x360_receiver/bin/
echo "installed $dir/libx360w_godot.dylib -> addons/x360_receiver/bin/"
