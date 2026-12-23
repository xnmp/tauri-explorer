#!/usr/bin/env bash
# One command for the GPUI vs WebView visual-parity harness (#2022).
#
#   scripts/parity/run.sh                         build both release binaries, capture every scene, write the report
#   scripts/parity/run.sh --no-build              reuse the binaries already in $PARITY_TARGET
#   scripts/parity/run.sh --only a,b              capture only these scenes (PARITY_OUT=<earlier run> merges into it)
#   scripts/parity/run.sh --dry-run               the safety dry run alone (GPUI for 5 s, one capture)
#   scripts/parity/run.sh --compare-to F.json     also print each scene's delta against an earlier scores.json
#   scripts/parity/run.sh --summary-to DIR        also copy the run's scores.json (and findings.json) into DIR
#   scripts/parity/run.sh --copy-to DIR           also copy the whole run (report and images) into DIR
#   PARITY_CLEAN=1 scripts/parity/run.sh          delete the build output in $PARITY_TARGET afterwards (reports stay)
#
# Runs go to $PARITY_TARGET/reports/<timestamp>/ (target-parity/ is
# gitignored), or $PARITY_OUT. Commit only a summary (--summary-to): the
# repository's screenshot hook wants every committed PNG read, so full image
# sets stay out of git unless a copy is asked for (--copy-to).
# See README.md for the safety rules this enforces.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
crate="$(cd "$here/../.." && pwd)"
repo="$(cd "$crate/../../.." && pwd)"
target="${PARITY_TARGET:-$repo/target-parity}"
out="${PARITY_OUT:-$target/reports/$(date +%F-%H%M%S)}"

for tool in cage grim wtype dbus-run-session bwrap gcc wayland-scanner pkg-config uv; do
  command -v "$tool" >/dev/null || { echo "parity: missing $tool" >&2; exit 2; }
done

build=1
compare_to=""
summary_to=""
copy_to=""
args=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) build=0 ;;
    --compare-to) compare_to="$(realpath "$2")"; shift ;;
    --summary-to) summary_to="$2"; shift ;;
    --copy-to) copy_to="$2"; shift ;;
    *) args+=("$1") ;;
  esac
  shift
done

# A partial run in a fresh folder scores only its scenes: copying that over
# a committed summary would drop the others. Rerun scenes into an earlier
# run's folder instead (PARITY_OUT), whose other results it merges with.
if [[ -n "$summary_to" && " ${args[*]} " == *" --only "* && -z "${PARITY_OUT:-}" ]]; then
  echo "parity: --summary-to with --only needs PARITY_OUT=<an earlier run's folder> (it merges)" >&2
  exit 2
fi

if [[ $build == 1 ]]; then
  # The WebView release binary needs the custom-protocol feature, or it is a
  # dev binary that dials localhost:1420. e2e-hooks only adds
  # env-gated delays (the held clipboard paste of the paste-progress scene).
  (cd "$crate" && CARGO_TARGET_DIR="$target/gpui" nice -n 19 cargo build --release --features parity-hold)
  (cd "$repo" && bun install && nice -n 19 bun run build)
  (cd "$repo/src-tauri" && CARGO_TARGET_DIR="$target/tauri" nice -n 19 cargo build --release --features tauri/custom-protocol,e2e-hooks)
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
  extra=()
  [[ -f "$out/findings.json" ]] && extra+=(--findings "$out/findings.json")
  [[ -n "$compare_to" ]] && extra+=(--compare-to "$compare_to")
  uv run --no-project --with pillow --with numpy python3 "$here/compare.py" "$out" "${extra[@]}"
  rm -rf "$out/raw"
  if [[ -n "$summary_to" ]]; then
    mkdir -p "$summary_to"
    cp "$out/scores.json" "$summary_to/"
    [[ -f "$out/findings.json" ]] && cp "$out/findings.json" "$summary_to/"
  fi
  if [[ -n "$copy_to" ]]; then
    mkdir -p "$copy_to"
    cp -r "$out/." "$copy_to/"
  fi
fi
echo "run: $out"

if [[ "${PARITY_CLEAN:-0}" == 1 ]]; then
  # The build output only: the reports are the run's record.
  rm -rf "$target/gpui" "$target/tauri"
fi

exit "$status"
