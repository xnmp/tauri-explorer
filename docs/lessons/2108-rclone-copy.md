# #2108, #2374: nothing could be copied to an rclone Google Drive

**Symptom.** Paste into `~/GDrive` (an `rclone mount`): "Invalid argument (os
error 22)".

**Cause.** Every copy is staged and published with
`renameat2(RENAME_NOREPLACE)`. rclone's FUSE server has no `rename2`, so the
kernel answers `EINVAL` for any rename with flags.

**Fix.** `Directory::rename_new`: when the exclusive rename is unsupported, check
that the name is free and rename (ADR 0018, amendment). `rename_noreplace` and
copy publication use it. Journaled moves keep `rename_to`, whose capability probe
refuses such a filesystem before it starts.

**Tried first and wrong.** Claiming the name with an exclusive create and renaming
over the empty claim keeps the no-replace promise, and every unit test and the
first look at the mount agreed. Copying 150 files and comparing the *backend*
some seconds later showed 2 to 6 of them empty or missing: rclone uploads the
claim in the background, and that upload races the rename. A plain rename lost
none. On a caching mount, check what reached the backend, not what the mount
says.

**Reproducing.** `rclone mount` needs no account: mount a local folder and run the
ignored test `copies_and_renames_work_without_exclusive_rename` as its comment
says. tmpfs and ext4 cannot show this failure.

**Left as it is.** After a folder is copied, rclone cannot serve the files inside it
until it has uploaded them (about 5 s): opening one gives an I/O error or, with
`--vfs-cache-mode full`, wrong bytes. Any program that renames a folder with
pending uploads sees this, `mv` included. The uploaded files were correct in
every cache mode (rclone 1.60).
