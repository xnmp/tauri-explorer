# #2108, #2374: nothing could be copied to an rclone Google Drive

**Symptom.** Paste into `~/GDrive` (an `rclone mount`): "Invalid argument (os
error 22)".

**Cause.** Every copy is staged and published with
`renameat2(RENAME_NOREPLACE)`. rclone's FUSE server has no `rename2`, so the
kernel answers `EINVAL` for any rename with flags.

**Fix.** `Directory::rename_new`: when the exclusive rename is unsupported, claim
the name with an exclusive create and rename over the claim (ADR 0018,
amendment). `rename_noreplace` and copy publication use it. Journaled moves keep
`rename_to`, whose capability probe refuses such a filesystem before it starts.

**Reproducing.** `rclone mount` needs no account: mount a local folder and run the
ignored test `copies_and_renames_work_without_exclusive_rename` as its comment
says. tmpfs and ext4 cannot show this failure.
