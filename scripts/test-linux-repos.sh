#!/usr/bin/env bash
# test-linux-repos.sh — installs, upgrades and removes packages through the
# repositories scripts/linux-repos.sh builds, on clean systems (#2001).
#
# Usage:
#   scripts/test-linux-repos.sh fixtures <dir>   Debian/Ubuntu with apt-utils,
#     createrepo-c, gnupg, jq and rpm: builds 1.0.0 and 2.0.0 stand-in packages
#     carrying the real maintainer scripts and files of
#     src-tauri/tauri.linux-repos.conf.json, signed by a throwaway key, and a
#     repository site for each version.
#   scripts/test-linux-repos.sh apt|dnf <dir>    root on a disposable system:
#     changes its package sources.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
CONFIG=$ROOT/src-tauri/tauri.linux-repos.conf.json
fail() { echo "FAIL: $*" >&2; exit 1; }
step() { echo "== $*"; }

# Copies the overlay's extra files for one package format into a staged root.
stage() {
  local format=$1 root=$2 target source
  mkdir -p "$root/usr/bin"
  printf '#!/bin/sh\necho %s\n' "$3" > "$root/usr/bin/tauri-explorer"
  chmod 755 "$root/usr/bin/tauri-explorer"
  while IFS=$'\t' read -r target source; do
    install -Dm644 "$ROOT/src-tauri/$source" "$root$target"
  done < <(jq -r ".bundle.linux.$format.files | to_entries[] | [.key, .value] | @tsv" "$CONFIG")
}
hook() { echo "$ROOT/src-tauri/$(jq -er ".bundle.linux.$1.$2" "$CONFIG")"; }

make_deb() {
  local version=$1 out=$2 root
  root=$(mktemp -d)
  chmod 755 "$root"
  stage deb "$root" "$version"
  mkdir "$root/DEBIAN"
  printf 'Package: tauri-explorer\nVersion: %s\nArchitecture: amd64\nMaintainer: test <test@example.invalid>\nDescription: stand-in\n' \
    "$version" > "$root/DEBIAN/control"
  install -m755 "$(hook deb postInstallScript)" "$root/DEBIAN/postinst"
  install -m755 "$(hook deb postRemoveScript)" "$root/DEBIAN/postrm"
  dpkg-deb --root-owner-group --build "$root" "$out/tauri-explorer_${version}_amd64.deb" >/dev/null
  rm -rf "$root"
}

