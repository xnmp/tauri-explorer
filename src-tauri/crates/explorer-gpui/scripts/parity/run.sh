#!/usr/bin/env bash
# One command for the GPUI vs WebView visual-parity harness (#2022).
#
#   scripts/parity/run.sh                 build both release binaries, capture every scene, write the report
#   scripts/parity/run.sh --no-build      reuse the binaries already in $PARITY_TARGET
#   scripts/parity/run.sh --only a,b      capture only these scenes (merged into the run's runs.json)
#   scripts/parity/run.sh --dry-run       the safety dry run alone (GPUI for 5 s, one capture)
#   PARITY_CLEAN=1 scripts/parity/run.sh  delete $PARITY_TARGET afterwards
#
# Outputs screenshots/feat/gpui-migration/parity/<date>/ (report.html, img/, scores.json).
# See README.md for the safety rules this enforces.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
crate="$(cd "$here/../.." && pwd)"
repo="$(cd "$crate/../../.." && pwd)"
target="${PARITY_TARGET:-$repo/target-parity}"
out="${PARITY_OUT:-$repo/screenshots/feat/gpui-migration/parity/$(date +%F)}"

for tool in cage grim wtype dbus-run-session gcc wayland-scanner pkg-config uv; do
  command -v "$tool" >/dev/null || { echo "parity: missing $tool" >&2; exit 2; }
done

build=1
args=()
for a in "$@"; do
  case "$a" in
    --no-build) build=0 ;;
    *) args+=("$a") ;;
  esac
done

if [[ $build == 1 ]]; then
  # The WebView release binary needs the custom-protocol feature, or it is a
  # dev binary that dials localhost:1420.
  (cd "$crate" && CARGO_TARGET_DIR="$target/gpui" nice -n 19 cargo build --release)
  (cd "$repo" && bun install && nice -n 19 bun run build)
  (cd "$repo/src-tauri" && CARGO_TARGET_DIR="$target/tauri" nice -n 19 cargo build --release --features tauri/custom-protocol)
fi

webview="$target/tauri/release/tauri-explorer"
gpui="$target/gpui/release/explorer-gpui"
mkdir -p "$out"

# The harness itself needs the caller's environment for exactly one thing:
# the read-only `hyprctl clients -j` leak monitor. Every child it starts gets
# an allow-listed environment instead (sandbox.py).
status=0
uv run --no-project --with pillow --with numpy \
  python3 "$here/run_parity.py" --webview "$webview" --gpui "$gpui" --out "$out" "${args[@]}" || status=$?
# 3 = safety abort: stop here. 1 = some scenes failed: still build the report.
if [[ $status -ne 0 && $status -ne 1 ]]; then
  exit "$status"
fi

if [[ " ${args[*]} " != *" --dry-run "* ]]; then
  findings=()
  [[ -f "$out/findings.json" ]] && findings=(--findings "$out/findings.json")
  uv run --no-project --with pillow --with numpy python3 "$here/compare.py" "$out" "${findings[@]}"
  rm -rf "$out/raw"
fi

if [[ "${PARITY_CLEAN:-0}" == 1 ]]; then
  rm -rf "$target"
fi

exit "$status"
