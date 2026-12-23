#!/usr/bin/env bash
# install-tauri-cli.sh: Tauri's released `cargo-tauri` binary for a CI runner.
# `cargo install tauri-cli` took 5 to 10 minutes of every packaging job (#2306).
# Pinned by checksum: release.yml runs it with the updater signing key. To move
# to another version, take the asset digests from the tauri-cli release page.
set -euo pipefail
version=2.13.1
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) asset=x86_64-unknown-linux-gnu.tgz sha=a7ce5f42f83c7c6d943b64497969a36d496ca7a10f5be1c4e231e4c29684a245 ;;
  Darwin-arm64) asset=aarch64-apple-darwin.zip sha=226c0e0983c7f94df459997f673a8a118c63771b0175f6acf5a21b9307f2f468 ;;
  MINGW*-x86_64 | MSYS*-x86_64) asset=x86_64-pc-windows-msvc.zip sha=b4ecddd30c3150e0c9ca829a2b65d8c56e03adfb94bb9bb2437cafb2c0b32f3c ;;
  *) echo "no pinned tauri-cli for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL --retry 5 --retry-all-errors -o "$work/$asset" \
  "https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v$version/cargo-tauri-$asset"
if command -v sha256sum >/dev/null; then sum=(sha256sum); else sum=(shasum -a 256); fi
(cd "$work" && echo "$sha  $asset" | "${sum[@]}" -c -)
bin=${CARGO_HOME:-$HOME/.cargo}/bin
mkdir -p "$bin"
# Windows' Git Bash has no unzip, and its GNU tar reads no zips; Windows' own does.
case "$asset" in
  *.tgz) tar -xzf "$work/$asset" -C "$bin" ;;
  *windows*) (cd "$bin" && "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -xf "$(cygpath -w "$work/$asset")") ;;
  *) unzip -oq "$work/$asset" -d "$bin" ;;
esac
cargo tauri --version
