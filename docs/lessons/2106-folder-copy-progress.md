# #2106 / #2086: folder copy progress jumped 0 → 50 → 100

**Symptom.** Copying two large folders showed 0%, 50%, 100%; copying one
folder of large files went straight from 0% to 100%.

**Cause.** The copy session's per-item inspection
(`copy_session/worker.rs`, `inspect`) set an item's byte total to 0 when the
item was a directory. Chunk progress did arrive (`copy_file_streamed`
advances the tracker per 1 MiB), but the frontend
(`state/session-operations.ts`) computes an item's fraction as
`bytesDone / bytesTotal` and treats a zero total as 0, so a folder only
counted when its `completed` event moved progress to `(item + 1) / total`.

**Fix.** A folder's total is now its tree size from `estimate_path_size`,
which counts exactly what `copy_recursively` advances (files by length,
symlinks as the link). No frontend change: the existing fraction now moves.
Regression: `folder_copy_reports_byte_progress_against_the_folder_total`
in `explorer-platform/test_support/copy_session.rs`.

**Lesson.** A progress bar that only moves at item boundaries usually means a
zero denominator somewhere upstream, not a missing event.
