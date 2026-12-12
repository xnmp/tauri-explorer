# #2130 — folder-views.json and manual-hidden.json saves overwrote concurrent edits

## The bug

`folder-views.json` (per-folder tile size, `state/folder-views.svelte.ts`)
and `manual-hidden.json` (`state/manual-hidden.svelte.ts`) were written whole
from the WebView's in-memory map, through `writeConfigQueued`, with no
re-read and without the platform's `.config-merge.lock`. A folder that
another writer changed between this window's last read and its next save
was reverted: another window, the native GPUI shell (which merges these
files per folder through `explorer_platform::config_merge`), a sync tool.
A folder another writer removed came back. `manual-hidden.json` has no
watcher reload at all, so a window held its startup copy for the whole
session, and its next hide or unhide reverted every change made elsewhere.
This is the same bug #2093 fixed for `settings.json` and `plugin.*.json`.

## The fix

Both stores now write through `state/keyed-config-document.ts`, which sits
on the #2093 seams (`config-merge-sync.ts` → `persisted.mergeConfigQueued`
→ `merge_config_file` → `explorer_platform::config_merge`). No second merge
stack and no Rust change: `merge_config_file` accepts any validated config
filename.

- **Per-folder changes.** `commit(next)` diffs the store's new map against
  the live one (`changedConfigKeys`), marks those folders dirty and sends
  them as `set`/`remove`. Every merge carries the whole map as `seed`, which
  only a missing or blank file takes, so a file deleted while running comes
  back whole on the next save.
- **Dirty folders survive re-reads.** A folder stays dirty until the write
  carrying its latest revision succeeds. The startup read, a watcher reload
  and a merge's returned text are all adopted with dirty folders overlaid at
  their live values (`applyConfigChanges(file, configChangesForKeys(dirty,
  live))`). Overlaying a removal deletes the folder, so a folder this window
  removed is not brought back by a re-read.
- **The merge result is adopted.** The returned text holds every other
  writer's folders. This is the only way `manual-hidden.json` learns of
  outside edits during a session.
- **Reloads that overlap our write are refused** (`decideConfigReload`,
  unchanged), and so is the startup read: if a save made before the file
  loaded overlaps it, the read may predate that write. The merge's own
  result, adopted when it lands, is newer, and a failed merge is retried and
  adopted then.
- **Corrupt files are refused.** A file that is not a JSON object is left
  as it is, both at startup and by the merge. Memory keeps its value, and the
  dirty folders are retried with backoff (1 s, doubling to 30 s) and after
  every readable reload.
- **Cache promotion.** If the file is missing or blank at startup and the
  localStorage cache is not empty, the cache is promoted with `fill`, so a
  file another writer creates meanwhile keeps its folders. A corrupt file is
  never promoted over. `manual-hidden.json` now promotes as well; before,
  its next save wrote the cache whole anyway.

The on-disk shape is unchanged: a JSON object keyed by folder path. The
merge writer serializes it with sorted keys and two-space indentation.
`folder-views.json` keys stay raw paths; `manual-hidden.json` keys stay
forward-slash normalized (`folderKey`).

Shape gate change: on its first load `folder-views.json` used to accept any
object, arrays included. Now an array is treated as corrupt, as the merge
writer treats it.

## Rules

- A file is written either whole or by merges, never both (#2093).
  `bookmarks.json` (an array) still writes whole through `config-document.ts`.
- Merges are per top-level key, here per folder. Two writers that change
  different fields of the same folder's entry still race on that folder.

## Known limits

- `manual-hidden.json` is not in the Rust config watcher's allowlist
  (`explorer_platform::config_watch`). It picks up outside edits only at
  startup and from its own merge results.
- A failed cache promotion is not retried.

## Tests

`tests/state/folder-views-merge-writes.test.ts` runs against a fake disk
that applies the platform contract (`mergeConfigText`). Cases:

- an outside change to folder A survives this window saving folder B;
- a folder removed elsewhere is not brought back;
- a deleted file comes back whole;
- a corrupt file is refused and written after it is fixed, by reload or by
  the backoff retry;
- a reload during an in-flight write, and an older write's result, keep the
  newer edit;
- a startup read overlapped by our write does not drop that folder;
- on first launch with no file, nothing is written until the first change,
  and promotion yields to another writer's new file.

Each mechanism was checked by reverting it (whole writes, the dirty overlay,
adopting the merge result, the post-reload flush, the reload and startup
race checks, the seed, `fill` promotion); each revert fails at least one
case.
