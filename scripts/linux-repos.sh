#!/usr/bin/env bash
# linux-repos.sh — signed APT and RPM repositories for the release packages
# (#2001, docs/linux-repos.md).
#
# Usage:
#   scripts/linux-repos.sh prepare
#     Prints mode=skip or mode=publish. For publish, also exports the public
#     signing key to packaging/linux-repos/keys/, where
#     src-tauri/tauri.linux-repos.conf.json bundles it into the packages.
#   scripts/linux-repos.sh build <deb> <rpm> <site-dir>
#     Writes the static site: <site-dir>/apt and <site-dir>/rpm.
#
# LINUX_REPO_KEY (repository variable) is the signing key's fingerprint and the
# switch: unset, packages ship without a repository, as before. Set, a missing
# or different LINUX_REPO_PRIVATE_KEY (secret, ASCII-armored, no passphrase)
# fails the release; nothing is ever published unsigned.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
die() { echo "::error::$* (docs/linux-repos.md)" >&2; exit 1; }

# Uses a throwaway keyring holding exactly the configured key.
import_key() {
  [[ $LINUX_REPO_KEY =~ ^[0-9A-F]{40}$ ]] \
    || die "LINUX_REPO_KEY must be a 40-digit uppercase fingerprint without spaces"
  [[ -n ${LINUX_REPO_PRIVATE_KEY:-} ]] || die "LINUX_REPO_KEY is set but LINUX_REPO_PRIVATE_KEY is not"
  GNUPGHOME=$(mktemp -d)
  export GNUPGHOME
  trap 'gpgconf --kill all 2>/dev/null || true; rm -rf -- "$GNUPGHOME"' EXIT
  gpg --batch --quiet --import <<<"$LINUX_REPO_PRIVATE_KEY" || die "LINUX_REPO_PRIVATE_KEY is not a usable key"
  gpg --batch --list-secret-keys "$LINUX_REPO_KEY" >/dev/null 2>&1 \
    || die "LINUX_REPO_PRIVATE_KEY is not the key LINUX_REPO_KEY names"
}

sign() { gpg --batch --yes --quiet --pinentry-mode error --local-user "$LINUX_REPO_KEY" --digest-algo SHA256 "$@"; }

prepare() {
  if [[ -z ${LINUX_REPO_KEY:-} ]]; then
    echo "::warning::LINUX_REPO_KEY is not set; the .deb and .rpm will not update through apt or dnf (docs/linux-repos.md)" >&2
    echo "mode=skip"
    return
  fi
  import_key
  sign --output /dev/null --detach-sign "$0" \
    || die "the signing key cannot sign; it must have no passphrase and not be expired"
  local keys="$ROOT/packaging/linux-repos/keys"
  mkdir -p "$keys"
  gpg --batch --yes --output "$keys/tauri-explorer.gpg" --export "$LINUX_REPO_KEY"
  gpg --batch --yes --armor --output "$keys/tauri-explorer.asc" --export "$LINUX_REPO_KEY"
  echo "mode=publish"
}

build_apt() {
  local deb=$1 apt=$2 dist index sum
  dist=dists/stable
  index=$dist/main/binary-amd64
  mkdir -p "$apt/pool/main" "$apt/$index/by-hash/SHA512"
  cp -- "$deb" "$apt/pool/main/"
  (
    cd "$apt"
    apt-ftparchive packages pool > "$index/Packages"
    gzip -9nk "$index/Packages"
    # Pages' CDN can serve a new Release beside a cached old index; apt then
    # fetches the index by its strongest hash instead of failing on the mismatch.
    for file in "$index/Packages" "$index/Packages.gz"; do
      sum=$(sha512sum "$file")
      cp -- "$file" "$index/by-hash/SHA512/${sum%% *}"
    done
    apt-ftparchive \
      -o APT::FTPArchive::Release::Origin="Tauri Explorer" \
      -o APT::FTPArchive::Release::Label="Tauri Explorer" \
      -o APT::FTPArchive::Release::Suite=stable \
      -o APT::FTPArchive::Release::Codename=stable \
      -o APT::FTPArchive::Release::Architectures=amd64 \
      -o APT::FTPArchive::Release::Components=main \
      -o APT::FTPArchive::Release::Acquire-By-Hash=yes \
      release "$dist" > Release.new
    mv Release.new "$dist/Release"
    sign --clearsign --output "$dist/InRelease" "$dist/Release"
    sign --armor --detach-sign --output "$dist/Release.gpg" "$dist/Release"
  )
}

build_rpm() {
  local rpm=$1 repo=$2 db
  # dnf checks the package's own signature too (gpgcheck=1). The Tauri bundler
  # makes it (TAURI_SIGNING_RPM_KEY); refuse a package it did not sign.
  db=$GNUPGHOME/rpmdb
  mkdir -p "$db"
  gpg --batch --armor --export "$LINUX_REPO_KEY" > "$GNUPGHOME/public.asc"
  rpmkeys --dbpath "$db" --import "$GNUPGHOME/public.asc"
  rpmkeys --dbpath "$db" --checksig "$rpm" | grep -q 'signatures OK$' \
    || die "$(basename "$rpm") is not signed by $LINUX_REPO_KEY"
  mkdir -p "$repo"
  cp -- "$rpm" "$repo/"
  createrepo_c --quiet "$repo"
  sign --armor --detach-sign --output "$repo/repodata/repomd.xml.asc" "$repo/repodata/repomd.xml"
}

build() {
  local deb=$1 rpm=$2 site=$3
  [[ -n ${LINUX_REPO_KEY:-} ]] || die "LINUX_REPO_KEY is not set"
  [[ -f $deb && -f $rpm ]] || die "expected one .deb and one .rpm"
  [[ ! -e $site ]] || die "$site already exists"
  import_key
  mkdir -p "$site"
  site=$(cd "$site" && pwd -P)
  build_apt "$(realpath -- "$deb")" "$site/apt"
  build_rpm "$(realpath -- "$rpm")" "$site/rpm"
}

case "${1:-} $#" in
  "prepare 1") prepare ;;
  "build 4") build "$2" "$3" "$4" ;;
  *) echo "Usage: $0 prepare | build <deb> <rpm> <site-dir>" >&2; exit 2 ;;
esac
