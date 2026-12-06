#!/usr/bin/env bash
# Links (default) or copies the addon into a Godot 4.6+ project.
# Usage: scripts/install.sh <path/to/godot/project> [--copy]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
project="${1:?usage: install.sh <godot project dir> [--copy]}"
mode="${2:-}"
[[ -f "$project/project.godot" ]] || { echo "error: $project has no project.godot" >&2; exit 1; }
[[ -f "$root/addons/x360_receiver/bin/libx360w_godot.dylib" ]] || "$root/scripts/build.sh" release

mkdir -p "$project/addons"
dest="$project/addons/x360_receiver"
if [[ -e "$dest" || -L "$dest" ]]; then
  echo "error: $dest already exists" >&2; exit 1
fi
if [[ "$mode" == "--copy" ]]; then
  cp -R "$root/addons/x360_receiver" "$dest"
  echo "copied addon to $dest"
else
  ln -s "$root/addons/x360_receiver" "$dest"
  echo "linked $dest -> $root/addons/x360_receiver"
fi
echo "Next: open the project, Project > Project Settings > Plugins, enable 'Xbox 360 Wireless Receiver'."
