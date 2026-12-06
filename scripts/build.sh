#!/usr/bin/env bash
# Builds the GDExtension and copies it into the addon.
#
# Usage: scripts/build.sh [release|debug|universal]   (default: release)
#   release    optimized build for this Mac's architecture
#   debug      unoptimized build for this Mac's architecture
#   universal  optimized x86_64 + arm64 builds merged with lipo (what gets committed;
#              needs: rustup target add x86_64-apple-darwin aarch64-apple-darwin)
set -euo pipefail
cd "$(dirname "$0")/.."

lib=libx360w_godot.dylib
bin_dir=addons/x360_receiver/bin
mode="${1:-release}"

# Strip local absolute paths (cargo registry, toolchain, checkout) from panic
# messages in the binary, since bin/ is committed.
export RUSTFLAGS="${RUSTFLAGS:-} \
--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=crates \
--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=rustup \
--remap-path-prefix=$PWD=."

mkdir -p "$bin_dir"
case "$mode" in
  release)
    cargo build -p x360w-godot --release
    cp "target/release/$lib" "$bin_dir/"
    ;;
  debug)
    cargo build -p x360w-godot
    cp "target/debug/$lib" "$bin_dir/"
    ;;
  universal)
    targets=(x86_64-apple-darwin aarch64-apple-darwin)
    for t in "${targets[@]}"; do
      cargo build -p x360w-godot --release --target "$t"
    done
    lipo -create -output "$bin_dir/$lib" \
      "target/x86_64-apple-darwin/release/$lib" \
      "target/aarch64-apple-darwin/release/$lib"
    ;;
  *)
    echo "usage: $0 [release|debug|universal]" >&2
    exit 2
    ;;
esac
echo "built $mode -> $bin_dir/$lib ($(lipo -archs "$bin_dir/$lib"))"
