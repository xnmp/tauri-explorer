#!/bin/sh
# Registers the APT repository, so `apt upgrade` updates the app (#2001).
# An existing file is never rewritten: it may carry the user's `Enabled: no`,
# or the one a distribution upgrade adds to third-party sources.
set -e
sources=/etc/apt/sources.list.d/tauri-explorer.sources
if [ "$1" = configure ] && [ -d "${sources%/*}" ] && [ ! -e "$sources" ]; then
  cat > "$sources" <<'EOF'
# Updates for Tauri Explorer, added by its package. To stop them, change
# "Enabled" to "no"; package upgrades keep that choice.
Enabled: yes
Types: deb
URIs: https://xnmp.github.io/tauri-explorer/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By: /usr/share/keyrings/tauri-explorer.gpg
EOF
  chmod 644 "$sources"
fi
