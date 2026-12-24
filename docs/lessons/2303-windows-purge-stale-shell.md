# #2303: the Shell can open a Recycle Bin item whose file is gone

Purging Recycle Bin items on Windows sometimes returned `MutationUncertain`
although it had worked. `purge_exact` settles the Shell's vague statuses by
opening the item again and accepting "not found" (#2009), but
`SHCreateItemFromParsingName` can still succeed right after the purge.

**Cause.** The Shell answers from a stale view. On a fresh runner, all three
items of the first run were in that state (statuses `0x00270008` and
`0x00270003`) with their `$R…` files already gone from the disk.

**Fix.** When the item still opens, its `$R…` file decides. Only a file seen
before the purge can later be seen gone, so a wrong or missing path never
counts as purged.

**Lesson.** The flake showed only on the first purge of a fresh machine, so
repeating the test on one machine does not reproduce it. Log the evidence and
start new machines.
