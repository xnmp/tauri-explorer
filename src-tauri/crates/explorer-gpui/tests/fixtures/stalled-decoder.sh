#!/bin/sh
# A decoder that never finishes, like ffmpeg probing a file on a stalled
# mount (model::video::ffmpeg tests).
exec sleep 30
