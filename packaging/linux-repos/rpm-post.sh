# Registers the DNF repository, so `dnf upgrade` updates the app (#2001).
# It holds only the newest version, so metadata cached for dnf's default 48
# hours would name a deleted package; and its outage must not fail other updates.
# An existing file is never rewritten: it may carry the user's `enabled=0`.
repo=/etc/yum.repos.d/tauri-explorer.repo
if [ -d "${repo%/*}" ] && [ ! -e "$repo" ]; then
  cat > "$repo" <<'EOF'
# Updates for Tauri Explorer, added by its package. To stop them, set
# enabled=0; package upgrades keep that choice.
[tauri-explorer]
name=Tauri Explorer
baseurl=https://xnmp.github.io/tauri-explorer/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
metadata_expire=1h
skip_if_unavailable=1
gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-tauri-explorer
EOF
  chmod 644 "$repo"
fi
