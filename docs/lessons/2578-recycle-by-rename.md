# #2578: recycling a large folder on Windows took minutes and could fail

A build folder of 17,000 files on a USB hard disk took seven minutes to recycle
and ended as "outcome is uncertain".

**Cause.** `IFileOperation` works through the whole tree, several calls for each
entry, so its time grows with the files and with every seek. A failure on the
way leaves an outcome nobody can state.

**Fix.** The item is renamed into the bin's own folder after its record is on
the disk (`windows_recycle.rs`). What cannot be proved safe goes to the Shell
with nothing changed. `docs/windows-file-operations.md` has the rules and the
measurements.

**Lessons.**

- The bin is a folder with a documented record format, but the Shell has rules
  beyond it: what counts as an extension (`1. some title` has none), names
  ending in a dot, paths of 260 characters below the bin's longer path, programs
  that run. Compare each with what the Shell itself does, on a real Windows.
- The Shell asks before it recycles a file marked *system*, also with
  `FOF_SILENT`. A test that deletes one that way waits for ever on a runner.
- `SHQueryRecycleBinW` reads every record. Asked once per item it makes a batch
  quadratic, so the size is read once and counted from there.
