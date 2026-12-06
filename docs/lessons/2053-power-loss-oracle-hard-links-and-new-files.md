# Power-loss oracle: hard links and never-synced new files (#2053)

Deleting the artifact seal's pending-file `sync_all` or the output stage's
file `sync_all` failed no power-loss test. Two gaps in the
`service_state::test_fs` oracle hid them:

1. **Hard-link publication claimed a sync it never made.** `write_sealed`
   called `test_fs.file_synced(&target)` after `fs::hard_link(pending, target)`.
   Production never fsyncs `target`; it is durable only because it is the same
   file object as the already-synced `pending`. That hook stayed true when the
   pending sync was removed, so the oracle kept the sealed bytes. The hook is
   now `test_fs.linked(&pending, &target)`: the target inherits the source's
   durability, whatever it is.
2. **A never-synced new file survived as an empty file.** The oracle restored
   a created-but-unsynced file to `""` once its directory entry was synced, so
   an empty stage file looked the same with or without its file barrier. The
   content snapshot is now `Option`: `None` means the file object was never
   synced, and power loss removes it even when its entry is durable (only
   fsync of the file persists the file itself; the directory fsync persists the
   name). Unlinking such a file records nothing to resurrect.

Regression tests in `service_state/tests.rs`:
`power_loss_after_seal_keeps_the_committed_bytes_only_if_pending_was_synced`
and `power_loss_after_stage_keeps_the_staged_output_file`, each failing when
its barrier is removed. When adding a hook after `fs::hard_link`, use
`linked`, never `file_synced`, unless production really syncs that path.
