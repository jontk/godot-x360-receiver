#!/usr/bin/env bash
# Runs the headless GDExtension integration test with the given Godot binary.
# Usage: scripts/ci/godot-test.sh <path/to/Godot>
set -euo pipefail
godot="${1:?path to Godot binary}"
cd "$(dirname "$0")/../.."
# First run imports the project (registers the extension); its exit code is not meaningful.
"$godot" --headless --path tests/godot --import >/dev/null 2>&1 || true
out="$("$godot" --headless --path tests/godot -s res://test_injection.gd 2>&1)"
echo "$out"
grep -q "^PASS: 0 failure(s)" <<<"$out"
