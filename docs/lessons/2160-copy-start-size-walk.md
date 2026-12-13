# Copy start must not wait for a size walk (#2160)

#2086/#2106 made folder copy progress move by counting the folder's bytes in
`inspect()`, before the copy began. On a large or slow tree (network mount,
node_modules, a photo library) the paste then sat idle until the whole walk
finished, breaking the older rule: never gate an operation's start on its
progress bar's prerequisites.

The walk now runs on a scoped thread beside the copy
(`copy_session/worker.rs` `with_concurrent_total`). The tracker reads the total
through `ProgressTracker::total_from`: 0 (unknown) until the walk stores it
once, so the reported total only goes from unknown to known. When the copy
ends first, a stop flag ends the walk (`file_ops::tree_bytes_until`), so the
copy's completion waits for at most one more filesystem call.

Test the start ordering with an injected walk that cannot finish until the
copy has begun, not with a real tree: a real walk on a small temp folder
finishes too fast to show the gate.
