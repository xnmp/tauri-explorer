# A delete that worked said "Delete failed"

Deleting a file under `\\wsl.localhost` removed it, then showed "Delete failed:
… Permanently deleted from a network share". Network shares have no Recycle
Bin, so the platform deletes for good and attaches a warning to the succeeded
item. `FileBatchOutcome::error()` merged warnings into the failure text, and
its callers treated any text as a failure. Discarding untracked files in the
Git panel used the same method, so on a network share it failed too.

`error()` is gone. `failure_message()` covers only what did not complete, and
warnings are read separately. The delete report shows them as an info toast in
place of "Moved to Recycle Bin", which would have been untrue.
