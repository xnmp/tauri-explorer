# Windows folder threads: name entries in an open folder, never by path (#2444)

The first threaded delete for Windows went by path and held each folder open so
that nobody could rename it. Every test passed. A reviewer broke it twice:

- **`canonicalize` follows the last component.** A folder swapped for a junction
  after it was chosen resolved to the junction's target, whose contents were
  then deleted, and the delete reported success.
- **An open folder can still become a link.** `FSCTL_SET_REPARSE_POINT` turns an
  empty folder into a junction in place, whatever the share mode, so a path
  below a "held" folder can start to lead elsewhere (the class of
  CVE-2022-21658).

`windows_removal.rs` now opens every entry relative to its folder's handle with
`OBJ_DONT_REPARSE`, as the standard library does, and leaves whatever fails to
`remove_dir_all`. That looks the path up anew, so it runs only while the path
still names the folder that was opened: a build tool may have put a new one
there meanwhile, which the first version of the fallback deleted.

Also from this change:

- **`try_for_each` stops its own iterator only.** Nested ones on other threads
  run to the end, so one unreadable file was reported only after the folders
  beside it had been copied. This was in the Linux copy of #2433 too.
  `CopyState` holds the first failure, which every thread checks.
- **Opening a file is what costs on Windows.** `symlink_metadata` and
  `set_permissions` each open the file again. The folder's listing already has
  the kind and size, and `CopyFileExW` brings the attributes.
- **Check that the benchmark ran the code.** Some of GitHub's Windows disks
  report a seek penalty, so the first run timed one thread in both apps. Arke's
  library also starts with its fast copy off, which its own log showed. The
  figures in `docs/arke-performance-survey.md` correct for both.
- **A progress report of nothing still counts as one.** `CopyFileExW` calls back
  with 0 bytes first, and `ProgressTracker` then stays quiet for 100 ms, so a
  quick copy never showed a percentage. Only the GPUI suite on Windows saw it.
