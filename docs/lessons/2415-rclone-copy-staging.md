# #2415: copying a small file to an rclone Drive waited on Drive

**Symptom.** "Copying file..." for 20 to 30 s for a tiny file on a throttled
Google Drive mount.

**Cause.** Every copy was staged in a private directory in the destination. rclone
keeps file contents in its cache, but `mkdir` and `rmdir` are synchronous requests.

**Fix.** `StagedEntry::prepare_file`: on a remote mount a file is staged as a hidden
file beside its target. 150 copies went from 300 directory requests to none.

**Checking it.** `rclone_uploads_every_copied_file_whole` compares the *backend*
with what was copied; the mount alone cannot show a lost upload.

**Not ours.** With `--vfs-write-back 0s` rclone starts an upload the moment a file
is closed, and that upload races the rename: 60 of 150 files did not arrive whole
with the old staging, 63 with the new. At 1 s and at the default 5 s none were
lost (rclone 1.60).
