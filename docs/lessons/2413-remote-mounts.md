# #2413: an open folder on a remote mount never showed the other machine's changes

**Symptom.** A file made on the far side of an `rclone mount` appeared only
after F5, and sometimes not even then.

**Cause.** Two caches in a row. The kernel's inotify reports what this machine
does through the mount, never what the other one does. rclone in turn serves
listings from its own cache (`--dir-cache-time`, 5 minutes by default), so an
app that reads again still gets the old listing.

**Fix.** The folder watch (`model::watch`) also lists each watched folder on a
remote mount (`files::is_remote_mount`) every 5 s, and announces it only when it
differs from the last look. The announcement is an ordinary change, so *when* to
rescan stays with `domain::refresh` and no view knows about remote folders. The
other end is the mount's: keep its listing cache under 5 s.

**Tried first and wrong.** Announcing remote folders on a timer. Every tick
would also have read the folder previews and Git status again. Folder tiles
keep their ordinary watch only, or a screen of them would be listed each time.

**Automatic Git work.** Measured through `rclone mount` over a real `sshd` with a
30 ms round trip, on this repository: `git status` over 100 s (0.26 s locally),
a recursive watch's walk of its folders over 20 s, and a `.git` probe in each of
200 listed folders over 20 s, on top of 0.4 s for the listing. None of the three runs on
a remote mount now, and the Source Control panel says so instead of starting a
scan at every change. Thumbnails stayed: a 2 MB photo takes 0.5 s in the
background and holds nothing up.

**Also found.** An SDK 4 package without a web frontend passed its manifest
check but could not be installed: the archive had to hold exactly four files.

**Reproducing.** `rclone mount` needs no account: `tests/watch_remote.rs` mounts
a local folder (`cargo nextest run --test watch_remote --run-ignored all`).
