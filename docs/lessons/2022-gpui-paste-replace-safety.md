# GPUI paste/replace: re-validate at execute time (#2022)

The first GPUI paste ran `delete_permanently(target)` for Replace, using only
the plan it made when the paste started. An adversarial review showed that
this lost data in three ways.

- **The target contains the source.** Moving `x/project/project` into `x`
  and choosing Replace deleted `x/project`, and the source with it.
- **The same file under two spellings.** Pasting through a symlinked folder,
  or a case variant on APFS or NTFS, made an item conflict with itself.
  Replace deleted the only copy.
- **A stale plan.** An old Copy clipboard whose source was gone, a second
  item of the same paste with the same name, or a file created while the
  dialog was open: in each case the target was deleted or silently
  overwritten.

Rules now in `model/fs_ops.rs`:

- Compare identities, not path strings. Use dev/ino without following
  symlinks, `same_file` when following them, and canonical paths for the
  "into itself" check.
- Re-check at execute time. A missing source is refused. A target that is,
  or contains, the source is refused. An unplanned target is never
  overwritten.
- Replace stages first. Put the incoming entry in a hidden sibling, rename
  the old target aside, swap, then delete the old copy. Each step undoes on
  failure.
- Don't use `fs::copy` for a new file, because it truncates an existing
  target. Use `create_new`.

The conflict dialog needs this rule too. gpui-component dialogs close on
Esc, the backdrop or the X button through `on_cancel`, not through the
footer buttons. Route that path to Cancel, or the transfer silently stops
and a Cut clipboard is never trimmed.

## Second review: concurrency, pipes and partial moves

Moving item execution off the UI thread made transfers run concurrently.
An independent verifier then showed one transfer's Replace deleting
another transfer's freshly moved file. Both transfers reported success.

Rules:

- Run transfers one at a time, app-wide. In `AppState`,
  `transfers: futures::lock::Mutex` is held for a whole run, including
  its conflict prompts.
- Plan a transfer only once its turn comes. A plan made earlier describes
  a folder that another transfer may be about to change.
- Rename with "no replace": `renameat2(RENAME_NOREPLACE)` on Linux. Plain
  `fs::rename` silently replaces its target.
- Never open what you only need to identify. `same_file::is_same_file`
  opens both paths, which blocks forever on a FIFO, so on Unix compare with
  stat (dev and inode). `copy_tree` refuses anything that is not a file, a
  folder or a symlink.
- A step that can fail after the user-visible operation succeeded (removing
  the source of a cross-device move, or deleting the replaced copy) is a
  warning on a successful item, not an error. An error keeps the item in a
  Cut clipboard, so a retried paste would Replace the good copy with the
  half-deleted leftover.
- Staging names must not embed the user's file name, or long names
  overflow the 255-byte name limit.
- Hard links share an inode, so identity alone doesn't make a rename a
  case change. Also require that the names differ only by case.
