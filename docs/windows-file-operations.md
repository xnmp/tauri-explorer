# Windows file operations: what they cost and what may replace them (#2578)

An audit of the Windows paths in `explorer-platform/src/files/`, started by a
4 GB build folder on a USB hard disk that took seven minutes to recycle and
then failed. Arke does the same in an instant. It is AGPL-3.0 and we are MIT,
so this work used only the fact that it renames items into the Recycle Bin's
folder. The code here follows Microsoft's documentation and the published
description of the bin's record files; none of Arke's source was opened for it.

## Findings

| Operation | Path | Work it does | Verdict |
| --- | --- | --- | --- |
| Recycle | `windows_recycle.rs`, else `windows_restore.rs` (`IFileOperation`) | By rename: one listing of the tree and one rename. By the Shell: several calls for each entry | **Fixed here** |
| Restore | `windows_restore.rs` (`IFileOperation::MoveItem`) | One Shell operation per item | Worth little: the Shell puts a large folder back quickly, and it also asks about names in use |
| Purge, empty the bin | `windows_purge.rs`, else `windows_restore.rs` (`IFileOperation`) | By ourselves: as "delete for good". By the Shell: several calls for each entry inside | **Replaced** (#2599): it took 11 to 14 times the time of our own removal |
| Delete for good | `windows_removal.rs`: `NtCreateFile` relative to the open folder and POSIX deletion, on up to 8 threads where the drive does not seek | One listing per folder, one open and removal per entry | Already native |
| Copy | `windows_copy.rs` (`CopyFileExW`) per file, on several threads on solid-state storage; `copy_session/` | One open, copy and close per file, which any way of copying needs. `CopyFileExW` clones on ReFS and keeps streams and attributes | Already native; nothing to gain without losing metadata |
| Move, rename | `MoveFileExW` with no flags (`publication.rs`), copy and delete across volumes | One call for a whole tree on one volume | Already native |
| List the bin | `trash_inventory.rs`, with original names from the Shell | Several Shell property reads for each item at the top of the bin; what is in a folder does not count. Not measured | Left as it is |
| Seek penalty, folder reads, watchers | `parallel_io.rs`, `native_directory/windows.rs`, `ReadDirectoryChangesW` | Handle-based; asked once per operation | Already native |

## Measured

On GitHub's `windows-latest` runner (virtual solid-state disk, Defender's
state as the runner has it), three rounds each. A spinning disk was not
available; there, the cost of each entry is a seek, so the gap grows with the
tree. Repeat with `cargo test -p explorer-platform --lib recycle_speed --
--ignored --nocapture`.

| | Shell | Ours |
| --- | --- | --- |
| Recycle a folder of 17,000 files | 1,500-1,600 ms | 57-113 ms |
| Recycle 200 files one by one | 1,740-1,800 ms | 204-320 ms |
| Restore the folder | 600-790 ms | |
| Purge the folder from the bin | 7,730-7,980 ms | 587-693 ms, as "delete for good" outside the bin |
| Purge the 200 files | 1,840-1,880 ms | |

Purging by ourselves came later (#2599), measured on a slower runner of the same kind:

| | Shell | Ours |
| --- | --- | --- |
| Purge the folder from the bin | 5,180-5,220 ms | 900-1,000 ms, as "delete for good" beside it (960-1,120 ms) |
| Purge the 200 files | 1,650-1,680 ms | 190-200 ms |

## Why the reported delete failed

`0x80270021` is `COPYENGINE_E_ACCESS_DENIED_SRC`. The likely course, not
reproduced: a process held something in the folder open (a build folder is
also what an indexer or a virus scanner visits), so the Shell could not move the
folder as one and went through it item by item, which took the minutes, until
one item was refused. It then reported a failure after having changed
something, which we rightly call uncertain. The rename does not have this
state: with a file open inside it fails at once with nothing changed, and only
then is the Shell asked, as for everything else.

## Recycling by rename: what it demands

`X:\$Recycle.Bin\<SID>` holds `$Rxxxxxx.ext`, the item, and `$Ixxxxxx.ext`, a
record with its size, time and original path (version 2,
`recycle_record.rs`). The order is: check, write the record and flush it,
rename. If it ends between the steps, the item is in its old place and the
Shell does not list the lone record. A failed rename takes its record back.
The item cannot be anywhere else, because a rename within a volume is one step
of NTFS.

The Shell does it instead, with nothing changed on the disk, for:

- a network share, a removable drive, a file system other than NTFS, a
  `subst` drive, or a volume whose bin the Shell has not made yet;
- a bin that is turned off (`NukeOnDelete`), has unknown settings or is under a
  policy, or that the item would overfill;
- a user who asked Windows to confirm each deletion;
- cloud placeholders, links and mounted volumes: the item itself, a folder
  above it, or (except links, which go along unfollowed) anything in it;
- a system file, and a folder marked system or read-only, as known folders are,
  or one that holds such a folder;
- a program or library that runs, or a folder with one in it: Windows would
  rename it, and the Shell refuses to delete it;
- names that end in a dot or a space or name a device (`nul`), and paths of 260 characters or more,
  counted both where the item is and where it would be in the bin, since the
  Shell could not bring them back;
- anything the file system refuses to open or rename, such as a file in use.

Known limits: the size of what the bin holds is asked once for a batch and
counted from there, so another program filling the bin meanwhile can take it
over its limit by that much; the Shell evicts old items at its next deletion.

A folder with a file in use inside still goes to the Shell, since it is not
ours to refuse what the Shell may manage. The failure described above can
therefore still happen to such a folder: #2606.

`test_support/windows_recycle.rs` has a test for each of these. In the one
that everything stands on, a separate PowerShell process finds the item in the
Shell's own Recycle Bin folder and brings it back with the menu's Restore.

## Purging by ourselves: what it demands

`windows_purge.rs` (#2599) removes an item with the removal that "delete for
good" uses, then its record, then tells the Shell. In that order an interrupted
purge leaves the item listed, since the Shell lists a record as long as its item
exists; it can be purged again, or brought back with what is left of it.

It takes only an item that is certainly one: named `$R…`, at the top of this
user's own bin on a fixed NTFS drive, not a link or a cloud placeholder, with an
`$I…` file of the same name that holds a version 2 record. The Shell purges
everything else as before. Links in a folder are removed, never followed.

A file in use inside ends the purge with an error that says so. The Shell is not
asked then: it would stop at the same file.

`test_support/windows_purge.rs` asks the Shell in a separate process what it
still lists.

Nothing else measured here is slow enough to be worth leaving the Shell for.
