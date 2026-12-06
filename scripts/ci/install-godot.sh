#!/usr/bin/env bash
# Downloads the official macOS Godot build and prints the path to its binary.
# Usage: scripts/ci/install-godot.sh <version> <dest-dir>
set -euo pipefail
version="${1:?version, e.g. 4.6.3}"
dest="${2:?destination directory}"
url="https://github.com/godotengine/godot-builds/releases/download/${version}-stable/Godot_v${version}-stable_macos.universal.zip"
mkdir -p "$dest"
curl -fsSL "$url" -o "$dest/godot.zip"
unzip -q "$dest/godot.zip" -d "$dest"
echo "$dest/Godot.app/Contents/MacOS/Godot"
