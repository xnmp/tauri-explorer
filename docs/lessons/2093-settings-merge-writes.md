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
- **Compare-and-retry, not an advisory lock**: the writers this guards against
  include editors and sync tools that never take a lock, so a lock would only
  order the shells among themselves. Byte comparison catches any writer, needs
  only plain reads on Linux, macOS and Windows, and does not depend on mtime
  resolution. The residual window is the final comparison-to-rename gap, one
  system call. In-process writers are serialized by `config`'s write lock.
- **WebView settings** (`state/settings.svelte.ts`): every change marks the
  top-level keys whose persisted value moved as *dirty* (with a revision). A
  save sends exactly the dirty keys through `persisted.mergeConfigQueued`. A
  key leaves `dirty` only when the write that carried its latest revision
  succeeds, so a failed write is retried by the next save, and a reload never
  reverts a change still on its way to disk (`keepLocal` overlays dirty keys,
  as it does the per-window `showPreviewPane`, #2110).
- **The merge result is adopted.** The backend returns the merged text; the
  store adopts it (with the overlay) and fires `onExternalChange`, which
  `config-watch` turns into `themeStore.syncFromSettings()`. Without this, an
  outside key could be missed: the watcher read overlapping our write is
  refused as `self-write-overlap`, and the echo of our own rename matches
  `lastWrittenConfig` (now the merged text) and is skipped.
- **Policy files** (`plugin.trace.json`, `plugin.openai-image.json`) merge
  inside their owner's cross-process store lock (`ai::update_trace_config`,
  `ai::image_migration::update_source`), so two shells cannot interleave there
  either.
- **Cache promotion** into a missing `settings.json` uses `fill` (add only
  keys the file lacks): another writer may create the file between our read
  and our write, and its keys win. **Reset** sends every default key, not only
  those that differ in this window's memory.
- **Plugin storage** keeps the plugin-facing API (`set(wholeDocument)`) and
  diffs it against the document it last read or wrote; only changed keys go
  out. With no prior `get`, a `set` writes its keys and removes nothing.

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

## Tests

Rust: `src-tauri/crates/explorer-platform/test_support/config_merge_test.rs`
(an edit injected between staging and rename survives; a file that never
settles is not overwritten; symlink and dangling-symlink targets; missing,
blank, corrupt and oversized files; 16 concurrent `merge_config_file` calls
keep every key). Vitest: `tests/state/settings-merge-writes.test.ts`,
`tests/plugins/plugin-storage-merge.test.ts`, `tests/state/config-writer.test.ts`
(`mergeConfigQueued`), `tests/domain/config-changes.test.ts`. Each regression
fails with the store, storage or merge step reverted.
