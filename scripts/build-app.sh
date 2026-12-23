#!/usr/bin/env bash
# build-app.sh — build the released app's executable (the GPUI shell, ADR 0032)
# and stage it where the packagers look for it.
#
# Usage:  scripts/build-app.sh [rust-target-triple]
#
# The crate builds in its own workspace. Its executable is copied to
# src-tauri/target/[<triple>/]release/tauri-explorer[.exe], where
# `cargo tauri bundle` expects the app: on Windows and macOS that command then
# makes the installers from src-tauri/tauri.conf.json (name, identifier, icons,
# signing), so an installed copy of the WebView app updates in place.
# scripts/linux-packages.sh packs the same file on Linux.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
CRATE=$ROOT/src-tauri/crates/explorer-gpui
triple=${1:-}

[[ $(uname -s) == Darwin ]] && "$ROOT/scripts/ensure-metal.sh"

# One known target folder: the bundler looks beside the staged file.
unset CARGO_TARGET_DIR

(cd "$CRATE" && cargo build --release --locked --bin explorer-gpui ${triple:+--target "$triple"})

built=$CRATE/target/${triple:+$triple/}release
staged=$ROOT/src-tauri/target/${triple:+$triple/}release
suffix=
[[ -f $built/explorer-gpui.exe ]] && suffix=.exe
mkdir -p "$staged"
cp "$built/explorer-gpui$suffix" "$staged/tauri-explorer$suffix"
echo "Staged $staged/tauri-explorer$suffix"
