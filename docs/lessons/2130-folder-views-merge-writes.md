# #2130 — folder-views.json and manual-hidden.json saves overwrote concurrent edits

## The bug

`folder-views.json` (per-folder tile size) and `manual-hidden.json` were
written whole from the WebView's in-memory map. When another writer (a
second window, the native GPUI shell, a sync tool) changed a folder, this
window's next save reverted it; a folder another writer had removed came
back. `manual-hidden.json` was never re-read during a session.

## The fix

- **Per-key merges, as for settings (#2093).** Both stores write through
  `state/keyed-config-document.ts` on `config-merge-sync`, sending only the
  folders that changed.
- **Reads are queued merges.** A read is an empty merge (`merge_config_file`
  returns the text and writes nothing). It goes through the same per-file
  queue as this window's writes, so it never overlaps one of them, and
  results arrive in file order. The race checks, the byte-echo check and the
  read ordering an earlier draft had are therefore unnecessary. Settings read
  this way too, which removes their echo false positive: another writer
  writing back exactly our last bytes was ignored as our own write.
- **Adopt with dirty keys kept.** Every read and merge result is adopted, with
  keys this window has not written yet kept at their live values. A failed
  write is retried with backoff; the retry calls `flush()`, and the queue
  combines duplicate merges.
- **The file is the truth for these two files.** Their merges carry no
  `seed` and there is no cache promotion. Every release since the files were
  introduced (v0.37.5) wrote them, so there is no localStorage-only data to
  migrate. Deleting the file is a reset: a missing file reads as no entries,
  and the next save writes only its folder. A blank or corrupt file is
  refused, so it is never adopted and never overwritten.
- **Settings keep `seed` and cache promotion.** A missing settings.json is a
  fresh install, and its first write must carry `settingsVersion`, or the
  next launch re-runs every migration (#2122 review).
- **Settings reloads adopt the file as written and never migrate,** as merge
  results already did. Without an echo check, migrating on reload would have
  run the stamp-0 cache promotion's deferred migration in this session, when
  the watcher reported the promotion's own write. Migrations run only at
  load.
- **`manual-hidden.json` is watched:** it is on the Rust config watcher
  allowlist and routed to `manualHiddenStore.reloadFromDisk`.

## Known limits

- Merges are per top-level key, here per folder. Two windows changing the
  same folder within the watcher debounce: the last one wins.
- Dirty keys live only in memory. A change refused while a file is corrupt
  is lost if the app restarts before the file is fixed.

## Tests

`tests/state/folder-views-merge-writes.test.ts` uses a fake disk that
follows the platform merge contract. It checks that:
- another writer's folder survives this window's save;
- a removed folder stays removed;
- a corrupt file is left alone and the change lands after the fix;
- unsaved edits survive reloads and older merge results;
- deleting the file is a reset.

`tests/state/config-read-through.ts` routes reads through tests that fake
the file with `readConfigFile`.
