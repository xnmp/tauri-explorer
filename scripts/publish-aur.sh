#!/usr/bin/env bash
# publish-aur.sh — push a release of tauri-explorer-bin to the AUR (#2001).
#
# Usage:  scripts/publish-aur.sh <version> <aur-clone>
#
# Runs on Arch as a non-root user (makepkg refuses root). <aur-clone> is a
# checkout of the AUR repository, with push access. The recipe is
# packaging/aur/ with the release's version and checksums; the package is built
# before it is pushed, so a release that does not repackage is never published.
# Does nothing when the AUR already has this recipe.
set -euo pipefail

VERSION=${1:?version} CLONE=${2:?AUR checkout}
RECIPE=$(cd "$(dirname "$0")/../packaging/aur" && pwd -P)
[[ $VERSION =~ ^[0-9]+(\.[0-9]+)+$ ]] || { echo "::error::unusable version '$VERSION'" >&2; exit 1; }

cd "$CLONE"
cp -- "$RECIPE/PKGBUILD" "$RECIPE/tauri-explorer-bin.install" .
sed -i "s/^pkgver=.*/pkgver=$VERSION/; s/^pkgrel=.*/pkgrel=1/" PKGBUILD
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export SRCDEST=$work BUILDDIR=$work PKGDEST=$work PKGEXT=.pkg.tar.zst
updpkgsums
makepkg --force --nodeps --noconfirm
bsdtar -tf "$work"/tauri-explorer-bin-*.pkg.tar.zst usr/bin/tauri-explorer >/dev/null
makepkg --printsrcinfo > .SRCINFO

git add PKGBUILD .SRCINFO tauri-explorer-bin.install
if git diff --cached --quiet; then
  echo "The AUR already has $VERSION."
  exit 0
fi
git commit -qm "Update to $VERSION"
git push origin HEAD:master
