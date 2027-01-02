# A Miller column kept a folder that was gone (#2635)

**Symptom.** With Folder Peek in the Miller columns, a folder deleted inside
the one the pane is in could stay in its column until something else changed.

**Cause.** The pane and its columns share one folder cache, where a newer read
of a folder supersedes the one in flight. The pane's own reload began a read of
the folder a column was already re-reading, so the column's answer was dropped,
and the pane's answer went into the cache without the column being told. Only
timing hid it: folder sizes made the two reads meet every time.

**Fix.** The pane's load tells the columns when its listing lands in the cache,
as their own reads do (`miller_landed`). Whoever fills a shared cache must
announce it to everyone who reads from it, not just to the one that asked.

**Test.** `miller::tree::open_folders_follow_the_disk`.
