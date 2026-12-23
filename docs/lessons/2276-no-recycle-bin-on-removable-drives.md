# #2276: Deleting from a removable drive on Windows failed as "uncertain"

A removable drive has no Recycle Bin, so the Shell offers to delete the item
for good. The delete sink vetoes that in `PreDeleteItem`, before any effect.
The veto worked, but the report was "outcome is uncertain; inspect the
affected files", with no way to delete the file.

**Cause.** `classify_delete` took a veto as "nothing happened" only when the
Shell then said nothing. The Shell does say something: it calls
`PostDeleteItem` for the same item with the veto as its failure. That one
callback was counted as deletion activity. The clean case was then reported as
an ordinary failure too, so neither reached the permanent-delete offer that
volumes without a trash get on Linux (#1550).

**Fix.** A vetoed root that the Shell reports as failed, with no recycled item
and no callback for anything else, is `DeleteOutcome::NoRecycleBin`, which is
`AppError::TrashUnavailable`. The existing path does the rest: the item is
listed in `trash_unavailable`, and the app opens its permanent-delete
confirmation for it. A callback for a descendant, a success status, a recycled
item or a second completion still counts as uncertain, and that message now
says which callback it was.

The confirmation always appears, also with "Confirm before deleting" off. The
Shell refuses items too large for the Recycle Bin the same way, and they get
the same offer.

**Not proven natively.** The report shows the flags (`0x00000200`) and
`PerformOperations`' `E_ABORT`, not the item's own status. That it is a failure
status for the root follows from the documented callback contract. The
classifier tests (`test_support/trash_outcome.rs`) assume it.
