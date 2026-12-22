#!/bin/sh
# The signing key leaves with the package's files, on removal as well as on
# purge, and a source without its key breaks `apt update`. So both drop it.
set -e
case "$1" in
  remove | purge) rm -f /etc/apt/sources.list.d/tauri-explorer.sources ;;
esac
