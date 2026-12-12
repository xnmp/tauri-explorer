# #2128 / #2127: a new symlink looked like a copy

**Symptom.** Right-click → Create Symlink "seems to just copy the file".

**Cause.** The backend made a real symlink (`file_ops.rs`, `Request::Symlink`;
receipt test `symlink_command_returns_the_link_path_and_link_metadata`). The
UI hid it: `EntrySymlinkBadge` and `FileItem` showed the link badge only for
non-directories, so a folder link was an identical folder with the target's
contents; and the link was named `name.ext - Link`, which dropped the
extension, so a file link got the generic icon and no longer opened with the
target's app.

**Fix.** `domain/symlink.ts`: `symlinkName` keeps the extension
(`song - Link.mp3`), `iconEntry` makes a file link wear its target's icon and
colour even when its own name differs. The badge shows for folder links too.
The mock `create_symlink` now reports a folder link as a directory, like the
backend.

**Lesson.** When a user says an operation "did something else", check the
real filesystem result before debugging the backend: here the operation was right and the
presentation erased the difference.
