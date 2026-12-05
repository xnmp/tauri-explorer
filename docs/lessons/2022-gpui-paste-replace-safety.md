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
