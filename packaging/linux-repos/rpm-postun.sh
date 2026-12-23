# $1 is the number of versions left installed: 0 on removal, 1 on upgrade.
if [ "$1" = 0 ]; then
  rm -f /etc/yum.repos.d/tauri-explorer.repo
fi
