# Replace keeps the old item, folders merge, and transfers report what failed (#2485)

Four gaps in copy and move sessions left data at risk or hid what happened:

- **Replace deleted the old item.** Outside `durable-recovery` builds,
  `files::replacement::replace` moved the existing entry aside only while
  publishing and then called `discard()`, permanently deleting it with no way
  for Undo to bring it back.
- **A folder conflict replaced the whole folder.** Sessions offered only
  Overwrite, Skip and Cancel, with one flat "for all" answer, so replacing a
  folder wiped the destination tree instead of merging it, and conflicts had no
  Keep Both option.
- **Only the first failure was shown.** `TransferOutcome` kept a flat error list
  and `PaneView::finish_transfer` toasted `errors.first()`, hiding the rest and
  leaving no way to retry the failed items.
- **A queued transfer was invisible.** `run_transfer` waited on the `transfers`
  lock before registering the job, so a transfer queued behind another (or its
  conflict prompt) never appeared in the jobs panel and could not be cancelled.

Rules to keep:

- **Every copy/move replacement goes through `files::replacement::replace` with
  a `Displace`, and only a `Replaced::Permanent` consent may delete.**
  `Displace::Trash` sends the displaced entry to the trash (`trash::trash_owned`)
  so Undo restores it in the same `Action::Batch` (`file_mutation::with_replaced`).
  Only `Replaced::Permanent` maps to `Displace::Delete`. If `apply` hits
  `AppError::TrashUnavailable` on a `Displace::Trash` replace, the session
  reconsiders the item with `Replaced::Permanent` and prompts again instead of
  deleting silently. (`durable-recovery` Linux builds still route copy/move
  overwrites through File Recovery, and generated image-crop overwrites use
  `replacement::replace_verified`.)
- **A conflict's "for all" answer is keyed by kind `(source_is_dir, dest_is_dir)`
  and stores the agreed `Replaced` fate.** An answer for files never replaces a
  folder, and agreeing to trash never authorizes permanent deletion. Inside a
  merged folder (`Kind::Merged`), nested folder-on-folder conflicts merge
  automatically.
- **The ledger (`files/copy_session/ledger.rs`) records steps in execution order
  so Undo can reverse them.** Owned by the supervisor outside the async
  orchestration (so panic or cancellation loses nothing recorded), merging
  pushes a folder's `Kind::Merged` entries and a trailing `Kind::Emptied` step
  ahead of the rest of `pending`, keeping `taken` in execution order for
  `file_mutation` to build reversible batches.
- **A transfer job is registered before it waits for its turn.** `run_transfer`
  calls `ui::jobs::start` before acquiring `AppState::transfers`, marks it
  `JobStatus::Waiting` (`jobs.wait`) while queued so it shows in the panel and
  can be cancelled (`control.cancelled` / `session.owner`), and calls
  `jobs.begin` once its turn starts.
- **An `Unstarted` item is not a failure when cancelled.** `copy_session::settle`
  records an item stopped by cancellation before changing anything as
  `ItemOutcome::Unstarted` rather than `Failed`, and `transfer_outcome` ignores
  `Unstarted` when `cancelled` is true. When `!cancelled` (an `Uncertain` item
  stopped the session early), `transfer_outcome` reports the remaining
  `Unstarted` items as retryable `"Not started"` failures.
- **A merge works on the paths it inspected.** `ledger::merge` takes the
  canonical source and destination, so a link changed while the prompt was open
  cannot redirect it. A merged item counts as moved only when its own folder was
  emptied (`ItemOutcome::Merged { gone }`); with no trash, the emptied source
  folder stays and the result says so, rather than being deleted.
- **A Keep Both move is one `Action::Move` with an exact target.** As a rename
  plus a move, its Undo also needed the new name to be free in the old folder.
- **Undo asks whether this item can be restored, not whether the platform can.**
  macOS has no general trash restore, but items this app trashed are
  `TrashArtifact::Recorded` and go back exactly, so `is_recorded()` allows their
  Undo and Redo.