make_rpm() {
  local version=$1 out=$2 top
  top=$(mktemp -d)
  stage rpm "$top/stage" "$version"
  {
    printf 'Name: tauri-explorer\nEpoch: 1\nVersion: %s\nRelease: 1\nSummary: stand-in\nLicense: MIT\nBuildArch: x86_64\n' "$version"
    printf '%%description\nstand-in\n%%install\ncp -a %s/stage/. %%{buildroot}/\n' "$top"
    printf '%%post\n'; cat "$(hook rpm postInstallScript)"
    printf '%%postun\n'; cat "$(hook rpm postRemoveScript)"
    printf '%%files\n'; (cd "$top/stage" && find . -type f | sed 's/^\.//')
  } > "$top/tauri-explorer.spec"
  rpmbuild --quiet --target x86_64 --define "_topdir $top" --define "_build_id_links none" -bb "$top/tauri-explorer.spec"
  # rpm's default gpg path is the distribution's guess (Ubuntu: gpg2).
  rpmsign --define "__gpg $(command -v gpg)" --define "_gpg_name $LINUX_REPO_KEY" --addsign "$top"/RPMS/x86_64/*.rpm >/dev/null
  cp "$top"/RPMS/x86_64/*.rpm "$out/"
  rm -rf "$top"
}

fixtures() {
  local out=$1 version
  mkdir -p "$out"
  GNUPGHOME=$(mktemp -d)
  export GNUPGHOME
  gpg --batch --quiet --passphrase '' --quick-generate-key "Tauri Explorer test" rsa4096 sign never
  LINUX_REPO_KEY=$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }')
  LINUX_REPO_PRIVATE_KEY=$(gpg --batch --armor --export-secret-keys)
  export LINUX_REPO_KEY LINUX_REPO_PRIVATE_KEY
  "$ROOT/scripts/linux-repos.sh" prepare
  for version in 1.0.0 2.0.0; do
    mkdir -p "$out/$version"
    make_deb "$version" "$out/$version"
    make_rpm "$version" "$out/$version"
    "$ROOT/scripts/linux-repos.sh" build "$out/$version"/*.deb "$out/$version"/*.rpm "$out/$version/site"
  done
}

# Serves <dir>/<version>/site at the published address's place.
publish() { ln -sfn "$DIR/$1/site" /srv/tauri-explorer; }
expect_version() { [[ $(tauri-explorer) == "$1" ]] || fail "expected $1, running $(tauri-explorer)"; }

test_apt() {
  local list=/etc/apt/sources.list.d/tauri-explorer.sources key=/usr/share/keyrings/tauri-explorer.gpg
  export DEBIAN_FRONTEND=noninteractive
  # Only this repository matters here: the system's own would need a network,
  # and `apt upgrade` would spend its time on the rest of the system.
  mkdir /srv/system-sources
  find /etc/apt -type f \( -name '*.list' -o -name '*.sources' \) -exec mv -t /srv/system-sources {} +
  step "installing 1.0.0 registers the repository"
  apt-get install -y "$DIR/1.0.0/tauri-explorer_1.0.0_amd64.deb"
  grep -qx 'URIs: https://xnmp.github.io/tauri-explorer/apt' "$list" || fail "no repository registered"
  [[ -f $key ]] || fail "no signing key installed"
  expect_version 1.0.0

  sed -i 's|^URIs:.*|URIs: file:/srv/tauri-explorer/apt|' "$list"
  step "apt upgrade installs 2.0.0"
  cp -r "$DIR/2.0.0/site" /srv/tauri-explorer
  # A CDN may serve the plain index stale; apt must manage with by-hash alone.
  rm /srv/tauri-explorer/apt/dists/stable/main/binary-amd64/Packages*
  apt-get update --error-on=any
  apt-get upgrade -y
  expect_version 2.0.0
  grep -q '^URIs: file:' "$list" || fail "the upgrade rewrote the user's source"

  step "altered metadata is refused"
  cp -r "$DIR/1.0.0/site" /srv/altered
  sed -i 's|/srv/tauri-explorer/|/srv/altered/|' "$list"
  apt-get update --error-on=any
  sed -i 's/^Suite: stable/Suite: st4ble/' /srv/altered/apt/dists/stable/InRelease
  ! apt-get update --error-on=any || fail "apt accepted altered metadata"

  step "purge removes the source and the key"
  apt-get purge -y tauri-explorer
  [[ ! -e $list && ! -e $key ]] || fail "purge left repository files behind"
  apt-get update --error-on=any

  step "plain removal leaves a working apt too"
  apt-get install -y "$DIR/1.0.0/tauri-explorer_1.0.0_amd64.deb"
  apt-get remove -y tauri-explorer
  [[ ! -e $list ]] || fail "removal left a source without its key"
}

test_dnf() {
  local repo=/etc/yum.repos.d/tauri-explorer.repo key=/etc/pki/rpm-gpg/RPM-GPG-KEY-tauri-explorer
  # Only this repository matters here; Fedora's own need a network.
  local only=(--disablerepo='*' --enablerepo=tauri-explorer)
  step "installing 1.0.0 registers the repository"
  dnf install -y --disablerepo='*' "$DIR"/1.0.0/tauri-explorer-1.0.0-1.x86_64.rpm
  grep -qx 'baseurl=https://xnmp.github.io/tauri-explorer/rpm' "$repo" || fail "no repository registered"
  [[ -f $key ]] || fail "no signing key installed"
  expect_version 1.0.0

  sed -i 's|^baseurl=.*|baseurl=file:///srv/tauri-explorer/rpm|' "$repo"
  step "dnf upgrade installs 2.0.0"
  publish 2.0.0
  dnf upgrade -y --refresh "${only[@]}"
  expect_version 2.0.0
  grep -q '^baseurl=file:' "$repo" || fail "the upgrade rewrote the user's repository file"

  step "altered metadata is refused"
  cp -r "$DIR/2.0.0/site" /srv/altered
  echo '<!-- altered -->' >> /srv/altered/rpm/repodata/repomd.xml
  sed -i 's|/srv/tauri-explorer/|/srv/altered/|' "$repo"
  ! dnf makecache -y --refresh "${only[@]}" --setopt=tauri-explorer.skip_if_unavailable=0 \
    || fail "dnf accepted altered metadata"

  step "removal drops the repository and the key"
  dnf remove -y --disablerepo='*' tauri-explorer
  [[ ! -e $repo && ! -e $key ]] || fail "removal left repository files behind"
}

[[ $# == 2 ]] || { echo "Usage: $0 fixtures|apt|dnf <dir>" >&2; exit 2; }
DIR=$(realpath -m -- "$2")
case "$1" in
  fixtures) fixtures "$DIR" ;;
  apt | dnf) "test_$1"; echo "PASS: $1" ;;
  *) echo "Usage: $0 fixtures|apt|dnf <dir>" >&2; exit 2 ;;
esac
