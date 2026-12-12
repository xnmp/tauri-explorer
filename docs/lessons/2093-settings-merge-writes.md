# #2093 — a settings save overwrote concurrent outside edits to settings.json

## The bug

`saveSettings` → `writeConfigQueued` wrote the window's whole in-memory
settings object to `settings.json`. The window learns about outside edits only
through the config watcher (200 ms trailing debounce plus IPC), so a key that
another writer changed in that gap — the native GPUI shell, another window, the
user's editor, a sync tool — was reverted by the window's next save of *any*
key. The other writer then reloaded and adopted the revert, so the edit was
lost everywhere. `plugin.<id>.json` storage (`createPluginStorage().set`) had
the same whole-document pattern, and so did the Nano Banana legacy-key
migration's rewrite of `settings.json`.

> #2130 changed how this design reads the file. Reads are now empty merges
> queued with the writes, so the reload race and echo checks described below
> are gone, and reloads adopt the file as written, without migrating
> (`docs/lessons/2130-folder-views-merge-writes.md`).

## The fix: read-modify-write of the changed keys only

- **Platform** (`explorer_platform::config_merge::merge_write_at`, exposed to
  shells as `config::merge_config_file` and to the WebView as the
  `merge_config_file` command): re-read the file, apply only the sent keys
  (`remove`, then `set`), stage an owner-only temp file beside the canonical
  target (symlinks resolved, per ADR 0004), fsync it, re-read the file and
  compare bytes with the first read, then rename and fsync the directory. A
  mismatch drops the temp file and retries, up to 8 times; then it fails with
  nothing written. `config::write_atomic_at` is the same staging for a whole
  file at an explicit path.
- **An advisory lock and compare-and-retry, for two kinds of writer.** The
  shells take `.config-merge.lock` (an OS lock beside the path they name, so
  never in a dotfiles repo) around read → rename. Comparison alone was not
  enough between shells: each writer's first read predates its fsync, so two
  merges starting within about one fsync of each other both passed the
  compare and one key was lost (measured: 134 of 200 two-thread rounds).
  Editors and sync tools take no lock; the byte comparison catches their
  writes, needs only plain reads on every OS and does not depend on mtime
  resolution. Against them a window remains between the final comparison and
  the rename, and an editor that saves in place can be caught between its
  truncate and its write; a set merge into an existing empty file is
  therefore refused unless it carries a seed.
- **Seed.** Every WebView merge carries the writer's whole document as
  `seed`, used only when the file is missing or blank. Without it a fresh
  install's first save wrote one key and no `settingsVersion`, so the next
  launch re-ran every migration (v1 reset `tabTitleGitRoot`), and a file
  deleted while running came back as the one changed key, after which the
  window adopted defaults for everything else. A seed is not an
  unconditional fill: that would resurrect keys another writer deleted.
- **WebView settings** (`state/settings.svelte.ts`, writing through
  `state/config-merge-sync.ts`): every change marks the
  top-level keys whose persisted value moved as *dirty* (with a revision). A
  save sends exactly the dirty keys through `persisted.mergeConfigQueued`. A
  key leaves `dirty` only when the write that carried its latest revision
  succeeds. A failed write is retried with backoff (1 s doubling to 30 s), and
  after every readable reload, even one that changes nothing; a reload never
  reverts a change still on its way to disk (`settings-input.keepLocal` overlays dirty keys,
  as it does the per-window `showPreviewPane`, #2110).
- **The merge result is adopted.** The backend returns the merged text; the
  store adopts it (with the overlay) and fires `onExternalChange`, which
  `config-watch` turns into `themeStore.syncFromSettings()`. Without this, an
  outside key could be missed: the watcher read overlapping our write is
  refused as `self-write-overlap`, and the echo of our own rename matches
  `lastWrittenConfig` (now the merged text) and is skipped.
  The text is adopted **as written, never migrated**: promoting a legacy
  localStorage cache writes stamp 0 so the *next* launch migrates it, and
  migrating the returned text in memory ran v1's `tabTitleGitRoot` reset on
  the first launch (`e2e/tab-title-git-root.spec.ts` "explicitly turned off").
- **Policy files** (`plugin.trace.json`, `plugin.openai-image.json`) merge
  inside their owner's cross-process store lock (`ai::update_trace_config`,
  `ai::image_migration::update_source`), so two shells cannot interleave there
  either.
- **Cache promotion** into a missing `settings.json` uses `fill` (add only
  keys the file lacks): another writer may create the file between our read
  and our write, and its keys win. **Reset** sends every default key, not only
  those that differ in this window's memory.
- **Plugin storage** (`plugins/plugin-storage.ts`) keeps the plugin-facing API (`set(wholeDocument)`) and
  diffs it against the document it last read or wrote; only changed keys go
  out. After a write that baseline is the merged file (what subscribers
  receive) with keys still in flight overlaid, never the plugin's own
  document, or a document taken from a subscriber would revert an outside
  key. With no prior `get`, a `set` writes its keys and removes nothing.
- **Migration write-backs** set only the keys the migration changed; keys the
  file lacked (defaults filled while parsing) go as `fill`.

## Corrupt or unreadable files

The merge refuses a file that is not a JSON object (or is unreadable, or over
4 MiB) and leaves it untouched; a leading UTF-8 BOM (PowerShell 5, old
Notepad) is accepted and dropped on rewrite. At startup a `settings.json`
that exists but is unusable to the WebView is not promoted over either. Before, a corrupt `settings.json` at startup
was replaced by the promoted localStorage cache — that silent replacement was
itself the bug, so it no longer happens. What is kept: a reload of an unusable
file still raises the "could not be read" toast and keeps the in-memory
settings. A refused save is logged; its keys stay dirty and go out after the
user fixes the file (the reload that adopts the fix flushes them).

## Rules

- Settings and plugin storage writes are per-key merges through the platform
  writer. Never send a whole settings or plugin document to `write_config_file`.
- A file is written either whole (`writeConfigQueued`) or by merges
  (`mergeConfigQueued`), never both: the two queues do not order against each
  other.
- The merge writer serializes objects with sorted keys (serde_json has no
  `preserve_order` here). Compare documents with `canonicalJson` /
  `changedConfigKeys`, not plain `JSON.stringify`.

## Known limits

- Merges are per top-level key. Two writers changing different entries of
  one object-valued key (`pluginsEnabled`, `plugin.ai-columns.json`'s
  `values`) still race on that key.
- The rewritten file has sorted keys at every depth.
- A failed cache promotion is not retried; later saves send only changed
  keys.

## Windows

`StagedWrite::commit` retries the rename briefly on a sharing violation or
access denied: an editor, indexer or antivirus scan holding the target without
delete sharing blocks the replace until it lets go.

## Tests

Rust: `src-tauri/crates/explorer-platform/test_support/config_merge_test.rs`
(two writers bypassing the process lock keep both keys; a set merge refuses
an existing empty file; missing and blank files take the seed; a result over
the size limit is refused; an edit injected between staging and rename survives; a file that never
settles is not overwritten; symlink and dangling-symlink targets; missing,
blank, corrupt and oversized files; 16 concurrent `merge_config_file` calls
keep every key). Vitest: `tests/state/settings-merge-writes.test.ts`,
`tests/plugins/plugin-storage-merge.test.ts`, `tests/state/config-merge-sync.test.ts`, `tests/state/config-writer.test.ts`
(`mergeConfigQueued`), `tests/domain/config-changes.test.ts`. Each regression
fails with the store, storage or merge step reverted.
