# #2046 — A same-second, same-size rewrite kept its stale thumbnail

**Symptom.** Two writes to a file within one second that left its size
unchanged (an editor's save then re-save, a re-export) kept the first write's
thumbnail, in the WebView and in the GPUI shell alike.

**Cause.** The platform's disk thumbnail cache already keys on the full
modification time (seconds and nanoseconds) and length, so a request would have
regenerated. But nothing asked: every content version upstream of it was
whole-second. `explorer_core::DirArena` stored `mtime` in whole seconds, so the
second scan's row equalled the first and `PaneModel::reconcile_arena` reported
`Unchanged` (no `updated` delta); the listing's `modified` text has whole
seconds, so `thumbnailVersion` (`#1937`) and the shell's `ThumbKey` gave the
same key; and `directory-reconciliation.ts`'s `sameEntry` kept the old object
on a full refresh.

**Fix.** The arena keeps the nanoseconds past the whole second in their own
column (`RowRef::mtime_subsec_nanos`), filled from `st_mtime_nsec` on Linux and
the `SystemTime` elsewhere (floored like the seconds, so pre-1970 times count
forward from the floor). Sorting and the displayed `modified` text stay on
whole seconds. Row equality compares the nanoseconds, and every wire form
carries them as `modified_nanos`, omitted when 0: `DeltaEntry`, `FileEntry`
JSON and an optional TEL column flagged `nanos` in the header (absent when every
row is whole; real filesystems almost always store sub-second times, so most
listings carry it, +4 bytes a row). `thumbnailVersion`, `sameEntry` and window
seeds read it, and the other content-version keys (the Preview pane's load,
image and text cache keys, the media-duration revision, folder-thumbnail
freshness) use `modifiedStamp` (`domain/file.ts`). The AI column's persisted
value cache stays keyed on the whole-second `modified`: re-keying it would ask
the model again for every cached value.

**Rule.** A version derived from a file's metadata needs the metadata's full
precision at every hop, including the equality that decides whether a change is
published at all. A precise cache key downstream does not help if an upstream
comparison already decided nothing changed.

Tests: `vfs::tests::a_same_second_same_size_rewrite_is_a_changed_row` in
`explorer-core` (fails with whole-second rows: the rescan reports `Unchanged`),
`files::entry_tests` in the platform, the `nanos` cases of
`tests/fixtures/directory-wire.json` and `tests/api/directory-wire.test.ts`,
`tests/state/thumbnail-cache.test.ts`, `tests/state/preview-content.test.ts`,
`tests/domain/media-duration.test.ts`, `tests/domain/directory-reconciliation.test.ts`.
