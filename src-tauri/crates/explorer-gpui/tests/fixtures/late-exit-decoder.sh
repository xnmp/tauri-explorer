#!/bin/sh
# A decoder that closes its output, then exits a moment later, as ffmpeg
# does after its last write: with 1 when an argument names "fail", else 0
# (model::video::ffmpeg tests).
exec >&-
sleep 0.3
case "$*" in *fail*) exit 1 ;; esac
exit 0
