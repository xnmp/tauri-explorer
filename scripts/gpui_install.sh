#!/usr/bin/env bash
# Build the newest development version (branch dev) and install it, on
# Linux and macOS. Windows: gpui_install.ps1.
#
#   scripts/gpui_install.sh                 build the branch's tip and install it
#   scripts/gpui_install.sh --source DIR    build from an existing checkout instead
#   scripts/gpui_install.sh --replace       install it in place of the WebView app
#   scripts/gpui_install.sh --restore       put the backed-up WebView app back
#
# By default the shell is a separate install beside the WebView app, which it
# leaves alone: ~/.local/bin/tauri-explorer-gpui (Linux) or
# ~/Applications/tauri-explorer-gpui (macOS), both bare executables that
# self-update does not touch. The two share settings and history.
#
# --replace swaps the WebView app's executable instead, so every launcher (menu
# entry, Dock, file-chooser portal, `tauri-explorer` on PATH) opens the GPUI
# shell. The first such install keeps the WebView executable beside it as
# `<name>.webview`, which --restore puts back. With no WebView install, it goes
# to ~/.local/bin/tauri-explorer or ~/Applications/tauri-explorer.
#
# Needs git and rustup (the crate pins its toolchain); Linux also needs the
# ALSA, xkbcommon-x11 and Vulkan libraries (Ubuntu: libasound2-dev
# libxkbcommon-x11-dev libvulkan1; Arch: alsa-lib libxkbcommon-x11 vulkan-icd-loader),
# and macOS needs Xcode (its Metal compiler; the Command Line Tools have none).
set -euo pipefail

BRANCH=dev
REPO_URL=https://github.com/xnmp/tauri-explorer.git
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/tauri-explorer-gpui"
source_dir=""
restore=0
replace=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --source) source_dir="$(cd "$2" && pwd)"; shift ;;
    --replace) replace=1 ;;
    --restore) restore=1 ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "gpui_install: unknown option $1" >&2; exit 2 ;;
  esac
  shift
done

os="$(uname -s)"
case "$os" in
  Linux|Darwin) ;;
  *) echo "gpui_install: $os is not supported here; on Windows run scripts/gpui_install.ps1" >&2; exit 1 ;;
esac

# The WebView app's executable, if it is installed.
webview_target() {
  if [[ $os == Darwin ]]; then
    local app
    for app in /Applications/tauri-explorer.app "$HOME/Applications/tauri-explorer.app"; do
      [[ -x "$app/Contents/MacOS/tauri-explorer" ]] && { echo "$app/Contents/MacOS/tauri-explorer"; return; }
    done
  else
    local bin
    bin="$(command -v tauri-explorer 2>/dev/null || true)"
    # An AppImage replaces itself on update and is not an executable to swap.
    [[ -n "$bin" && "$bin" != *.AppImage ]] && { readlink -f "$bin"; return; }
  fi
}

# Run with sudo only when the target's folder is not ours to write.
as_owner() {
  if [[ -w "$(dirname "$target")" ]]; then "$@"; else sudo "$@"; fi
}

if [[ $os == Darwin ]]; then bin_dir="$HOME/Applications"; else bin_dir="$HOME/.local/bin"; fi
if [[ $replace == 1 || $restore == 1 ]]; then
  target="$(webview_target || true)"
  [[ -n "$target" ]] || target="$bin_dir/tauri-explorer"
else
  target="$bin_dir/tauri-explorer-gpui"
fi
backup="$target.webview"

# macOS checks a bundle's signature at launch; a swapped executable needs the
# bundle re-signed ad hoc.
resign() {
  if [[ $os == Darwin && "$target" == *.app/Contents/MacOS/* ]]; then
    as_owner codesign --force --deep --sign - "${target%/Contents/MacOS/*}"
  fi
}

if [[ $restore == 1 ]]; then
  [[ -f "$backup" ]] || { echo "gpui_install: no WebView backup at $backup" >&2; exit 1; }
  as_owner mv -f "$backup" "$target"
  resign
  echo "Restored the WebView app at $target."
  exit 0
fi

# The source: an existing checkout, or a cached clone reset to the branch tip.
if [[ -z "$source_dir" ]]; then
  source_dir="$CACHE/src"
  if [[ -d "$source_dir/.git" ]]; then
    git -C "$source_dir" fetch --depth 1 origin "$BRANCH"
    git -C "$source_dir" reset --hard FETCH_HEAD
  else
    mkdir -p "$CACHE"
    git clone --depth 1 --branch "$BRANCH" --single-branch "$REPO_URL" "$source_dir"
  fi
fi
crate="$source_dir/src-tauri/crates/explorer-gpui"
[[ -f "$crate/Cargo.toml" ]] || { echo "gpui_install: $source_dir has no GPUI crate (is it on $BRANCH?)" >&2; exit 1; }
echo "Building the GPUI shell at $(git -C "$source_dir" rev-parse --short HEAD 2>/dev/null || echo '?')..."
if [[ $os == Darwin && -x "$source_dir/scripts/ensure-metal.sh" ]]; then
  "$source_dir/scripts/ensure-metal.sh"
fi
(cd "$crate" && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$CACHE/target}" cargo build --release)
built="${CARGO_TARGET_DIR:-$CACHE/target}/release/explorer-gpui"
[[ -x "$built" ]] || { echo "gpui_install: the build produced no $built" >&2; exit 1; }

# Keep the WebView executable once; a later install replaces only the shell.
if [[ $replace == 1 && -f "$target" && ! -f "$backup" ]] && ! grep -aq "explorer-gpui" "$target" 2>/dev/null; then
  as_owner cp -p "$target" "$backup"
  echo "Kept the WebView app as $backup (scripts/gpui_install.sh --restore puts it back)."
fi
as_owner mkdir -p "$(dirname "$target")"
# install unlinks first, so a running copy keeps its old file.
as_owner install -m 755 "$built" "$target"
resign
echo "Installed the GPUI shell at $target. Restart any open GPUI windows."
[[ $replace == 1 ]] || exit 0

case "$target" in
  /usr/*) command -v pacman >/dev/null && echo "Note: a package upgrade (pacman) puts the released version back; rerun this script after one." ;;
esac
echo "Note: self-update installs the released version; turn off 'Install Updates Automatically' in Settings to keep this build."
