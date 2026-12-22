# #2009: Deleting several Recycle Bin items stopped after the first

**Symptom.** On Windows, permanently deleting several items in the Recycle Bin
view deleted the first, reported "Windows returned deletion status 0x0027…"
and did not start the rest.

**Cause.** `IFileOperation` reports a purge with a status that describes the
copy engine's bookkeeping, not the result. On Windows 11 a purged file or empty
folder settles with `0x00270008` (`COPYENGINE_S_DONT_PROCESS_CHILDREN`) and a
folder with children with `0x00270003` (`COPYENGINE_S_NOT_HANDLED`), neither
with a created item. `classify_delete` rightly calls those uncertain for a
recycle, and an uncertain outcome stops the batch.

**Fix.** `purge_exact` settles an inconclusive purge by looking the item up
again. That would be wrong for an original path, which something else can take
over at any time, but a Recycle Bin identity is never reused, so "not found" is
proof. Any other answer stays uncertain. No status was added to the accepted
list.

**Verify natively.** `purging_recycled_files_and_folders_removes_each_exact_item`
recycles and purges its own file, empty folder and tree. The pure classifier
tests passed all along because they assumed which statuses Windows returns.
