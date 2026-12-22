#!/usr/bin/env bash
# linux-packages.sh — pack the staged executable (scripts/build-app.sh) as
# .deb, .rpm and AppImage under src-tauri/target/release/bundle/.
#
# Usage:  scripts/linux-packages.sh
#
# Not `cargo tauri bundle`: on Linux it always adds WebKitGTK and GTK, as
# package dependencies and inside the AppImage, and this app uses neither.
#
# Environment:
#   LINUX_REPOS=publish        the .deb and .rpm register the package
#                              repositories (#2001, docs/linux-repos.md) and
#                              the .rpm is signed with LINUX_REPO_PRIVATE_KEY.
#   TAURI_SIGNING_PRIVATE_KEY  also writes each package's updater signature
#                              (`.sig`, docs/auto-update.md); needs tauri-cli.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
BINARY=$ROOT/src-tauri/target/release/tauri-explorer
OUT=$ROOT/src-tauri/target/release/bundle
NFPM_URL=https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_x86_64.tar.gz
NFPM_SHA=494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15
LINUXDEPLOY_URL=https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
LINUXDEPLOY_SHA=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d

[[ -x $BINARY ]] || { echo "linux-packages: run scripts/build-app.sh first" >&2; exit 1; }
VERSION=$(sed -nE 's/^ *"version": *"([^"]+)".*/\1/p' "$ROOT/package.json" | head -n1)

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

fetch() { # url sha256 destination
  curl --fail --silent --show-error --location --retry 3 -o "$3" "$1"
  echo "$2  $3" | sha256sum --check --quiet
}
fetch "$NFPM_URL" "$NFPM_SHA" "$work/nfpm.tar.gz"
tar -xzf "$work/nfpm.tar.gz" -C "$work" nfpm
fetch "$LINUXDEPLOY_URL" "$LINUXDEPLOY_SHA" "$work/linuxdeploy.AppImage"
chmod +x "$work/linuxdeploy.AppImage"

rm -rf -- "$OUT/deb" "$OUT/rpm" "$OUT/appimage"
mkdir -p "$OUT/deb" "$OUT/rpm" "$OUT/appimage"

# Paths in the configuration are relative to the repository root.
cd "$ROOT"
repositories=
if [[ ${LINUX_REPOS:-} == publish ]]; then
  repositories=--repositories
  export RPM_KEY_FILE=$work/rpm-key.asc
  (umask 077; printf '%s\n' "${LINUX_REPO_PRIVATE_KEY:?}" > "$RPM_KEY_FILE")
fi
pack() { # format destination
  node scripts/nfpm-config.mjs "$1" $repositories > "$work/$1.yaml"
  "$work/nfpm" package --config "$work/$1.yaml" --packager "$1" --target "$2"
}
pack deb "$OUT/deb/tauri-explorer_${VERSION}_amd64.deb"
pack rpm "$OUT/rpm/tauri-explorer-${VERSION}-1.x86_64.rpm"

# NO_STRIP: keep the symbol table that readable panic backtraces need (#1682).
# Extracted rather than mounted, since CI runners have no FUSE.
cp src-tauri/icons/128x128@2x.png "$work/tauri-explorer.png"
NO_STRIP=true ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 \
  LDAI_OUTPUT="$OUT/appimage/tauri-explorer_${VERSION}_amd64.AppImage" \
  "$work/linuxdeploy.AppImage" --appdir "$work/AppDir" \
  --executable "$BINARY" \
  --desktop-file packaging/tauri-explorer.desktop \
  --icon-file "$work/tauri-explorer.png" \
  --output appimage

packages=("$OUT"/deb/*.deb "$OUT"/rpm/*.rpm "$OUT"/appimage/*.AppImage)
if [[ -n ${TAURI_SIGNING_PRIVATE_KEY:-} ]]; then
  for package in "${packages[@]}"; do cargo tauri signer sign "$package"; done
fi
ls -l "${packages[@]}"
