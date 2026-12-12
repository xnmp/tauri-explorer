# #2109: deleting on an rclone Google Drive mount refused staging

**Symptom.** Delete on `~/GDrive/...` (an `rclone mount`): "Permission
denied: Deletion staging directory is not a fresh private directory".

**Cause.** Permanent deletion captures an item by renaming it into a fresh
`.tauri-delete-*` folder made with mode 0700, then `verify_container` checks
the folder is owned by us with no group/other bits. rclone's VFS ignores the
requested mode and reports every directory with its fixed `--dir-perms`
(0755 by default), so the check could never pass. GVfs already skipped
staging for the same class of reason (#1508): remote FUSE inodes are
in-memory node numbers and the staging mkdir and rename are remote calls, so
the capture proves no object identity.

**Fix.** `Mount::is_remote_fuse` (GVfs or `fuse.rclone`) selects
`Capture::InPlace` in `permanent_delete::capture_for`, reusing the shipped
GVfs path (version and birth checks at the selected name, then removal).
Test: `only_remote_fuse_mounts_select_in_place_removal`.

**Residual.** Other filesystems that ignore Unix modes (vfat/exFAT/NTFS
mounts with a `umask`) can fail the same staging check. They have stable
local identities, so they were not moved to in-place removal here.
