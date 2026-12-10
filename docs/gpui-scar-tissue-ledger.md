# GPUI shell scar-tissue ledger (#2022)

This ledger checks whether the native GPUI shell (`src-tauri/crates/explorer-gpui/`, branch `feat/gpui-migration`) keeps the project's scar tissue: every lesson and bug fix that still applies to a native shell. It complements [gpui-parity-ledger.md](gpui-parity-ledger.md), which triages e2e specs (feature coverage); this one triages lessons and fixes (failure modes). Date: 2026-12-05, dev at `008ad2e29`. It is an audit only: no code was changed.

## Method

Sources, all of them, not a sample:

1. `docs/lessons/*.md`: 409 per-issue lessons.
2. `docs/lessons_learnt.md`: 222 `## ` sections (ids `A:001`… in file order).
3. `git log dev` subjects starting with `fix`: 878 commits. 137 share an issue number with a lesson and inherit that lesson's row (the best-matching lesson when an issue has several); the other 741 were classified from subject, file list and, where needed, the diff.
4. The 18 path-scoped `CLAUDE.md` files from the root table, split into 190 paragraph/bullet rules.

Following the gotcha-retrieval study (`docs/gotcha-study/STUDY.md` in the main checkout, not on this branch: a one-line index read by a model beats grep for recall), a script first built a one-line index of all 1,699 items. Sonnet classifiers then worked through 23 chunks with a shared brief (GPUI feature inventory, which Rust code GPUI really shares, class definitions). They read the full item whenever the class was not obvious and opened the GPUI code for every rule whose feature exists in the shell. The ledger author re-read the GPUI code behind every VIOLATED row and several cross-chunk conflicts, and overrode 16 rows: some were reclassified, false positives were dropped, and missed violations were added (the `trash` crate fallbacks, the raw Trash folder, the mount-crossing permanent delete). The author also spot-checked samples of the other statuses and verified that every test named as evidence for HONOURED-TESTED exists. The index is in [gpui-lessons-index.tsv](gpui-lessons-index.tsv) (`id, source, heading, mechanism, triggers, class, status, severity, feature`): grep it by feature or trigger word before porting or debugging.

Classes:

- **N/A-WEBVIEW**: exists only because of the DOM/CSS/Svelte/WebKitGTK/WebView2/WKWebView/IPC/mock architecture.
- **N/A-INFRA**: CI, release, packaging, website, docs or test-harness plumbing, with no product behaviour. This class was added to the brief's three.
- **DUP**: the same fix as another item, named in its evidence.
- **SHARED-BACKEND**: the fix lives in `explorer-core` / `explorer-platform` code that GPUI calls (listing, wire paths, git status/SCM/history/graph ops).
- **RULE**: a contract a native shell must also honour. Each rule gets one status:
  - **HONOURED-TESTED**: a named GPUI test would fail if the rule were broken.
  - **HONOURED-UNTESTED**: GPUI code honours the rule, but no test would catch a regression.
  - **VIOLATED**: GPUI does what the lesson warns against.
  - **FEATURE-NOT-PORTED**: the feature the rule belongs to is not in GPUI yet.
  - **UNCLEAR**: the row says what would resolve it.
  - **see lesson**: a commit whose lesson is VIOLATED. It is counted once, under the lesson.

Caveats: the file:line references drift, because another agent is editing the shell (its settings UI, keybinding editor and cheatsheet are in progress and were judged as they stood). HONOURED-UNTESTED rows rest on code reading. Several rows in the Fix commits table were classified from the subject and file list alone. The biggest structural finding sits behind most file-operation violations: GPUI reimplements file operations on `std::fs` and the `trash` crate (`model/fs_ops.rs`) instead of sharing the Tauri `files/` stack. Every file-op lesson whose rule is not restated in `fs_ops.rs` must be ported by hand, or the stack lifted into `explorer-platform` (ADR 0032 Stage A).


## Counts

| Source | Items | N/A-WEBVIEW | N/A-INFRA | DUP | SHARED-BACKEND | RULE: tested | RULE: untested | RULE: VIOLATED | RULE: not ported | RULE: unclear |
|---|---|---|---|---|---|---|---|---|---|---|
| Lessons (`docs/lessons/`) | 415 | 84 | 89 | 3 | 29 | 125 | 40 | 0 | 36 | 9 |
| Archive (`lessons_learnt.md`) | 222 | 65 | 19 | 3 | 7 | 76 | 42 | 0 | 9 | 1 |
| Fix commits on `dev` | 878 | 270 | 148 | 48 | 36 | 191 | 95 | 0 | 86 | 4 |
| Path-scoped CLAUDE.md rules | 190 | 19 | 113 | 3 | 4 | 31 | 8 | 0 | 12 | 0 |
| **Total** | 1705 | 438 | 369 | 57 | 76 | 423 | 185 | 0 | 143 | 14 |

Batch GG2 (2026-12-10: git graph network operations with Cancel, pull, remote branch delete, GitHub PR badges/dropdown/mutations, resolved author avatars with Gravatar consent, shared status scans, cache watch leases) moved 11 rows to HONOURED-TESTED: `L:1082-pr-action-verification`, `L:505-git-graph-tab-cache-capacity`, `L:514-git-avatar-image-validation`, `f6691c7bf`, `3f6b61ed4`, R:gg-04, R:gg-08, R:gg-09, R:gg-10 and R:gg-12 from FEATURE-NOT-PORTED, and A:203 from VIOLATED (the last VIOLATED row). Counts recomputed from the TSV.

Batch ST (2026-12-10: Settings, keybindings, palette and Quick Open) moved A:032, `3d7a9db1c`, `7c747ee83`, `3b5f07426`, R:files-03 and R:files-04 from FEATURE-NOT-PORTED to HONOURED-TESTED and R:files-05 to SHARED-BACKEND (per-root demand checks live in the platform's `search_observation`); the table counts `C:151002923`, filed as a RULE row with status SHARED-BACKEND, in the SHARED-BACKEND column.

Counts recomputed from `docs/gpui-lessons-index.tsv` (the authoritative row list) when batches IE, L, GG and L2 were merged on 2026-12-08, and again by batch W2 (2026-12-09), since later batches had updated rows without the table. Batch W2 (2026-12-09: window chrome, title bar, materials, launch and single instance) moved L:1691, `2af32d350`, `0b18a53d8`, L:1006, `3122da509`, L:1757, `a04284eb3` and `5ca49d760` from FEATURE-NOT-PORTED to HONOURED-TESTED and resolved `671c1abdc` (UNCLEAR) as tested; L:1903 and `b0664a76d` stay not ported (GPUI owns `WM_NCACTIVATE`). Batch SC2 (2026-12-09: repository folders, status chips and names, the `showScmPanel` default) moved R:comp-10 and R:comp-11 from FEATURE-NOT-PORTED to HONOURED-TESTED. Batch SC (2026-12-08: SCM discard / remove, archive / Trash / ignore, Initialize Repository, Abort / Continue, the diff view's file and hunk actions, row selection, graph commit diffs in the preview) moved 17 scm rows to tested: the six discard / ignore lessons (#1591, #1604–#1606, #1615, #1616), A:006, A:037, A:041, A:184, `be29c3284`, `472672bbe` and R:comp-24, and synced the index for A:022, A:220, `b6064b392` and `4f366b2ad`, which this ledger already marked tested.

Batch PR1 (2026-12-09: preview pane and dock) moved A:185 from unclear to tested (the preview decode gate; counts recomputed from the TSV when PR1 took in W2 and ST, 2026-12-10); L:1361-html-zoom-reflow and `f2f5b3a0c` stay not ported (no HTML preview zoom in the shell).

Batch PV-a (2026-12-10: the PDF viewer, pages drawn by `hayro` in the out-of-process helper) moved L:1010-fullscreen-pdf-arrows, L:728-pdf-centered-zoom, L:729-pdf-pan-and-link-ownership, `af8594065` and R:comp-30 from FEATURE-NOT-PORTED to HONOURED-TESTED (`tests/ui_pdf_preview.rs`), and with Markdown math (typeset by `katex-native` in the same helper) L:1418-markdown-preview-navigation-lag from UNCLEAR to HONOURED-TESTED (`tests/ui_markdown_math.rs`), and with the HTML page zoom L:1361-html-zoom-reflow and `f2f5b3a0c` from FEATURE-NOT-PORTED and L:1332-html-preview from HONOURED-UNTESTED to HONOURED-TESTED (`tests/ui_html_preview.rs`); counts recomputed from the TSV.

Batch PV-b (2026-12-10: the video and audio player, decoded by ffmpeg and played through cpal, and video frames as thumbnails) moved L:1058-video-click-fullscreen, L:1926-fullscreen-video-click, L:2010-fullscreen-video-double-click, `547c951a4`, `f8f41aa1b`, L:607-video-preview-frame, R:state-15, L:664-video-preview-resolution, `9c699ba77`, L:823-video-frame-indicator, L:970-bounded-native-video-preview, L:972-minimum-video-dock-containment and `a284dfade` from FEATURE-NOT-PORTED to HONOURED-TESTED (`tests/ui_video_preview.rs`, `tests/ui_thumbnails.rs`, `model::video::ffmpeg`). The count table above is recomputed at merge. Its review round 1 kept them so and added tests for the end of a stream, the sound timeline, atlas release, the ring, whole-frame reads, probe cancellation and `PR_SET_PDEATHSIG`.

Batch H (2026-12-07: image jobs and job surfaces, Open in Terminal, manual hide in peek and Miller) moved six rows: A:049, L:ai-operation-elapsed-stops, `44f4140c9` and `43bdba745` to tested, `377cdd833` and `efe4dbeff` (both delegated to the shared backend) to untested. Counts were updated on 2026-12-06 after the #2022 fix pass (the 2026-12-05 audit had 57 VIOLATED rows and 7 `see lesson` commits), and again after the shared-backend pass (#2022/#2028): trash, permanent delete, the Recycle Bin, drives, the file opener, chmod tolerance and the conflict details now come from or match `explorer-platform`, which resolved 14 VIOLATED rows and the 4 `see lesson` commits. The one VIOLATED row left is the shared Git status scan (A:203). The Folder Peek port (#1238/#1240/#1241) then honoured 16 peek rules; spring-open peeks during drags and lineage peeks remain not ported. The marquee port honoured all 13 marquee RULE rows (10 tested). The Miller columns port honoured 25 Miller rows (23 tested); the Bookmarks drop and the Miller context menu remain not ported. The extra Details columns port (column menu, Length, Resolution, Date opened) honoured the keyed-columns rule (R:comp-15, tested); the lazy Length/Resolution/Date opened values stay not ported until `media_duration`, `image_resolution` and `open_history` move to `explorer-platform` (#2023). The tab strip port (overflow, tab search, drag-reorder) honoured the crowded-strip rule (L:1705, tested) and extended the tests behind #1749. The Folder Peek follow-up (Tiles outline, List card fades, drops into a folder's own tree) honoured the seamless-tab rule (L:1294 and its commit, untested: visual) and tested the same-folder drop rule (`0bd82f8a3`). Batch C (Quick Open and Search in Files on the shared search, thumbnails and preview renditions on the shared `thumbnails` service, the OS clipboard through the shared worker, frontmatter and fullscreen zoom) moved 20 rows to SHARED-BACKEND (search, thumbnail encoding and the clipboard backends are explorer-platform code the shell calls), tested 25 more and left 7 untested, resolved 2 UNCLEAR rows (#1054 renditions) and added the GPUI lesson on fullscreen overlay occlusion; video, PDF, syntax highlighting, Quick Open downvote/debug and the image-paste progress UI stay not ported. Batch E (undo/redo and file history, recovery, the jobs panel, Recycle Bin drag-out restore; 2026-12-07) routed every file mutation through `explorer-platform`'s history, receipts, transfer engine and recovery runtime: 19 rows moved to SHARED-BACKEND (durable moves, claims, retention, admission), 12 were tested and 4 honoured by reading; cross-window drag undo stays not ported. Its Open with chooser (L:822), the platform config watcher (L:938, L:913, R:tauri-15) and the Length / Date opened values (L:995, R:comp-02) moved 4 more rows to SHARED-BACKEND and tested 3. Batch F (2026-12-07: the terminal over the platform PTY, every WebView colour theme and user themes with the picker, thumbnails in rows and at every tile size, folder previews, Quick Open downvote and debug, the platform emptiness probe) tested 15 rows (terminal key ownership, cwd follow, echo tracking, quoting, palette; theme preview/revert, duplicate ids, user themes; the Quick Open breakdown; two thumbnail-size commits), honoured 1 by reading and moved 6 to SHARED-BACKEND (the platform's input sequencer, zsh shim and user-theme listing); layouts and theme-from-image stay not ported. Batch G (2026-12-07: New Window, drags between windows, window-close teardown, Report Issue with draft persistence, attachments and diagnostics, the SCM filter, diffs and per-file history, the tab-title setting) tested 24 rows (new-window path/view/size/focus, cross-window drag and its shared undo, the in-flight report toast, draft ownership and persistence, no log tails, video attachments, diff refresh and preview routing, the SCM filter's empty states) and honoured 4 by reading (window registry, app-wide clipboard, host-pinned report URLs, bounded attachment reads); reopening closed windows, tab transfer, the recent-actions trail and slow-load diagnostics stay not ported. Its review found that a path-set match must not grant a move to an OS drop (the WebView's #1283; `lessons/2022-gpui-cross-window-drag.md`). The tab-strip fillet fix (2026-12-07) reclassified three rows from N/A-WEBVIEW to tested RULE rows: the scroller bleed that keeps the last tab's right foot (L:1734-tab-slide-fillets) and the hover pill that must not fight the fillet (A:192, `539feaf1d`), and added the tested GPUI lesson on transparent fillet holes (`lessons/2022-gpui-tab-fillets.md`). 137 fix commits share an issue number with a lesson and inherit its classification (status `see lesson` when the lesson is VIOLATED, so each violation is counted once). The plugins and AI port (2026-12-07, ADR 0033) moved 12 rules to tested and 6 to untested (shared-backend profile ownership, serialized package actions). The layout themes port (2026-12-07, #2022: layouts resolved from the WebView's stylesheets) reclassified four layout rows from N/A-WEBVIEW to RULE: the tab owning the window (L:1785, tested), the islands' tab accent (L:1891, untested), Soft Cards' card gap (`283eb119a`, untested) and the ledger's monospace chrome (`bd6b75b78`, not ported), and tested the terminal island half of L:1651; its lesson (`lessons/2022-gpui-layout-tokens.md`) is a tested GPUI row. Batch IE (2026-12-07, `9e1100211`: the image editor and clipboard-image progress) tested five rows (L:681, L:982 and `7d13f05d4`; L:722 and `70f5c0b81`), added its GPUI lesson (`lessons/2022-gpui-image-editor.md`, tested) and moved `151002923` to SHARED-BACKEND: the Codex image editing it fixed left the app in #996, and its rule (find CLIs outside the desktop PATH) lives on in the platform's AI CLI lookup, which the shell's text service uses.

Batch GG (2026-12-07: git graph layout, inline details/diffs/commit panel, column/gutter resize, branch-status badges, base-update merge muting, lineage tracing, author filter & branch search, merge-base jump, snapshot cache, F5 local-branch sync, chip/reference menus) moved 7 rows from FEATURE-NOT-PORTED to HONOURED-TESTED: `L:1081-trunk-aware-branch-status`, `L:1281-merge-base-jump-filter-reload-race`, `L:1590-sync-branches-linked-worktree`, `afe5cc888`, `87aa3b6f4`, `ae0bf3c5b`, and `R:gg-02`. Batch H (2026-12-07: image jobs and job surfaces, Open in Terminal, manual hide in peek and Miller) moved six rows: A:049, L:ai-operation-elapsed-stops, `44f4140c9` and `43bdba745` to tested, `377cdd833` and `efe4dbeff` (both delegated to the shared backend) to untested. Counts were updated on 2026-12-06 after the #2022 fix pass (the 2026-12-05 audit had 57 VIOLATED rows and 7 `see lesson` commits), and again after the shared-backend pass (#2022/#2028): trash, permanent delete, the Recycle Bin, drives, the file opener, chmod tolerance and the conflict details now come from or match `explorer-platform`, which resolved 14 VIOLATED rows and the 4 `see lesson` commits. The one VIOLATED row left is the shared Git status scan (A:203). The Folder Peek port (#1238/#1240/#1241) then honoured 16 peek rules; spring-open peeks during drags and lineage peeks remain not ported. The marquee port honoured all 13 marquee RULE rows (10 tested). The Miller columns port honoured 25 Miller rows (23 tested); the Bookmarks drop and the Miller context menu remain not ported. The extra Details columns port (column menu, Length, Resolution, Date opened) honoured the keyed-columns rule (R:comp-15, tested); the lazy Length/Resolution/Date opened values stay not ported until `media_duration`, `image_resolution` and `open_history` move to `explorer-platform` (#2023). The tab strip port (overflow, tab search, drag-reorder) honoured the crowded-strip rule (L:1705, tested) and extended the tests behind #1749. The Folder Peek follow-up (Tiles outline, List card fades, drops into a folder's own tree) honoured the seamless-tab rule (L:1294 and its commit, untested: visual) and tested the same-folder drop rule (`0bd82f8a3`). Batch C (Quick Open and Search in Files on the shared search, thumbnails and preview renditions on the shared `thumbnails` service, the OS clipboard through the shared worker, frontmatter and fullscreen zoom) moved 20 rows to SHARED-BACKEND (search, thumbnail encoding and the clipboard backends are explorer-platform code the shell calls), tested 25 more and left 7 untested, resolved 2 UNCLEAR rows (#1054 renditions) and added the GPUI lesson on fullscreen overlay occlusion; video, PDF, syntax highlighting, Quick Open downvote/debug and the image-paste progress UI stay not ported. Batch E (undo/redo and file history, recovery, the jobs panel, Recycle Bin drag-out restore; 2026-12-07) routed every file mutation through `explorer-platform`'s history, receipts, transfer engine and recovery runtime: 19 rows moved to SHARED-BACKEND (durable moves, claims, retention, admission), 12 were tested and 4 honoured by reading; cross-window drag undo stays not ported. Its Open with chooser (L:822), the platform config watcher (L:938, L:913, R:tauri-15) and the Length / Date opened values (L:995, R:comp-02) moved 4 more rows to SHARED-BACKEND and tested 3. Batch F (2026-12-07: the terminal over the platform PTY, every WebView colour theme and user themes with the picker, thumbnails in rows and at every tile size, folder previews, Quick Open downvote and debug, the platform emptiness probe) tested 15 rows (terminal key ownership, cwd follow, echo tracking, quoting, palette; theme preview/revert, duplicate ids, user themes; the Quick Open breakdown; two thumbnail-size commits), honoured 1 by reading and moved 6 to SHARED-BACKEND (the platform's input sequencer, zsh shim and user-theme listing); layouts and theme-from-image stay not ported. Batch G (2026-12-07: New Window, drags between windows, window-close teardown, Report Issue with draft persistence, attachments and diagnostics, the SCM filter, diffs and per-file history, the tab-title setting) tested 24 rows (new-window path/view/size/focus, cross-window drag and its shared undo, the in-flight report toast, draft ownership and persistence, no log tails, video attachments, diff refresh and preview routing, the SCM filter's empty states) and honoured 4 by reading (window registry, app-wide clipboard, host-pinned report URLs, bounded attachment reads); reopening closed windows, tab transfer, the recent-actions trail and slow-load diagnostics stay not ported. Its review found that a path-set match must not grant a move to an OS drop (the WebView's #1283; `lessons/2022-gpui-cross-window-drag.md`). The tab-strip fillet fix (2026-12-07) reclassified three rows from N/A-WEBVIEW to tested RULE rows: the scroller bleed that keeps the last tab's right foot (L:1734-tab-slide-fillets) and the hover pill that must not fight the fillet (A:192, `539feaf1d`), and added the tested GPUI lesson on transparent fillet holes (`lessons/2022-gpui-tab-fillets.md`). 137 fix commits share an issue number with a lesson and inherit its classification (status `see lesson` when the lesson is VIOLATED, so each violation is counted once). The plugins and AI port (2026-12-07, ADR 0033) moved 12 rules to tested and 6 to untested (shared-backend profile ownership, serialized package actions). Batch IE (2026-12-07, `9e1100211`: the image editor and clipboard-image progress) tested five rows (L:681, L:982 and `7d13f05d4`; L:722 and `70f5c0b81`), added its GPUI lesson (`lessons/2022-gpui-image-editor.md`, tested) and moved `151002923` to SHARED-BACKEND: the Codex image editing it fixed left the app in #996, and its rule (find CLIs outside the desktop PATH) lives on in the platform's AI CLI lookup, which the shell's text service uses.


## Must fix (VIOLATED)

VIOLATED rows grouped into defects, ranked by severity (data loss > crash > wrong behaviour > cosmetic; no crash was found). Paths are under `src-tauri/crates/explorer-gpui/src/` unless stated; line numbers are from 2026-12-05 and drift while the shell is edited. Every defect was re-read against the GPUI code by the ledger author, not only by the classifier.

| # | Severity | Defect | Where | Failure scenario | Source items | Status (2026-12-06) |
|---|---|---|---|---|---|---|
| 1 | data-loss | Permanent delete removes by pathname and crosses mount points | model/fs_ops.rs:177-187 (`delete_permanently`: `symlink_metadata`, then `fs::remove_dir_all` / `fs::remove_file`) | Deleting a folder that has a filesystem mounted inside it (bind mount, sshfs, USB under `~/mnt/x`) deletes the mounted contents too, because std `remove_dir_all` does not stop at a device change. Also: an entry swapped between the check and the delete is removed instead (narrow TOCTOU), and the loop stops at the first error with a partial delete and no list of what went. The Tauri shell captures the entry, checks identity and stays on one filesystem (`contained_removal`). | [L:739-permanent-delete-identity](lessons/739-permanent-delete-identity.md) | Fixed (#2022/#2028): Shift+Delete goes through explorer-platform `files::trash::delete` (prepared identity capture, contained removal); `delete_permanently` deleted |
| 2 | wrong-behaviour | Move to Trash goes through the `trash` crate's own fallbacks | model/fs_ops.rs:173-175 (`trash::delete_all`, trash 5.4.0 in the GPUI lockfile) | (1) On a GVfs (Google Drive) folder, Delete shows the crate's raw error with no "use Delete Permanently" offer. (2) On rclone/ocamlfuse-style mounts the crate creates and uses `$topdir/.Trash-$uid` without the private-directory check (`freedesktop.rs:473-477`), so trashed files land in a world-readable folder. (3) When the per-volume trash fails with PermissionDenied it falls back to the home trash with a cross-device copy then `remove_dir_all` of the source (`freedesktop.rs:63-64, 600-615`): a slow full copy that ADR 0019 rules out, and the source removal has the mount-crossing problem above. | [L:1508-gvfs-google-drive-delete](lessons/1508-gvfs-google-drive-delete.md), [L:1550-no-usable-trash-permanent-delete-fallback](lessons/1550-no-usable-trash-permanent-delete-fallback.md) | Fixed (#2022/#2028): trash crate removed; platform trash placement (ADR 0019) with the confirmed permanent-delete offer for `trash_unavailable` items |
| 3 | wrong-behaviour | Recycle Bin is the raw `Trash/files` directory | ui/sidebar.rs:41-48 (`trash_dir`), ui/workspace.rs:566 (`OpenRecycleBin`) | The pane lists payload files under their stored names, with no original location or restore. Delete, rename or paste inside it act on trash payloads and orphan their `.trashinfo` files (Delete re-trashes a trashed file into the same trash). Items trashed on other volumes are missing. A relative `XDG_DATA_HOME` resolves against the cwd (only an empty value is ignored). The folder then also shows up in Recent (see below). | [L:863-in-app-trash](lessons/863-in-app-trash.md), [L:660-linux-recycle-bin-launcher-fallback](lessons/660-linux-recycle-bin-launcher-fallback.md) | Fixed (#2022/#2028): `trash://` pane view over platform `trash_inventory` with original location, restore (refuses occupied destinations) and purge by ID (tests/ui_trash.rs) |
| 4 | wrong-behaviour | Copy fails on filesystems that refuse chmod | model/fs_ops.rs:491 (dirs), :513 (`to.set_permissions(perms)` in `copy_file_new`) | Pasting into a GVfs Google Drive or other FUSE mount that answers chmod with ENOTSUP fails on the first file and leaves that file behind. The Tauri copier tolerates only ENOTSUP/EOPNOTSUPP for mode preservation. | [L:1507-gvfs-copy-mode-enotsup](lessons/1507-gvfs-copy-mode-enotsup.md) | Fixed (#2022): `apply_mode` tolerates only ENOTSUP/EOPNOTSUPP (fs_ops.rs copying_onto_a_filesystem_without_modes_still_succeeds) |
| 5 | wrong-behaviour | The shared `settings.json` is rewritten world-readable | model/settings_file.rs:126-143 (`write_atomic`: `std::fs::write(&tmp, …)` then rename) | The WebView writes `settings.json` 0600 because it can hold API keys. A GPUI save replaces it with a umask-default (usually 0644) file, also through a dotfile-manager symlink target. | `b682a6dfc` | Already honoured; evidence was stale |
| 6 | wrong-behaviour | Open folder deleted: the pane stays on an error screen | model/pane.rs:209-214 (`apply_load` Err: `self.error = Some(e); self.listing = None`), ui/pane.rs ~1565-1572 (placeholder) | `rm -rf` of the open folder from a terminal, or deleting it from the other pane: the watcher reload lands on "The folder does not exist." until the user clicks Go back. The WebView falls back to the nearest existing parent. | A:153, `a49730bbe`, `c00b8fe66`, `ee3342076` | Fixed `08681afca` |
| 7 | wrong-behaviour | Watcher refresh has no single-pending cap or backoff | ui/pane.rs:52 (`WATCH_DEBOUNCE` 150 ms), :271-284 (`watch`), :240 (`load_task` replaced each refresh) | In a directory that changes continuously (`/tmp`, a build output folder) with a listing slower than the event interval, each refresh drops the in-flight load, so the pane can stop updating altogether while the CPU keeps rescanning. The WebView keeps one pending request, backs off from slow listings and enforces a minimum interval per directory. | [L:482-adaptive-watcher-refresh-backoff](lessons/482-adaptive-watcher-refresh-backoff.md), `7abe389c5`, `820757a29` | Fixed `08681afca` |
| 8 | wrong-behaviour | Blocking filesystem calls on the UI thread | ui/pane.rs:775-796 (`commit_edit`: `fs_ops::rename`, `create_dir`, `create_file`), ui/workspace.rs:~670-690 (`update_suggestions`: `read_dir` per keystroke), ui/sidebar.rs:51-70,171 (`removable_drives` read on every sidebar render) | On a stalled NFS/SMB/sshfs mount, committing a rename or new folder, typing in the address bar, or any sidebar repaint freezes the window. Delete and paste already run on the background executor. | A:098, `bf6f667d0`, A:161 | Fixed `9a87a7155`, `27010520c`, `377cc7430`; sidebar per-render stats stay with #10 |
| 9 | wrong-behaviour | Recent folders: no existence prune, every navigation recorded, Trash included | model/store.rs:180-202 (`recent_folders`), ui/sidebar.rs:~138, ui/workspace.rs:310-312 (`record_access` on every `Navigated`) | A deleted or moved folder stays in Recent and in empty-query Quick Open, and clicking it errors. Plain browsing ranks every folder passed through (the WebView records only file actions since commit 4bf441b63). Opening the Recycle Bin puts `Trash/files` in Recent next to the dedicated row. | A:034, A:051, A:168, `911505710`, `d628da500`, `2c958cfaf`, `4bf441b63`, [L:1893-trash-in-sidebar-recent](lessons/1893-trash-in-sidebar-recent.md) | Fixed `ff0a983d5` |
| 10 | wrong-behaviour | Removable drives: hardcoded Linux paths, never refreshed | ui/sidebar.rs:51-70 (`removable_drives`), :171 | Only `/run/media/$USER` and `/media/$USER` are read, so macOS `/Volumes`, Windows drives, `/mnt` and other mount points never show, and the list is empty when `USER` is unset (desktop launches). Nothing watches the mount base, so insert/eject shows only on an unrelated repaint. The Tauri shell reads the mount table (Linux) and watches it. | A:052, A:071, [L:546-linux-mount-table-drive-enumeration](lessons/546-linux-mount-table-drive-enumeration.md), `c0ea4a86a`, `a44bdfc30` | Fixed (#2022): `files::drives::list` off the UI thread, Linux volume monitor (ui/drives.rs) |
| 11 | wrong-behaviour | Quick Open never finds recent or frecent paths outside the current folder | ui/picker.rs:~165-190 (walks only `self.cwd`), model/quick_open.rs:194 (`score_known`, used only by its test) | From `~/Repos/x`, typing "wall" cannot find `~/Pictures/Wallpaper`, which the WebView finds through its injected recent/frecency candidates. Also no trailing debounce: every keystroke starts a walk (the previous one is cancelled). | A:162, `28fbe42be`, `45a050a3e`, [L:600-quick-open-search-debounce](lessons/600-quick-open-search-debounce.md) | Fixed `ff0a983d5` |
| 12 | wrong-behaviour | Settings autoreload misses a symlinked `settings.json` | ui/mod.rs:39-62 (`watch_settings` watches the settings directory only; its comment admits it) | With `settings.json` linked into a dotfile repo (chezmoi, nix), edits at the target are never adopted live. Writes already follow the link. | [L:604-config-autoreload-symlinks](lessons/604-config-autoreload-symlinks.md), R:tauri-14 (`src-tauri/CLAUDE.md`), `67ee4a970`, `9e27bbef3` | Fixed `25b49008c` |
| 13 | wrong-behaviour | Git graph: first paint waits for a full status scan; graph does not follow navigation | model/git_graph.rs:189-205 (`load_snapshot` computes `working_files` in the same blocking load), ui/pane/git.rs:197-216 (graph built once for `repo.root`) | On a big repository the graph shows nothing until `collect_status` finishes, although the revwalk takes milliseconds. Navigating the pane to another repository or a non-repo folder (sidebar, breadcrumbs) keeps showing the old graph. Graph, SCM panel and badges also each run their own status scan per change. | A:013, `34f6e2730`, A:203 | Fixed `c8d2f9181`; shared status scan (A:203) fixed in Batch GG2 |
| 14 | wrong-behaviour | Drag and drop ignores Ctrl | ui/pane.rs:~1199-1205 (row drop: always `TransferMode::Move`), :~1717-1732 (pane drop: external always `Copy`, internal always `Move`) | There is no way to copy by dragging between panes or folders; the WebView moves by default and copies with Ctrl, for internal and external drops alike. | A:143 | Fixed `fc2ed1d34`; external drops copy (`634a45828`) |
| 15 | wrong-behaviour | Preview dock size is not capped to the window | domain/preview.rs:166-181 (`HEIGHT_RANGE`/`WIDTH_RANGE` fixed 120-600 / 160-600), ui/workspace.rs:~1361 | A persisted 600 px bottom or top dock in a small window (minimum height 320) leaves the file list with no usable height; the WebView caps the dock to the available size minus a file-list floor. | R:comp-28 (`src/lib/components/CLAUDE.md`) | Fixed `629b0cad0` |
| 16 | wrong-behaviour | Opening a file uses xdg-open content sniffing | ui/app_state.rs:47-49 (`opener::open`) | `.md`, `.ts` and similar files sniffed as text/plain open in the wrong application on Linux; the WebView resolves the handler from the extension through xdg-mime. | `e2ed5bb44` | Fixed (#2022): `external_apps::open_file` from explorer-platform; `opener` removed |
| 17 | wrong-behaviour | Breadcrumbs split POSIX names on backslash | domain/paths.rs:10-12 (`segments` splits on `/` and `\`), used by breadcrumbs (~:96) and `basename` | A folder named `a\b` shows two crumbs, and clicking the first navigates to a path that does not exist. | [L:1597-windows-autocomplete-and-remote-branch-suffix](lessons/1597-windows-autocomplete-and-remote-branch-suffix.md) | Fixed `43a6b034e` |
| 18 | wrong-behaviour | Command line: only the first argument is read | main.rs:3-9 (`std::env::args().nth(1)`) | `explorer-gpui --new-tab /path` (or any leading flag) opens `--new-tab` as a path and falls back, dropping the real path. | [L:1478-cli-new-tab](lessons/1478-cli-new-tab.md) | Fixed `43a6b034e` (first positional wins, as in the WebView) |
| 19 | wrong-behaviour | Ctrl+F in Settings reaches the file-list filter (settings UI in progress) | ui/settings.rs:218 (`key` handles Escape only), ui/workspace.rs (overlay inside the Workspace key context) | Ctrl+F while Settings is open runs FilterCurrentDir and focuses the filter bar behind the overlay instead of the Settings search. Re-check when the settings port lands. | `1e4fe6791` | Fixed `25b49008c` |
| 20 | cosmetic | Conflict dialog gives nothing to compare | ui/dialogs.rs:~235 | "name already exists in this folder." without size or date for either file, so Replace is a blind choice. | A:118, `af31067cc` | Fixed (#2022): Source/Existing size and age (dialogs.rs conflict_details, ui_workspace cut_paste_moves_and_conflicts_prompt) |
| 21 | cosmetic | Any `.git` marker makes a folder look like a repository | ui/pane.rs:236 (`ScanOptions::default()`: `git_repo_validator` None, explorer-core vfs.rs:89,187) | A folder with a stale `.git` file or directory gets the repository icon; pass a libgit2 validator as the Tauri shell does. | [L:609-validate-git-folder-markers](lessons/609-validate-git-folder-markers.md), `ef02d3e2e` | Fixed `c8d2f9181` |
| 22 | cosmetic | System folders cannot be removed from the sidebar | ui/sidebar.rs:~96 (system rows `removable: None`); model/store.rs:47,133 (`hidden_system_folders` read, never set) | Videos, Music and the rest stay pinned; the store supports hiding them but no UI action does. | A:104, `e43a66cee` | Fixed `6d5c07617` |
| 23 | cosmetic | Platform wording: "Recycle Bin" on Linux and macOS | ui/dialogs.rs:37, :56 | Delete confirmations say "will be moved to the Recycle Bin" on every OS; the WebView says Trash outside Windows. | [L:1919-recycle-bin-label](lessons/1919-recycle-bin-label.md) | Dialog matches the WebView (it also says Recycle Bin); toast fixed `6d5c07617` |
| 24 | cosmetic | Cut items are not dimmed | ui/pane.rs:~1075 (`secondary` covers hidden and empty folders only) | After Cut, nothing marks the entries waiting to move, in any view. | `92c38331d` | Fixed `6d5c07617` |
| 25 | cosmetic | Address-bar suggestions skip symlinked folders | ui/workspace.rs:~688 (`e.file_type()` does not follow links) | Symlinked folders are never suggested. | A:127 | Fixed `27010520c` |
| 26 | cosmetic | Git graph changed-file paths are not truncated | ui/git_graph.rs:~940 | Long paths wrap or overflow instead of one line with the basename kept. | `85312a65a` | Fixed `c8d2f9181` |

## Unclear

Each says what would settle it.

| Item | Feature | Rule | What would resolve it |
|---|---|---|---|
| [L:1014-preview-revisit-reload](lessons/1014-preview-revisit-reload.md) | preview | revisiting a recent image should not reload visibly. | GPUI drops images from cache on move-on (tests/ui_preview.rs:660); needs timing check of large-PNG revisit. |
| [L:1173-tab-switch-remount](lessons/1173-tab-switch-remount.md) | tabs-panes | tab switch is cheap and keeps scroll offset. | tests/ui_workspace.rs:596 tabs_open_close_and_reopen has no scroll assertion; check GPUI per-tab scroll state. |
| [L:1416-large-folder-memory](lessons/1416-large-folder-memory.md) | listing-backend | transient listing memory must be returned (malloc_trim/arena cap). | GPUI uses explorer-core listing; resolve by measuring PSS of GPUI after 500k open/close cycles. |
| [L:1417-large-folder-pipeline](lessons/1417-large-folder-pipeline.md) | listing-backend | 100k/500k open perf budget. | IPC part N/A natively; scan uses shared explorer-core. Resolve by timing GPUI open of 500k fixture. |
| [L:1418-markdown-preview-navigation-lag](lessons/1418-markdown-preview-navigation-lag.md) | preview | preview render must not block key-repeat selection. | Resolve by checking GPUI model/preview.rs debounce/cancel and timing a large markdown. |
| [L:1552-horizon-git-folder-red](lessons/1552-horizon-git-folder-red.md) | themes-zoom | git tint distinct from critical colour per theme. | Resolved (batch L2): HONOURED-TESTED (`domain::theme::tests::repository_folder_git_tint_stays_distinct_from_critical_and_folder_in_every_builtin_theme`). |
| [L:1703-pane-continuity](lessons/1703-pane-continuity.md) | tabs-panes | palette command after split runs on new active pane. | Resolve with GPUI test: split, open ctrl-shift-p, run view command, check which pane changed (ui_workspace.rs:625 does not). |
| [L:1746-rename-word-punctuation](lessons/1746-rename-word-punctuation.md) | file-ops | rename Ctrl+Arrow/Backspace stop at every non-alnum. | GPUI uses gpui-component InputState (pane.rs:700); its word rules are third-party. Resolve with a UI test on 'a&b'. |
| [L:1806-gtk-delayed-selection-ack](lessons/1806-gtk-delayed-selection-ack.md) | dnd | external file drop acks even if URI data arrives after last motion. | GPUI accepts ExternalPaths (pane.rs:1717) but ack is in GPUI platform layer; resolve with native Wayland/X11 drop test. |
| [L:29-drop-policy-differential](lessons/29-drop-policy-differential.md) | dnd | drop outcome follows policy matrix. | GPUI ui/pane.rs:1199,1717-1732 hardcodes Move internal/Copy external, no modifier or cross-window handling; need oracle compare to judge. |
| [L:797-keyboard-traversal](lessons/797-keyboard-traversal.md) | keyboard-focus | every region keyboard-operable, visible themed focus indicator. | GPUI uses track_focus (pane.rs:1684) but no tab_stop/focus-ring code or Tab-cycle test found. Resolve: audit Tab traversal. |
| [L:trace-31-cross-pane-selection](lessons/trace-31-cross-pane-selection.md) | selection | additive cross-pane click keeps active-pane focus. | Resolved (batch DV): FEATURE-NOT-PORTED, deferred with `LB:cross-pane-selection` (batch DD). GPUI mouse-down always emits PaneEvent::Activated (pane.rs:1780); need product decision plus test of ctrl-click in inactive pane. |
| [L:trace-virtual-viewport](lessons/trace-virtual-viewport.md) | file-list-views | cursor stays revealed when viewport shrinks (e.g. | Resolved (batch DV): HONOURED-TESTED (`ui_file_views::a_revealed_cursor_stays_in_view_when_the_list_shrinks`). preview dock opens). Resolve by reading ui/pane.rs scroll-to-cursor on resize; no test found. |
| A:077 | tabs-panes | new tab renders instantly, no empty flash. | workspace.rs:377 new_tab_at builds fresh state via initial_pane_state (async scan, shows Loading...); would need to check whether it seeds listing. |
| A:181 | file-list-views | inline rename box fits long names in every view. | Resolved (batch PV-a2): HONOURED-TESTED; see the row below.
| A:185 | preview | bound image decode dims/alloc and file size. | HONOURED-TESTED (PR1 (review and recheck fixes, rounds 1–7): every preview picture is decoded by the shell's own loaders (`ui::preview::picture::PreviewPicture`, and `DocumentPicture` for an HTML preview's `data:` images), never GPUI's. Guards never trust an estimate: the load reads a bounded header only (`model::picture::probe_file`) for the Pixels row and refuses a header no decode could draw; the SVG root scan (`domain::image_budget::svg_root`, tokenised as XML attributes; a size behind an entity is unknown) only fills that row. The decode does its own single read and is the guard (`load_file`): the format is sniffed from the content (never the name); its plan counts what the decoder holds (`plan_still`: a JPEG decoder's copy of the file and a progressive one's coefficients; `plan_animation`: an animation decoder's canvases, so the plan matches the decoder's own limit and a GIF the probe passes decodes); a still streams from the file into one buffer converted and oriented in place; an animation's canvas comes from its decoder (a WebP naming two `VP8X` canvases is refused) and a running `FrameBudget` counts the file, the decoder's canvases and each frame as it arrives, falling back to the first frame past 256 MB. What a decode keeps is counted from its result: the revisit cache counts each picture as the pixels its decode produced (`DecodedSizes`, `PreviewImageCache::measure`), and an HTML document reserves each `data:` image's produced bytes from its 256 MB budget once decoded (one decode at a time; past the budget that image is dropped, the earlier stay); a document's keys are recorded as their loads start and an evicted document draws nothing more. SVG source is capped at 16 MiB after inflating (SVGZ too) and drawn out of process, since no in-process bound on resvg's work is complete and a failed allocation inside it aborts the process: this binary started in its helper mode (`model::svg_raster`, `--te-svg-raster-v2`, handled in `main` before any UI; any other `--te-svg-raster*` marker exits 64, so a mismatched shell never starts the GUI from a preview) reads the side to draw at and the source on stdin and writes a BGRA frame or a refusal on stdout, which the parent checks against that side and the decode budget; it runs under hard limits, each lowered from what it inherited and never raised (Linux `RLIMIT_DATA` 1 GiB, `RLIMIT_CPU` 20 s, no core dump, not dumpable, killed with its parent, and it exits if its parent, named in its environment, is already gone once that is armed; Windows started suspended and resumed only once in a Job object the parent holds, with a process memory and CPU-time limit, die-on-unhandled-exception and kill-on-close; macOS enforces no memory rlimit, so there the deadline bounds it), with its environment cleared but for its loader's and fonts' variables (`USERPROFILE` on Windows), no network code and no file read beside the SVG. A child that dies at a resource limit (an abort on a failed allocation, `SIGXCPU`/`SIGKILL` from the CPU limit, the Windows fail-fast, no-memory and quota codes) is tried once more at 4096, 2048, then 1024 a side, since a large canvas's layers (nested opacity groups, a mask over opacity) outgrow 1 GiB at 8192; a panic, a refusal, a deadline kill or garbage is not retried. Measured (2026-12-10, debug build): 13–17 ms per SVG for the process (median 14 ms, about 1 ms more with text); inline `data:` icons are drawn one after another. The queue (`model::svg_worker`) runs one child at a time, newest first, drops jobs for pictures no preview shows, kills a running child once no preview shows its picture or at 10 s, and remembers neither as a failure: the next preview to show that picture draws it again. A refusal, a panic, an abort, running out of memory, or a garbage or short answer fails that picture alone ("Cannot preview image") and writes no crash report. Filter work (morphology radius × region, convolution, turbulence) still bounds the raster to 2048, 1024 or 512 a side, else the SVG is refused, as the child's first guess. A JPEG's probe seeks over its metadata segments to its frame header (past stray, fill and stuffed bytes between segments, as zune-jpeg resynchronises) and takes its size from there (camera and editor metadata can push it past the first MiB), refusing exactly the frames the decoder refuses (lossless, differential and arithmetic-coded frames, 12-bit, a height left to `DNL`, a horizontal sampling factor not 1, 2 or 4, a vertical one not 1–4, bad tables), so the Pixels row never promises a picture the decode cannot draw. An in-process codec panic fails its picture without a crash report (`model::crash::contained`: a thread-local scope the panic hook honours). Evictions look pictures up in what the shell recorded (`DecodedSizes` keeps a weak handle to each drawn image; a document keeps its own), never in GPUI's cache, whose lookup starts a load; a retired document starts no load. Markdown draws no images (as the WebView); embedded SVG pictures are budgeted and files beside an SVG are never read; content no decoder reads, and a decode that fails after its header passed, show "Cannot preview image". The crop editor's provisional picture uses the same loader. Tests fail with each check removed: `model::picture::tests`, `domain::image_budget::tests`, `domain::preview_image_cache::tests`, `model::svg_raster::tests` (the protocol refuses short, long, garbage and past-budget answers), `model::svg_worker::tests`, `tests/svg_raster.rs` (the real helper: a real resvg draw, an inherited-environment check, a hung child killed at its deadline and retried when shown again, a child nobody wants killed with the newest job next, a panic with no crash report, out of memory, garbage, short answers and refusals failed with one child, a 4096 canvas past the memory limit drawn at 4096, lower inherited hard limits, a parent already gone, unknown markers exiting 64), `tests/crash_scope.rs` (a contained panic writes no report, any other does), `tests/picture_peak.rs` (counting allocator: a turned JPEG, a 16-bit PNG and a progressive JPEG peak within what their plan counts; a progressive header past the budget is refused before it allocates), `model::picture::tests::a_jpeg_whose_metadata_passes_the_head_still_probes_and_decodes` (17×64 KB APP1, 60× extended XMP, 20× ICC, 18× APP13), `model::picture::tests::the_jpeg_probe_refuses_what_its_decoder_refuses`, `domain::image_budget::tests::a_frame_header_its_decoder_refuses_parses_to_nothing`, `ui_preview::{pictures_are_decoded_within_the_budget, a_hung_svg_never_holds_up_the_next_picture, an_svg_render_past_its_deadline_is_killed_and_retried_on_return, a_panicking_svg_render_fails_only_its_own_picture, a_retired_document_starts_no_picture_load, evicting_a_picture_never_loaded_starts_no_load, html_pictures_are_data_urls_decoded_within_one_document_budget, html_pictures_are_counted_as_drawn_not_as_their_roots_claim, the_revisit_cache_counts_pictures_as_drawn_not_as_their_roots_claim, a_document_evicted_before_its_pictures_load_leaves_none_behind, a_closed_preview_is_forgotten_by_the_svg_worker, a_gif_the_decoder_cannot_draw_says_so, a_picture_whose_decode_fails_says_so}`.) Selection-contract part is Svelte-only. |
| A:213 | tabs-panes | tab-bar visibility keeps the show-window-controls clause. | Resolved (2026-12-07): HONOURED-TESTED, see the main table. |
| `8aefcc39b` | file-ops | fix: rename word movement stops at every punctuation character (#1746) (#1761) | Same fix as L:1746-rename-word-punctuation. |
| `9e0a71f9c` | preview | bound image decode dims/alloc. | ui/preview.rs:563 img(path) no explicit limits (model/preview.rs:275 reads header only). Resolve: preview a huge-dimension PNG. |
| `8b8cb3cd5` | file-ops | fix: details view name overflow + custom word-nav in rename input | No word-boundary code in GPUI src; depends on gpui_kit Input default Ctrl+Arrow motion. Resolve by reading gpui_kit input word motion or a rename test. |
| `698b1f82b` | breadcrumbs-address | nav buttons yield to address bar when narrow. | GPUI truncates crumbs by measured width (workspace.rs:82) but nav-button hiding not seen; resolve by narrowing window. |
| `671c1abdc` | window-chrome | menus stay on screen. | GPUI uses gpui_kit PopupMenu (pane.rs:1753); edge fitting unverified, open a menu at bottom-right to check. |

## Read before porting

FEATURE-NOT-PORTED rules grouped by feature area, largest first. A port agent for a feature reads its group (and greps `docs/gpui-lessons-index.tsv` by feature) before writing code.


### terminal (36)

- [L:1580-terminal-restart-navigation](lessons/1580-terminal-restart-navigation.md): follow-cwd reconciles once shell ready.
- [L:1597-powershell-terminal-quoting](lessons/1597-powershell-terminal-quoting.md): PowerShell terminal paths were double-quoted (#1597)
- [L:1651-terminal-theme-and-island](lessons/1651-terminal-theme-and-island.md): #1651 — Terminal didn't match the theme, and wasn't an island
- [L:496-terminal-app-keybindings](lessons/496-terminal-app-keybindings.md): terminal owns non-allowlisted keys.
- [L:608-terminal-toggle-from-focused-terminal](lessons/608-terminal-toggle-from-focused-terminal.md): terminal toggle chord escapes terminal focus.
- [L:709-terminal-input-order](lessons/709-terminal-input-order.md): #709 — Terminal input reached the PTY out of order
- [L:779-zsh-shim-race](lessons/779-zsh-shim-race.md): never delete shared dir others read; atomic rename.
- [L:784-zsh-shim-history-path](lessons/784-zsh-shim-history-path.md): injected shell shim must keep user HISTFILE.
- [L:882-terminal-input-queue](lessons/882-terminal-input-queue.md): #882 — One terminal input queue, ordered by the backend
- [L:929-pty-resize-readline-race](lessons/929-pty-resize-readline-race.md): #929 — A PTY resize lost to readline's prompt preparation
- A:011: counted echo tracker.
- A:014: register listeners before emitter starts.
- A:197: shell owns plain/single-Ctrl keys, app owns Alt/Meta/Ctrl+Shift.
- `c9248d576`: fix: quote PowerShell terminal paths verbatim (#1597) (#1912)
- `1f571d601`: fix: terminal matches theme colours and floats on its own island (#1651) (#1652)
- `a75672a26`: terminal shell shims.
- `5cef5c6a4`: fix: replace zsh shim files atomically instead of rebuilding the directory (#779) (#780)
- `bbf742dc6`: fix: keep terminal input in order on its way to the PTY (#709) (#775)
- `7a734c62e`: fix: keep Alt+M T available from terminal focus (#618)
- `6e9c930e1`: fix: let terminal apps own non-core keybindings (#583)
- `1a526c2e2`: fix: terminal keeps primary-modifier clipboard combos on mac (#403)
- `6ee2fdb60`: fix: terminal cd sync speaks the spawned shell's dialect (#409, #418)
- `8ab1d9886`: WSL folders open terminal via wsl.exe.
- `261efaed0`: terminal Ctrl+C copies when selection.
- `72eb4bab6`: injected cd echoes must not navigate pane.
- `305772604`: cwd sync must not race tab switches.
- `c2c582d3d`: app Ctrl shortcuts beat shell in terminal.
- `cdc1655ac`: fix: app shortcuts take precedence over the shell while terminal focused (#249)
- `d61d9c11b`: Alt+M T toggles terminal.
- `44f4140c9`: fix: Alt+M T opens the integrated terminal panel when the option is enabled (#237)
- `b7e53d755`: fix: terminal opened blank when the prompt raced listener registration (#201)
- `044673a8f`: fix: terminal/plugin hardening batch (#154)
- `304b53b65`: fix: Windows cd sync sent a corrupting Ctrl+U prefix (#150)
- `175b99bcb`: fix: fix alt+m t terminal shortcut printing garbage (#fix/terminal-shortcut-garbage)
- `efe4dbeff`: open-in-terminal uses per-emulator cwd args.
- R:domain-05 (`src/lib/domain/CLAUDE.md`): terminal owns keys except allowlist.

### folder-peek (30)

- [L:1240-folder-peek-list](lessons/1240-folder-peek-list.md): List cards (#1240, folder peek phase 3)
- [L:1241-folder-peek-tiles](lessons/1241-folder-peek-tiles.md): Tiles panels (#1241, folder peek phase 4)
- [L:1242-folder-peek-spring-load](lessons/1242-folder-peek-spring-load.md): Spring-loaded peeks (#1242, folder peek phase 5)
- [L:1260-peek-overflow-ancestor-notifications](lessons/1260-peek-overflow-ancestor-notifications.md): 1260 — An evicted peek can receive an ancestor refresh
- [L:1269-spring-load-gesture-identity](lessons/1269-spring-load-gesture-identity.md): #1269: spring-load follow-ups
- [L:1294-tiles-peek-tab-and-tile-size](lessons/1294-tiles-peek-tab-and-tile-size.md): #1294 Tiles Folder Peek: seamless selected tab, grid-sized panel tiles
- [L:1298-caretless-dblclick-toast](lessons/1298-caretless-dblclick-toast.md): #1298 — caret-less Folder Peek refuses folder double-click
- [L:1307-caretless-notice-cooldown](lessons/1307-caretless-notice-cooldown.md): #1307 — Avoid repeated caret-less Folder Peek advice
- [L:1308-restore-tab-peeks](lessons/1308-restore-tab-peeks.md): #1308 — Restore peek membership with closed tabs
- [L:1316-caretless-folder-open](lessons/1316-caretless-folder-open.md): #1316 — Mouse navigation with peek carets hidden
- [L:1323-permanent-peek-drop](lessons/1323-permanent-peek-drop.md): Permanent peek drop destinations
- [L:1324-list-peek-full-flow](lessons/1324-list-peek-full-flow.md): List peek overflow has explicit expansion stages (#1324)
- [L:1330-list-peek-lineage](lessons/1330-list-peek-lineage.md): List peek lineage
- [L:1360-list-column-stage-less](lessons/1360-list-column-stage-less.md): #1360 — List peek column stage had no way back to the compact card
- [L:1365-list-peek-in-place](lessons/1365-list-peek-in-place.md): #1365 — List peek-in-place: opening a folder and +N more never move its header
- [L:1431-lineage-peek](lessons/1431-lineage-peek.md): index by occurrence; dedupe file lists.
- [L:1443-lineage-peek-reveal-race](lessons/1443-lineage-peek-reveal-race.md): late-grouped reveal must stay selected.
- [L:1448-lineage-peek-caretless-affordance](lessons/1448-lineage-peek-caretless-affordance.md): every peekable row has one pointer affordance.
- `17b277e31`: fix: caret-less peek gives lineage parents a toggle (#1448) (#1451)
- `fe727306c`: fix: a reveal that beats the lineage load opens it when grouping lands (#1443) (#1453)
- `209b126b4`: fix: let Less return a List peek column to its compact card (#1360) (#1364)
- `35d91d2be`: peek collapses after full expansion.
- `7a323751a`: folder peek behaviour.
- `5ea389e46`: fix: add hover navigation to caretless folder peeks (#1316) (#1321)
- `924a928e7`: tab peeks.
- `1a1503a20`: fix: seamless selected tab and grid-sized tiles in Tiles peek panels (#1294) (#1296)
- `af653188c`: fix: spring-load gesture identity, lost-Leave fallback and late-drop routing (#1269) (#1282)
- `d7ff25b27`: fix: make native peek overflow check follow ancestor notifications (#1260) (#1261)
- R:domain-06 (`src/lib/domain/CLAUDE.md`): peek header stable across stages.
- R:e2etauri-08 (`e2e-tauri/CLAUDE.md`): child metadata change reaches watched parent.

### wsl-windows-paths (27)

- [L:480-slow-mount-git-repo-probes](lessons/480-slow-mount-git-repo-probes.md): no per-child .git probe on UNC/9P.
- [L:793-windows-directory-reopen-fat32](lessons/793-windows-directory-reopen-fat32.md): Windows dir reopen on FAT.
- [L:799-windows-native-identity](lessons/799-windows-native-identity.md): one canonical identity per dir for list+watch.
- A:001: external USB HDDs are removable.
- A:002: delegate git on \\wsl.localhost to native git.
- A:005: use wsl.exe --exec for literal argv.
- A:009: normalise before comparing git vs pane paths.
- A:070: bare drive letter normalizes to root.
- `00a02b13f`: fix: classify USB hard drives as removable, not fixed (#430)
- `c98441bad`: fix: quickfind WSL deep folders - use wsl.exe --exec for find delegation (#423)
- `f79c12042`: fix: Quick Open delegates WSL UNC walks to the distro's find (#414)
- `6d8ead01f`: fix(windows): allow deleting files on WSL/UNC paths
- `aebf309f7`: one canonical path spelling for keys.
- `ed335689d`: fix(windows): batch of explorer UX fixes
- `ba7810715`: spawned CLIs must not flash consoles on Windows.
- `8f9e017a0`: fix(windows): address feedback — terminal cwd, fullscreen zoom, folder-in-icon, audio thumbs, miller hidden, GDrive label, cross-window tabs
- `7e8f89040`: Windows system folders hidden unless show-hidden.
- `b76e26494`: spawned CLIs (git) must not flash consoles on Windows.
- `11ce212e4`: fix(windows): manual hide failed due to mixed path separators
- `51b75c1af`: fix(windows dnd): separator-agnostic path equality for no-op drops
- `03cea04e8`: fix(windows): resolve deferred Windows issues + marquee zoom offset
- `de435b529`: fix(windows): UNC paths now drag through the plugin
- `00579f8f7`: fix(windows): engage native OLE drag and avoid UNC-path panics
- `834237fa4`: fix: handle UNC paths in breadcrumb/parent-path navigation
- `51d4a6e47`: fix: normalize bare drive letters in address bar (#33)
- `84ae52ca6`: fix: show home icon and resolve "Root" button on Windows paths
- `8e8b3d6e7`: fix: handle Windows drive-letter paths in breadcrumb navigation

### miller-columns (24)

- [L:1642-miller-stale-listing](lessons/1642-miller-stale-listing.md): Miller columns: a slow listing overwrote a newer one
- [L:1699-miller-islands-split-panes](lessons/1699-miller-islands-split-panes.md): #1699 — Miller columns jumped between pane and left island in split panes
- [L:1964-new-pane-miller-columns](lessons/1964-new-pane-miller-columns.md): new panes inherit source presentation choice.
- [L:598-miller-columns-local-mutations](lessons/598-miller-columns-local-mutations.md): publish affected parent after mutation.
- A:024: column background is a drop target.
- A:053: emptiness uses same hidden rule as display.
- A:056: any view showing a dir must register a watch.
- A:086: Left/Right navigate in Miller.
- A:094: drop=move, Ctrl=copy with conflict handling.
- A:097: ancestor column refresh on fs change.
- A:112: Miller is a panel showing directories only.
- `b4409c7a5`: fix: keep Miller columns inline in split panes under Floating Islands (#1699) (#1700)
- `90ce2bb8c`: fix: refresh Miller columns after folder mutations (#623)
- `179d2441f`: fix: miller column rename, hide, and empty cache invalidation
- `742a6969e`: fix: enable drag-and-drop into Miller column entries and backgrounds
- `ece9df02e`: fix: allow dropping files onto empty space in miller columns (#84)
- `64ea91b0a`: fix: make miller column headers contiguous with folder entries (#89)
- `3583d8ced`: fix: register miller column paths with fs watcher
- `6e7012013`: fix: arrow select-first works with miller view (#fix/arrow-select-first-v2)
- `d84a93897`: fix: remove redundant directory filter from Miller cache (#fix/miller-double-filter)
- `341b3320a`: fix: invalidate Miller columns cache on filesystem changes (#fix/miller-stale-folders)
- `da029d102`: fix: miller columns reactively respect showHidden setting
- `7d1d8a288`: fix: miller columns show only directories (#feat/miller-view)
- R:state-08 (`src/lib/state/CLAUDE.md`): Miller source column refreshes after mutation.

### clipboard (24)

- [L:722-clipboard-image-progress](lessons/722-clipboard-image-progress.md): Clipboard-image paste must own its progress lifetime (#722)
- [L:835-cross-window-clipboard-order-and-cut-ownership](lessons/835-cross-window-clipboard-order-and-cut-ownership.md): Cut only moves if our native ownership token still holds.
- [L:871-atomic-cross-window-cut-claim](lessons/871-atomic-cross-window-cut-claim.md): only one paster moves a Cut.
- [L:876-clipboard-backend-seam](lessons/876-clipboard-backend-seam.md): Cut only if write ownership proven.
- [L:877-native-cut-ownership](lessons/877-native-cut-ownership.md): Cut survives only while we own selection.
- [L:912-windows-clipboard-powershell-chain](lessons/912-windows-clipboard-powershell-chain.md): #912 — Keep process starts off the ordered file-clipboard path
- [L:927-wayland-cut-per-write-identity](lessons/927-wayland-cut-per-write-identity.md): #927 — Wayland Cut needs per-write identity, not matching bytes
- A:132: paste enabled when either clipboard has files.
- `c53c2edcd`: OS file clipboard path arrays.
- `f1d462625`: clipboard probe timeouts.
- `f9d7f055a`: fix: prove Wayland Cut by a per-write token, not matching bytes (#927) (#1184)
- `0361894c8`: cross-window clipboard writes serialized.
- `70f5c0b81`: fix: show immediate progress while pasting clipboard images (#722) (#961)
- `5f67c3bbd`: fix: native Windows file-clipboard I/O so Paste never queues behind PowerShell (#912) (#945)
- `50946c6d7`: fix: claim a Cut before moving it so only one paste moves it (#871) (#908)
- `1404dd22d`: Copy then Paste immediately works.
- `beeb9d157`: close menu only after copy completes.
- `8d0ff5825`: fix: clipboard read failures surface readably and only when they matter (#401)
- `9757de1ba`: OS clipboard failures show reason.
- `4ec00e9d7`: fix: macOS clipboard image paste (#162)
- `bb59cb2bb`: fix(windows): system-clipboard paste, follow .lnk shortcuts, rounded new windows
- `890866da4`: paste accepts files copied by other apps.
- R:clipboard-01 (`src-tauri/src/clipboard/CLAUDE.md`): accepted clipboard write publishes invalidation.
- R:clipboard-02 (`src-tauri/src/clipboard/CLAUDE.md`): mixed image/file clipboard routing.

### preview (23)

- [L:1010-fullscreen-pdf-arrows](lessons/1010-fullscreen-pdf-arrows.md): fullscreen PDF Left/Right changes page.
- [L:1058-video-click-fullscreen](lessons/1058-video-click-fullscreen.md): video click enters fullscreen.
- [L:1099-preview-actions-pane-admission](lessons/1099-preview-actions-pane-admission.md): preview diff Stage/Discard honour pane dialog ownership.
- [L:1361-html-zoom-reflow](lessons/1361-html-zoom-reflow.md): #1361 — HTML preview zoom reflowed instead of magnifying
- [L:1926-fullscreen-video-click](lessons/1926-fullscreen-video-click.md): fullscreen video click = play/pause.
- [L:2010-fullscreen-video-double-click](lessons/2010-fullscreen-video-double-click.md): double-click exits fullscreen video.
- [L:607-video-preview-frame](lessons/607-video-preview-frame.md): key async preview frame by path/mtime/size.
- [L:664-video-preview-resolution](lessons/664-video-preview-resolution.md): 664 — Video preview resolution
- [L:728-pdf-centered-zoom](lessons/728-pdf-centered-zoom.md): #728: PDF zoom coordinates belong to the measured viewport
- [L:729-pdf-pan-and-link-ownership](lessons/729-pdf-pan-and-link-ownership.md): #729: PDF pointer capture must preserve link intent
- [L:970-bounded-native-video-preview](lessons/970-bounded-native-video-preview.md): #970 — native video playback without whole-file buffering
- [L:972-minimum-video-dock-containment](lessons/972-minimum-video-dock-containment.md): Minimum video docks must retain reachable controls
- `547c951a4`: fix: double-clicking a fullscreen video leaves fullscreen (#2010) (#2013)
- `f8f41aa1b`: fix: clicking a fullscreen video pauses it instead of minimizing (#1926) (#1929)
- `f2f5b3a0c`: fix: magnify HTML previews instead of reflowing them on zoom (#1361) (#1363)
- `af8594065`: fix: provide centered PDF zoom, hand navigation and compact native preview (#728, #729, #730)
- `0f25eb710`: show frontmatter properties incl.
- `9c699ba77`: video preview frame sized to need.
- `4b087d270`: fullscreen image centred, pan and cursor-anchored zoom.
- `479e8c2c7`: fix: adapt syntax highlighting colors to light/dark theme (#fix/light-theme-preview)
- R:comp-30 (`src/lib/components/CLAUDE.md`): PDF arrows page before pan/sibling.
- R:state-15 (`src/lib/state/CLAUDE.md`): video frame guarded by full revision.
- R:domain-08 (`src/lib/domain/CLAUDE.md`): only scalar frontmatter becomes panel, else plain Markdown.

### undo-redo (23)

- [L:1582-file-recovery-retire-loading](lessons/1582-file-recovery-retire-loading.md): busy flag settled by its own operation.
- [L:685-durable-move-ordering](lessons/685-durable-move-ordering.md): 685 — A durable move is an ordering problem, not a copy problem
- [L:736-durable-move-retirement](lessons/736-durable-move-retirement.md): #736: Move retirement owns the inverse and both artifact roots
- [L:740-inverse-trash-admission](lessons/740-inverse-trash-admission.md): #740: Native history ownership does not exclude filesystem mutations
- [L:749-inverse-rename-admission](lessons/749-inverse-rename-admission.md): inverse ops share admission/claims.
- [L:760-durable-move-retirement-followups](lessons/760-durable-move-retirement-followups.md): admit only what can later be discarded.
- [L:788-stale-alias-identity-rejects-artifact-root](lessons/788-stale-alias-identity-rejects-artifact-root.md): symlink inode identity not durable evidence.
- [L:794-stale-alias-claim-identity](lessons/794-stale-alias-claim-identity.md): alias claims fence paths not inode identity.
- [L:795-edited-durable-move-record](lessons/795-edited-durable-move-record.md): admission checks everything effect will check.
- A:113: paste and multi-item ops undo as one step.
- `e6531eebf`: durable move record resolves when destination edited.
- `6474b11cb`: fix: parent-alias recovery claims fence paths without claiming object identity (#794) (#1154)
- `77a0e7cea`: fix: durable move retirement follow-ups (#760) (#790)
- `32f831360`: fix: stop a reused symlink inode from disowning a new artifact root (#788) (#789)
- `6f8b86fde`: rename undo admission.
- `db0bf7ac5`: Trash undo/redo effects.
- `c0fb75b02`: interrupted restore retryable and non-destructive.
- `a970be650`: fix: multi-item drag-and-drop is one undoable operation (#163)
- `eaf29e6e1`: fix: show error toast on failed undo and fix paste-overwrite duplicate key crash
- `62370dd2b`: fix: enable undo for cross-window drag-and-drop operations
- `a16e8b127`: fix: Ctrl+Z works for pastes and multi-file drag (#fix/undo-paste, #fix/undo-multi-drag)
- `af008e067`: undo/redo must refresh all panes.
- `efcd206ea`: delete is undoable.

### thumbnails (20)

- [L:1267-thumbnail-cache-key-shape](lessons/1267-thumbnail-cache-key-shape.md): #1267: thumbnail-cache invalidation never matched
- [L:1659-avif-thumbnails](lessons/1659-avif-thumbnails.md): #1659 — AVIF thumbnails missing in release builds
- [L:1937-thumbnail-content-version](lessons/1937-thumbnail-content-version.md): thumbnail cache keys include content version.
- [L:593-thumbnail-scroll-jank](lessons/593-thumbnail-scroll-jank.md): thumbnail scroll must stay smooth (async decode).
- [L:823-video-frame-indicator](lessons/823-video-frame-indicator.md): video frames visibly distinct from images.
- A:025: cooldown for watcher refresh after local mutation.
- A:134: transparent images must thumbnail correctly.
- A:135: only load thumbnails near viewport.
- `04e3f64d7`: fix: reload a thumbnail when its file's contents change (#1937) (#1938)
- `7d4fb2285`: fix: thumbnail-cache invalidation and rename match real cache keys (#1267) (#1276)
- `d66fce459`: loaded thumbnails persist across layout changes.
- `a284dfade`: fix(windows): ffmpeg discovery (winget glob + FFmpeg-path setting) + folder thumbnail tab visible
- `f1fa15fa0`: fix: improve thumbnail scroll performance on Linux
- `2390084e4`: fix: set mutation cooldown before async backend calls to prevent thumbnail reload on Linux
- `91d49e193`: fix: suppress watcher refresh after local mutations to prevent thumbnail reload (#90)
- `2005daccb`: fix: reload thumbnails when size/quality changes
- `2cfaa5671`: fix: separate display size from backend genSize in ThumbnailImage
- `85db8b0e7`: thumbnail cache key must include requested size.
- `4888cb5bb`: detect image format by content.
- `1ee586c1d`: thumbnail loading must not block list.

### plugins (6)

- [L:1172-process-custody-inference](lessons/1172-process-custody-inference.md): process runs name their operation explicitly.
- [L:881-plugin-move-ordered-session](lessons/881-plugin-move-ordered-session.md): #881: Plugin moves must preserve admission and worker cancellation
- [L:trace-32-image-estimates](lessons/trace-32-image-estimates.md): TraceExplorer #32: image timing cohorts
- [L:view-eligibility-barrier-lifetimes](lessons/view-eligibility-barrier-lifetimes.md): File-view eligibility barrier lifetimes
- `3a9d03de7`: fix: host.process.run never infers operation custody (#1172) (#1177)
- `6732c4e8f`: plugin preview fullscreen.

### scm (19)

- [L:1591-gitignore-entry-escaping](lessons/1591-gitignore-entry-escaping.md): .gitignore entries must be escaped and anchored (#1591)
- [L:1604-discard-typechange-symlink](lessons/1604-discard-typechange-symlink.md): Discarding a file replaced by a symlink wrote through the link (#1604)
- [L:1605-discard-worktree-rename](lessons/1605-discard-worktree-rename.md): A worktree rename row had no correct discard (#1605)
- [L:1606-discard-deleted-file-directory](lessons/1606-discard-deleted-file-directory.md): Discarding a deleted file must not delete a directory now in its place (#1606)
- [L:1615-discard-nested-repository](lessons/1615-discard-nested-repository.md): Remove must never delete another repository or ignored files (#1615)
- [L:1616-discard-filter-drivers](lessons/1616-discard-filter-drivers.md): Discard wrote the raw blob instead of running smudge filters (#1616)
- A:006: reader/writer of keyed store must rendezvous.
- A:019: folder-level stage via collected paths.
- A:022: keep old diff until new arrives.
- A:036: collapse state keyed by full path.
- A:037: ignore is idempotent, path repo-relative.
- A:041: untracked discard = disk delete, distinct confirmation.
- A:184: diff view keeps Stage/Unstage actions.
- A:220: active filter expands collapsed folders and distinguishes empty-from-filtered.
- `be29c3284`: fix: run smudge filter drivers when discarding (#1616) (#1632)
- `b6064b392`: fix: sidebar SCM diffs reach the preview pane (#386)
- `472672bbe`: stage-from-diff follows file across index.
- `4f366b2ad`: fix: prevent diff view blinking on refresh (#98)
- R:comp-24 (`src/lib/components/CLAUDE.md`): archived files leave Untracked via .gitignore.

### git-graph (10)

- [L:1082-pr-action-verification](lessons/1082-pr-action-verification.md): PR mutation binds hostname+repo, uncertain outcomes.
- [L:505-git-graph-tab-cache-capacity](lessons/505-git-graph-tab-cache-capacity.md): remount with valid cache skips reload.
- [L:514-git-avatar-image-validation](lessons/514-git-avatar-image-validation.md): validate avatar bytes by full decode.
- `f6691c7bf`: fix(git-graph): cancel hung network operations (#643)
- `3f6b61ed4`: fix: PR details dropdown shows body + comments; Open-on-GitHub beside title; branch row removed (#468)
- R:gg-04 (`src/lib/components/git-graph/CLAUDE.md`): only true base-update merges muted.
- R:gg-08 (`src/lib/components/git-graph/CLAUDE.md`): network phase cancellable, pull fail-closed.
- R:gg-09 (`src/lib/components/git-graph/CLAUDE.md`): PR mutations confirmed and repo-pinned.
- R:gg-10 (`src/lib/components/git-graph/CLAUDE.md`): failed PR mutation may have succeeded.
- R:gg-12 (`src/lib/components/git-graph/CLAUDE.md`): avatar failures fall back; consent separate.

### dnd (17)

- [L:1100-wayland-drag-intent](lessons/1100-wayland-drag-intent.md): Ctrl-copy intent read from live modifiers on GNOME Wayland drag.
- [L:1704-native-drop-position-scale](lessons/1704-native-drop-position-scale.md): #1704: native drag targets resolved at cursor ÷ scale on HiDPI displays
- [L:675-bookmark-file-drop-destination](lessons/675-bookmark-file-drop-destination.md): Bookmark file-drop destinations
- A:067: drag folder/recent onto sidebar bookmarks.
- A:115: breadcrumb drops always move.
- `d9bb4389d`: fix: native drop positions are CSS viewport pixels on every platform (#1704) (#1707)
- `703ec8222`: native drag-out URIs percent-encoded.
- `3036c54bb`: fix: show not-allowed cursor when dragging Recent items outside Bookmarks
- `c45ffa6ec`: fix: restore drag-and-drop from Miller columns and Recent into Bookmarks on macOS
- `503ba7e55`: fix: drag-and-drop into bookmarks from Miller columns, Recent items, and file views on all platforms
- `a191fe490`: fix: drag and drop into bookmarks from all sources on all platforms
- `f1576f961`: fix: drag folders to bookmarks works again (#fix/drag-to-bookmarks)
- `33343e527`: fix: breadcrumb drop should move not copy (#fix/breadcrumb-drop-move)
- R:comp-25 (`src/lib/components/CLAUDE.md`): drop on bookmark row moves files, folders pin.
- R:domain-07 (`src/lib/domain/CLAUDE.md`): feedback matches source kind.
- R:nfd-01 (`src-tauri/src/native_file_drag/CLAUDE.md`): unknown copy intent cancels drop not move.
- R:nfd-02 (`src-tauri/src/native_file_drag/CLAUDE.md`): verified file:// URIs on drag-out.

### reports-diagnostics (15)

- [L:1059-report-video-attachments](lessons/1059-report-video-attachments.md): attachment size caps, bounded reads.
- [L:497-preview-navigation-diagnostics](lessons/497-preview-navigation-diagnostics.md): navigation/preview failures leave a diagnostic trace (path, elapsed).
- [L:595-remove-recent-logs-from-user-reports](lessons/595-remove-recent-logs-from-user-reports.md): don't attach unanchored log tails to reports.
- [L:596-in-flight-report-toast](lessons/596-in-flight-report-toast.md): optimistic close needs in-flight indicator.
- [L:661-user-report-draft-persistence](lessons/661-user-report-draft-persistence.md): Keep unsent report text outside the dialog
- [L:851-pending-report-draft-ownership](lessons/851-pending-report-draft-ownership.md): pending submission survives dialog close; clear only unchanged draft.
- `1becff3b2`: report attachments accept video.
- `7167ded7a`: report draft ownership.
- `a96550529`: unsent report text persists.
- `d4520600a`: fix: keep the in-flight report toast from being displaced or overlapped (#596)
- `e33d92462`: fix: announce an in-flight issue report with a toast (#596)
- `2442dadd9`: fix: drop the "Recent logs" section from in-app issue reports (#595)
- `3823962ef`: fix: upload report images through gh-image (#587)
- `ade07b3ca`: external URLs host-pinned.
- R:tauri-04 (`src-tauri/CLAUDE.md`): orderly exits disarm unclean-exit marker.

### ai (10)

- [L:ai-operation-elapsed-stops](lessons/ai-operation-elapsed-stops.md): A settled AI job's duration must end at settlement, not at its last update
- [L:ai-ops-auto-settle-review](lessons/ai-ops-auto-settle-review.md): Automatic AI settlement must reconcile custody before releasing claims
- [L:ai-ops-bound-spool-sweep](lessons/ai-ops-bound-spool-sweep.md): Acquisition release cancels a pending bound host spool
- [L:ai-ops-custody-tenth-review](lessons/ai-ops-custody-tenth-review.md): AI custody must follow OS completion and artifact authority
- [L:ai-ops-durable-completion-ordering](lessons/ai-ops-durable-completion-ordering.md): AI success commits through the sealed completion sidecar
- [L:ai-ops-released-preparation-settlement](lessons/ai-ops-released-preparation-settlement.md): Released preparation custody does not settle presentation
- `6958d3d3d`: menu placement of AI command.
- `377cdd833`: fix: security audit Tier 2 — nano-banana injection surface, asset denies, plugin docs (#209)
- `43bdba745`: fix: deduplicate Nano Banana output filename (#feat/nano-banana)
- R:comp-19 (`src/lib/components/CLAUDE.md`): Theme from Image in AI submenu for single image.

### marquee (13)

- [L:1169-marquee-settled-preview](lessons/1169-marquee-settled-preview.md): content loading deferred until marquee settles.
- [L:1387-marquee-drag-end-initial-time](lessons/1387-marquee-drag-end-initial-time.md): elapsed-since timestamp starts -Infinity.
- [L:756-scaled-marquee-scroll-geometry](lessons/756-scaled-marquee-scroll-geometry.md): marquee rects follow scroll/zoom.
- [L:TraceExplorer-61-marquee-anchor](lessons/TraceExplorer-61-marquee-anchor.md): TraceExplorer #61: marquee selection and range anchors
- A:058: marquee rect correct at non-default zoom.
- A:138: marquee must hit-test real grid geometry.
- `76721ed89`: fix: keep marquee drags from loading previews mid-drag (#1169) (#1192)
- `563bcad25`: fix: keep scaled marquee selection aligned through virtualized scrolling (#756) (#959)
- `de9fc6c0d`: fix: clamp marquee Y to container height to prevent overflow scrollbars
- `14ebb2e0c`: fix: reduce marquee drag lag at medium/large tile sizes
- `f88faddeb`: drag-select must end when button released outside.
- `4422cd756`: marquee may start anywhere in empty list area.
- R:comp-09 (`src/lib/components/CLAUDE.md`): marquee must not trail pointer in image folders.

### trash (13)

- [L:1208-recycle-bin-hidden-extensions](lessons/1208-recycle-bin-hidden-extensions.md): Recycle Bin rows need real filename not shell display name.
- [L:1554-drag-out-of-trash](lessons/1554-drag-out-of-trash.md): trash drags route to restore, never file drop.
- [L:735-trash-preparation-admission](lessons/735-trash-preparation-admission.md): Trash admission must reserve its prepared effects
- `ebd351f3f`: permanent delete in Trash view needs confirmation; Linux drag works.
- `d8af3c6b1`: recovery accounting never blocks ops.
- `b7fc71ba3`: retention enforcement not on startup.
- `3c1a121ad`: open Trash location on Linux without trash:// URI.
- `cbfeb3b48`: Recycle Bin open falls back.
- R:state-09 (`src/lib/state/CLAUDE.md`): restore by opaque IDs, trash change republished.
- R:files-07 (`src-tauri/src/files/CLAUDE.md`): trash:// view lists and restores.
- R:files-08 (`src-tauri/src/files/CLAUDE.md`): open system trash view per platform via FileManager1.
- R:files-09 (`src-tauri/src/files/CLAUDE.md`): never proof trash view via gio/xdg-open.
- R:files-10 (`src-tauri/src/files/CLAUDE.md`): restore name from PKEY_FileName.

### multi-window (13)

- A:122: restore-closed-tab must see other windows' closes.
- A:164: new window opens at the given path, not restored state.
- A:182: window lifecycle decisions use registry state not label.
- `f39b21d6f`: fix: focus address bar in new windows (#622)
- `b4eaa1212`: fix: spawn new window at parent size, offset 30px to bottom-right
- `0e3484c02`: child window opens at requested path not saved state.
- `52d0022ae`: new window inherits focused window path/view.
- `7880e21fc`: drag between windows works.
- `b6a94a912`: file changes propagate to other windows.
- `d9c8e661a`: reopen-closed restores window.
- `6c9d750f5`: source refreshed after cross-window DnD move.
- `0687569f4`: clipboard is app-wide across windows.
- R:state-12 (`src/lib/state/CLAUDE.md`): new window focuses address bar after initial path.

### file-ops (12)

- [L:680-native-mutation-authority](lessons/680-native-mutation-authority.md): Native mutation authority must match its evidence
- [L:686-archive-admission-coverage](lessons/686-archive-admission-coverage.md): 686 — Extending admission is mostly an inventory problem
- [L:687-recovery-artifact-retention](lessons/687-recovery-artifact-retention.md): 687 — Recovery artifact retention and durable retirement
- [L:742-cold-recovery-admission](lessons/742-cold-recovery-admission.md): Cold recovery admission must retry the authority entry before probing emptiness
- [L:802-session-cancellation-qualification](lessons/802-session-cancellation-qualification.md): cancel before worker start leaves no effect.
- A:055: removing UI row != worker cancel.
- A:160: long transfers show progress.
- `20b1a4787`: fix: admission-gate cold recovery initializers (#742)
- `f40004d61`: archive extraction caps total declared bytes.
- `ba0bcff2b`: extraction rejects escaping/symlink entries.
- `80a841f83`: large transfers stream with byte progress and mid-file cancel.
- `1dafd3dd6`: fix: dismiss progress dialog on cancel

### themes-zoom (12)

- [L:2022-gpui-layout-tokens](lessons/2022-gpui-layout-tokens.md): Layout themes in the native shell are the WebView's CSS, resolved (#2022)
- [L:2022-gpui-layout-sweep-raster-cost](lessons/2022-gpui-layout-sweep-raster-cost.md): Rasters keyed by window size made the layout sweep hang (#2022)
- [L:1595-user-theme-listing-skips-bad-files](lessons/1595-user-theme-listing-skips-bad-files.md): One bad theme file must not hide all user themes (#1595)
- [L:1996-user-themes-as-stylesheet](lessons/1996-user-themes-as-stylesheet.md): user themes must load reliably.
- [L:585-duplicate-theme-id-mount-crash](lessons/585-duplicate-theme-id-mount-crash.md): user themes dedupe by id, picker cannot crash.
- [L:791-generated-theme-contrast](lessons/791-generated-theme-contrast.md): generated text tokens meet AA on composited surfaces.
- A:064: theme preview not persisted; Escape reverts.
- `d52cb1cd5`: fix: user-theme-stylesheet — serve user themes as a stylesheet instead of a one-shot IPC load (#1996) (#1998)
- `39435d5dc`: fix: generated-theme-contrast — solve Theme from Image text tokens for WCAG AA (#791) (#1042)
- `7324c5b0e`: fix: duplicate theme ids and dialog mount crashes no longer soft-lock the app (#585)
- `ee9a12f75`: fix: theme-dedupe-dialog-crash-guard (#585)
- `cbd66be53`: fix: theme picker scroll follows keyboard selection

### linux-desktop-integration (10)

- [L:1660-udisks-auth-message](lessons/1660-udisks-auth-message.md): #1660 — "can't mount external hdd": UDisks `NotAuthorizedCanObtain`
- [L:1995-portal-login-deadlock](lessons/1995-portal-login-deadlock.md): portal-backend mode must claim bus name before any portal call.
- [L:677-linux-unmounted-volumes](lessons/677-linux-unmounted-volumes.md): Linux removable volumes before mounting (#677)
- [L:888-linux-volume-dbus-subscription](lessons/888-linux-volume-dbus-subscription.md): Subscribe to UDisks2 once; do not reconnect per poll (#888)
- A:093: set-as-wallpaper fills monitor.
- `03c98b5ed`: fix: portal-login-deadlock — own the FileChooser bus name before GTK starts (#1995) (#1997)
- `9274a0284`: fix: explain UDisks polkit refusals when mounting a drive (#1660) (#1822)
- `5be3712e8`: fix: use fill fit_mode for hyprpaper wallpaper (#fix/hyprpaper-fill-mode)
- `bbe1ee481`: fix: suppress hyprpaper stdout/stderr when restarting
- `da3141f5f`: fix: restart hyprpaper instead of IPC for reliable wallpaper changes

### file-list-views (8)

- [L:678-empty-folder-marker-invalidation](lessons/678-empty-folder-marker-invalidation.md): Empty-folder marker invalidation
- [L:994-details-image-resolution](lessons/994-details-image-resolution.md): Details image resolution
- [L:995-details-length-column](lessons/995-details-length-column.md): #995 — Details Length column
- A:049: manual hide parity in all views.
- `b9b1da095`: fix: clear stale empty-folder markers after moves (#678)
- R:comp-02 (`src/lib/components/CLAUDE.md`): extra Details columns resolve lazily not in scans.
- R:comp-13 (`src/lib/components/CLAUDE.md`): header-only bounded image resolution, never in eager scans.
- R:comp-15 (`src/lib/components/CLAUDE.md`): columns independent, defaults ordered.

### startup-session (6)

- [L:1006-tab-address-focus](lessons/1006-tab-address-focus.md): launch focusAddressBar delivered once, not on tab activation.
- [L:1691-appimage-launch-cwd](lessons/1691-appimage-launch-cwd.md): #1691 — AppImage launches opened their own mount
- `2af32d350`: fix: open home, not the AppImage mount, on AppImage launch (#1691) (#1721)
- `3122da509`: fix: stop replaying address-bar focus on tab activation (#1006) (#1009)
- `a04284eb3`: validate persisted tab state.
- `0b18a53d8`: fix: eliminate navigation race when launched from CLI with stale saved state

### macos (6)

- [L:1441-macos-wallpaper-all-spaces](lessons/1441-macos-wallpaper-all-spaces.md): wallpaper applies to all displays.
- [L:1731-macos-wallpaper-all-spaces](lessons/1731-macos-wallpaper-all-spaces.md): #1731 — Set as Wallpaper on macOS 26 (Tahoe) displays and Spaces
- [L:1733-macos-vibrancy-material](lessons/1733-macos-vibrancy-material.md): window material on every window.
- `3abf67bda`: fix: re-land Set as Wallpaper on macOS 26 displays and Spaces (#1731) (#1782)
- `2b6288874`: fix: Set as Wallpaper reaches macOS 26 displays and Spaces (#1731) (#1745)
- `bc54a2cf3`: fix: macOS Set as Wallpaper reaches every display and Space (#1441) (#1442)

### content-search (6)

- A:133: content search reuses searcher and skips binaries.
- `41308da28`: fix(backend): search and content-search correctness
- `b14e80525`: fix: Enter opens selected file in content search when results exist
- `75a4b74d7`: fix: suppress autocomplete pill on content search inputs
- `167792bab`: reopening search dialog resets state.
- `5ed3e1224`: stream results in time-batched chunks.

### window-chrome (5)

- [L:1757-unified-translucency](lessons/1757-unified-translucency.md): native picks window material per OS build.
- [L:1903-windows-backdrop-inactive](lessons/1903-windows-backdrop-inactive.md): backdrop persists while unfocused.
- A:069: tab strip stays mounted while hosting controls.
- `b0664a76d`: fix: keep Windows Acrylic/Mica drawn while the window is unfocused (#1903) (#1922)
- `5ca49d760`: fix: keep tab bar visible with one tab when window controls are on (#34)

### quick-open (5)

- `7c747ee83`: fix: quickopen downvote focus-trap and keyboard regressions, modal focusable query (#438)
- `3b5f07426`: fix: QuickOpen debug mode with score breakdown (#fix/quickopen-debug-settings)
- R:files-03 (`src-tauri/src/files/CLAUDE.md`): cached walks only while invalidation watch is live.
- R:files-04 (`src-tauri/src/files/CLAUDE.md`): cancel releases watch demand.
- R:files-05 (`src-tauri/src/files/CLAUDE.md`): recheck demand per root.

### gdrive (4)

- [L:1894-windows-google-drive-sidebar](lessons/1894-windows-google-drive-sidebar.md): scope presentation filters per platform.
- [L:731-google-drive-sidebar](lessons/731-google-drive-sidebar.md): #731: Google Drive sidebar presentation
- `3a4b60f62`: fix: keep Google Drive for desktop in the Windows sidebar (#1894) (#1896)
- `d9a05427a`: GDrive shortcut hidden when absent.

### image-editor (4)

- [L:681-format-preserving-crop](lessons/681-format-preserving-crop.md): #681: format-preserving crop codecs
- [L:982-crop-editor-ux](lessons/982-crop-editor-ux.md): #982: crop editor controls and opening responsiveness
- `151002923`: discover tools outside shell PATH.
- `7d13f05d4`: fix: polish crop editor and reduce opening delay (#982) (#984)
- [L:2022-gpui-image-editor](lessons/2022-gpui-image-editor.md): GPUI image editor: focus, Tab and orientation (#2022, batch IE)

### sidebar-bookmarks (4)

- `9ca896d5f`: unmounted volumes listed, mounted before navigation.
- `ea256aafe`: dropping files on a bookmark moves them; folders pin.
- `bbff4cd1d`: fix: reload bookmark and folder-view config changes (#613)
- `441c1658d`: dropping a folder on sidebar pins bookmark.

### other (4)

- `14c3e2162`: fix: restore macOS support for set as desktop background
- `93db9546b`: fix: add macOS support for set as desktop background
- `1ae317f46`: fix: pass terminalApp setting from command palette, use open -a on macOS
- R:comp-23 (`src/lib/components/CLAUDE.md`): About shows packaged version and closes with modals.

### palette-commands (2)

- A:032: each toggle setting has a command.
- `3d7a9db1c`: About command shows running version.

### tabs-panes (2)

- `c2802e606`: fix: enable git-root tab decoration by default — git icon on repo tabs (#471)
- `e916e7e64`: fix: multi-pane amendments — titlebar tabs, per-pane miller, surface hotkeys, workspace picker (#229)

### navigation-history (2)

- `ecf6c33c2`: fix(explorer): up-one-level shouldn't auto-enter single subfolder
- `3527762c7`: fix(explorer): reword drive-removed message; skip auto-enter from breadcrumbs

### git-status (2)

- R:comp-10 (`src/lib/components/CLAUDE.md`): repo-folder badge distinct from folder icon.
- R:comp-11 (`src/lib/components/CLAUDE.md`): compact repo badge geometry in all views.

### open-with (1)

- [L:822-installed-application-chooser](lessons/822-installed-application-chooser.md): stale catalogue results must not reopen chooser; no shell concatenation.

### settings (1)

- [L:938-config-watch-nested-root-retarget](lessons/938-config-watch-nested-root-retarget.md): Config symlink retargets can remove surviving inotify watches

### breadcrumbs-address (1)

- `4ae846196`: drop onto breadcrumb moves.

## Lessons (`docs/lessons/*.md`)

| Item | Rule / subject | Class | GPUI status | Evidence |
|---|---|---|---|---|
| [L:1000-tau-aperture-icns](lessons/1000-tau-aperture-icns.md) | Render every ICNS representation from the canonical artwork | N/A-INFRA | - | App icon asset generation script; no runtime behaviour. |
| [L:1003-picker-source-navigation](lessons/1003-picker-source-navigation.md) | Picker source window and keyboard ownership | N/A-WEBVIEW | - | Tauri xdg portal FileChooser picker window; GTK/WebKit/localStorage mechanics, no GPUI portal picker. |
| [L:1006-tab-address-focus](lessons/1006-tab-address-focus.md) | launch focusAddressBar delivered once, not on tab activation. | RULE | HONOURED-TESTED | ui_windows::tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection: launch address focus is a one-shot of WorkspaceView::opened (WindowRequest::focus_address), never replayed on tab open or switch; mutation-checked by replaying begin_address_edit on activation |
| [L:1007-quick-open-watch-cancellation](lessons/1007-quick-open-watch-cancellation.md) | search must not own nav watch lock/recursive registration. | RULE | HONOURED-TESTED | The shell passes `Unwatched` coverage, so a search registers no watch; dropping the stream cancels the walk: model::quick_open::tests::dropping_the_stream_cancels_the_walk; tests/ui_workspace.rs::quick_open_keeps_local_rows_while_walking_and_new_input_leaves_the_old_walk. |
| [L:1010-fullscreen-pdf-arrows](lessons/1010-fullscreen-pdf-arrows.md) | fullscreen PDF Left/Right changes page. | RULE | HONOURED-TESTED | Fullscreen Left/Right select pages first, zoomed or not; a focused link or button keeps its keys (tests/ui_pdf_preview.rs fullscreen_arrows_select_pages_and_clamp, fullscreen_arrows_select_pages_from_the_preview_too, fullscreen_arrows_leave_a_focused_link_or_button_alone; domain::pdf_view key). |
| [L:1014-preview-revisit-reload](lessons/1014-preview-revisit-reload.md) | revisiting a recent image should not reload visibly. | RULE | UNCLEAR | GPUI drops images from cache on move-on (tests/ui_preview.rs:660); needs timing check of large-PNG revisit. |
| [L:1022-slow-load-diagnostics](lessons/1022-slow-load-diagnostics.md) | Slow folder loads: capture while stuck (#1022) | N/A-INFRA | - | Diagnostic instrumentation of Tauri IPC/watch-lock path; no GPUI equivalent behaviour. |
| [L:1028-recursive-watch-navigation-isolation](lessons/1028-recursive-watch-navigation-isolation.md) | recursive native registration never blocks navigation. | RULE | HONOURED-UNTESTED | GPUI model/watch.rs:64 runs recursive registration on its own thread; no shared lease mutex. |
| [L:1037-plugin-profile-lock-release](lessons/1037-plugin-profile-lock-release.md) | explicit unlock for plugin profile lock across fork. | RULE | HONOURED-UNTESTED | 2026-12-07: shared backend; ui::run initializes the host and calls installed_plugins::shutdown on quit, which releases the profile. No GPUI test starts the host. |
| [L:1039-fullscreen-text-zoom](lessons/1039-fullscreen-text-zoom.md) | Fullscreen text preview size and wheel zoom (#1039) | N/A-WEBVIEW | - | CSS zoom compensation for root UI zoom; mechanism meaningless natively. |
| [L:1040-preview-large-folder-lag](lessons/1040-preview-large-folder-lag.md) | folder preview children list virtualized. | RULE | HONOURED-UNTESTED | GPUI ui/preview.rs:483 uniform_list("preview-folder-rows"). No large-folder test. |
| [L:1044-linked-folder-tile-icon-size](lessons/1044-linked-folder-tile-icon-size.md) | #1044 - symlinked folder tile icon larger than a real folder's | N/A-WEBVIEW | - | CSS flex-shrink/transform scale bug. |
| [L:1051-marquee-compositor-only-band](lessons/1051-marquee-compositor-only-band.md) | #1051: Marquee band must be transform-only, not a resized element | N/A-WEBVIEW | - | WebKitGTK compositor cost of resized layer; GPUI has no marquee. |
| [L:1053-context-menu-single-scale-fixed-offset](lessons/1053-context-menu-single-scale-fixed-offset.md) | 1053 — context menu opened left of the pointer under zoom (Linux) | N/A-WEBVIEW | - | CSS zoom/position:fixed engine difference. |
| [L:1054-large-image-preview-lag](lessons/1054-large-image-preview-lag.md) | preview shows display-sized rendition, not full decode, for huge images. | RULE | HONOURED-TESTED | Large JPEG/PNG/WebP/BMP previews draw explorer-platform `preview_rendition::get_preview_image` at a 1024/2048/3072 bucket, fetched off the UI thread; fullscreen draws the original: tests/ui_preview.rs::a_large_image_previews_a_rendition_and_fullscreen_the_original (revert-checked). Review fix: a step in fullscreen fetches no rendition until the docked pane needs it (fullscreen_steps_fetch_no_rendition_until_the_dock_needs_one, revert-checked). |
| [L:1056-startup-crash-report-false-positive](lessons/1056-startup-crash-report-false-positive.md) | 1056: "crashed last time" on every launch | N/A-WEBVIEW | - | Frontend event payload/unhandled rejection crash recording; no GPUI crash reporter. |
| [L:1057-webkit-renderer-repaint-lag](lessons/1057-webkit-renderer-repaint-lag.md) | #1057 — Disabling WebKitGTK compositing made scroll, marquee and menus CPU-bound | N/A-WEBVIEW | - | WebKitGTK env var renderer workaround. |
| [L:1058-video-click-fullscreen](lessons/1058-video-click-fullscreen.md) | video click enters fullscreen. | RULE | HONOURED-TESTED | A docked click enters fullscreen without playing (batch PV-b: tests/ui_video_preview.rs clicks_enter_fullscreen_and_toggle_play_and_a_double_click_leaves; domain::video_player clicks_enter_fullscreen_docked_and_toggle_play_in_fullscreen). |
| [L:1059-report-video-attachments](lessons/1059-report-video-attachments.md) | attachment size caps, bounded reads. | RULE | HONOURED-UNTESTED | batch G: the shared limits (`user_report::validate_attachments`, the platform's magic check) and the dialog's (`domain::user_report::validate_files`, tested); picked files are read with `take(2 MiB + 1)` so a file that grew is refused without an unbounded read (not tested). |
| [L:1061-tile-layout-delivery](lessons/1061-tile-layout-delivery.md) | Size the pane canvas in CSS, not from a deferred measurement | N/A-WEBVIEW | - | DOM ResizeObserver/CSS layout timing. |
| [L:1062-context-menu-double-open](lessons/1062-context-menu-double-open.md) | 1062 — context menu appeared to load twice (blinked after opening) | N/A-WEBVIEW | - | WebKitGTK compositor glitch with backdrop-filter animation. |
| [L:1078-preview-image-click-target](lessons/1078-preview-image-click-target.md) | only clicking the picture enters fullscreen. | RULE | HONOURED-TESTED | The picture's box hugs the visible picture (`image_zoom::placement`, `ui/preview/fit.rs`) and holds the click handler: tests/ui_preview.rs::only_the_picture_enters_fullscreen (revert-checked by sizing the box to the area). |
| [L:1079-renderer-env-leak](lessons/1079-renderer-env-leak.md) | 1079: app-set WebKitGTK renderer variables leaked to children | N/A-WEBVIEW | - | Env set only for WebKitGTK renderer; GPUI sets none. |
| [L:1080-shared-modal-flash](lessons/1080-shared-modal-flash.md) | 1080 — shared modal entrances flashed through to the file listing | N/A-WEBVIEW | - | WebKitGTK composited animation glitch. |
| [L:1081-trunk-aware-branch-status](lessons/1081-trunk-aware-branch-status.md) | merged=reachable via merge not ancestor; trunk not from HEAD; bounded. | RULE | HONOURED-TESTED | Ported via `explorer_platform::git_branch_status::classify_branches` + `domain::git_graph::branch_status_badge`; tested in `tests/ui_git_graph.rs::branch_status_badges_are_trunk_aware_and_independent_of_merge_muting`. |
| [L:1082-pr-action-verification](lessons/1082-pr-action-verification.md) | PR mutation binds hostname+repo, uncertain outcomes. | RULE | HONOURED-TESTED | Batch GG2: confirmations name the repository and PR, a mutation is repository-pinned, an uncertain outcome blocks retry until the user checked GitHub: tests/ui_git_graph_pr.rs::an_uncertain_approval_cannot_retry_until_github_is_checked, merge_needs_confirmation_sends_its_method_and_drops_the_merged_badge (fails with the retry gate removed). |
| [L:1099-preview-actions-pane-admission](lessons/1099-preview-actions-pane-admission.md) | preview diff Stage/Discard honour pane dialog ownership. | RULE | FEATURE-NOT-PORTED | GPUI preview has no diff actions (staging lives in scm.rs). |
| [L:1100-wayland-drag-intent](lessons/1100-wayland-drag-intent.md) | Ctrl-copy intent read from live modifiers on GNOME Wayland drag. | RULE | FEATURE-NOT-PORTED | GPUI has no native file drag. |
| [L:1101-quick-access-late-native-rejection](lessons/1101-quick-access-late-native-rejection.md) | #1101 — Quick Access pin lost when only dragend arrives before a late native rejection | N/A-WEBVIEW | - | HTML5 dragend/dropEffect/native handoff interplay. |
| [L:1106-test-watch-ack-hang-guard](lessons/1106-test-watch-ack-hang-guard.md) | 1106: test watch acknowledgements need a hang guard, and shared test locks must recover | N/A-INFRA | - | Test-harness hang guard / poison recovery in Tauri crate. |
| [L:1113-webkit-plugin-tile-focus](lessons/1113-webkit-plugin-tile-focus.md) | #1113: a plugin grid must accept the keys it owns | N/A-INFRA | - | e2e fixture bug; plugin SDK. |
| [L:1116-show-hidden-discoverability](lessons/1116-show-hidden-discoverability.md) | listing returns dotfiles; hiding is display-only and toggle discoverable. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:186 toggle_hidden_shows_dotfiles_in_every_pane; ui_settings.rs:236. |
| [L:1133-ci-trigger-policy](lessons/1133-ci-trigger-policy.md) | Heavy CI belongs after every dev merge | N/A-INFRA | - | CI trigger policy. |
| [L:1138-linux-renderer-loss-reload](lessons/1138-linux-renderer-loss-reload.md) | #1138 — A crashed Linux renderer left a blank window until restart | N/A-WEBVIEW | - | Web-process loss recovery; no web process in GPUI. |
| [L:1152-recursive-watch-ack-after-overlap-rebuild](lessons/1152-recursive-watch-ack-after-overlap-rebuild.md) | 1152: a recursive-watch write can go unacknowledged when it lands during an overlap rebuild | N/A-INFRA | - | Tauri src/search.rs recursive-watch search-cache generation logic; GPUI has no search cache or overlap rebuild. |
| [L:1169-marquee-settled-preview](lessons/1169-marquee-settled-preview.md) | content loading deferred until marquee settles. | RULE | HONOURED-TESTED | `PaneState::begin_selection_gesture` holds the preview on the pre-drag selection; tests/ui_marquee.rs the_preview_waits_for_the_drag_to_settle and model::pane a_selection_gesture_keeps_the_preview_on_the_settled_selection (revert-checked). |
| [L:1170-report-relay-video-deployment](lessons/1170-report-relay-video-deployment.md) | Video reports and relay deployment (#1170) | N/A-INFRA | - | Relay deployment and bug-report dialog. |
| [L:1171-linux-video-silent-audio](lessons/1171-linux-video-silent-audio.md) | #1171 — Linux videos play without sound | N/A-WEBVIEW | - | WebKitGTK GStreamer pipeline; GPUI has no video playback. |
| [L:1172-process-custody-inference](lessons/1172-process-custody-inference.md) | process runs name their operation explicitly. | RULE | FEATURE-NOT-PORTED | GPUI has no plugins/AI. |
| [L:1173-tab-switch-remount](lessons/1173-tab-switch-remount.md) | tab switch is cheap and keeps scroll offset. | RULE | UNCLEAR | tests/ui_workspace.rs:596 tabs_open_close_and_reopen has no scroll assertion; check GPUI per-tab scroll state. |
| [L:1174-keydown-availability-cost](lessons/1174-keydown-availability-cost.md) | match binding before evaluating availability. | RULE | HONOURED-UNTESTED | GPUI domain/commands.rs:758 available() takes a precomputed Availability ctx, no per-key O(n) selection scans. |
| [L:1176-test-cache-trust-and-expiration](lessons/1176-test-cache-trust-and-expiration.md) | Test-result cache trust and expiration | N/A-INFRA | - | CI cache policy. |
| [L:1179-windows-child-env-test-import](lessons/1179-windows-child-env-test-import.md) | 1179: Windows smoke failed on a Unix-only test module import | N/A-INFRA | - | Test cfg gating in Tauri crate for Windows CI lint. |
| [L:1188-windows-clipboard-probe-timeout](lessons/1188-windows-clipboard-probe-timeout.md) | 1188 — Windows clipboard smoke probe timeout | N/A-INFRA | - | e2e-tauri harness plumbing. |
| [L:1194-windows-clipboard-cmdlet-stall](lessons/1194-windows-clipboard-cmdlet-stall.md) | 1194 — Independent Windows clipboard cmdlet stall | N/A-INFRA | - | e2e-tauri independent clipboard reader; GPUI clipboard is in-app only. |
| [L:1202-windows-clipboard-fixture-array](lessons/1202-windows-clipboard-fixture-array.md) | 1202 — Windows clipboard fixture array conversion | N/A-INFRA | - | e2e-tauri WinForms test fixture bug. |
| [L:1208-recycle-bin-hidden-extensions](lessons/1208-recycle-bin-hidden-extensions.md) | Recycle Bin rows need real filename not shell display name. | RULE | FEATURE-NOT-PORTED | Trash view/restore not in GPUI. |
| [L:1215-streaming-search-timeout](lessons/1215-streaming-search-timeout.md) | Streaming-search completion timeout (#1215) | N/A-WEBVIEW | - | Tauri event listener dispatch quirk in Rust test fixture; GPUI Quick Open has no Tauri events. |
| [L:1216-trash-deletion-and-shortcut-defaults](lessons/1216-trash-deletion-and-shortcut-defaults.md) | user overrides win over changed defaults; all commands in registry. | RULE | HONOURED-TESTED | src/domain/keybindings.rs:448 effective_prefers_overrides_and_ignores_unparseable_ones. Trash part not ported. |
| [L:1217-linux-html5-native-drag-ownership](lessons/1217-linux-html5-native-drag-ownership.md) | One GTK native source for an HTML5 file drag (#1217) | N/A-WEBVIEW | - | WebKitGTK HTML5 dragstart vs GTK plugin source conflict; GPUI has no HTML5 DnD (DnD not ported). |
| [L:1225-dnd-outcome-qualification](lessons/1225-dnd-outcome-qualification.md) | #1225: Green test counts are not DnD acceptance | N/A-INFRA | - | Test-qualification and CI enforcement policy. |
| [L:1228-native-trash-live-rows](lessons/1228-native-trash-live-rows.md) | 1228 — Native Trash rows: resolve by identity, not by cached handles | N/A-INFRA | - | WebDriver e2e helper bug, not product behaviour. |
| [L:1233-open-with-catalogue-readiness](lessons/1233-open-with-catalogue-readiness.md) | #1233 — Wait for the Open With catalogue before testing its focus cycle | N/A-INFRA | - | Playwright test readiness fix; Open With not ported. |
| [L:1236-git-palette-live-targets](lessons/1236-git-palette-live-targets.md) | open palette picks up late Git targets and keeps highlight. | RULE | HONOURED-TESTED | tests/ui_git_graph.rs:944 an_open_palette_updates_its_targets_and_keeps_the_highlight; picker.rs:209 set_git_targets. |
| [L:1239-list-column-flow](lessons/1239-list-column-flow.md) | List column flow (#1239, phase 2) | N/A-WEBVIEW | - | ResizeObserver/DOM timing and CSS layout mechanics of List view. |
| [L:1240-folder-peek-list](lessons/1240-folder-peek-list.md) | List cards (#1240, folder peek phase 3) | RULE | HONOURED-UNTESTED | List cards from domain::list_flow::build_model; header identity is a DOM concern, the card stays under its header (tests/ui_peek.rs bounds). Scrolled edges fade (tests/ui_peek.rs list_card_edges_fade_only_where_rows_are_scrolled_past). |
| [L:1241-folder-peek-tiles](lessons/1241-folder-peek-tiles.md) | Tiles panels (#1241, folder peek phase 4) | RULE | HONOURED-TESTED | domain/tile_panels.rs crowded_rows_put_the_second_panel_above_then_stacked, arrows_walk_the_panel_grid_then_leave_it_spatially; tests/ui_peek.rs tiles_show_an_open_folder_in_a_panel_below_its_tile; the tab-and-page outline: domain/tile_outline.rs unit tests, tests/ui_peek.rs an_open_tiles_folder_joins_its_panel_in_one_outline. |
| [L:1242-folder-peek-spring-load](lessons/1242-folder-peek-spring-load.md) | Spring-loaded peeks (#1242, folder peek phase 5) | RULE | HONOURED-TESTED | Batch FP: temporary peeks live in `PeekSession::spring`, projected into the tree (`ExpandedPaths::with_temporary`, ordinal 0, so never a user peek's watch) and never into `expanded`, List memory or Tiles heights; navigation clears them: tests/ui_peek.rs::holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there, leaving_a_spring_peek_closes_it_and_nested_springs_close_with_their_outer (revert-checked: dropping the navigation reset fails it). The rule that a spring never moves the hovered element from under the pointer: a wrapped List card's `springWrapBridges` (its vacated rows, the rows below it and the gap channel, FP-R1) and the Tiles tile-to-panel gap are bridges inside the peek that take its drops, and a temporary card that wraps ends its column and is revealed (a_list_spring_card_that_wraps_ends_its_column_and_the_displaced_row_is_its_own, a_list_spring_card_that_wraps_out_of_view_is_revealed_and_the_way_to_it_stays_inside), and a Tiles spring keeps the grid's scroll (a_list_folder_whose_card_wraps_stays_open_and_takes_the_drop_in_its_old_slot, a_tiles_spring_from_a_scrolled_grid_keeps_the_hovered_tile_in_place; each revert-checked). A stacked temporary panel's ribbon corridor and label are inside it too (FP-R2: a_stacked_spring_panel_is_reachable_along_its_ribbon_which_takes_a_drop, revert-checked). Bridges are exactly the WebView's: a Tiles panel's tab column across the band gap only (a_tiles_spring_bridge_is_only_the_tab_column_between_row_and_panel); a row gutter is a peek folder's only inside a peek (a_row_insets_gutter_drops_into_a_folder_only_inside_a_peek); a navigation that keeps the drag (its source still listed, in a peek of the folder left) voids a running delay (a_navigation_that_keeps_the_source_listed_restarts_the_spring_delay). |
| [L:1244-preview-plain-text-colour](lessons/1244-preview-plain-text-colour.md) | plain text shows literal, no guessed highlighting. | RULE | HONOURED-TESTED | Code is highlighted only for highlight.js's registered languages and aliases (built-in and `registerAliases`), never guessed (`domain::syntax::language_for_file`, `files_take_the_webviews_registered_languages_by_extension`); `model::preview::tests::code_files_are_highlighted_and_huge_or_unknown_ones_stay_text` (notes.txt stays Text). |
| [L:1245-preview-font-size](lessons/1245-preview-font-size.md) | Markdown descendants must follow the preview font setting (#1245) | N/A-WEBVIEW | - | CSS hardcoded font sizes in {@html} markdown; GPUI TextView styling is separate. |
| [L:1246-selectable-icon-packs](lessons/1246-selectable-icon-packs.md) | Selectable file icon packs | N/A-WEBVIEW | - | SVG icon rendering and Playwright DPR pixel assertions. |
| [L:1254-native-git-watch-readiness](lessons/1254-native-git-watch-readiness.md) | 1254 — Native Git-watch readiness uses acknowledgement identity | N/A-INFRA | - | WebDriver spec helper path-key normalisation. |
| [L:1255-minimal-icon-color-assertion](lessons/1255-minimal-icon-color-assertion.md) | Assert glyph colors through the file-icon slot | N/A-INFRA | - | Playwright assertion robustness. |
| [L:1260-peek-overflow-ancestor-notifications](lessons/1260-peek-overflow-ancestor-notifications.md) | 1260 — An evicted peek can receive an ancestor refresh | RULE | HONOURED-TESTED | Batch FP: a root watcher reload marks every reachable open peek without its own watch stale (`PaneState::refresh_unwatched_peeks`), so an evicted peek refreshes through its ancestor: tests/ui_peek.rs::the_newest_sixteen_peeks_are_watched_and_a_root_change_refreshes_the_rest (revert-checked: the 17th peek kept its stale listing). |
| [L:1267-thumbnail-cache-key-shape](lessons/1267-thumbnail-cache-key-shape.md) | #1267: thumbnail-cache invalidation never matched | SHARED-BACKEND | SHARED | The platform disk cache owns its key shape; the shell never invalidates by key, it versions keys by (mtime, size). |
| [L:1269-spring-load-gesture-identity](lessons/1269-spring-load-gesture-identity.md) | #1269: spring-load follow-ups | RULE | HONOURED-TESTED | Batch FP: GPUI has one drag per window and resolves a drop in the frame the user saw (each drop target captured its folder at paint); the drag's end is deferred past the drop handlers (a capture-phase release listener), a drag that ended unseen (released or exited outside the window) ends at the next frame, and a pending delay is disarmed with it: tests/ui_peek.rs::holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there, leaving_a_spring_peek_closes_it_and_nested_springs_close_with_their_outer, files_dragged_in_from_the_os_spring_a_folder_open (revert-checked: a no-op end fails them). The deferral itself is proven: ending synchronously in the capture-phase release listener fails the Tiles gap drop and the List vacated-slot drop in holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there and a_list_folder_whose_card_wraps_stays_open_and_takes_the_drop_in_its_old_slot (a bridge is read only while its peek is open). A Recycle Bin restore drag is a gesture too (ui_trash::a_bin_restore_drag_springs_a_folder_open_and_restores_into_it). Escape (a keystroke interceptor, ahead of any binding) cancels the drag and its springs (escape_cancels_a_drag_and_closes_its_springs), and so does the gesture's pane no longer listing a dragged entry (`sourceGone`: deleted in its folder or an open peek, or a navigation away: a_source_deleted_mid_drag_cancels_the_drag, a_source_inside_an_open_peek_deleted_mid_drag_cancels_the_drag, the_source_pane_navigating_away_cancels_the_drag). The WebView's native-receiver captures (#1283) have no counterpart: no second drop channel exists. |
| [L:1270-command-palette-late-registrations](lessons/1270-command-palette-late-registrations.md) | 1270: command palette misses commands registered after it opens | DUP | - | Same lesson as L:1236-git-palette-live-targets; plugin commands not ported. |
| [L:1275-tiles-motion-test-clock](lessons/1275-tiles-motion-test-clock.md) | Tiles motion sampling must use controlled time | N/A-INFRA | - | Playwright clock for animation test. |
| [L:1281-merge-base-jump-filter-reload-race](lessons/1281-merge-base-jump-filter-reload-race.md) | 1281: a debounced path-filter reload retired the merge-base jump | RULE | HONOURED-TESTED | `ui/git_graph/filter.rs::jump_to_merge_base` synchronously drops `path_debounce_task` before awaiting merge-base lookup; tested in `tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`. |
| [L:1292-spring-peek-hit-test-readiness](lessons/1292-spring-peek-hit-test-readiness.md) | Spring peek state is earlier than hit-test readiness | N/A-INFRA | - | Playwright test readiness fix. |
| [L:1294-tiles-peek-tab-and-tile-size](lessons/1294-tiles-peek-tab-and-tile-size.md) | #1294 Tiles Folder Peek: seamless selected tab, grid-sized panel tiles | RULE | HONOURED-UNTESTED | ui/pane/tiles.rs `tile`: an open folder's tile is square and has no selected underline on its panel's side (tab_below also for stacked), selected tint solid; panel tiles use the grid's tile height and a one-cell track. Visual only (checked on the release binary, compare/gpui-peek-tiles.png); headless tests cannot read colours. No focus ring in GPUI tiles. |
| [L:1298-caretless-dblclick-toast](lessons/1298-caretless-dblclick-toast.md) | #1298 — caret-less Folder Peek refuses folder double-click | RULE | HONOURED-TESTED | tests/ui_peek.rs caretless_rows_toggle_on_click_and_refuse_double_click (one predicate, domain::folder_peek::should_toggle_on_row_click). |
| [L:1299-preview-source-pixels](lessons/1299-preview-source-pixels.md) | Pixels row shows source dims from file header. | RULE | HONOURED-TESTED | model/preview.rs:273 image_pixels; tests/ui_preview.rs:281 images_show_with_their_pixel_size. |
| [L:1304-tiles-tab-solid-selection](lessons/1304-tiles-tab-solid-selection.md) | #1304: keep tile text over solid backgrounds | N/A-WEBVIEW | - | axe-core/CSS gradient accessibility scan limitation. |
| [L:1307-caretless-notice-cooldown](lessons/1307-caretless-notice-cooldown.md) | #1307 — Avoid repeated caret-less Folder Peek advice | RULE | HONOURED-TESTED | Cooldown in AppState, not the view; domain/folder_peek.rs click_policy_and_notice (NoticeCooldown). |
| [L:1308-restore-tab-peeks](lessons/1308-restore-tab-peeks.md) | #1308 — Restore peek membership with closed tabs | RULE | HONOURED-TESTED | tests/ui_peek.rs a_restored_tab_reopens_its_peeks_and_a_new_tab_has_none (closed stack carries ExpandedPaths; fresh tabs unseeded). |
| [L:1309-legacy-sidebar-binding](lessons/1309-legacy-sidebar-binding.md) | stale obsolete overrides must not hijack chords. | RULE | HONOURED-UNTESTED | GPUI has no focusFilesSidebar command, so stale key in shared overrides is ignored (domain/keybindings.rs:185 effective). |
| [L:1310-sidebar-rebind-alias](lessons/1310-sidebar-rebind-alias.md) | #1310 — Sidebar rebinding left another command on the old chord | DUP | - | Same lesson as L:1309-legacy-sidebar-binding. |
| [L:1311-unboxed-list-peeks](lessons/1311-unboxed-list-peeks.md) | #1311 — Remove List peek bounding boxes | N/A-WEBVIEW | - | CSS pseudo-element styling of a WebView component. |
| [L:1316-caretless-folder-open](lessons/1316-caretless-folder-open.md) | #1316 — Mouse navigation with peek carets hidden | RULE | HONOURED-UNTESTED | Hover Open action on caret-less folder rows (ui/pane/peek.rs open_action); no test. |
| [L:1323-permanent-peek-drop](lessons/1323-permanent-peek-drop.md) | Permanent peek drop destinations | RULE | HONOURED-UNTESTED | Nested file rows and status rows drop into their peek folder (ui/pane.rs row_shell drop_target, list/tiles surfaces); no drag test. |
| [L:1324-list-peek-full-flow](lessons/1324-list-peek-full-flow.md) | List peek overflow has explicit expansion stages (#1324) | RULE | HONOURED-TESTED | domain/list_flow.rs spill_takes_the_column_and_the_next_then_more; tests/ui_peek.rs list_cards_scroll_under_their_folder_and_more_spills_then_less_returns. |
| [L:1325-caretless-open-placement](lessons/1325-caretless-open-placement.md) | Caretless Open action placement | N/A-WEBVIEW | - | CSS flex layout of a WebView-only control. |
| [L:1330-list-peek-lineage](lessons/1330-list-peek-lineage.md) | List peek lineage | RULE | HONOURED-UNTESTED | Card guides include the card folder's own group (ui/pane/list.rs card_body); no test. |
| [L:1332-html-preview](lessons/1332-html-preview.md) | HTML rendered as document, no line cap, no script execution. | RULE | HONOURED-TESTED | HTML is a document, not source: no 200-line cap, no script runs (the TextView's HTML reader has no script engine), only data: images (tests/ui_html_preview.rs html_renders_as_a_document_and_text_files_stay_source; tests/ui_preview.rs html_pictures_are_data_urls_decoded_within_one_document_budget). |
| [L:1351-pointer-focus-visible-ring](lessons/1351-pointer-focus-visible-ring.md) | pointer clicks show selection edge only, not keyboard cursor ring. | RULE | HONOURED-TESTED | `domain::focus_ring::RowFocusRing` via `pane::FocusRing`: a pointer press hides the ring, the keyboard moving the cursor shows it, a fresh window starts without it; `tests/ui_chrome.rs` `the_first_entry_starts_selected_and_the_ring_follows_the_keyboard` fails without the pointer clause. |
| [L:1357-list-peek-startup-budget](lessons/1357-list-peek-startup-budget.md) | List peek refactor exceeded the startup budget | N/A-WEBVIEW | - | JS bundle budget; no equivalent in native binary. |
| [L:1360-list-column-stage-less](lessons/1360-list-column-stage-less.md) | #1360 — List peek column stage had no way back to the compact card | RULE | HONOURED-TESTED | domain/list_flow.rs stages_are_forgotten_when_their_folder_closes; Less in tests/ui_peek.rs list_cards_scroll_under_their_folder_and_more_spills_then_less_returns. |
| [L:1361-html-zoom-reflow](lessons/1361-html-zoom-reflow.md) | #1361 — HTML preview zoom reflowed instead of magnifying | RULE | HONOURED-TESTED | Zoom scales the Fit layout of max(1280, pane, pane / scale) and never re-lays it out at pane / scale; zoom keeps the visible centre (domain::html_zoom tests; tests/ui_html_preview.rs zoom_magnifies_the_page_without_reflowing_it, zooming_in_keeps_the_visible_centre, wide_documents_fit_by_default_and_zoom_on_request, fullscreen_shows_the_page_at_the_window_width). |
| [L:1365-list-peek-in-place](lessons/1365-list-peek-in-place.md) | #1365 — List peek-in-place: opening a folder and +N more never move its header | RULE | HONOURED-TESTED | domain/list_flow.rs opening_never_moves_the_header_at_any_row_and_height. |
| [L:1367-ci-scoping](lessons/1367-ci-scoping.md) | #1367 — PR CI scoping and the slow Playwright install | N/A-INFRA | - | CI workflow tuning. |
| [L:1368-e2e-impact-map](lessons/1368-e2e-impact-map.md) | Coverage-based E2E selection: what browser coverage cannot see | N/A-INFRA | - | CI test-selection tooling. |
| [L:1381-shared-e2e-bundle](lessons/1381-shared-e2e-bundle.md) | Serving browser E2E from a prebuilt bundle (#1381) | N/A-INFRA | - | Test-harness plumbing for browser e2e; no product behaviour. |
| [L:1384-webkit-resize-observer-loop](lessons/1384-webkit-resize-observer-loop.md) | The ResizeObserver loop at dense island startup was the frame sampler's | N/A-WEBVIEW | - | DOM ResizeObserver/CSS link behaviour in WebKit; meaningless natively. |
| [L:1386-per-push-impact-map](lessons/1386-per-push-impact-map.md) | #1386 — per-dev-push E2E impact map | N/A-INFRA | - | CI test selection tooling. |
| [L:1387-marquee-drag-end-initial-time](lessons/1387-marquee-drag-end-initial-time.md) | elapsed-since timestamp starts -Infinity. | RULE | HONOURED-UNTESTED | No drag-end timestamp exists: GPUI fires a row click only for a press and release on that row, so a marquee release never reads as a click (ui/pane/marquee.rs). |
| [L:1388-spring-peek-first-frame-readiness](lessons/1388-spring-peek-first-frame-readiness.md) | Rows hit-test before the first frame measures the List | N/A-WEBVIEW | - | DOM hit-test before first rendering update; ResizeObserver timing. |
| [L:1404-quick-open-threadpool-busy](lessons/1404-quick-open-threadpool-busy.md) | walk errors must not become empty cached results. | SHARED-BACKEND | SHARED | Quick Open runs explorer-platform `search::start_streaming_search` (model/quick_open.rs:95); the busy-pool walk and no-cache-on-error rule are the platform's. |
| [L:1405-ai-operations-model-proptest](lessons/1405-ai-operations-model-proptest.md) | AI-operation fixtures must own the process-wide host gates (#1405) | N/A-INFRA | - | Rust test-fixture flake in AI ops. |
| [L:1416-large-folder-memory](lessons/1416-large-folder-memory.md) | transient listing memory must be returned (malloc_trim/arena cap). | RULE | UNCLEAR | GPUI uses explorer-core listing; resolve by measuring PSS of GPUI after 500k open/close cycles. |
| [L:1417-large-folder-pipeline](lessons/1417-large-folder-pipeline.md) | 100k/500k open perf budget. | RULE | UNCLEAR | IPC part N/A natively; scan uses shared explorer-core. Resolve by timing GPUI open of 500k fixture. |
| [L:1418-markdown-preview-navigation-lag](lessons/1418-markdown-preview-navigation-lag.md) | preview render must not block key-repeat selection. | RULE | HONOURED-TESTED | Markdown loads and math prepare run off the UI thread; math is typeset out of process, one job per shown file, dropped (child killed) when the selection moves, answers for a file left discarded, drawn formulas cached per expression (tests/ui_markdown_math.rs arrowing_through_math_files_typesets_only_where_the_selection_stops, going_back_to_a_typeset_file_typesets_nothing, a_hung_typesetter_never_holds_the_selection_or_the_preview, what_the_helper_typeset_for_a_file_already_left_is_dropped). |
| [L:1425-video-volume-control](lessons/1425-video-volume-control.md) | Video volume control: a pop-up that never moves the controls row | N/A-WEBVIEW | - | CSS hover layout and pointer events in WebKit video controls. |
| [L:1427-portal-process-lifecycle](lessons/1427-portal-process-lifecycle.md) | FileChooser portal process lifetime | N/A-INFRA | - | Tauri app's FileChooser portal backend packaging; GPUI has no portal. |
| [L:1431-lineage-peek](lessons/1431-lineage-peek.md) | index by occurrence; dedupe file lists. | RULE | FEATURE-NOT-PORTED | Lineage peek absent in GPUI. Open, blocked on shared prerequisite #19 (host-side entry-lineage provider; plugin JS is not run, ADR 0033). Port with the grouping when the provider lands. |
| [L:1433-plugin-profile-owner](lessons/1433-plugin-profile-owner.md) | refusal names lock holder. | RULE | HONOURED-UNTESTED | 2026-12-07: a refused enable shows the platform's message, which names the holder, as the dialog error (ui_plugins_dialog::a_refused_enable_is_the_dialogs_error_and_the_package_stays_off uses a scripted message). |
| [L:1441-macos-wallpaper-all-spaces](lessons/1441-macos-wallpaper-all-spaces.md) | wallpaper applies to all displays. | RULE | FEATURE-NOT-PORTED | No Set as Wallpaper in GPUI. |
| [L:1443-lineage-peek-reveal-race](lessons/1443-lineage-peek-reveal-race.md) | late-grouped reveal must stay selected. | RULE | FEATURE-NOT-PORTED | Lineage peek absent in GPUI. Open, blocked on shared prerequisite #19 (host-side entry-lineage provider; plugin JS is not run, ADR 0033). Port with the grouping when the provider lands. |
| [L:1448-lineage-peek-caretless-affordance](lessons/1448-lineage-peek-caretless-affordance.md) | every peekable row has one pointer affordance. | RULE | FEATURE-NOT-PORTED | Lineage peek absent in GPUI. Open, blocked on shared prerequisite #19 (host-side entry-lineage provider; plugin JS is not run, ADR 0033). Port with the grouping when the provider lands. |
| [L:1465-row-thumbnails-remount-bindings](lessons/1465-row-thumbnails-remount-bindings.md) | #1465 — Row thumbnails: a same-component remount clears its own bindings | N/A-WEBVIEW | - | Svelte {#key} BranchManager ordering. |
| [L:1473-arch-install-prebuilt-release](lessons/1473-arch-install-prebuilt-release.md) | Arch installer installs the release through pacman | N/A-INFRA | - | Packaging/installer script for Tauri release. |
| [L:1477-repository-emblem-clear-of-peek-caret](lessons/1477-repository-emblem-clear-of-peek-caret.md) | Repository Git emblem must stay clear of the peek caret (#1477) | N/A-WEBVIEW | - | SVG/CSS icon geometry in Tiles peek; no peek caret natively. |
| [L:1478-cli-new-tab](lessons/1478-cli-new-tab.md) | parse flags in any position, first positional wins. | RULE | HONOURED-TESTED | Fixed in `43a6b034e` (2026-12-06). Guarded by `model::launch::tests::a_leading_flag_does_not_replace_the_path`; each fails with the fix reverted. Reuses `src-tauri/src/launch_args.rs` through `#[path]` until it moves to explorer-platform (#2023). |
| [L:1479-dependabot-bun-and-vendored-links](lessons/1479-dependabot-bun-and-vendored-links.md) | Dependabot npm/cargo updates failed every week (#1479) | N/A-INFRA | - | Dependabot config. |
| [L:1490-pack-native-repository-folders](lessons/1490-pack-native-repository-folders.md) | Repository folders follow each icon pack's special-folder idiom (#1490) | N/A-WEBVIEW | - | Icon-pack SVG styling, visual only. |
| [L:1491-special-folder-icons](lessons/1491-special-folder-icons.md) | #1491 — special folder icons | N/A-WEBVIEW | - | Bundle budget and Svelte scoped CSS. |
| [L:1497-dependabot-zip-feature-rename](lessons/1497-dependabot-zip-feature-rename.md) | Dependabot renames zip's `bzip2` feature on a major bump (#1497) | N/A-INFRA | - | Dependabot config. |
| [L:1499-special-folder-icons-everywhere](lessons/1499-special-folder-icons-everywhere.md) | #1499 — special folder icons everywhere | N/A-WEBVIEW | - | Svelte lazy chunk/bundle accounting for icon surfaces. |
| [L:1507-gvfs-copy-mode-enotsup](lessons/1507-gvfs-copy-mode-enotsup.md) | copy must ignore chmod ENOTSUP. | RULE | HONOURED-TESTED | Fixed (#2022, 2026-12-06): model/fs_ops.rs `apply_mode` tolerates only ENOTSUP/EOPNOTSUPP. Test: fs_ops.rs copying_onto_a_filesystem_without_modes_still_succeeds (fails with the tolerance removed); other_mode_failures_still_fail_the_copy_and_leave_nothing guards the narrowness. |
| [L:1508-gvfs-google-drive-delete](lessons/1508-gvfs-google-drive-delete.md) | refuse trash on GVfs with 'use Delete Permanently'. | RULE | HONOURED-TESTED | Fixed (#2022/#2028, 2026-12-06): Delete goes through explorer-platform `files::trash::delete` (GVfs refused as TrashUnavailable before any probe, platform-tested). The shell offers a confirmed permanent delete for refused items: model/trash.rs delete_report_offers_permanent_delete_only_for_refused_items; ui/pane.rs `delete`. |
| [L:1520-apt-timeout-orphans-dpkg-lock](lessons/1520-apt-timeout-orphans-dpkg-lock.md) | #1520 — `timeout sudo apt-get` orphans apt and keeps the dpkg lock | N/A-INFRA | - | Release pipeline script. |
| [L:1522-ai-filter-silent-no-op](lessons/1522-ai-filter-silent-no-op.md) | every outcome needs visible feedback; AltGr handling. | RULE | HONOURED-TESTED | 2026-12-07 plugins/AI port: every outcome toasts; tests ui_ai_filter::an_empty_request_and_a_model_that_matches_nothing_both_say_so, without_a_language_model_alt_enter_explains_and_sends_nothing, a_backend_failure_or_malformed_reply_is_reported; describe is the platform's bounded describe_owned. AltGr: Windows Ctrl+Alt+Enter counts (domain::ai_filter alt_enter_is_the_key_and_altgraph_counts_on_windows); a Linux ISO_Level3 Alt depends on GPUI's modifier mapping (unverified). |
| [L:1528-pending-plugin-queue-late-ownership](lessons/1528-pending-plugin-queue-late-ownership.md) | attach work to ownership transition. | RULE | HONOURED-UNTESTED | 2026-12-07: shared backend; ui::run calls installed_plugins::initialize, which binds the queue to the ownership transition. No GPUI test starts the host. |
| [L:1529-plugin-menu-native-controls](lessons/1529-plugin-menu-native-controls.md) | #1529 — Plugins menu controls looked like browser defaults | N/A-WEBVIEW | - | Undefined CSS custom properties. |
| [L:1530-plugin-icon-filter-scroll](lessons/1530-plugin-icon-filter-scroll.md) | #1530 — CSS `filter` on `<img>` icons wrecks Tiles scrolling in WebKitGTK | N/A-WEBVIEW | - | WebKitGTK CSS filter cost. |
| [L:1532-icon-shadow-filter](lessons/1532-icon-shadow-filter.md) | #1532 — Icon drop-shadow filter cost Tiles scroll frames | N/A-WEBVIEW | - | WebKitGTK CSS filter cost. |
| [L:1550-no-usable-trash-permanent-delete-fallback](lessons/1550-no-usable-trash-permanent-delete-fallback.md) | a volume without a usable private trash refuses Trash and offers confirmed permanent delete; never copy into home trash (ADR 0019). | RULE | HONOURED-TESTED | Fixed (#2022/#2028, 2026-12-06): the trash crate is gone; explorer-platform places trash per ADR 0019 (private-dir check, no cross-device copy) and reports `trash_unavailable`; the shell opens the permanent-delete confirmation for exactly those items. Test: model/trash.rs delete_report_offers_permanent_delete_only_for_refused_items; tests/ui_trash.rs delete_trashes_the_item_and_the_bin_lists_and_restores_it (real XDG trash). |
| [L:1552-horizon-git-folder-red](lessons/1552-horizon-git-folder-red.md) | git tint distinct from critical colour per theme. | RULE | HONOURED-TESTED | batch L2: `domain::theme::tests::repository_folder_git_tint_stays_distinct_from_critical_and_folder_in_every_builtin_theme` verifies Horizon (`#b877db`) and every built-in theme (hue >= 20 deg from critical, distinct from folder, >= 3:1 contrast). |
| [L:1553-filled-tau-app-icon](lessons/1553-filled-tau-app-icon.md) | #1553 — Windows app icon read oversized; tau was see-through | N/A-INFRA | - | App icon asset generation for Tauri packaging. |
| [L:1554-drag-out-of-trash](lessons/1554-drag-out-of-trash.md) | trash drags route to restore, never file drop. | RULE | HONOURED-TESTED | batch E (2026-12-07): bin row drags carry a private `TrashDrag` and restore by ID through `restore_to`, never a file drop: ui_trash::dragging_bin_rows_onto_a_folder_restores_them_there. |
| [L:1579-content-search-late-cancel](lessons/1579-content-search-late-cancel.md) | #1579 — a superseded content search's late cancel removed its replacement's listener | N/A-WEBVIEW | - | IPC event listener slot; content search not ported. |
| [L:1580-terminal-restart-navigation](lessons/1580-terminal-restart-navigation.md) | follow-cwd reconciles once shell ready. | RULE | HONOURED-TESTED | batch F (2026-12-07): `domain::terminal_shell::CwdFollow::started` reconciles a shell that started in another folder once it is up; `following_syncs_once_per_path_and_shell_and_reconciles_at_start` fails if it does not. UI: `tests/ui_terminal.rs::the_terminal_follows_the_explorer_into_another_folder`. |
| [L:1581-quick-open-search-id-adoption](lessons/1581-quick-open-search-id-adoption.md) | #1581 — a window could adopt another search's stream events | N/A-WEBVIEW | - | App-event broadcast over IPC; GPUI search is in-process with cancel flag. |
| [L:1582-file-recovery-retire-loading](lessons/1582-file-recovery-retire-loading.md) | busy flag settled by its own operation. | RULE | HONOURED-TESTED | batch E (2026-12-07): File recovery's busy flag is one exclusive operation settled by its own completion (`model/recovery.rs`): model::recovery::tests::reclaim_and_item_actions_are_exclusive. |
| [L:1583-pdf-preview-controls-wrap](lessons/1583-pdf-preview-controls-wrap.md) | #1583 — PDF preview controls wrapped in a narrow preview pane | N/A-WEBVIEW | - | CSS flex wrap and container queries in WebKit. |
| [L:1588-save-copy-same-file](lessons/1588-save-copy-same-file.md) | copy must never truncate its own source via aliases. | RULE | HONOURED-TESTED | model/fs_ops.rs:508 create_new; test fs_ops.rs:653 replace_refuses_an_item_whose_target_is_its_source (unit, not UI). |
| [L:1589-git-pathspec-glob-literal-paths](lessons/1589-git-pathspec-glob-literal-paths.md) | Git: user-selected file names are not pathspecs (#1589) | SHARED-BACKEND | SHARED | Fix in explorer-platform git_common::literal_repo_path/git_index_reset; GPUI model/git.rs:273 calls git_scm::stage_paths. |
| [L:1590-sync-branches-linked-worktree](lessons/1590-sync-branches-linked-worktree.md) | use git fetch . | RULE | HONOURED-TESTED | Wired F5 local-branch sync over `explorer_platform::git_actions::git_sync_local_branches` (`f5SyncsLocalBranches` setting); tested with a real linked worktree in `model::git_graph_ops::tests::sync_local_branches_fast_forwards_reports_diverged_and_protects_linked_worktree` and `tests/ui_git_graph.rs::f5_local_branch_sync_fast_forwards_reports_diverged_and_protects_linked_worktree`. |
| [L:1591-gitignore-entry-escaping](lessons/1591-gitignore-entry-escaping.md) | .gitignore entries must be escaped and anchored (#1591) | RULE | HONOURED-TESTED | batch SC: Add to .gitignore calls the shared `git_add_to_gitignore`; ui_scm_actions::ignore_writes_an_anchored_escaped_entry_once (`f[1].txt` writes `/f\[1].txt` once and leaves `f1.txt` untracked; `git check-ignore` agrees). |
| [L:1592-non-utf8-filenames](lessons/1592-non-utf8-filenames.md) | wire paths, never lossy. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:763 non_utf8_names_keep_their_identity_through_copy_and_delete; domain/wire.rs:54 round-trip; wire.rs calls explorer_core::wire_path. |
| [L:1593-watcher-debounce-starvation](lessons/1593-watcher-debounce-starvation.md) | debounce must cap wait. | RULE | HONOURED-UNTESTED | ui/pane.rs:278 sleeps fixed 150ms after first event then drains, so refresh at most 150ms later; same pane/git.rs:121. No starvation test. |
| [L:1594-symlink-into-own-target](lessons/1594-symlink-into-own-target.md) | symlink source exempt from into-itself. | RULE | HONOURED-UNTESTED | model/fs_ops.rs:227 uses symlink_metadata is_real_dir before canonicalize. Test 690 covers real dir via alias only, not the exemption. |
| [L:1595-user-theme-listing-skips-bad-files](lessons/1595-user-theme-listing-skips-bad-files.md) | One bad theme file must not hide all user themes (#1595) | SHARED-BACKEND | SHARED | batch F: user themes are listed by the platform's `config::list_user_themes_in`, which skips bad files; the shell parses what it returns. |
| [L:1596-git-log-stale-cursor](lessons/1596-git-log-stale-cursor.md) | git_log cursor: stale or malformed is an error, not an empty page (#1596) | SHARED-BACKEND | SHARED | explorer_platform git_history STALE_CURSOR_CODE; model/git_graph.rs:232 handles it; test git_graph.rs:772 paging_appends_gap_free_and_a_stale_cursor_asks_for_a_reload. |
| [L:1597-media-extension-tables](lessons/1597-media-extension-tables.md) | label/colour/icon tables agree for media. | RULE | HONOURED-UNTESTED | domain/file_types.rs has webm in video list; tests 470/480 check webm label and colour only. No thumbnails. |
| [L:1597-plugin-stale-start-failure](lessons/1597-plugin-stale-start-failure.md) | Plugin start failures outlive the install they describe (#1597) | RULE | HONOURED-TESTED | 2026-12-07: package start failures are pruned by each listing that shows the package disabled or gone (model::plugins::Failures; ui_plugins_dialog::a_start_failure_shows_on_its_row_until_the_package_is_disabled, revert-checked). |
| [L:1597-powershell-terminal-quoting](lessons/1597-powershell-terminal-quoting.md) | PowerShell terminal paths were double-quoted (#1597) | RULE | HONOURED-TESTED | batch F: `domain::terminal_shell` quotes PowerShell verbatim (`-LiteralPath`, doubled U+0027/U+2018-201B): `powershell_quotes_verbatim_and_doubles_every_single_quote`, `cd_sync_clears_the_line_in_the_shells_dialect`. |
| [L:1597-undeclared-dev-imports](lessons/1597-undeclared-dev-imports.md) | #1597 — undeclared test imports and an unfrozen CI install | N/A-INFRA | - | JS dependency hygiene for test harness and CI. |
| [L:1597-windows-autocomplete-and-remote-branch-suffix](lessons/1597-windows-autocomplete-and-remote-branch-suffix.md) | #1597: Windows address-bar autocomplete and remote-branch suffix matching | RULE | HONOURED-TESTED | Fixed in `43a6b034e` (2026-12-06). Guarded by `domain::paths::tests::a_backslash_in_a_posix_name_is_not_a_separator`; each fails with the fix reverted. Backslash still separates on Windows. |
| [L:1599-windows-native-contract-regression](lessons/1599-windows-native-contract-regression.md) | Windows native contract regression | N/A-INFRA | - | Test fixture for Tauri batch worker, not used by GPUI. |
| [L:1604-discard-typechange-symlink](lessons/1604-discard-typechange-symlink.md) | Discarding a file replaced by a symlink wrote through the link (#1604) | RULE | HONOURED-TESTED | batch SC: Discard goes through the shared `git_discard`; ui_scm_actions::discarding_a_file_replaced_by_a_symlink_never_writes_through_it (Unix; fails with a naive write-the-blob discard). |
| [L:1605-discard-worktree-rename](lessons/1605-discard-worktree-rename.md) | A worktree rename row had no correct discard (#1605) | RULE | HONOURED-TESTED | batch SC: the shared status splits a worktree rename into Deleted + Untracked rows; ui_scm_actions::a_worktree_rename_discards_as_two_rows (Discard restores the old file, the new one stays). |
| [L:1606-discard-deleted-file-directory](lessons/1606-discard-deleted-file-directory.md) | Discarding a deleted file must not delete a directory now in its place (#1606) | RULE | HONOURED-TESTED | batch SC: ui_scm_actions::discarding_a_deleted_file_keeps_a_directory_in_its_place (refused with a "Discard failed" toast; fails with a checkout -f style discard). |
| [L:1615-discard-nested-repository](lessons/1615-discard-nested-repository.md) | Remove must never delete another repository or ignored files (#1615) | RULE | HONOURED-TESTED | batch SC: ui_scm_actions::remove_refuses_a_nested_repository ("Remove failed", the nested `.git` and its work stay; fails with a remove_dir_all discard). |
| [L:1616-discard-filter-drivers](lessons/1616-discard-filter-drivers.md) | Discard wrote the raw blob instead of running smudge filters (#1616) | RULE | HONOURED-TESTED | batch SC: ui_scm_actions::discard_runs_smudge_filters (repo-local `tr a-z A-Z` smudge: the file reads HELLO; fails with a raw-blob discard). |
| [L:1617-index-lock-across-read-plan-write](lessons/1617-index-lock-across-read-plan-write.md) | #1617 — libgit2 index writers must hold `index.lock` from read to write | SHARED-BACKEND | SHARED | explorer_platform git_index_lock used by git_scm stage/unstage that GPUI calls (model/git.rs); test model/git.rs:399 concurrent_index_writers_all_succeed (in-process only). |
| [L:1619-native-wsl-status-parity](lessons/1619-native-wsl-status-parity.md) | Native and WSL status rows disagreed with git (#1619) | SHARED-BACKEND | SHARED | explorer_platform git_scm::collect_status classify used by GPUI SCM/badge loads; GPUI domain/git.rs mirrors intent-to-add (l.345). |
| [L:1625-rust-fixture-platform-portability](lessons/1625-rust-fixture-platform-portability.md) | #1625 — Rust git fixtures must not depend on the host filesystem or git config | N/A-INFRA | - | Test fixture portability in Tauri-crate/platform tests. |
| [L:1626-pr-cli-fixture-text-busy](lessons/1626-pr-cli-fixture-text-busy.md) | PR CLI fixtures must not execute freshly written files | N/A-INFRA | - | Test fixture for PR actions in Tauri crate. |
| [L:1637-filtered-discard-status-oracle](lessons/1637-filtered-discard-status-oracle.md) | Filtered discard needs a filter-aware status oracle | N/A-INFRA | - | Test oracle for Tauri discard tests; discard not ported. |
| [L:1642-miller-stale-listing](lessons/1642-miller-stale-listing.md) | Miller columns: a slow listing overwrote a newer one | RULE | HONOURED-TESTED | Each column read carries a ticket and only the newest settles (model/miller.rs `MillerListings::apply`); model::miller a_slow_listing_cannot_overwrite_the_newer_one (revert-checked). |
| [L:1647-apt-mirror-fallback](lessons/1647-apt-mirror-fallback.md) | #1647 — hosted runners' Ubuntu mirror outage | N/A-INFRA | - | CI apt.sh. |
| [L:1651-terminal-theme-and-island](lessons/1651-terminal-theme-and-island.md) | #1651 — Terminal didn't match the theme, and wasn't an island | RULE | HONOURED-TESTED | batch F: the palette is the card composited over the base, status/accent ANSI and `--terminal-*` pins (`domain::terminal_theme` tests; `tests/ui_themes.rs::the_terminal_palette_follows_previews_and_commits`). The island half: the terminal is its own island under the panes in Floating Islands (`tests/ui_layouts.rs::the_terminal_is_an_island_in_floating_islands`). |
| [L:1656-external-drop-html-marker](lessons/1656-external-drop-html-marker.md) | #1656: external apps pasted the drag session URN | N/A-WEBVIEW | - | HTML5 drag-source marker flavour is a WebKitGTK/DOM mechanism. |
| [L:1658-settings-native-controls](lessons/1658-settings-native-controls.md) | #1658 — Language models settings rendered native widgets | N/A-WEBVIEW | - | WebKitGTK native form control styling. |
| [L:1659-avif-thumbnails](lessons/1659-avif-thumbnails.md) | #1659 — AVIF thumbnails missing in release builds | SHARED-BACKEND | SHARED | AVIF decoding is explorer-platform `thumbnails` (native-codecs). |
| [L:1660-udisks-auth-message](lessons/1660-udisks-auth-message.md) | #1660 — "can't mount external hdd": UDisks `NotAuthorizedCanObtain` | RULE | FEATURE-NOT-PORTED | GPUI sidebar lists mounted volumes only (ui/sidebar.rs:50); no mounting. |
| [L:1666-ubuntu-2604-runner-image](lessons/1666-ubuntu-2604-runner-image.md) | Ubuntu 26.04 runner image: renamed WebKit driver, multicall coreutils | N/A-INFRA | - | CI image/script. |
| [L:1682-release-backtrace-symbols](lessons/1682-release-backtrace-symbols.md) | Release panic backtraces need the symbol table (#1682) | N/A-INFRA | - | Release profile and packaging strip settings for the Tauri app. |
| [L:1691-appimage-launch-cwd](lessons/1691-appimage-launch-cwd.md) | #1691 — AppImage launches opened their own mount | RULE | HONOURED-TESTED | model::launch::tests::an_appimage_mount_is_never_the_launch_folder, ordinary_folders_are_launch_folders: model::launch ports is_launcher_artifact_cwd (root, exe folder, $APPDIR or any .mount_* with AppRun) for the launch folder and handed-over launches |
| [L:1699-miller-islands-split-panes](lessons/1699-miller-islands-split-panes.md) | #1699 — Miller columns jumped between pane and left island in split panes | RULE | HONOURED-TESTED | No island layout: every pane draws its own columns inline, whatever pane has focus. tests/ui_miller.rs the_choice_is_per_pane_and_new_panes_inherit_it checks the unfocused pane keeps its columns. |
| [L:1703-pane-continuity](lessons/1703-pane-continuity.md) | palette command after split runs on new active pane. | RULE | UNCLEAR | Resolve with GPUI test: split, open ctrl-shift-p, run view command, check which pane changed (ui_workspace.rs:625 does not). |
| [L:1704-native-drop-position-scale](lessons/1704-native-drop-position-scale.md) | #1704: native drag targets resolved at cursor ÷ scale on HiDPI displays | RULE | FEATURE-NOT-PORTED | GPUI has only in-app drag and drop; no OS file drag/drop. |
| [L:1705-tab-overflow](lessons/1705-tab-overflow.md) | New tab and active tab stay reachable with many tabs. | RULE | HONOURED-TESTED | Chrome sizing in domain::tab_strip (120px active floor, 32px icon target, scroll past it); New tab and tab search sit outside the scroller; the title takes the tab's free width so the close button stays at its edge; reveal on every activation, including picking the current tab from search; the search button toggles and a press elsewhere dismisses; edge scrolling accumulates fractional travel and is owned by the drag (dropped on release, Escape, replacement). tests/ui_tabs.rs crowded_tabs_shrink_to_icons_and_keep_the_controls_reachable, an_overflowing_strip_reveals_the_active_tab_through_every_change (revert-checked: an in-flow strip pushed New tab off a narrow window), arrows_and_the_wheel_browse_tabs_without_activating_them, tab_search_keys_pointer_dismissal_and_placement, holding_a_dragged_tab_at_an_edge_scrolls_to_distant_tabs; domain::tab_strip unit tests. |
| [L:1709-pane-motion-perf](lessons/1709-pane-motion-perf.md) | 1709: animate the visible region, not the file-grid dimensions | N/A-WEBVIEW | - | CSS/ResizeObserver pane reveal animation; GPUI has no split animation. |
| [L:1712-pane-motion-press-fixture](lessons/1712-pane-motion-press-fixture.md) | 1712-pane-motion-press-fixture.md | N/A-INFRA | - | Playwright fixture readiness. |
| [L:1718-split-reflow-glide](lessons/1718-split-reflow-glide.md) | 1718: reflow a split source on the first frame, glide its entries | N/A-WEBVIEW | - | CSS var/ResizeObserver/FLIP choreography. |
| [L:1725-resize-observer-crash-notice](lessons/1725-resize-observer-crash-notice.md) | ResizeObserver loop notices are not crashes (#1725) | N/A-WEBVIEW | - | Browser-only ResizeObserver event. |
| [L:1728-user-theme-light-dark](lessons/1728-user-theme-light-dark.md) | User themes keep light-dark() in release builds (#1728) | N/A-WEBVIEW | - | CSS minifier behaviour. |
| [L:1729-new-tab-focus-ring](lessons/1729-new-tab-focus-ring.md) | #1729 — Ctrl+T flashed the keyboard focus ring (WKWebView) | RULE | HONOURED-TESTED | The restore rule, not the WebKit bug: a new tab's or split's first focus keeps the last row's ring state (`FocusReturn::Restore`, `restores_row_focus`); `tests/ui_chrome.rs` `the_ring_after_the_palette_a_view_switch_and_a_new_tab_follows_the_webview` (Ctrl+T after a click shows no ring) fails when a key press lights the ring by itself, as the shell did before. Key presses reach the state through `cx.intercept_keystrokes` (`ui::init`): a `capture_key_down` listener never sees a key a binding consumed. |
| [L:1729-new-tab-selection-flash](lessons/1729-new-tab-selection-flash.md) | seeded tab/split must not flash an unselected state. | RULE | HONOURED-UNTESTED | GPUI never auto-selects a row on load (model/pane.rs:239 apply_load only retains), so split_from (model/pane.rs:115) shows the same no-selection state before and after its load; no flash. Parity gap: WebView selects fir… |
| [L:1730-field-shortcuts](lessons/1730-field-shortcuts.md) | Ctrl/Cmd window chords work from fields. | RULE | HONOURED-UNTESTED | ui/workspace.rs:696 address_key handles only escape/up/down/tab, others propagate. No ctrl-t-in-field test; macOS Option punctuation unchecked. |
| [L:1731-macos-wallpaper-all-spaces](lessons/1731-macos-wallpaper-all-spaces.md) | #1731 — Set as Wallpaper on macOS 26 (Tahoe) displays and Spaces | RULE | FEATURE-NOT-PORTED | Set as Wallpaper not in GPUI. |
| [L:1732-macos-squircle-icon](lessons/1732-macos-squircle-icon.md) | #1732 — macOS 26 put the standalone folder icon on a grey tile | N/A-INFRA | - | App icon asset generation/packaging. |
| [L:1733-macos-vibrancy-material](lessons/1733-macos-vibrancy-material.md) | window material on every window. | RULE | FEATURE-NOT-PORTED | GPUI has no translucency/vibrancy (grep translucen\|vibrancy empty in src, README). |
| [L:1734-island-overlay-position](lessons/1734-island-overlay-position.md) | Fixed overlays inside islands (#1734) | N/A-WEBVIEW | - | CSS containing-block/stacking context quirk. |
| [L:1734-tab-owns-window](lessons/1734-tab-owns-window.md) | Floating Islands: the active tab owns the window (#1734) | N/A-WEBVIEW | - | Floating Islands CSS/SVG visual design. |
| [L:1734-tab-seam-inline-svg](lessons/1734-tab-seam-inline-svg.md) | Tab seam marks: inline SVG updated in place (#1734) | N/A-WEBVIEW | - | WKWebView image-drop workaround for SVG/mask animation. |
| [L:1734-tab-slide-fillets](lessons/1734-tab-slide-fillets.md) | the scroller clips at its box: bleed it so the first and last tab keep both fillets. | RULE | HONOURED-TESTED | Reclassified 2026-12-07: the GPUI strip clipped the last tab's right foot. `Geometry::overhang` (tabs.rs); tests/ui_tabs.rs every_active_tab_stands_on_both_feet (revert-checked). The slide animation stays CSS-only. |
| [L:1746-rename-word-punctuation](lessons/1746-rename-word-punctuation.md) | rename Ctrl+Arrow/Backspace stop at every non-alnum. | RULE | UNCLEAR | GPUI uses gpui-component InputState (pane.rs:700); its word rules are third-party. Resolve with a UI test on 'a&b'. |
| [L:1749-tab-drag-polish](lessons/1749-tab-drag-polish.md) | close active -> right, last -> left. | RULE | HONOURED-TESTED | model/workspace.rs closing_tabs_activates_right_then_left_and_last_closes_window; tests/ui_tabs.rs closing_the_active_middle_tab_activates_its_right_neighbour. Live displacement resolves against resting slots captured at the press (domain::tab_reorder), and the dragged tab dims as a placeholder: tests/ui_tabs.rs dragging_a_tab_moves_the_others_aside_then_drops_it_there (revert-checked: without swallowing the drop's release, the release also clicked the stale tab index and activated the wrong tab), escape_cancels_a_drag_and_the_later_release_does_nothing, closing_tabs_under_a_drag_ends_it (revert-checked). |
| [L:1752-windows-wallpaper-lint](lessons/1752-windows-wallpaper-lint.md) | Windows native smoke failed in Rust lint | N/A-INFRA | - | CI lint recovery for wallpaper module. |
| [L:1756-macos-duplicate-window-controls](lessons/1756-macos-duplicate-window-controls.md) | no duplicate custom controls beside native ones. | RULE | HONOURED-TESTED | `domain::titlebar::effective_window_controls` is false on macOS whatever the setting; `a_lone_tab_shows_only_while_drawn_controls_hold_the_row_open` fails without that clause. |
| [L:1757-unified-translucency](lessons/1757-unified-translucency.md) | native picks window material per OS build. | RULE | HONOURED-TESTED | ui_window_chrome::a_window_keeps_the_material_it_was_built_with, the_default_layout_fades_the_window_uniformly_under_vibrancy, ui::translucency tests: one Translucency setting maps each platform's material (vibrancy/acrylic to Blurred, Mica to MicaBackdrop, none to Opaque) at window creation; a live window keeps its material (requires restart); the kit root's opaque fill no longer hides it |
| [L:1759-macos-pdf-zoom-anchor](lessons/1759-macos-pdf-zoom-anchor.md) | #1759 macOS Native UI lost its zoom anchor when #1756 hid window controls | N/A-INFRA | - | Native e2e oracle anchor choice. |
| [L:1768-tab-title-fragment-ci](lessons/1768-tab-title-fragment-ci.md) | #1768: a stepped frame must be paused before it is inspected | N/A-INFRA | - | Playwright frame-stepping test determinism. |
| [L:1769-ci-floating-islands-rollback](lessons/1769-ci-floating-islands-rollback.md) | CI recovery: Floating Islands tab rollback | N/A-INFRA | - | CI recovery revert. |
| [L:1785-tab-owns-window](lessons/1785-tab-owns-window.md) | #1785 — The active tab owns the whole window | RULE | HONOURED-TESTED | Layouts (#2022): the island tab seam is a raster of the strip shade with the tab's hole, the surface's corner pockets and one outline (`domain::island_seam`; `the_raster_shades_the_strip_but_not_the_tab_and_strokes_one_outline`, `the_padding_clears_the_surface_corner`). |
| [L:1789-ledger-list-selection](lessons/1789-ledger-list-selection.md) | Hairline Ledger: a List selection is ruled, not inverted (#1789) | N/A-WEBVIEW | - | Theme CSS selector scoping. |
| [L:1789-translucent-surfaces-compound](lessons/1789-translucent-surfaces-compound.md) | Translucent surfaces compound; fade the opaque window instead (#1789) | N/A-WEBVIEW | - | CSS alpha-stacking; GPUI has no translucency. |
| [L:1806-gtk-delayed-selection-ack](lessons/1806-gtk-delayed-selection-ack.md) | external file drop acks even if URI data arrives after last motion. | RULE | UNCLEAR | GPUI accepts ExternalPaths (pane.rs:1717) but ack is in GPUI platform layer; resolve with native Wayland/X11 drop test. |
| [L:1810-macos-runner-not-acquired](lessons/1810-macos-runner-not-acquired.md) | #1810 — macOS Smoke "failed" because no runner picked it up | N/A-INFRA | - | CI runner capacity. |
| [L:1823-audit-frontend-batch](lessons/1823-audit-frontend-batch.md) | stage/unstage errors are surfaced. | RULE | HONOURED-UNTESTED | ui/scm.rs:145 emits Toast Error '{label} failed'. No test asserts it. |
| [L:1827-native-robustness-batch](lessons/1827-native-robustness-batch.md) | non-UTF-8 names keep identity. | RULE | HONOURED-TESTED | domain/wire.rs:54 non_utf8_names_round_trip; tests/ui_workspace.rs:763 non_utf8_names_keep_their_identity_through_copy_and_delete. |
| [L:1838-media-preview-fixture-text-busy](lessons/1838-media-preview-fixture-text-busy.md) | Companion-audio fixtures must execute stable launchers | N/A-INFRA | - | Rust test fixture race. |
| [L:1859-overlays-under-title-bar](lessons/1859-overlays-under-title-bar.md) | Overlays inside the window body stayed under the title bar (#1859) | N/A-WEBVIEW | - | CSS stacking context. |
| [L:1864-video-marker-webkit-budget](lessons/1864-video-marker-webkit-budget.md) | Video-marker matrix exhausted WebKit's test budget | N/A-INFRA | - | Playwright test budget. |
| [L:1884-ai-generated-column](lessons/1884-ai-generated-column.md) | bounded reads refuse, callers must cut. | RULE | HONOURED-TESTED | 2026-12-07: AI Rename/Organize hints read at most HINT_READ_BYTES and cut (ui::ai::suggest tests a_hint_read_stops_at_its_budget_instead_of_refusing_a_large_file). AI columns themselves are not ported. |
| [L:1891-islands-tab-accent](lessons/1891-islands-tab-accent.md) | #1891 — No accent on the selected tab (Floating Islands) | RULE | HONOURED-UNTESTED | Layouts (#2022): the selected tab keeps its 2px accent top border in every layout; under the island seam only its fill goes (`ui/workspace/tabs.rs`). Checked in the harness captures, no headless test. |
| [L:1892-report-dialog-small-window](lessons/1892-report-dialog-small-window.md) | #1892 — Report Issue dialog overflowed small or zoomed windows | N/A-WEBVIEW | - | CSS zoom/vw interaction; report dialog not ported. |
| [L:1893-trash-in-sidebar-recent](lessons/1893-trash-in-sidebar-recent.md) | Recent excludes the trash location. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `model::store::tests::the_trash_folder_never_lists_as_recent`; each fails with the fix reverted. |
| [L:1894-windows-google-drive-sidebar](lessons/1894-windows-google-drive-sidebar.md) | scope presentation filters per platform. | RULE | HONOURED-TESTED | Cloud & Remote lists every cloud drive on every platform (#2056 removed the filter): `ui::sidebar::tests::cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark` fails with the old `cfg!(windows)` filter on Linux and macOS runners (on Windows that filter kept the drive). |
| [L:1903-windows-backdrop-inactive](lessons/1903-windows-backdrop-inactive.md) | backdrop persists while unfocused. | RULE | FEATURE-NOT-PORTED | Deferred (needs GPUI support): DWM draws Mica/system acrylic only while the frame is active; the fix answers WM_NCACTIVATE(FALSE) with DefWindowProcW(WM_NCACTIVATE, TRUE), but GPUI's Windows window procedure owns WM_NCACTIVATE and the shell has no hook short of subclassing GPUI's HWND |
| [L:1919-recycle-bin-label](lessons/1919-recycle-bin-label.md) | label per OS (Trash on Linux/macOS). | RULE | HONOURED-UNTESTED | Re-checked 2026-12-06: the WebView delete dialog (`DeleteDialog.svelte`) and sidebar also say "Recycle Bin" on every OS, so the GPUI dialog matches. The trash toast now goes through `domain::trash_label` (`6d5c07617`, unit-tested by `domain::trash_label::tests::windows_says_recycle_bin_and_others_keep_trash`); its wiring changes nothing on Linux, so no test there catches a regression. |
| [L:1920-thematic-scrollbars](lessons/1920-thematic-scrollbars.md) | #1920 — Thematic scrollbars | N/A-WEBVIEW | - | CSS webkit-scrollbar behaviour. |
| [L:1925-native-pdf-dock-oracle-hit-strip](lessons/1925-native-pdf-dock-oracle-hit-strip.md) | #1925 — macOS Native UI failed after the unified resize handle | N/A-INFRA | - | WebDriver oracle geometry. |
| [L:1926-fullscreen-video-click](lessons/1926-fullscreen-video-click.md) | fullscreen video click = play/pause. | RULE | HONOURED-TESTED | A fullscreen click plays or pauses and stays fullscreen (batch PV-b: tests/ui_video_preview.rs clicks_enter_fullscreen_and_toggle_play_and_a_double_click_leaves; domain::video_player clicks_enter_fullscreen_docked_and_toggle_play_in_fullscreen). |
| [L:1937-thumbnail-content-version](lessons/1937-thumbnail-content-version.md) | thumbnail cache keys include content version. | RULE | HONOURED-TESTED | Thumbnail keys carry (mtime seconds, mtime nanoseconds, size) (`domain::thumbnails::ThumbKey.version`): tests/ui_thumbnails.rs::an_edited_image_gets_a_fresh_thumbnail (revert-checked: a constant version times out) and, for the sub-second part (#2046), a_same_second_same_size_rewrite_gets_a_fresh_thumbnail (revert-checked: a whole-second version times out). |
| [L:1944-split-pane-island-corner-clip](lessons/1944-split-pane-island-corner-clip.md) | #1944 — Square shadow wedges at split-pane island corners | N/A-WEBVIEW | - | CSS overflow/box-shadow clipping. |
| [L:1945-sidebar-section-menu-zoom](lessons/1945-sidebar-section-menu-zoom.md) | 1945 — sidebar section menus misplaced under zoom | N/A-WEBVIEW | - | CSS root zoom scaling position:fixed offsets. |
| [L:1953-light-theme-translucency](lessons/1953-light-theme-translucency.md) | #1953: light user themes hid the window material | N/A-WEBVIEW | - | CSS variable fallback; no translucency in GPUI. |
| [L:1955-dev-ci-red-direct-push](lessons/1955-dev-ci-red-direct-push.md) | #1955: dev red after commits pushed straight to dev | N/A-INFRA | - | CI/process lesson. |
| [L:1956-delete-dialog-per-pane](lessons/1956-delete-dialog-per-pane.md) | confirm belongs to the invoking pane, never a hidden one. | RULE | HONOURED-UNTESTED | pane.rs:583-585 confirm_delete called from the acting pane only; panes of hidden tabs get no key events. |
| [L:1959-modal-hidden-tab-ownership](lessons/1959-modal-hidden-tab-ownership.md) | modal in non-visible tab must not own input. | RULE | HONOURED-UNTESTED | GPUI dialogs open from the active pane (pane.rs:584); git-graph PR dialog not ported. Async-opened dialog after tab switch untested. |
| [L:1960-rename-per-pane](lessons/1960-rename-per-pane.md) | rename state is per pane. | RULE | HONOURED-UNTESTED | pane.rs:163 edit_input is a field of each pane; begin_rename pane.rs:645 touches only that pane. |
| [L:1964-new-pane-miller-columns](lessons/1964-new-pane-miller-columns.md) | new panes inherit source presentation choice. | RULE | HONOURED-TESTED | `PaneState::split_from` and new tabs copy the pane's Miller choice (None follows Settings). tests/ui_miller.rs the_choice_is_per_pane_and_new_panes_inherit_it (revert-checked). |
| [L:1965-reload-app-command](lessons/1965-reload-app-command.md) | #1965 — Reload App palette command | N/A-WEBVIEW | - | Document reload of the WebView; no native equivalent. |
| [L:1972-github-latest-on-alpha](lessons/1972-github-latest-on-alpha.md) | #1972 — GitHub "Latest" stuck on the v1.28.2 bridge | N/A-INFRA | - | Release pipeline. |
| [L:1974-ci-selection-inert-changes](lessons/1974-ci-selection-inert-changes.md) | #1974 — CI ran everything for inert changes | N/A-INFRA | - | CI selection. |
| [L:1980-readme-portal-contract](lessons/1980-readme-portal-contract.md) | #1980 — README simplification broke the portal documentation contract | N/A-INFRA | - | Docs contract test. |
| [L:1983-pane-click-reveal-scroll](lessons/1983-pane-click-reveal-scroll.md) | clicking a pane must not scroll/shift it. | RULE | HONOURED-UNTESTED | GPUI splits are h_resizable shrink-to-fit with no scroll container (ui/workspace.rs:1003), nothing to reveal. |
| [L:1986-settings-write-before-load](lessons/1986-settings-write-before-load.md) | never overwrite unloaded/unreadable settings. | RULE | HONOURED-TESTED | Loaded synchronously in AppState::new; save writes only changed keys. model/settings_file.rs:291 unreadable_files_are_never_overwritten |
| [L:1995-portal-login-deadlock](lessons/1995-portal-login-deadlock.md) | portal-backend mode must claim bus name before any portal call. | RULE | FEATURE-NOT-PORTED | GPUI has no portal backend mode/packaging (no GTK); no such code in explorer-gpui. |
| [L:1996-user-themes-as-stylesheet](lessons/1996-user-themes-as-stylesheet.md) | user themes must load reliably. | RULE | HONOURED-TESTED | batch F: user themes are read before the first frame and re-read on change (`tests/ui_themes.rs::a_user_theme_paints_is_listed_and_persists_across_a_restart`, `editing_or_removing_the_active_user_theme_redraws_live`). |
| [L:2005-split-panes-shrink-to-fit](lessons/2005-split-panes-shrink-to-fit.md) | panes shrink to fit the window, no workspace scroll. | RULE | HONOURED-UNTESTED | GPUI uses h_resizable/v_resizable panels (ui/workspace.rs:1003) with min_w_0, no overflow scroll. |
| [L:2010-fullscreen-video-double-click](lessons/2010-fullscreen-video-double-click.md) | double-click exits fullscreen video. | RULE | HONOURED-TESTED | A fullscreen double click leaves fullscreen with playback as it was before the sequence (batch PV-b: tests/ui_video_preview.rs clicks_enter_fullscreen_and_toggle_play_and_a_double_click_leaves; domain::video_player clicks_enter_fullscreen_docked_and_toggle_play_in_fullscreen). |
| [L:2011-webkit-narrow-window-containment](lessons/2011-webkit-narrow-window-containment.md) | #2011 — Preview containment asserted a pane floor #2005 removed | N/A-WEBVIEW | - | Playwright spec asserted stale layout floor; WebKit font-metric flake. |
| [L:2020-webkitgtk-254-file-drag](lessons/2020-webkitgtk-254-file-drag.md) | #2020 — WebKitGTK 2.54.4+ strips `file://` from `text/uri-list` and non-reactive `useDropTarget` epoch | N/A-WEBVIEW | - | WebKitGTK/wry drag pasteboard and Svelte reactivity bug; GPUI uses native on_drag/on_drop. |
| [L:2022-gpui-fullscreen-preview-occlusion](lessons/2022-gpui-fullscreen-preview-occlusion.md) | full-window overlays occlude the layers below. | RULE | HONOURED-TESTED | ui/workspace.rs wraps the fullscreen preview in an `occlude()`d layer: tests/ui_preview.rs::a_fullscreen_image_zooms_and_pans asserts a press on the picture leaves the list selection alone (fails without it). |
| [L:2022-gpui-preview-stale-measurement](lessons/2022-gpui-preview-stale-measurement.md) | size the preview picture from this frame's bounds, never an earlier frame's measurement. | RULE | HONOURED-TESTED | ui/preview/fit.rs lays the picture out in prepaint; fullscreen hides the header and info rows: tests/ui_preview.rs::fullscreen_fits_and_centres_the_picture_in_its_first_frame, leaving_fullscreen_restores_the_docked_picture_in_its_first_frame, fullscreen_covers_the_window_without_the_pane_chrome (all fail on the pre-fix code). |
| [L:2022-gpui-tab-fillets](lessons/2022-gpui-tab-fillets.md) | a concave hole stays transparent; the tab scroller must not clip the last tab's foot. | RULE | HONOURED-TESTED | ui/workspace/tabs.rs `fillet_foot`, `Geometry::overhang`: tests/ui_tabs.rs every_active_tab_stands_on_both_feet and hovering_an_inactive_tab_shows_only_its_pill (both revert-checked). |
| [L:2022-gpui-preview-watch-thrash](lessons/2022-gpui-preview-watch-thrash.md) | a bounded watch set never evicts what is on screen; a landing re-read invalidates only on a real difference. | RULE | HONOURED-TESTED | ui/pane/thumbnail.rs reconciles preview-folder watches once per frame through `domain::folder_preview::preview_watch_set`, and a landing compares the folder's modified time and preview before starting a new epoch: tests/ui_thumbnail_size.rs::many_folder_previews_on_screen_settle_without_registering_again, a_preview_watch_landing_on_an_unchanged_folder_starts_no_new_epoch (both fail on the pre-fix code). |
| [L:2022-gpui-layout-tokens](lessons/2022-gpui-layout-tokens.md) | layouts are resolved from the WebView's stylesheets with real specificity; island children never paint into rounded corners; bounds canvases are pinned to their parent's corner. | RULE | HONOURED-TESTED | domain/layout.rs golden tests (`floating_islands_resolves_its_stylesheet_values`, `a_user_layout_builds_on_its_base`); tests/ui_layouts.rs `islands_keep_their_corners_and_gutters_clear`, `the_island_seam_follows_the_selected_tab` |
| [L:2022-gpui-layout-sweep-raster-cost](lessons/2022-gpui-layout-sweep-raster-cost.md) | key a raster by what its pixels depend on, never the window size; measure paint cost in a debug build. | RULE | HONOURED-TESTED | domain/island_seam.rs `the_left_piece_survives_a_resize`, `a_wide_strip_rasterises_quickly`; domain/backdrop.rs `an_axis_aligned_body_is_one_picture_at_every_size`; tests/ui_layout_invariants.rs sweep budget (`CASE_BUDGET_SECS`) |
| [L:2022-gpui-paste-replace-safety](lessons/2022-gpui-paste-replace-safety.md) | re-validate paste/replace at execute time, compare identities. | RULE | HONOURED-TESTED | model/fs_ops.rs:622 replace_refuses_a_target_that_contains_the_source; :653; :803 symlink source |
| [L:2022-gpui-image-editor](lessons/2022-gpui-image-editor.md) | a dialog cycles Tab in its own key context and scrolls focus into view; EXIF-tagged previews are normalized; a scrolling card reserves its scrollbar gutter; number fields step. | RULE | HONOURED-TESTED | tests/ui_image_crop.rs the_keyboard_reaches_every_control_and_stays_inside, the_editor_fits_every_window_and_zoom, pixel_fields_step_with_arrows_and_spin_buttons; tests/platform_image_crop.rs an_oriented_jpeg_preview_is_upright (each fails with its fix reverted). |
| [L:29-drop-policy-differential](lessons/29-drop-policy-differential.md) | drop outcome follows policy matrix. | RULE | UNCLEAR | GPUI ui/pane.rs:1199,1717-1732 hardcodes Move internal/Copy external, no modifier or cross-window handling; need oracle compare to judge. |
| [L:29-pane-dialog-lifetimes](lessons/29-pane-dialog-lifetimes.md) | dialog close restores focus to still-active owner, no stuck input. | RULE | HONOURED-UNTESTED | ui/workspace.rs:596 DialogEvent::Close => focus_active; native overlays have no host-parking. |
| [L:426-git-status-cancellation](lessons/426-git-status-cancellation.md) | cancel superseded status scans, discard late results. | RULE | HONOURED-UNTESTED | Cancel flag + ticket: ui/pane/git.rs:43 cancel_load, model/git.rs:28 Tickets; only flag->Err tested (model/git.rs:368). |
| [L:457-windows-tauri-smoke-hang](lessons/457-windows-tauri-smoke-hang.md) | #457 — Windows smoke hang: elevated WebView2 ignored the debug override | N/A-INFRA | - | Tauri-binary E2E CI harness issue. |
| [L:480-slow-mount-git-repo-probes](lessons/480-slow-mount-git-repo-probes.md) | no per-child .git probe on UNC/9P. | RULE | FEATURE-NOT-PORTED | GPUI paths are Unix-only (domain/paths.rs); UNC unreachable; listing uses ScanOptions::default (ui/pane.rs:236). |
| [L:482-adaptive-watcher-refresh-backoff](lessons/482-adaptive-watcher-refresh-backoff.md) | back off refresh when listing slow, one pending. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_busy_folder_is_rescanned_at_most_every_two_seconds`, `domain::refresh::tests::events_during_a_rescan_leave_one_pending_refresh`, `domain::refresh::tests::slow_listings_back_off_and_a_healthy_one_restores_the_cadence`; each fails with the fix reverted. Per pane, not global per directory; the first event of a burst fixes the debounce deadline (see the module doc). Review follow-up `ad3dd4c1e`: the pending rescan after an in-flight one is guarded by `tests/ui_workspace.rs::a_change_during_a_slow_rescan_is_picked_up_after_it` (listings take fake time through `AppState::listing_latency`); a listing under 100 ms never backs off (`domain::refresh::tests::a_fast_listing_never_counts_as_slow`). |
| [L:493-macos-context-menu-zoom](lessons/493-macos-context-menu-zoom.md) | Context-menu coordinates under macOS zoom | N/A-WEBVIEW | - | CSS root zoom with position:fixed engine differences. |
| [L:495-preview-image-fit](lessons/495-preview-image-fit.md) | Preview image flex sizing (#495) | N/A-WEBVIEW | - | CSS flex min-height negotiation. |
| [L:496-terminal-app-keybindings](lessons/496-terminal-app-keybindings.md) | terminal owns non-allowlisted keys. | RULE | HONOURED-TESTED | batch F: a focused terminal owns every key but Quick Open, the palette, Ctrl+PageUp/Down and the toggle chord (`domain::terminal_keys::KeyRouter`, a keystroke interceptor before bindings). `tests/ui_terminal.rs::a_focused_terminal_owns_explorer_shortcuts_but_not_core_navigation`, `only_core_navigation_leaves_a_focused_terminal`. |
| [L:497-preview-navigation-diagnostics](lessons/497-preview-navigation-diagnostics.md) | navigation/preview failures leave a diagnostic trace (path, elapsed). | RULE | FEATURE-NOT-PORTED | GPUI has no logging/diagnostics layer yet (load_error ui/pane.rs:181 only sets UI state); belongs to the diagnostics port. |
| [L:502-crash-report-popup-opaque](lessons/502-crash-report-popup-opaque.md) | Issue 502: Keep crash notices readable | N/A-WEBVIEW | - | CSS token choice for WebView crash notice. |
| [L:503-hover-feedback-latency](lessons/503-hover-feedback-latency.md) | #503: CSS transition time is hover latency | N/A-WEBVIEW | - | CSS transition latency; GPUI hover styles paint immediately (ui/pane.rs:1214). |
| [L:505-git-graph-tab-cache-capacity](lessons/505-git-graph-tab-cache-capacity.md) | remount with valid cache skips reload. | RULE | HONOURED-TESTED | Batch GG2: cached roots keep a watch lease (ui::git_graph::lease_cached_repos) and a remount from a valid snapshot skips the reload: tests/ui_git_graph.rs::twelve_hidden_graphs_remount_from_cache_without_reloading; recheck round 2: a graph read after a change was heard stays cached (`tests/ui_git_graph.rs::a_graph_read_after_a_change_was_heard_stays_cached`). |
| [L:509-settings-toggle-flex-sizing](lessons/509-settings-toggle-flex-sizing.md) | Settings toggle flex sizing (#509) | N/A-WEBVIEW | - | CSS flex shrink; GPUI settings row alignment test is separate (ui_settings.rs:456). |
| [L:513-git-graph-session-undo](lessons/513-git-graph-session-undo.md) | Git graph session undo (#513) | SHARED-BACKEND | SHARED | explorer_platform::git_graph_ops::undo_head_move; GPUI model/git_graph_ops.rs:133 ops::undo; ui_git_graph.rs:721 undo_is_refused_when_the_branch_moved_since |
| [L:514-git-avatar-image-validation](lessons/514-git-avatar-image-validation.md) | validate avatar bytes by full decode. | RULE | HONOURED-TESTED | Batch GG2: the shell fully decodes avatar bytes off the UI thread (model::avatars::decode) and keeps the initials otherwise: model::avatars::tests::only_complete_images_decode, tests/ui_git_graph_avatars.rs::undecodable_avatar_bytes_keep_the_fallback; the platform's git_avatar cache keeps its own full-decode tests. |
| [L:529-git-graph-file-path-filter](lessons/529-git-graph-file-path-filter.md) | Git graph file-path filtering (#529) | SHARED-BACKEND | SHARED | explorer_platform::git_history file_path + disable_pathspec_match (git_history.rs:200); GPUI model/git_graph.rs:162 passes file_path; model/git_graph.rs:729 filters_narrow_the_walk |
| [L:546-linux-mount-table-drive-enumeration](lessons/546-linux-mount-table-drive-enumeration.md) | enumerate drives via /proc/self/mountinfo. | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): sidebar drives come from explorer-platform `files::drives::list` (mountinfo; platform test exposes_removable_mounts_from_any_mount_path_without_user_environment). Shell test ui/sidebar.rs drive_rows_follow_the_platform_list_and_offer_to_mount_unmounted_volumes covers rendering, not enumeration. |
| [L:554-report-dialog-button-style](lessons/554-report-dialog-button-style.md) | #554: Keep report dialog actions in the shared control language | N/A-WEBVIEW | - | CSS button class reuse. |
| [L:555-solid-report-fallback-toast](lessons/555-solid-report-fallback-toast.md) | #555: Opaque fallback notification surfaces | N/A-WEBVIEW | - | CSS background token for toast. |
| [L:564-filechooser-portal-enable](lessons/564-filechooser-portal-enable.md) | FileChooser portal enablement | N/A-INFRA | - | Packaging/system config note for portal backend, no app behaviour. |
| [L:584-lazy-dialog-import-softlock](lessons/584-lazy-dialog-import-softlock.md) | #584 — Unguarded lazy dialog import soft-locks all hotkeys | N/A-WEBVIEW | - | Code-split dynamic import failure; GPUI dialogs are compiled in. |
| [L:585-duplicate-theme-id-mount-crash](lessons/585-duplicate-theme-id-mount-crash.md) | user themes dedupe by id, picker cannot crash. | RULE | HONOURED-TESTED | batch F: `domain::theme_css::merge` lists an id once, last definition winning; `tests/ui_themes.rs::a_duplicated_theme_id_lists_once_with_the_last_definition_winning`, `duplicate_ids_list_once_with_the_last_definition_winning`. |
| [L:592-fullscreen-preview-vertical-docks](lessons/592-fullscreen-preview-vertical-docks.md) | fullscreen preview fills viewport in every dock and restores dock size. | RULE | HONOURED-TESTED | ui/workspace.rs absolute inset_0 overlay: tests/ui_preview.rs::fullscreen_covers_the_window_without_the_pane_chrome asserts the overlay equals the window and the pane returns to its docked bounds for the right, bottom and top docks (revert-checked by keeping vertical docks in their slot). |
| [L:593-thumbnail-scroll-jank](lessons/593-thumbnail-scroll-jank.md) | thumbnail scroll must stay smooth (async decode). | RULE | HONOURED-TESTED | Decodes run on the platform runtime, 4 at a time, newest-first from a 64-entry queue (domain/thumbnails.rs): domain::thumbnails tests a_request_queues_once_and_loads_start_newest_first_within_the_limit, the_queue_drops_the_oldest_requests_past_its_limit. |
| [L:595-remove-recent-logs-from-user-reports](lessons/595-remove-recent-logs-from-user-reports.md) | don't attach unanchored log tails to reports. | RULE | HONOURED-TESTED | batch G: no log tail is attached; recent errors are an opt-in, previewed section. ui_report::recent_errors_are_opt_in_and_sent_as_previewed (unticked sends no diagnostics). |
| [L:596-in-flight-report-toast](lessons/596-in-flight-report-toast.md) | optimistic close needs in-flight indicator. | RULE | HONOURED-TESTED | batch G: `ToastKind::Progress` (its own type, retired before the outcome); ui_report a_report_closes_at_once_announces_itself_and_names_the_issue, other_toasts_never_replace_the_in_flight_indicator (revert-checked). |
| [L:598-miller-columns-local-mutations](lessons/598-miller-columns-local-mutations.md) | publish affected parent after mutation. | RULE | HONOURED-TESTED | Transfers, deletes, renames and creates publish the changed folders (`AppState::dirs_changed`); every pane re-reads shown columns at once. tests/ui_miller.rs drops_move_into_entries_and_column_folders (revert-checked). Mutations from a Miller context menu do not exist: that menu is not ported. |
| [L:599-config-autoreload](lessons/599-config-autoreload.md) | adopt external settings edits, no write loop or revert. | RULE | HONOURED-TESTED | Own writes read back equal (settings_file.rs:reload). ui_settings.rs:404 an_external_edit_to_settings_json_applies_live |
| [L:600-quick-open-search-debounce](lessons/600-quick-open-search-debounce.md) | trailing debounce on recursive search, cancel on new input. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::quick_open_matches_history_now_and_walks_after_the_debounce`; each fails with the fix reverted. Review follow-up `634a45828`: the walk landing and the prune on open keep the highlight on its path (`tests/ui_workspace.rs::quick_open_keeps_the_highlight_when_results_land`). |
| [L:601-polished-repository-git-badge](lessons/601-polished-repository-git-badge.md) | Repository Git badge polish | N/A-WEBVIEW | - | SVG/CSS variable and screenshot-scale notes. |
| [L:602-markdown-preview-colours](lessons/602-markdown-preview-colours.md) | Markdown preview theme colours | N/A-WEBVIEW | - | Svelte scoped CSS vs {@html}. |
| [L:604-config-autoreload-symlinks](lessons/604-config-autoreload-symlinks.md) | watch symlinked config targets. | RULE | HONOURED-TESTED | Fixed in `25b49008c` (2026-12-06). Guarded by `tests/ui_settings.rs::a_symlinked_settings_json_reloads_when_its_target_changes`, `model::settings_file::watch_dir_tests::a_link_chain_adds_each_target_folder_once`; each fails with the fix reverted. |
| [L:605-config-autoreload-writer-ownership](lessons/605-config-autoreload-writer-ownership.md) | delayed watcher read must not revert newer state. | RULE | HONOURED-UNTESTED | Saves are synchronous (ui/app_state.rs:123) and reload compares content (settings_file.rs reload); notify test watch.rs:142; no interleave test. |
| [L:606-copy-path-in-context-menu](lessons/606-copy-path-in-context-menu.md) | Copy Path writes text to OS clipboard. | RULE | HONOURED-TESTED | ui/pane.rs:1733 write_to_clipboard; tests/ui_workspace.rs:565 context_menu_copy_path_writes_the_clipboard reads it back |
| [L:607-video-preview-frame](lessons/607-video-preview-frame.md) | key async preview frame by path/mtime/size. | RULE | HONOURED-TESTED | The player belongs to the preview's subject, whose identity includes the file's modification time and size, so a rewritten video reopens and no frame of the old file is shown (batch PV-b: tests/ui_video_preview.rs a_rewritten_video_reopens_from_its_start). |
| [L:608-terminal-toggle-from-focused-terminal](lessons/608-terminal-toggle-from-focused-terminal.md) | terminal toggle chord escapes terminal focus. | RULE | HONOURED-TESTED | batch F: `tests/ui_terminal.rs::alt_m_t_opens_a_live_shell_and_toggles_it_without_ending_it` (Alt+M T hides a focused terminal), `the_toggle_chord_escapes_and_other_alt_m_chords_do_not` (Alt+M B's B goes to the shell and ends the chord). |
| [L:609-validate-git-folder-markers](lessons/609-validate-git-folder-markers.md) | a .git marker counts only after libgit2 validates it. | RULE | HONOURED-TESTED | Fixed in `c8d2f9181` (2026-12-06). Guarded by `tests/ui_git.rs::only_folders_git_opens_get_the_repository_icon`; each fails with the fix reverted. |
| [L:611-scm-dispose-teardown-race](lessons/611-scm-dispose-teardown-race.md) | #611 — teardown must own every async pane lifecycle | N/A-INFRA | - | Test harness teardown ordering |
| [L:624-file-list-boundary-shortcuts](lessons/624-file-list-boundary-shortcuts.md) | Ctrl+Home/End selects and reveals target. | RULE | HONOURED-UNTESTED | pane.rs:435-470 reveal_cursor after nav. ui_workspace.rs:303 ctrl-home asserts selection only, not scroll. |
| [L:635-preview-image-pan-compositing](lessons/635-preview-image-pan-compositing.md) | Preview image pan compositing (#635) | N/A-WEBVIEW | - | CSS compositing hint |
| [L:650-themed-update-notice](lessons/650-themed-update-notice.md) | #650 — Keep update notices on shared dialog chrome | N/A-WEBVIEW | - | CSS variable fallback in Svelte dialog; updater not ported |
| [L:651-quick-open-large-directory](lessons/651-quick-open-large-directory.md) | bounded result list, no stale walk cache. | RULE | HONOURED-TESTED | Platform streaming search capped at RESULT_LIMIT 20 (model/quick_open.rs); `Unwatched` coverage means no cached listing can go stale. Tests: model::quick_open::tests::dropping_the_stream_cancels_the_walk, domain::quick_open tests (merge cap). |
| [L:660-linux-recycle-bin-launcher-fallback](lessons/660-linux-recycle-bin-launcher-fallback.md) | resolve Trash dir from absolute XDG_DATA_HOME, default when empty or relative. | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): the shell no longer resolves a Trash dir; the Recycle Bin lists through explorer-platform trash_inventory, which uses an absolute data dir only (`dirs::data_dir().filter(is_absolute)`). External launcher part N/A. |
| [L:661-user-report-draft-persistence](lessons/661-user-report-draft-persistence.md) | Keep unsent report text outside the dialog | RULE | HONOURED-TESTED | batch G: the draft is `model::user_report::Drafts` in AppState, its text written to gpui-report-draft.json; ui_report::the_text_survives_a_restart_until_it_is_sent, model::user_report tests. |
| [L:664-video-preview-resolution](lessons/664-video-preview-resolution.md) | 664 — Video preview resolution | RULE | HONOURED-TESTED | Frames are decoded at the stage's device size, never above the picture, and again larger fullscreen (batch PV-b: tests/ui_video_preview.rs a_video_opens_paused_on_its_first_frame_at_the_stage_size, fullscreen_decodes_at_the_larger_size; domain::video_player frames_are_decoded_at_the_stage_size_never_above_the_picture). |
| [L:666-csv-preview-table](lessons/666-csv-preview-table.md) | parse quoted CSV before limiting rows. | RULE | HONOURED-TESTED | domain/preview.rs:716 csv_parses_quotes_newlines_and_bom; parse_csv(text,CSV_ROW_LIMIT) at model/preview.rs:228. |
| [L:672-linux-trash-uri-dispatch](lessons/672-linux-trash-uri-dispatch.md) | Linux trash URI dispatch is not handler success | DUP | - | Same rule as L:660 (Recycle Bin launch dispatch); GPUI navigates in-app. |
| [L:675-bookmark-file-drop-destination](lessons/675-bookmark-file-drop-destination.md) | Bookmark file-drop destinations | RULE | FEATURE-NOT-PORTED | sidebar.rs has no drop targets (grep on_drop/can_drop empty); bookmark drop not ported |
| [L:677-linux-unmounted-volumes](lessons/677-linux-unmounted-volumes.md) | Linux removable volumes before mounting (#677) | RULE | FEATURE-NOT-PORTED | sidebar.rs:50 lists only mounted volumes under /run/media and /media; no UDisks2 |
| [L:678-empty-folder-marker-invalidation](lessons/678-empty-folder-marker-invalidation.md) | Empty-folder marker invalidation | RULE | HONOURED-TESTED | Transfers bump per-folder probe epochs (`resolutions::EmptyKey`, `contents_changed`), so a cached empty cue cannot outlive a move or copy: ui_workspace::a_folder_stops_looking_empty_once_the_app_copies_into_it (mutation-checked: no epoch bump fails it); ui_file_views::a_move_clears_the_destination_cue_and_marks_the_emptied_source (all three views) |
| [L:680-native-mutation-authority](lessons/680-native-mutation-authority.md) | Native mutation authority must match its evidence | SHARED-BACKEND | SHARED | batch E (2026-12-07): receipts and their inverse projection are `explorer_platform::file_mutation`, which `model/mutations.rs` settles. |
| [L:680-startup-boundaries](lessons/680-startup-boundaries.md) | #680 — Startup boundaries and repository cleanup | N/A-WEBVIEW | - | Bundle/Vite/Svelte import architecture |
| [L:681-format-preserving-crop](lessons/681-format-preserving-crop.md) | #681: format-preserving crop codecs | RULE | HONOURED-TESTED | Batch IE: the codecs are the platform's `image_crop` encoder; the shell's save plan (`model/image_crop.rs`, a port of the app's `SavePlan`) crops immutable captured bytes, re-verifies the source before encoding, staging and publishing, publishes copies without overwriting and replaces through `replace_verified`: tests/platform_image_crop.rs every_raster_format_saves_exactly_the_selected_pixels, vector_icon_and_avif_formats_keep_their_format, an_oriented_original_is_cropped_in_its_upright_space, a_changed_source_is_refused (fails with all three re-verifications removed; a change between encoding and publishing is not separately pinned), a_bad_copy_name_is_refused; a late capture never reopens a closed editor (tests/ui_image_crop.rs a_pending_capture_shows_loading_and_can_be_cancelled). |
| [L:684-native-test-manifest-and-ci-capacity](lessons/684-native-test-manifest-and-ci-capacity.md) | #684 — Native test manifests and browser CI capacity | N/A-INFRA | - | CI and Tauri build manifest |
| [L:685-durable-move-ordering](lessons/685-durable-move-ordering.md) | 685 — A durable move is an ordering problem, not a copy problem | SHARED-BACKEND | SHARED | batch E (2026-12-07): moves run the platform's `move_session::MoveWork` under the recovery runtime (`model/mutations.rs`); durable records follow the `durable-recovery` feature, as in the app. |
| [L:686-archive-admission-coverage](lessons/686-archive-admission-coverage.md) | 686 — Extending admission is mostly an inventory problem | RULE | FEATURE-NOT-PORTED | Managed-mutation admission not in GPUI |
| [L:687-recovery-artifact-retention](lessons/687-recovery-artifact-retention.md) | 687 — Recovery artifact retention and durable retirement | SHARED-BACKEND | SHARED | batch E (2026-12-07): retention is the platform runtime's; File recovery's Reclaim space calls `retire_eligible`. |
| [L:692-webkit-backward-focus-qualification](lessons/692-webkit-backward-focus-qualification.md) | 692: qualify browser focus delivery separately from file-list routing | N/A-WEBVIEW | - | Playwright WebKit sequential-navigation quirk |
| [L:696-startup-phase-attribution](lessons/696-startup-phase-attribution.md) | 696 — attributing cold startup before changing startup policy | N/A-INFRA | - | Startup measurement tooling for WebView boot |
| [L:697-native-failure-timing-artifacts](lessons/697-native-failure-timing-artifacts.md) | Preserve timing artifacts across Bash pipeline failures | N/A-INFRA | - | CI shell script |
| [L:701-preview-live-allocation](lessons/701-preview-live-allocation.md) | #701 — Preserve live preview sizing when capping available height | N/A-WEBVIEW | - | CSS layout of Svelte wrapper |
| [L:702-browser-load-qualification](lessons/702-browser-load-qualification.md) | 702 — browser load qualification: what four workers actually exposed | N/A-INFRA | - | Playwright load flakes |
| [L:703-native-webdriver-session-loss](lessons/703-native-webdriver-session-loss.md) | #703 — A lost native session leaves no evidence unless it was recorded first | N/A-INFRA | - | WebDriver harness |
| [L:704-native-error-visibility](lessons/704-native-error-visibility.md) | #704 — Navigation completion does not imply final visual visibility | N/A-INFRA | - | WebDriver fixture timing |
| [L:709-terminal-input-order](lessons/709-terminal-input-order.md) | #709 — Terminal input reached the PTY out of order | SHARED-BACKEND | SHARED | batch F: the platform's per-terminal input sequencer orders writes; the shell numbers every write from one counter per shell (`model::terminal::TerminalSession::next_seq`), replies included. |
| [L:710-window-transfer-webview2-polling](lessons/710-window-transfer-webview2-polling.md) | #710 — Keep native transfer observation off the synchronous driver loop | N/A-INFRA | - | WebDriver test polling |
| [L:711-address-bar-enter-prefers-typed-path](lessons/711-address-bar-enter-prefers-typed-path.md) | Enter uses typed path unless arrowed. | RULE | HONOURED-UNTESTED | workspace.rs:692 suggestion=None on update; :645 PressEnter uses typed value if None. No test. |
| [L:715-windows-native-clipboard-diagnostics](lessons/715-windows-native-clipboard-diagnostics.md) | #715 — Distinguish paste failure from delayed listing publication | N/A-INFRA | - | Native E2E diagnostics; OS clipboard not in GPUI |
| [L:722-clipboard-image-progress](lessons/722-clipboard-image-progress.md) | Clipboard-image paste must own its progress lifetime (#722) | RULE | HONOURED-TESTED | Batch IE: Paste and Paste Image enter a per-window pending entry (`domain::clipboard::ImagePastes`) before the probe and leave it when the write settles, even after the window closes; probe and read failures are reported apart from an empty clipboard: tests/ui_clipboard.rs a_clipboard_image_paste_shows_progress_until_it_is_saved (fails without the card), paste_image_reports_what_went_wrong, a_failed_image_probe_is_reported_and_ends_the_progress. PNG validation, staging and no-clobber publication are the platform's `clipboard_paste_image`. |
| [L:728-pdf-centered-zoom](lessons/728-pdf-centered-zoom.md) | #728: PDF zoom coordinates belong to the measured viewport | RULE | HONOURED-TESTED | Zoom anchors are viewport units from the measured viewport's centre, converted once (tests/ui_pdf_preview.rs pages_fit_centred_and_zoom_about_the_centre, a_zoomed_page_pans_by_hand_and_the_wheel_zooms_at_the_pointer at 100/150% docked and fullscreen; domain::pdf_view zoom tests). |
| [L:729-pdf-pan-and-link-ownership](lessons/729-pdf-pan-and-link-ownership.md) | #729: PDF pointer capture must preserve link intent | RULE | HONOURED-TESTED | The viewport owns pan and link activation; a moved gesture swallows its click, a still press on a link opens it (tests/ui_pdf_preview.rs a_drag_from_a_link_pans_and_a_click_opens_it, a_lost_pan_ends_and_later_motion_moves_nothing; domain::pdf_view Pointer). |
| [L:730-pdf-worker-resource-lifetime](lessons/730-pdf-worker-resource-lifetime.md) | #730: Own the PDF worker and await library cleanup | N/A-WEBVIEW | - | PDF.js worker/Svelte effects |
| [L:731-google-drive-sidebar](lessons/731-google-drive-sidebar.md) | #731: Google Drive sidebar presentation | RULE | HONOURED-TESTED | The omission itself was reverted by #2056 (`docs/lessons/2056-show-google-drive-sidebar-linux.md`); what remains holds: the provider comes from the backend's `CloudProvider`, never the mount name, and the drive and its root are kept (`cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark`). |
| [L:732-linux-terminal-paste-webkit-permission](lessons/732-linux-terminal-paste-webkit-permission.md) | 732 — Linux terminal paste denied by WebKit's Clipboard API | N/A-WEBVIEW | - | WebKitGTK Clipboard API permission; terminal not ported |
| [L:735-trash-preparation-admission](lessons/735-trash-preparation-admission.md) | Trash admission must reserve its prepared effects | SHARED-BACKEND | SHARED | batch E (2026-12-07): trash admission is the platform's `trash::delete` over the recovery runtime (no longer `Unadmitted`). |
| [L:736-durable-move-retirement](lessons/736-durable-move-retirement.md) | #736: Move retirement owns the inverse and both artifact roots | SHARED-BACKEND | SHARED | batch E (2026-12-07): move retirement is the platform recovery runtime's; the shell calls it (`model/mutations.rs`). |
| [L:737-immutable-listing-revisions](lessons/737-immutable-listing-revisions.md) | #737: Immutable listings should not acquire per-entry reactive signals | N/A-WEBVIEW | - | Svelte reactivity cost |
| [L:739-permanent-delete-identity](lessons/739-permanent-delete-identity.md) | permanent delete removes exactly the selected entry (capture + identity check) and never descends into other filesystems. | RULE | HONOURED-UNTESTED | Fixed (#2022/#2028, 2026-12-06): `delete_permanently` deleted; Shift+Delete calls explorer-platform `files::trash::delete(permanent)` (prepared identity capture, contained removal that never crosses a mount; platform/app tests). tests/ui_trash.rs permanent_delete_skips_the_trash proves the route but cannot stage a mount or swap, so the shell side is untested. |
| [L:740-inverse-trash-admission](lessons/740-inverse-trash-admission.md) | #740: Native history ownership does not exclude filesystem mutations | RULE | HONOURED-UNTESTED | batch E (2026-12-07): Undo/Redo of trash and restore run `trash::delete`/`trash::restore` with the recovery runtime (`model/mutations.rs` `ShellOperations`), never unadmitted. |
| [L:742-cold-recovery-admission](lessons/742-cold-recovery-admission.md) | Cold recovery admission must retry the authority entry before probing emptiness | SHARED-BACKEND | SHARED | batch E (2026-12-07): cold admission is the platform coordinator's. |
| [L:743-dedicated-worker-test-permits](lessons/743-dedicated-worker-test-permits.md) | #743 — dedicated-worker tests stranded a queued future and aborted the suite | N/A-INFRA | - | Tauri batch worker test; not used by GPUI |
| [L:745-native-fixture-lifetime](lessons/745-native-fixture-lifetime.md) | #745: Native fixtures must outlive the application session | N/A-INFRA | - | Native E2E cleanup ordering |
| [L:748-listing-transport](lessons/748-listing-transport.md) | #748 — directory transport can dominate a WebKit frame gap | N/A-WEBVIEW | - | Tauri custom-protocol Response.json cost; GPUI lists in-process without IPC. |
| [L:749-inverse-rename-admission](lessons/749-inverse-rename-admission.md) | inverse ops share admission/claims. | RULE | HONOURED-UNTESTED | batch E (2026-12-07): rename inverses run `entry_execution::execute` with the same runtime as forward renames (`ShellOperations::rename`). |
| [L:754-recent-location-downvote](lessons/754-recent-location-downvote.md) | dismiss keeps history, re-access un-dismisses. | RULE | HONOURED-TESTED | batch F: dismissing a Recent row is the WebView's downvote with dismissal (`Store::dismiss_recent` → `downvote(path, true)`: the newest half of its accesses is forgotten, it stays hidden until used again). `model::store::tests::a_downvote_lowers_the_score_now_and_recovers_with_use`, `recent_excludes_home_bookmarks_and_dismissed`. No Windows key normalisation (Unix-only). |
| [L:756-scaled-marquee-scroll-geometry](lessons/756-scaled-marquee-scroll-geometry.md) | marquee rects follow scroll/zoom. | RULE | HONOURED-TESTED | Hits use the last painted bounds and re-run after every frame of the drag; touching edges and zero-area bands select nothing. tests/ui_marquee.rs scrolling_under_a_still_band_reselects (revert-checked), details_rows_are_selected_by_the_band_and_span_the_list; domain::marquee unit tests. |
| [L:757-linux-trash-directory-terminal-handler](lessons/757-linux-trash-directory-terminal-handler.md) | never open Trash via xdg-open directory MIME (may be a terminal). | RULE | HONOURED-UNTESTED | GPUI never launches an external handler for Trash; it navigates in-app (ui/workspace.rs:566). See L:863 for the in-app view's own problem. |
| [L:758-separate-shortcut-settings](lessons/758-separate-shortcut-settings.md) | separate Settings/Keyboard Shortcuts surfaces, no stacking. | RULE | HONOURED-TESTED | tests/ui_settings.rs:~675 settings_links_to_the_editor_and_editor_rows_align (overlay==keybindings); CommandId::OpenKeybindings. Work in progress. |
| [L:759-custom-chord-recording](lessons/759-custom-chord-recording.md) | chord only after second key; modifier keydowns not steps. | RULE | HONOURED-TESTED | tests/ui_settings.rs:612 a_recorded_chord_runs_after_both_keys; ui/keybindings.rs:152 is_modifier_key skip. Modifier-only path untested. |
| [L:760-durable-move-retirement-followups](lessons/760-durable-move-retirement-followups.md) | admit only what can later be discarded. | SHARED-BACKEND | SHARED | batch E (2026-12-07): admission budgets are the platform runtime's, read through its `Settings` port (`SettingsFile`). |
| [L:761-native-fixture-lifetime](lessons/761-native-fixture-lifetime.md) | 761 — Keep every native fixture until application teardown | N/A-INFRA | - | Tauri-binary WebDriver harness plumbing. |
| [L:772-cross-platform-rust-tests](lessons/772-cross-platform-rust-tests.md) | 772 — The Rust suite had never run on macOS or Windows | N/A-INFRA | - | CI test-environment lessons for Tauri crate; not product behaviour. |
| [L:774-native-recovery-suites](lessons/774-native-recovery-suites.md) | 774 — Gated native recovery suites never ran | N/A-INFRA | - | Test-harness gating for Tauri native e2e. |
| [L:776-copy-session-convergence](lessons/776-copy-session-convergence.md) | 776 — One production copy path | N/A-WEBVIEW | - | IPC command/mock retirement; GPUI has a single in-process copy path model/transfer.rs. |
| [L:779-zsh-shim-race](lessons/779-zsh-shim-race.md) | never delete shared dir others read; atomic rename. | SHARED-BACKEND | SHARED | batch F: the zsh OSC 7 shim is installed by the platform's `terminal_spawn`. |
| [L:781-fresh-window-selection-diagnostics](lessons/781-fresh-window-selection-diagnostics.md) | #781: Sample before native window retirement and fresh selection | N/A-INFRA | - | Native e2e diagnostics harness. |
| [L:782-plugin-failure-isolation](lessons/782-plugin-failure-isolation.md) | one plugin failure/hang must not block others. | RULE | HONOURED-TESTED | 2026-12-07: ui::plugins::run reports `<Plugin>: <message>` and touches no other plugin (ui_plugins::a_failing_plugin_action_is_reported_under_its_name_and_others_still_work, revert-checked); menus/palette order by plugin list position (domain::contributions contributions_list_by_plugin_position_not_by_completion_order). Native built-ins activate synchronously, so no activation can hang another. |
| [L:784-zsh-shim-history-path](lessons/784-zsh-shim-history-path.md) | injected shell shim must keep user HISTFILE. | SHARED-BACKEND | SHARED | batch F: the zsh shim is the platform's. |
| [L:785-theme-contrast-accessibility](lessons/785-theme-contrast-accessibility.md) | theme text >=4.5:1 on all surfaces. | RULE | HONOURED-TESTED | src/domain/theme.rs:267 text_meets_wcag_aa_on_every_surface (LIGHT/DARK, composited). Only two themes, no axe-style render check. |
| [L:788-stale-alias-identity-rejects-artifact-root](lessons/788-stale-alias-identity-rejects-artifact-root.md) | symlink inode identity not durable evidence. | SHARED-BACKEND | SHARED | batch E (2026-12-07): artifact-root identity is the platform coordinator's. |
| [L:791-generated-theme-contrast](lessons/791-generated-theme-contrast.md) | generated text tokens meet AA on composited surfaces. | RULE | HONOURED-TESTED | batch L2: `domain::theme_from_palette` solves text and `-text` tokens in OKLCH lightness against all composited surfaces (`domain::theme_from_palette::tests::generated_themes_meet_wcag_aa_on_all_composited_surfaces`). |
| [L:792-preview-containment](lessons/792-preview-containment.md) | 792 — Preview containment: measure reachability, not clipping | N/A-WEBVIEW | - | DOM getBoundingClientRect/CSS zoom layout spec. |
| [L:793-windows-directory-reopen-fat32](lessons/793-windows-directory-reopen-fat32.md) | Windows dir reopen on FAT. | RULE | FEATURE-NOT-PORTED | Fix in src-tauri native_directory (not shared); GPUI paths are Unix-only. |
| [L:794-stale-alias-claim-identity](lessons/794-stale-alias-claim-identity.md) | alias claims fence paths not inode identity. | SHARED-BACKEND | SHARED | batch E (2026-12-07): claims are the platform coordinator's. |
| [L:795-edited-durable-move-record](lessons/795-edited-durable-move-record.md) | admission checks everything effect will check. | SHARED-BACKEND | SHARED | batch E (2026-12-07): undo admission of durable moves is the platform's `execute_history`, which the shell's history calls (`ShellOperations::replacement`). |
| [L:797-keyboard-traversal](lessons/797-keyboard-traversal.md) | every region keyboard-operable, visible themed focus indicator. | RULE | UNCLEAR | GPUI uses track_focus (pane.rs:1684) but no tab_stop/focus-ring code or Tab-cycle test found. Resolve: audit Tab traversal. |
| [L:798-macos-runner-acceptance](lessons/798-macos-runner-acceptance.md) | 798 — Qualify PTY and case-only operations on the actual volume | N/A-INFRA | - | CI qualification of Tauri crate tests; case-only rename lesson itself covered by other items. |
| [L:799-windows-native-identity](lessons/799-windows-native-identity.md) | one canonical identity per dir for list+watch. | RULE | FEATURE-NOT-PORTED | GPUI paths.rs is Unix-only; no Windows support yet. |
| [L:800-windows-native-spec-parity](lessons/800-windows-native-spec-parity.md) | #800 — Windows native-spec parity audit | N/A-INFRA | - | Native WDIO spec gating. |
| [L:801-windows-window-ownership-acceptance](lessons/801-windows-window-ownership-acceptance.md) | #801 — Windows window-ownership acceptance must execute each outcome | N/A-INFRA | - | Acceptance-evidence process for WebDriver specs. |
| [L:802-session-cancellation-qualification](lessons/802-session-cancellation-qualification.md) | cancel before worker start leaves no effect. | RULE | HONOURED-TESTED | batch E (2026-12-07): copies and moves are the platform's ordered session, cancelled through its `Control`: ui_history::cancelling_at_a_conflict_keeps_the_prefix_undoable, ui_history::cancelling_a_job_stops_the_copy. |
| [L:803-external-jobs-acceptance](lessons/803-external-jobs-acceptance.md) | 803 — Qualify external-job timeout through the real worker and UI | N/A-INFRA | - | Test-qualification ledger for plugin/AI jobs; neither ported. |
| [L:807-macos-search-cache-retention-flake](lessons/807-macos-search-cache-retention-flake.md) | 807 — Isolate exact cache-reuse assertions from older parent events | N/A-INFRA | - | Test isolation for Tauri search cache; GPUI has no search cache. |
| [L:809-windows-bounded-soak](lessons/809-windows-bounded-soak.md) | 809 — Keep bounded Windows soak evidence separate from long retention | N/A-INFRA | - | Native soak CI job plumbing. |
| [L:817-linux-webkit-ipc-retention](lessons/817-linux-webkit-ipc-retention.md) | #817: Linux child-window churn retained WebKit views | N/A-WEBVIEW | - | Wry/WebKitGTK GObject cycle. |
| [L:819-release-lockfile-version-drift](lessons/819-release-lockfile-version-drift.md) | #819 — Release builds must keep the cross-platform Bun lockfile | N/A-INFRA | - | Release pipeline. |
| [L:821-html-web-document-icon](lessons/821-html-web-document-icon.md) | HTML/HTM (any case) share one icon. | RULE | HONOURED-TESTED | `domain::file_icons::file_identity` maps html/htm in any case to the web-document glyph; `ui_file_views::html_aliases_share_the_web_document_icon_in_every_view` fails when `htm` is dropped (batch DV2). |
| [L:822-installed-application-chooser](lessons/822-installed-application-chooser.md) | stale catalogue results must not reopen chooser; no shell concatenation. | RULE | HONOURED-TESTED | batch E (2026-12-07): the chooser's session state dies with its view and a late catalogue never replaces a shown list: domain::open_with::tests::a_late_catalogue_never_replaces_the_shown_list, ui_open_with::a_catalogue_answering_after_cancel_reopens_nothing, a_running_launch_keeps_the_chooser_and_its_input; the desktop ID goes to the platform's `open_file_with_application` as data (no concatenation, by reading). |
| [L:823-video-frame-indicator](lessons/823-video-frame-indicator.md) | video frames visibly distinct from images. | RULE | HONOURED-TESTED | Video tiles carry the play badge over their frame; audio covers and pictures do not (batch PV-b: tests/ui_thumbnails.rs a_video_tile_shows_a_frame_and_the_video_badge). |
| [L:828-config-watch-handover-test-race](lessons/828-config-watch-handover-test-race.md) | #828: Observe the replacement source before judging watcher handover | N/A-INFRA | - | Test-race fix for Tauri config watcher; GPUI has no config symlink watch. |
| [L:835-cross-window-clipboard-order-and-cut-ownership](lessons/835-cross-window-clipboard-order-and-cut-ownership.md) | Cut only moves if our native ownership token still holds. | RULE | HONOURED-TESTED | Copy/Cut publish through explorer-platform `clipboard_publish`; a Cut another program replaced is never moved: tests/ui_clipboard.rs::a_replaced_cut_is_never_moved. |
| [L:836-browser-final-gate-reliability](lessons/836-browser-final-gate-reliability.md) | 836 — Browser qualification must separate refresh completion from fetch feedback | N/A-INFRA | - | Browser e2e test contract fix. |
| [L:846-tauri-dependency-api-compatibility](lessons/846-tauri-dependency-api-compatibility.md) | #846: Coordinate Tauri upgrades across package and native APIs | N/A-INFRA | - | Dependency management for Tauri stack. |
| [L:848-navigation-shortcut-tooltips](lessons/848-navigation-shortcut-tooltips.md) | hints show effective (overridden) binding. | RULE | HONOURED-UNTESTED | src/ui/workspace.rs:1056 tip() via actions::shortcut(cx,id). No test asserts tooltip text; New Tab tooltip hardcodes Ctrl+T (workspace.rs:945). |
| [L:849-report-relay-fail-closed](lessons/849-report-relay-fail-closed.md) | Shared report limits must validate their acknowledgement | N/A-INFRA | - | website/api relay service. |
| [L:851-pending-report-draft-ownership](lessons/851-pending-report-draft-ownership.md) | pending submission survives dialog close; clear only unchanged draft. | RULE | HONOURED-TESTED | batch G: a submission carries the revision it saw; only it settles, and a success clears only an unchanged draft. ui_report::a_pending_report_is_sent_once_and_a_newer_draft_survives_it (revert-checked), model::user_report tests. |
| [L:853-marquee-zoom-layout-readiness](lessons/853-marquee-zoom-layout-readiness.md) | 853 — Measure marquee bounds after zoomed layout fits the viewport | N/A-WEBVIEW | - | Chromium CSS-zoom layout transient in Playwright test. |
| [L:863-in-app-trash](lessons/863-in-app-trash.md) | Trash is a virtual location (trash://) whose rows map payload+.trashinfo and offer restore. | RULE | HONOURED-TESTED | Fixed (#2022/#2028, 2026-12-06): `trash://` pane view (ui/pane/bin.rs) over platform trash_inventory with original location, restore and purge by ID; file commands are intercepted and fs_ops refuses non-absolute destinations. Tests: tests/ui_trash.rs delete_trashes_the_item_and_the_bin_lists_and_restores_it, restore_refuses_an_occupied_destination, deleting_from_the_bin_asks_then_purges_the_payload, file_commands_cannot_write_into_the_bin; fs_ops.rs nothing_is_created_or_pasted_into_a_virtual_location. |
| [L:871-atomic-cross-window-cut-claim](lessons/871-atomic-cross-window-cut-claim.md) | only one paster moves a Cut. | RULE | HONOURED-TESTED | Paste claims the Cut (`clipboard_claim_cut`) before moving and releases or compare-and-clears after: tests/ui_clipboard.rs::a_cut_another_paste_holds_is_not_moved_twice (revert-checked). A claim the worker fails is reported as an error, not as already pasted, and the Cut stays: a_failed_claim_is_reported_and_the_cut_stays. |
| [L:876-clipboard-backend-seam](lessons/876-clipboard-backend-seam.md) | Cut only if write ownership proven. | SHARED-BACKEND | SHARED | The backend seam is explorer-platform's clipboard worker; the shell adds only `model::clipboard::OsClipboard` over it. |
| [L:877-native-cut-ownership](lessons/877-native-cut-ownership.md) | Cut survives only while we own selection. | SHARED-BACKEND | SHARED | Native Cut ownership is the platform worker's (`clipboard_snapshot`/`clipboard_claim_cut`). |
| [L:881-plugin-move-ordered-session](lessons/881-plugin-move-ordered-session.md) | #881: Plugin moves must preserve admission and worker cancellation | RULE | FEATURE-NOT-PORTED | Plugins and admission/undo session stack absent in GPUI. |
| [L:882-terminal-input-queue](lessons/882-terminal-input-queue.md) | #882 — One terminal input queue, ordered by the backend | SHARED-BACKEND | SHARED | batch F: one input stream per terminal from reservation (typeahead held) is the platform's `terminal` registry; the shell reserves the id before spawning and writes only through `terminal_write`. |
| [L:888-linux-volume-dbus-subscription](lessons/888-linux-volume-dbus-subscription.md) | Subscribe to UDisks2 once; do not reconnect per poll (#888) | RULE | FEATURE-NOT-PORTED | Drive/volume listing not in GPUI (no udisks/drives code in src). |
| [L:912-windows-clipboard-powershell-chain](lessons/912-windows-clipboard-powershell-chain.md) | #912 — Keep process starts off the ordered file-clipboard path | SHARED-BACKEND | SHARED | Windows clipboard backends are explorer-platform's. |
| [L:913-config-watch-lock-across-watcher-calls](lessons/913-config-watch-lock-across-watcher-calls.md) | no callback-shared lock across watch/unwatch. | SHARED-BACKEND | SHARED | batch E (2026-12-07): the lock discipline is inside the platform's config watcher, which the shell now uses. |
| [L:927-wayland-cut-per-write-identity](lessons/927-wayland-cut-per-write-identity.md) | #927 — Wayland Cut needs per-write identity, not matching bytes | RULE | HONOURED-UNTESTED | The Wayland owner helper is the platform's; main.rs dispatches `run_owner_mode` first, as the Tauri binary does. No Wayland test in the shell (the platform's data-control test compositor is cfg(test) only). |
| [L:929-pty-resize-readline-race](lessons/929-pty-resize-readline-race.md) | #929 — A PTY resize lost to readline's prompt preparation | RULE | HONOURED-TESTED | batch F: `tests/ui_terminal.rs::the_grid_fits_the_panel_and_the_shell_sees_the_size` reads `stty size` only at the next prompt after the resize, as the lesson's rule asks. |
| [L:931-parked-warm-window-wedge](lessons/931-parked-warm-window-wedge.md) | #931 — Never script a parked warm window; a parked page runs no foreground work | N/A-INFRA | - | WebDriver harness plus warm WebView pool. |
| [L:936-macos-main-webview-startup-stall](lessons/936-macos-main-webview-startup-stall.md) | #936 — A macOS startup timeout hid two different failures | N/A-WEBVIEW | - | WKWebView WebContent crash and CI launch qualifier. |
| [L:938-config-watch-nested-root-retarget](lessons/938-config-watch-nested-root-retarget.md) | Config symlink retargets can remove surviving inotify watches | SHARED-BACKEND | SHARED | batch E (2026-12-07): the shell's config reload is the platform's `config_watch::watch_config_changes` (`model/config_watch.rs`), whose nested-root restoration has its own suite; the retarget outcome is ui_settings::a_symlinked_settings_json_reloads_when_its_target_changes (fails with a plain folder watch). |
| [L:942-macos-renderer-loss-reload](lessons/942-macos-renderer-loss-reload.md) | #942 — A lost macOS renderer stayed dead, and qualification called it a pass | N/A-WEBVIEW | - | WebContent process termination; no WebView in GPUI. |
| [L:949-atomic-update-api](lessons/949-atomic-update-api.md) | Atomic update API compatibility | N/A-INFRA | - | Toolchain lint drift in Tauri crate. |
| [L:965-driver-transcript-drain](lessons/965-driver-transcript-drain.md) | #965: Driver exit precedes transcript completion | N/A-INFRA | - | WDIO runner plumbing. |
| [L:970-bounded-native-video-preview](lessons/970-bounded-native-video-preview.md) | #970 — native video playback without whole-file buffering | RULE | HONOURED-TESTED | ffmpeg streams the file; frames wait in a two-slot channel and sound in a half-second ring, never the whole file (batch PV-b: model::video::ffmpeg the_sound_ring_holds_no_more_than_its_capacity, a_push_larger_than_the_ring_goes_in_as_the_output_plays). |
| [L:972-minimum-video-dock-containment](lessons/972-minimum-video-dock-containment.md) | Minimum video docks must retain reachable controls | RULE | HONOURED-TESTED | Play and Seek stay reachable in every dock down to its minimum at 150%; the player scrolls when narrower than its controls (batch PV-b: tests/ui_video_preview.rs a_video_is_contained_with_reachable_controls_in_every_dock). |
| [L:974-search-cache-fixture-event-order](lessons/974-search-cache-fixture-event-order.md) | 974 — Separate cache contracts from delayed native notifications | N/A-INFRA | - | Test-fixture timing of Tauri search cache; GPUI has no search cache. |
| [L:975-fractional-pane-scrollbars](lessons/975-fractional-pane-scrollbars.md) | #975 — Fractional workspace dimensions caused unnecessary scrollbar gutters | N/A-WEBVIEW | - | CSS clientWidth rounding / ResizeObserver. |
| [L:980-arch-installer-skipped-dependency-preparation](lessons/980-arch-installer-skipped-dependency-preparation.md) | Arch installer skipped dependency preparation | N/A-INFRA | - | Arch packaging script. |
| [L:982-crop-editor-ux](lessons/982-crop-editor-ux.md) | #982: crop editor controls and opening responsiveness | RULE | HONOURED-TESTED | Batch IE: the opening picture shows while the capture is pending and Save waits for it (tests/ui_image_crop.rs a_pending_capture_shows_loading_and_can_be_cancelled, fails with the picture removed); gesture geometry follows scrolling and zoomed views map through the drawn image (scrolling_during_a_held_drag_keeps_image_coordinates, a_zoomed_and_panned_view_maps_pointer_pixels); themed compact controls match the WebView (parity scenes crop-editor, crop-editor-narrow). |
| [L:988-arch-installer-sudo-authentication](lessons/988-arch-installer-sudo-authentication.md) | Arch installer authenticates before building | N/A-INFRA | - | Installer script. |
| [L:989-arch-installer-unnecessary-release-relink](lessons/989-arch-installer-unnecessary-release-relink.md) | Arch installer rebuilt unchanged embedded frontend assets | N/A-INFRA | - | Arch packaging / frontend embed. |
| [L:993-details-column-menu-zoom](lessons/993-details-column-menu-zoom.md) | Details column menu under interface zoom | N/A-WEBVIEW | - | CSS fixed positioning under WebKit zoom. |
| [L:994-details-image-resolution](lessons/994-details-image-resolution.md) | Details image resolution | RULE | HONOURED-TESTED | Values come from a lazy header read (`explorer_platform::files::image_resolution`, `ui::resolutions::resolution`) asked only by drawn rows, never from the listing, preview pixels or thumbnails; the bounded cache keys on (path, mtime, size) so a rewrite reads again: ui_details::resolution_shows_the_image_header_size (mutation-checked: a key without the version fails it), the_scrolled_resolution_column_stays_in_view_through_keyboard_jumps; domain::image_resolution tests (one read per version, bounded eviction) |
| [L:995-details-length-column](lessons/995-details-length-column.md) | #995 — Details Length column | RULE | HONOURED-TESTED | batch E (2026-12-07): durations from the platform's `media_duration`, lazy per row and keyed by content version: ui_details_metadata::videos_show_their_length_and_other_rows_stay_blank, a_rewritten_video_shows_its_new_length (fails without `modified_nanos` in the key). |
| [L:README](lessons/README.md) | Lessons — one file per issue | N/A-INFRA | - | Docs process. |
| [L:TraceExplorer-61-marquee-anchor](lessons/TraceExplorer-61-marquee-anchor.md) | TraceExplorer #61: marquee selection and range anchors | RULE | HONOURED-TESTED | `Selection::apply_band` replaces or adds without moving cursor or anchor; tests/ui_marquee.rs ctrl_adds_to_the_selection_and_keeps_the_cursor_and_anchor, domain::selection a_band_replaces_or_adds_and_keeps_cursor_and_anchor. |
| [L:ai-operation-elapsed-stops](lessons/ai-operation-elapsed-stops.md) | A settled AI job's duration must end at settlement, not at its last update | RULE | HONOURED-TESTED | Job timing ends at settledAtMs (package jobs) or the outcome (built-ins); a settled job without an end shows no figure (domain::native_jobs::a_settled_job_freezes_its_elapsed_time, ui_image_jobs::generate_starts_the_job_with_the_stored_key_and_shows_its_progress). |
| [L:ai-ops-auto-settle-review](lessons/ai-ops-auto-settle-review.md) | Automatic AI settlement must reconcile custody before releasing claims | RULE | FEATURE-NOT-PORTED | No AI in GPUI. |
| [L:ai-ops-bound-spool-sweep](lessons/ai-ops-bound-spool-sweep.md) | Acquisition release cancels a pending bound host spool | RULE | FEATURE-NOT-PORTED | No AI in GPUI. |
| [L:ai-ops-custody-tenth-review](lessons/ai-ops-custody-tenth-review.md) | AI custody must follow OS completion and artifact authority | RULE | FEATURE-NOT-PORTED | No AI in GPUI. |
| [L:ai-ops-durable-completion-ordering](lessons/ai-ops-durable-completion-ordering.md) | AI success commits through the sealed completion sidecar | RULE | FEATURE-NOT-PORTED | No AI in GPUI. |
| [L:ai-ops-legacy-ledger-test-contention](lessons/ai-ops-legacy-ledger-test-contention.md) | Legacy ledger convergence must exclude unrelated test contention | N/A-INFRA | - | Test contention in AI ops; no AI in GPUI. |
| [L:ai-ops-released-preparation-settlement](lessons/ai-ops-released-preparation-settlement.md) | Released preparation custody does not settle presentation | RULE | FEATURE-NOT-PORTED | No AI in GPUI. |
| [L:fullscreen-preview-pane-width](lessons/fullscreen-preview-pane-width.md) | fullscreen keeps pane rects. | RULE | HONOURED-TESTED | ui/workspace.rs render_preview_dock keeps the empty spacer slot: tests/ui_preview.rs::fullscreen_covers_the_window_without_the_pane_chrome asserts the dock slot and pane column keep their bounds in every dock (revert-checked by collapsing the slot). |
| [L:trace-31-cross-pane-selection](lessons/trace-31-cross-pane-selection.md) | additive cross-pane click keeps active-pane focus. | RULE | FEATURE-NOT-PORTED (batch DV: Deferred (with `LB:cross-pane-selection`, batch DD: the rule keeps the active pane through an additive press in another pane so a combined selection can act across panes; the shell has no combined selection yet, and commands act on the active pane's selection only, so keeping the other pane inactive would strand what the press selected)) | GPUI mouse-down always activates its pane (`row_mouse_down` emits `PaneEvent::Activated`); port the focus rule together with the combined selection (batch DD). |
| [L:trace-32-image-estimates](lessons/trace-32-image-estimates.md) | TraceExplorer #32: image timing cohorts | RULE | FEATURE-NOT-PORTED | Plugin job service/estimates absent in GPUI. |
| [L:trace-virtual-viewport](lessons/trace-virtual-viewport.md) | cursor stays revealed when viewport shrinks (e.g. | RULE | HONOURED-TESTED | A keyboard move or type-ahead owns the scroll in its folder (`PaneView::reveal_cursor_by_keyboard`); a viewport resize while it owns it reveals the cursor again, and a wheel, a pointer press, a view change or leaving the folder releases it: `ui_file_views::a_revealed_cursor_stays_in_view_when_the_list_shrinks` (Details, List, Tiles; mutation-checked: no re-reveal, no wheel release, no List-flow wheel release, no press release each fail it). |
| [L:view-eligibility-barrier-lifetimes](lessons/view-eligibility-barrier-lifetimes.md) | File-view eligibility barrier lifetimes | RULE | FEATURE-NOT-PORTED | Plugin file views and eligibility barrier absent in GPUI. |

## Archive (`docs/lessons_learnt.md` sections, numbered in file order)

| Item | Rule / subject | Class | GPUI status | Evidence |
|---|---|---|---|---|
| A:001 | external USB HDDs are removable. | RULE | FEATURE-NOT-PORTED | GPUI drives are Linux-only /run/media,/media scan (ui/sidebar.rs:51); no Windows drive enumeration. |
| A:002 | delegate git on \\wsl.localhost to native git. | RULE | FEATURE-NOT-PORTED | GPUI domain/paths.rs is Unix-only; no WSL/UNC handling. |
| A:003 | 2026-07-18 fix/local-tests-navigator-platform: Node/Bun now ship a real-OS `navigator` global | N/A-INFRA | - | vitest harness only |
| A:004 | penalties skip exact matches. | RULE | HONOURED-UNTESTED | model/quick_open.rs:69 `if deferred && !name.eq_ignore_ascii_case(query)`; no test covers it. |
| A:005 | use wsl.exe --exec for literal argv. | RULE | FEATURE-NOT-PORTED | GPUI Quick Open has no WSL delegation. |
| A:006 | reader/writer of keyed store must rendezvous. | RULE | HONOURED-TESTED | batch SC: the diff belongs to the pane that opened it (`diff_anchor`); its buttons route there and another pane taking focus closes it and clears the first panel's row: ui_scm_actions::the_diff_belongs_to_the_pane_that_opened_it. Same pane: when the panel moves to another folder or repository it drops the diff and the preview closes it, and the panel acts only on the diff it still shows, in that diff's repository (review D1): a_diff_left_behind_never_discards_in_the_next_repository, a_stale_hunk_never_applies_in_a_clone (each fails with either half reverted). |
| A:007 | start op before prerequisite scans. | RULE | HONOURED-UNTESTED | model/transfer.rs plans per turn, runs off UI thread, no size pre-walk. |
| A:008 | 2026-07-13 fix/windows-fullscreen-preview-edges: backdrop-filter creates a fixed-position containing block on Chromium | N/A-WEBVIEW | - | CSS containing-block quirk |
| A:009 | normalise before comparing git vs pane paths. | RULE | FEATURE-NOT-PORTED | GPUI paths are Unix-only (domain/paths.rs); Windows unsupported. |
| A:010 | step along drawn first-parent edges. | RULE | HONOURED-TESTED | tests/ui_git_graph.rs:515 ctrl_up_and_down_follow_the_selected_line; domain/git_graph.rs:1090 stepping_follows_first_parents. |
| A:011 | counted echo tracker. | RULE | HONOURED-TESTED | batch F: `domain::terminal_shell::InjectedCds` is a counted, bounded multiset keyed by `directory_key`; `injected_echoes_are_counted_and_bounded`. |
| A:012 | first-parent edges keep child's colour; tip joining a line gets own colour. | RULE | HONOURED-TESTED | domain/git_graph.rs:930 uncoloured_tip_joining_an_existing_branch_gets_its_own_colour; :844. |
| A:013 | paint history before working-changes scan. | RULE | HONOURED-TESTED | Fixed in `c8d2f9181` (2026-12-06). Guarded by `model::git_graph::tests::history_paints_before_the_working_tree_scan`; each fails with the fix reverted. |
| A:014 | register listeners before emitter starts. | RULE | HONOURED-UNTESTED | batch F: the panel reserves the id and creates its event channel before `terminal_spawn` runs, so no output can precede the listener (`ui::terminal::TerminalPanel::start`). |
| A:015 | 2026-07-05 fix/terminal-smoke-flake: PTY tests need readiness gates, not tighter timeouts | N/A-INFRA | - | test flake gating for terminal smoke |
| A:016 | 2026-07-05 fix/macos-boot-glob: platform-foreign glob patterns crash Tauri at boot | N/A-WEBVIEW | - | Tauri asset-protocol scope config |
| A:017 | toggle commands read current state. | RULE | HONOURED-UNTESTED | domain/commands.rs:345 view.toggleSidebar alt-m b; no activity bar. |
| A:018 | refresh badges after stage/commit; empty Enter must not amend. | RULE | HONOURED-TESTED | ui_git.rs:383 commit_refusals_are_shown_and_nothing_is_committed; ui_git.rs:253 repo-watch refresh. |
| A:019 | folder-level stage via collected paths. | RULE | HONOURED-UNTESTED | Tree folders stage/unstage the paths collected under them (`ui/scm.rs` `render_folder`, `ScmTreeRow::Folder::paths`, whose collection `domain::git::scm_tree_tests::rows_group_by_folder_folders_first_and_collapse` checks); no test clicks a folder's button. |
| A:020 | feat/git-scm-own-panel (#96): SCM as independent panel instead of sidebar tab | N/A-WEBVIEW | - | Svelte sidebar-view registry layout; GPUI panel is per pane |
| A:021 | fix/zoom-drag-drop-marquee-broken (#88): Zoom breaks drag-drop hit detection, column resize, and marquee | N/A-WEBVIEW | - | WebKitGTK CSS zoom coordinate mismatch |
| A:022 | keep old diff until new arrives. | RULE | HONOURED-TESTED | batch G: `model::git::WorkingDiff` keeps the shown diff while re-checking the same target and blanks only for another; model::git::tests::a_reload_in_flight_is_coalesced_and_never_starved. Batch SC keeps it: actions re-check without blanking (ui_scm_actions::one_hunk_stages_and_unstages_alone). |
| A:023 | badges refetch on fs change. | RULE | HONOURED-TESTED | tests/ui_git.rs:253 a_change_anywhere_in_the_repo_refreshes_the_badges; model/watch.rs:168. |
| A:024 | column background is a drop target. | RULE | HONOURED-TESTED | A column's background drops into its folder (ui/pane/miller.rs). tests/ui_miller.rs drops_move_into_entries_and_column_folders (revert-checked). |
| A:025 | cooldown for watcher refresh after local mutation. | RULE | HONOURED-UNTESTED | A refresh keeps (path, mtime, size) keys, so the cached bitmap is redrawn with no reload or flash (ui/thumbnails.rs). |
| A:026 | fix/miller-column-contiguous-title (#89): Miller column header styling | N/A-WEBVIEW | - | CSS styling |
| A:027 | SCM rows scope to browsed folder. | RULE | HONOURED-TESTED | tests/ui_git.rs:435 the_panel_follows_the_pane_into_a_subfolder; domain/git.rs:370. |
| A:028 | fix/git-scm-layout-shift-hover (#94): SCM row hover shift | N/A-WEBVIEW | - | CSS grid display toggle |
| A:029 | Enter/Ctrl+Enter commit, no bubbling to list. | RULE | HONOURED-TESTED | tests/ui_git.rs:350 enter_commits_the_staged_changes_with_the_message; scm.rs keeps input outside FILE_LIST. |
| A:030 | SCM gated by git setting. | RULE | HONOURED-UNTESTED | GPUI opens panel by turning indicators on (ui_git.rs:300 opening_the_panel_turns_the_indicators_on); no SCM-visible-while-off state. |
| A:031 | fix/recent-folders-hover-height (#91): X button overlay on long names | N/A-WEBVIEW | - | CSS positioning |
| A:032 | each toggle setting has a command. | RULE | HONOURED-TESTED | batch ST: `domain::commands::tests::every_settings_switch_has_a_palette_toggle` (every switch row has a palette toggle except the WebView's own exemptions), `ui_settings::palette_toggles_flip_every_generated_setting` |
| A:033 | fix/rename-layout-shift (#86): Inline rename input shifts layout | N/A-WEBVIEW | - | CSS padding/border |
| A:034 | drop non-existent recents after mutations. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::prune_drops_missing_paths_from_both_histories`; each fails with the fix reverted. Pruned off the UI thread on Quick Open, window activation, startup and after delete/move. Review follow-up `634a45828`: one prune in flight; requests meanwhile share one follow-up run (`domain::coalesce`). |
| A:035 | Alt+M B sidebar, Alt+M G SCM distinct. | RULE | HONOURED-UNTESTED | domain/commands.rs:345,396 (toggleSidebar, toggleScmPanel). |
| A:036 | collapse state keyed by full path. | RULE | HONOURED-TESTED | `ScmState::toggle_folder` keys by repo-relative directory, per repository root; `domain::git::scm_tree_tests::rows_group_by_folder_folders_first_and_collapse`, `ui_scm::the_scm_panel_draws_and_groups_like_the_webview`. |
| A:037 | ignore is idempotent, path repo-relative. | RULE | HONOURED-TESTED | batch SC: Add to .gitignore uses the shared idempotent `git_add_to_gitignore` with the repo-relative path; ui_scm_actions::ignore_writes_an_anchored_escaped_entry_once (a second add writes no second line). |
| A:038 | surface affordance near action. | RULE | HONOURED-UNTESTED | ui/scm.rs:54,163 placeholder mentions Ctrl+Enter amend. |
| A:039 | effective amend derived in one place. | RULE | HONOURED-TESTED | domain/git.rs:401 commit_admission_matches_the_store; tests/ui_git.rs:415 amend_rewrites_the_previous_commit. |
| A:040 | fix/scm-file-row-expands-to-two-lines-on-hover: Two grid items in the same column collide | N/A-WEBVIEW | - | CSS grid auto-flow |
| A:041 | untracked discard = disk delete, distinct confirmation. | RULE | HONOURED-TESTED | batch SC: Discard and Remove share `git_discard` but ask in different words ("Discard change?" / "Remove untracked file?" … permanently deleted), Cancel first; the diff view's Discard of an untracked file asks too. ui_scm_actions::discard_asks_first_and_enter_keeps_the_change, remove_deletes_an_untracked_file_after_its_own_warning, an_untracked_file_from_its_diff. |
| A:042 | test/update-scm-commit-button-test-for-amend-no-edit (#83): Update tests when behaviour changes | N/A-INFRA | - | test maintenance note |
| A:043 | chore/improve-preview-pane-and-progress-dialog-screenshots (#82): Mock parity unlocks UI verification | N/A-WEBVIEW | - | mock-invoke.ts parity |
| A:044 | capture inputs before dialog teardown. | RULE | HONOURED-UNTESTED | ui/pane.rs:583-600 request_delete passes entries Vec into delete(); no test. |
| A:045 | dismiss dialog, run async, toast. | RULE | HONOURED-UNTESTED | ui/pane.rs:597 delete spawns background job then toast; no test of non-lingering. |
| A:046 | all tabs refresh on fs change. | RULE | HONOURED-UNTESTED | ui/pane.rs:269 each pane watches its own path whatever tab is active; the Cut dimming reads the app-global clipboard mirror (AppState `clipboard`), so a paste in one tab clears it in every tab. No cross-tab test. |
| A:047 | investigate/preview-renders-faster-than-thumbnails (issue #69): Different pipelines, not a bug | N/A-WEBVIEW | - | investigation of Tauri asset-protocol path |
| A:048 | bust preview on modified/size. | RULE | HONOURED-UNTESTED | model/preview.rs show() compares subject incl. mtime_secs (:24,:184 invalidate); a_stale_load test is ticket-only. |
| A:049 | manual hide parity in all views. | RULE | HONOURED-TESTED | Hide/Unhide and Show Manually Hidden in every view, peeked levels and Miller columns (ui_workspace::hide_and_unhide_follow_the_manual_hidden_file, ui_peek::manually_hidden_entries_stay_out_of_peeked_levels, ui_peek::the_filter_keeps_no_folder_for_a_manually_hidden_match, ui_miller::manually_hidden_folders_leave_their_column). |
| A:050 | repeat sort flips direction. | RULE | HONOURED-TESTED | `ui_sorting::palette_sorts_match_the_headers_and_repeat_flips_the_direction` (Sort by Size twice reverses; the palette commands go through `PaneView::sort_by` → `click_sort`, as the header does). |
| A:051 | sidebar recents must drop missing paths. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::prune_drops_missing_paths_from_both_histories`; each fails with the fix reverted. Pruned off the UI thread on Quick Open, window activation, startup and after delete/move. Review follow-up `634a45828`: one prune in flight; requests meanwhile share one follow-up run (`domain::coalesce`). |
| A:052 | drive list updates on eject/insert. | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): ui/drives.rs keeps `AppState::drives` from `files::drives::list` off the UI thread; on Linux the platform volume monitor wakes it (30 s fallback poll), elsewhere 1.5 s polling as the WebView. Not covered by a shell test. |
| A:053 | emptiness uses same hidden rule as display. | RULE | HONOURED-TESTED | batch F: emptiness is now the platform probe (`files::emptiness::directory_is_empty`, #2059), as in the WebView, cached per hidden setting. Its hidden rule is dot-prefix only, while listings also hide `~$*` and Windows system names (`explorer_core::is_hidden_name`): a folder holding only `Thumbs.db` is not ghosted but lists empty. Same in the WebView; reported as a shared-crate fix. tests/ui_miller.rs hide_empty_leaves_out_empty_folders_but_never_the_path, tests/ui_workspace.rs only_dot_entries_make_a_folder_look_empty. |
| A:054 | fix/rename-input-font-size-larger-than-file-row-font: `font: inherit` does not protect against later overrides | N/A-WEBVIEW | - | CSS font override |
| A:055 | removing UI row != worker cancel. | RULE | HONOURED-TESTED | batch E (2026-12-07): Cancel retires the session's `Control`, not just the row: ui_history::cancelling_a_job_stops_the_copy. |
| A:056 | any view showing a dir must register a watch. | RULE | HONOURED-TESTED | Shown columns register watches, hidden ones drop them (ui/pane/miller.rs `update_miller_watches`). tests/ui_miller.rs a_watched_column_rereads_after_an_outside_change (revert-checked). |
| A:057 | fix/activity-bar-tests-flake-under-all-view-modes-parallelism: Scope role-based queries when multiple widgets share the same ARIA role | N/A-INFRA | - | Playwright locator/test-harness plumbing only. |
| A:058 | marquee rect correct at non-default zoom. | RULE | HONOURED-TESTED | No zoom conversion: band and hit rects are window pixels as painted. tests/ui_marquee.rs acceptance runs at 150% (details_reverse_marquee_at_150_percent, list/tiles at 150%). |
| A:059 | perf/marquee-selection-remaining-lag: Eliminate remaining marquee selection lag sources | N/A-WEBVIEW | - | rAF pipeline, getBoundingClientRect, Svelte reactive Set; marquee also not ported. |
| A:060 | perf/marquee-selection-raf-throttle: Coalesce high-frequency pointer events to display refresh rate | N/A-WEBVIEW | - | DOM rAF/reactive-chain/compositor transform specifics. |
| A:061 | OS file drops handled in-app, not navigating. | RULE | HONOURED-UNTESTED | src/ui/pane.rs:1714 drag_over::<ExternalPaths>, :1717 on_drop. |
| A:062 | hide-address-bar hides whole nav bar. | RULE | HONOURED-UNTESTED | workspace.rs:1393 show_address_bar.then(render_nav_bar); filter-while-hidden not checked. |
| A:063 | design/saturate-app-icon-colours: Bump chroma from the rendered PNG, not the SVG | N/A-INFRA | - | Tauri app icon asset pipeline. |
| A:064 | theme preview not persisted; Escape reverts. | RULE | HONOURED-TESTED | batch F: the theme picker previews without saving and every close re-applies the saved theme; `tests/ui_themes.rs::arrows_preview_live_and_escape_reverts_to_the_saved_theme`, `committing_a_theme_applies_it_on_the_first_attempt_and_saves_it`. |
| A:065 | fix/spurious-text-highlighting: Default `user-select: none` on UI chrome | N/A-WEBVIEW | - | DOM native text selection; GPUI text is not selectable by default. |
| A:066 | setting and palette command both toggle the address bar. | RULE | HONOURED-UNTESTED | domain/settings.rs:83 show_address_bar, ui/workspace.rs:480 toggle; no test asserts the toggle. |
| A:067 | drag folder/recent onto sidebar bookmarks. | RULE | FEATURE-NOT-PORTED | sidebar.rs has no drag/drop handlers (grep empty). |
| A:068 | recent entries removable (dismissed). | RULE | HONOURED-TESTED | sidebar.rs:143 DismissRecent; store.rs:220 recent_excludes_home_bookmarks_and_dismissed. |
| A:069 | tab strip stays mounted while hosting controls. | RULE | HONOURED-TESTED | Show Window Controls setting (2026-12-07); `domain::titlebar::show_tab_strip(count, renameable, row_held_open)`; `tests/ui_chrome.rs` `the_title_row_shows_only_when_the_strip_has_something_to_show`. |
| A:070 | bare drive letter normalizes to root. | RULE | FEATURE-NOT-PORTED | domain/paths.rs is Unix-only; no Windows path handling. |
| A:071 | feat/sidebar-removable-drives: Platform-specific volume enumeration | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): enumeration is explorer-platform `files::drives` (Linux mountinfo, macOS /Volumes, Windows drives; platform-tested). Shell renders removable and cloud groups (ui/sidebar.rs drive_rows_follow_the_platform_list_and_offer_to_mount_unmounted_volumes). |
| A:072 | stationary pointer does not change selection. | RULE | HONOURED-UNTESTED | picker.rs:~310 rows use on_click only, no hover-select, so cannot occur. |
| A:073 | chore/drop-macos-intel-build: Dropped macos-13 Release Matrix Cell | N/A-INFRA | - | GitHub Actions release matrix. |
| A:074 | fix/ci-rollup-optional-deps: CI Rollup Optional Deps Fail on Non-Linux Runners | N/A-INFRA | - | bun/rollup JS CI plumbing. |
| A:075 | fix/test-setup-stub-node25: Node 25 Native localStorage Breaks Test Stub | N/A-INFRA | - | vitest harness. |
| A:076 | no cursor + arrow selects first. | RULE | HONOURED-TESTED | domain/navigation.rs:283 first_key_focuses_the_first_row; yazi Left=Parent without selection mirrors webview ordering. |
| A:077 | new tab renders instantly, no empty flash. | RULE | UNCLEAR | workspace.rs:377 new_tab_at builds fresh state via initial_pane_state (async scan, shows Loading...); would need to check whether it seeds listing. |
| A:078 | toggling hidden updates folder preview. | RULE | HONOURED-TESTED | ui/preview.rs:653 passes settings.show_hidden each render; domain/preview.rs:802 hidden_children_follow_the_setting. |
| A:079 | no click-to-rename. | RULE | HONOURED-UNTESTED | pane.rs begin_rename reachable only from command (pane.rs:398); no timer on click. |
| A:080 | fix/breadcrumb-caret-spacing: Tighter Breadcrumb Carets | N/A-WEBVIEW | - | Pure CSS spacing. |
| A:081 | Page keys move and clamp, Shift extends. | RULE | HONOURED-TESTED | domain/navigation.rs:254 PageDown/PageUp assertions (uses 10 lines not 8; picker.rs uses 8). |
| A:082 | cut preview at 200 lines, cap read. | RULE | HONOURED-TESTED | tests/ui_preview.rs:320 long_code_is_cut_at_200_lines_with_a_note; model/preview.rs:538 over-limit refused. No highlighting to gate. |
| A:083 | fix/folder-preview-hidden: Folder Preview Respects Hidden Files | DUP | - | Same lesson as A:078; domain/preview.rs:427 visible_children. |
| A:084 | fix/arrow-select-first: Arrow Key Selects First Item | DUP | - | Same lesson as A:076; navigation.rs:283 test. |
| A:085 | fix/tab-open-flash: Tab Open Flash and Close Animation | N/A-WEBVIEW | - | CSS keyframe replay/setTimeout close animation. |
| A:086 | Left/Right navigate in Miller. | RULE | HONOURED-UNTESTED | The current WebView has no Miller arrow keys (no keyboard consumer of millerLayers); Left/Right keep their file-list meaning in both shells. |
| A:087 | feat/tab-open-animation: Tab Opening Animation | N/A-WEBVIEW | - | Pure CSS animation. |
| A:088 | create row shows in empty dir. | RULE | HONOURED-UNTESTED | pane.rs:1588 empty state skipped when state.edit is Some; test at ui_workspace.rs:375 uses non-empty fixture. |
| A:089 | fix/tiles-delete-lag: Tiles View Delete Lag and Thumbnail Flicker | N/A-WEBVIEW | - | Svelte progressive-render effect and CSS animation timing. |
| A:090 | dotfiles/scripts preview as text. | RULE | HONOURED-TESTED | domain/file_types.rs:452 text_files_follow_the_webview_rules (.gitignore, Makefile, a.rs). |
| A:091 | chord suffix not treated as type-ahead. | RULE | HONOURED-UNTESTED | GPUI keymap consumes matched multi-key sequences before pane key handler (pane.rs:932 type_ahead); ui_settings.rs:637 chord test does not assert no selection change. |
| A:092 | fix/light-theme-preview: Preview Pane Light Theme Support | N/A-WEBVIEW | - | highlight.js global CSS import; GPUI has no syntax highlighting; text colours from tokens. |
| A:093 | set-as-wallpaper fills monitor. | RULE | FEATURE-NOT-PORTED | No wallpaper action in GPUI. |
| A:094 | drop=move, Ctrl=copy with conflict handling. | RULE | HONOURED-TESTED | Column entries and backgrounds use the shared `drop_into` (move, copy modifier copies, conflict dialog). tests/ui_miller.rs drops_move_into_entries_and_column_folders; the modifier is tested in ui_workspace dragging_onto_a_folder_moves_and_the_copy_modifier_copies. |
| A:095 | fix/scan-metadata-syscalls: Minimize Metadata Syscalls | SHARED-BACKEND | SHARED | explorer-core vfs.rs:604 read_dir + symlink_metadata; GPUI lists via PaneModel/OsVfs (pane.rs:234). |
| A:096 | fix/miller-double-filter: Don't Filter at Cache Level | N/A-WEBVIEW | - | Svelte cache/derived layering in MillerColumns; feature not ported. |
| A:097 | ancestor column refresh on fs change. | RULE | HONOURED-TESTED | A watcher event re-reads the column after 150 ms. tests/ui_miller.rs a_watched_column_rereads_after_an_outside_change (revert-checked). |
| A:098 | fix/remaining-sync-commands: Audit All Commands After Async Conversion | RULE | HONOURED-TESTED | Fixed in `9a87a7155` (2026-12-06). Guarded by `tests/ui_workspace.rs::rename_and_create_run_off_the_ui_thread`, `tests/ui_git_graph.rs::showing_the_graph_finds_its_repository_off_the_ui_thread`, `tests/ui_workspace.rs::a_path_typed_into_quick_open_is_checked_off_the_ui_thread`; each fails with the fix reverted. Also `377cc7430` (graph, fetch and Quick Open path lookups). The sidebar still stats the trash folder and reads the drive roots per render (A:052, deferred). Review follow-up `9f83913fa`: a result applies only to the editor that started it (`tests/ui_workspace.rs::a_late_create_result_leaves_the_next_editor_alone`); `5f2c22d34`: a second graph toggle cancels a pending lookup (`tests/ui_git_graph.rs::toggling_twice_while_the_repository_lookup_runs_leaves_the_list`). Blocking probes still share GPUI's fixed background pool (see the 2026-12-06 review note in the lesson). |
| A:099 | fix/streaming-dir-listing: Parallel Directory Scanning with jwalk | SHARED-BACKEND | SHARED | explorer-core vfs.rs parallel scan (module doc line 5); GPUI scans on background_executor via PaneModel (pane.rs:234). |
| A:100 | fix/explorer-facade-god-object: Explorer Facade Cleanup | N/A-INFRA | - | Frontend refactor hygiene only. |
| A:101 | fix/view-component-duplication: View Interaction Composable | N/A-WEBVIEW | - | Svelte composable extraction; no native contract. |
| A:102 | fix/blocking-rust-commands: Async Tauri Commands | DUP | - | Same lesson as A:098 (UI thread must not do fs I/O); see that row for GPUI rename/create violation. |
| A:103 | fix/extract-error-recursion: extractError Infinite Recursion | N/A-WEBVIEW | - | TypeScript IPC error extraction helper. |
| A:104 | system folders can be hidden from the sidebar, and that persists. | RULE | HONOURED-TESTED | Fixed in `6d5c07617` (2026-12-06). Guarded by `tests/ui_workspace.rs::system_folders_can_be_removed_from_bookmarks_and_restored`; each fails with the fix reverted. |
| A:105 | recents exclude root/home. | RULE | HONOURED-TESTED | store.rs:189 parent().is_some() and path != home; store.rs:220 recent_excludes_home_bookmarks_and_dismissed (includes "/"). |
| A:106 | fix/miller-spacing: Miller Column Spacing | N/A-WEBVIEW | - | Pure CSS spacing. |
| A:107 | Ctrl+F focuses settings filter. | RULE | HONOURED-TESTED | Resolved 2026-12-06 with `1e4fe6791`: fixed in `25b49008c`, guarded by `tests/ui_settings.rs::ctrl_f_in_settings_focuses_its_search`, which fails with the fix reverted. |
| A:108 | recents sorted by score, exclude bookmarks/system. | RULE | HONOURED-TESTED | store.rs:185-199; store.rs:220 test asserts ordering and exclusion. |
| A:109 | fix/drag-to-bookmarks: Drag to Bookmarks Race Condition | N/A-WEBVIEW | - | HTML5 dragend event ordering; GPUI drag uses typed payloads (and no sidebar drop yet, see A:067). |
| A:110 | frecency results ranked via same fuzzy scorer. | RULE | HONOURED-TESTED | model/quick_open.rs:58 fuzzy_score; :274 exact_names_and_frecency_rank_first. |
| A:111 | fix/quickopen-debug-settings: QuickOpen Score Breakdown | RULE | HONOURED-TESTED | batch F: Quick Open's Alt+D breakdown (`domain::quick_open::debug_lines` over each hit's `ScoreParts`); `tests/ui_workspace.rs::quick_open_alt_d_shows_the_score_breakdown`, `debug_lines_break_the_score_down`. |
| A:112 | Miller is a panel showing directories only. | RULE | HONOURED-TESTED | A panel left of the list in every view, folders only. tests/ui_miller.rs toggling_shows_the_ancestor_columns_left_of_the_list. |
| A:113 | paste and multi-item ops undo as one step. | RULE | HONOURED-TESTED | batch E (2026-12-07): one history entry per paste or drop (platform `Batch`): ui_history::one_undo_reverts_a_multi_item_drop, ui_history::undo_removes_what_a_paste_created. |
| A:114 | feat/git-indicator-polish: Polished Git Indicators | N/A-WEBVIEW | - | Pure visual styling of badge component. |
| A:115 | breadcrumb drops always move. | RULE | FEATURE-NOT-PORTED | GPUI has no breadcrumb drop targets (ledger breadcrumb-drop.spec Gap). |
| A:116 | fix/remove-sidebar-buttons: Sidebar Cleanup | N/A-WEBVIEW | - | Svelte dead-state cleanup and labels. |
| A:117 | fix/mock-paste-ops: Mock Paste Operations | N/A-WEBVIEW | - | mock-invoke and agent-browser harness issue. |
| A:118 | conflict prompt shows source/target size and date. | RULE | HONOURED-TESTED | Fixed (#2022, 2026-12-06): the conflict prompt shows Source/Existing size (files with content) and age, read off the UI thread. Tests: ui/dialogs.rs conflict_details_compare_size_and_age_of_both_sides; tests/ui_workspace.rs cut_paste_moves_and_conflicts_prompt. |
| A:119 | git badges render in every view. | RULE | HONOURED-TESTED | tests/ui_git.rs:191 badges_show_status_letters_and_folder_rollup_in_every_view. |
| A:120 | chore/pin-dolt-port: Dolt Port Race Condition | N/A-INFRA | - | Agent tooling. |
| A:121 | chore/add-unit-test-hook: Pre-Commit Unit Tests | N/A-INFRA | - | Dev workflow hook. |
| A:122 | restore-closed-tab must see other windows' closes. | RULE | HONOURED-TESTED | batch W: app-wide `AppState::closed_tabs` (`domain::window_session::ClosedTabStack`), shared across all windows and persisted in `Store.closed_tabs`; `ui_windows::closing_a_tab_in_one_window_is_restorable_in_another`, mutation-checked 2026-12-09 (restoring from a per-window copy of the stack taken when the window opened, the WebView's stale-storage failure, makes it fail). |
| A:123 | dragging a selected row drags the whole selection. | RULE | HONOURED-UNTESTED | ui/pane.rs:1159 `drag_paths = if selected { self.selected_paths() }`; drop iterates all. No test. |
| A:124 | fix/addressbar-responsive-icons: Responsive Nav Icons | RULE | HONOURED-TESTED | Ported 2026-12-07: `paths::nav_controls_fit` (the 400px container query on the measured bar); `tests/ui_chrome.rs` `a_narrow_navigation_bar_drops_its_buttons`. |
| A:125 | fix/terminal-shortcut-garbage + fix/revert-chord-prefix: Alt Chord Shortcuts | N/A-WEBVIEW | - | WebKitGTK compose-character quirk; GPUI has own key handling (Alt+M G chord exists). |
| A:126 | name matches outrank path-only matches. | RULE | HONOURED-TESTED | domain/fuzzy.rs:159 filename_matches_outrank_directory_matches; quick_open.rs:68 name/dir bonus. |
| A:127 | suggestions are directories only. | RULE | HONOURED-TESTED | Fixed in `27010520c` (2026-12-06). Guarded by `tests/ui_workspace.rs::address_suggestions_are_debounced_and_include_symlinked_folders`; each fails with the fix reverted. Review follow-up `05da0c8fa`: typing clears the highlighted pick and Escape drops a pending listing (`tests/ui_workspace.rs::address_enter_opens_what_was_typed_and_escape_keeps_suggestions_closed`); `634a45828`: one listing in flight. |
| A:128 | fix/new-folder-tile-size: New Folder Sizing in Tiles | N/A-WEBVIEW | - | CSS variable inheritance. |
| A:129 | fix/titlebar-disabled-margin: Top Margin When Title Bar Disabled | N/A-WEBVIEW | - | DOM spacer div. |
| A:130 | fix/small-tiles-spacing: Reduce Spacing in Small Tiles Mode | N/A-WEBVIEW | - | CSS custom properties styling. |
| A:131 | tauri-explorer-gmpb: Material Design File Icons | N/A-WEBVIEW | - | Icon font and Playwright locator details. |
| A:132 | paste enabled when either clipboard has files. | RULE | HONOURED-TESTED | Copy publishes file URIs other programs paste: tests/ui_clipboard.rs::copy_publishes_the_files_to_the_system_clipboard; tests/clipboard_interop.rs (real X11 clipboard under a private Xvfb, ignored by default). |
| A:133 | content search reuses searcher and skips binaries. | SHARED-BACKEND | SHARED | Search in Files runs explorer-platform `content_search` (the WebView's backend: reused searcher, binary skip); model/content_search.rs. |
| A:134 | transparent images must thumbnail correctly. | SHARED-BACKEND | SHARED | Encoding is explorer-platform `thumbnails::get_thumbnail_data`. |
| A:135 | only load thumbnails near viewport. | RULE | HONOURED-UNTESTED | Only drawn tiles request a thumbnail (ui/pane/tiles.rs `tile_thumbnail` runs in the virtual list's render). |
| A:136 | same-dir folder copy to 'name - Copy' works. | RULE | HONOURED-UNTESTED | GPUI uses own model/fs_ops.rs:472 copy_tree to the explicit target (no fs_extra); same-dir folder copy not tested end to end. |
| A:137 | one keystroke runs paste once. | RULE | HONOURED-UNTESTED | GPUI dispatches via keymap actions, one handler (ui/pane.rs:1708). tests/ui_workspace.rs:412 copy_paste... does not assert no extra copy. |
| A:138 | marquee must hit-test real grid geometry. | RULE | HONOURED-TESTED | Hit tests the painted entry bounds clipped to their scrollers (no row math). tests/ui_marquee.rs tiles_*_marquee, list_band_skips_card_rows_scrolled_out_of_their_card (revert-checked). |
| A:139 | batch delete, selection drops deleted paths. | RULE | HONOURED-TESTED | domain/selection.rs:290 selection_survives_reorder_and_drops_vanished_rows; pane.rs:597 delete(entries). |
| A:140 | same key may bind differently per context. | RULE | HONOURED-TESTED | domain/keybindings.rs:465 conflicts_cover_duplicates_prefixes_and_respect_scopes; commands.rs:982 same chord allowed across key scopes. |
| A:141 | tauri-pghn / tauri-enf4: Themed Icons via CSS Variables | N/A-WEBVIEW | - | CSS cascade. |
| A:142 | detect symlinks without following. | RULE | HONOURED-TESTED | model/fs_ops.rs:908 copy_tree_recreates_symlinks; fs_ops.rs:29,227 symlink_metadata; listing flag from explorer-core vfs.rs:385. |
| A:143 | drop default move, Ctrl copy. | RULE | HONOURED-TESTED | Fixed in `fc2ed1d34` (2026-12-06). Guarded by `tests/ui_workspace.rs::dragging_onto_a_folder_moves_and_the_copy_modifier_copies`; each fails with the fix reverted. Drops from other applications always copy (`634a45828`): GPUI exposes no drop action or keyboard state for them, see `lessons/2022-gpui-external-drop-intent.md`; guarded by `tests/ui_workspace.rs::a_drop_from_another_application_copies`. |
| A:144 | persist to platform config file, migrate legacy. | RULE | HONOURED-TESTED | model/settings_file.rs:321 a_missing_file_is_seeded_from_legacy_state_and_created_on_save; :231 unknown keys survive. |
| A:145 | tauri-5hlj / tauri-ksp2: Address Bar "/ >" Prefix and Triangles | N/A-WEBVIEW | - | Svelte SVG and CSS currentColor. |
| A:146 | context menu works in all three views. | RULE | HONOURED-UNTESTED | All views build rows via shared ui/pane.rs:1151 row_shell (right-click handler); tests only exercise one view (ui_workspace.rs:565). |
| A:147 | tauri-jmcg: Symlink Double-Click Opens Terminal Instead of Navigating | SHARED-BACKEND | SHARED | explorer-core vfs.rs:385-393 follows symlink target for is_dir; GPUI opens via row.is_dir() (ui/pane.rs:333). Address-bar suggestions still miss symlinked dirs (see A:127). |
| A:148 | drag/drop works in every view with per-row highlight. | RULE | HONOURED-UNTESTED | Shared row_shell ui/pane.rs:1186-1206 with drag_over per row; no per-view test. |
| A:149 | source pane refreshes after drag moves items away. | RULE | HONOURED-UNTESTED | GPUI pane watches its folder (ui/pane.rs:52 WATCH_DEBOUNCE) and refreshes after transfers; no drag-out test. |
| A:150 | tauri-vmpc: Copy/Cut Freezes Window ($effect Infinite Loop) | N/A-WEBVIEW | - | Svelte 5 reactivity trap. |
| A:151 | Enter then blur must commit inline edit once. | RULE | HONOURED-UNTESTED | ui/pane.rs:810 commit_edit clears edit before refocus; commit_edit_on_blur (759) returns when edit is None. No test. |
| A:152 | keys in a modal never reach file commands. | RULE | HONOURED-UNTESTED | GPUI dialogs (ui/dialogs.rs, window.open_dialog) own focus; tests/ui_workspace.rs:395 confirms with Enter but selects a file, not the folder case. |
| A:153 | if current dir vanishes, fall back to nearest existing parent. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_deleted_open_folder_falls_back_to_its_nearest_existing_ancestor`, `tests/ui_workspace.rs::history_to_a_deleted_folder_lands_on_its_nearest_ancestor`; each fails with the fix reverted. Review follow-up `9f83913fa`: a fallback during an inline edit returns the keyboard to the list and a failed in-flight rename still reports (`tests/ui_workspace.rs::a_folder_vanishing_under_an_inline_edit_keeps_the_keyboard`). |
| A:154 | tauri-usui: Theme Selector Dropdown Uses Browser-Default Colors | N/A-WEBVIEW | - | Native select styling. |
| A:155 | WebKitGTK Native Form Controls Ignore CSS Backgrounds on Dark Themes | N/A-WEBVIEW | - | WebKitGTK form control rendering. |
| A:156 | backdrop-filter Creates Visible Color Seams on Padding Areas | N/A-WEBVIEW | - | CSS compositing behaviour. |
| A:157 | tauri-mfjv / tauri-zf0z / tauri-zmjd / tauri-sa5i: List/Tiles View CSS Bugs | N/A-WEBVIEW | - | CSS border-width shift. GPUI keeps constant 3px transparent left border (ui/pane.rs:1217); marquee covered by A:138. |
| A:158 | tauri-31co: Transparent Column Headers | N/A-WEBVIEW | - | CSS theme token choice. |
| A:159 | apply-to-all answers stick, each conflict asked once. | RULE | HONOURED-TESTED | model/transfer.rs:178 each_conflict_is_asked_once_and_all_answers_stick; :214 cancel_stops_before_the_remaining_items. |
| A:160 | long transfers show progress. | RULE | HONOURED-TESTED | batch E (2026-12-07): the jobs panel shows running copies past the 1.5 s gate: ui_history::a_long_copy_shows_in_the_jobs_panel_and_completes. |
| A:161 | don't list a directory on every keystroke; drop stale results. | RULE | HONOURED-TESTED | Fixed in `27010520c` (2026-12-06). Guarded by `tests/ui_workspace.rs::address_suggestions_are_debounced_and_include_symlinked_folders`; each fails with the fix reverted. Review follow-up `05da0c8fa`: typing clears the highlighted pick and Escape drops a pending listing (`tests/ui_workspace.rs::address_enter_opens_what_was_typed_and_escape_keeps_suggestions_closed`); `634a45828`: one listing in flight. |
| A:162 | Quick Open also surfaces recent/frecency paths outside the walk root. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::quick_open_matches_history_now_and_walks_after_the_debounce`, `model::quick_open::tests::history_matches_reach_outside_the_walked_folder`; each fails with the fix reverted. Review follow-up `634a45828`: the walk landing and the prune on open keep the highlight on its path (`tests/ui_workspace.rs::quick_open_keeps_the_highlight_when_results_land`). |
| A:163 | tauri-jsn1.8: True window transparency on Linux (WebKitGTK) — BLOCKED | N/A-WEBVIEW | - | WebKitGTK compositing bugs. |
| A:164 | new window opens at the given path, not restored state. | RULE | HONOURED-TESTED | batch G (2026-12-07): New Window opens the active pane's folder, never restored state. tests/ui_windows.rs ctrl_n_opens_this_folder_and_view_with_the_path_selected. |
| A:165 | tauri-vup6: UI Facelift - Premium Polish | N/A-WEBVIEW | - | Visual CSS styling. |
| A:166 | tauri-jsn1 (EPIC): Advanced Theme Engine | N/A-WEBVIEW | - | CSS/canvas/Tauri asset protocol; themes beyond light/dark not ported. |
| A:167 | tauri-explorer-9djf: Architecture Improvements (Tech Debt) | N/A-WEBVIEW | - | Tauri macro and Svelte scoping. |
| A:168 | prune non-existent paths from recents/frecency. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::prune_drops_missing_paths_from_both_histories`; each fails with the fix reverted. Pruned off the UI thread on Quick Open, window activation, startup and after delete/move. Review follow-up `634a45828`: one prune in flight; requests meanwhile share one follow-up run (`domain::coalesce`). |
| A:169 | tauri-explorer-ggbb: Ctrl+P Quick Open typing broken | N/A-WEBVIEW | - | Svelte 5 effect dependency tracking; no native analogue. |
| A:170 | tauri-explorer-zden: Resizable preview pane | N/A-WEBVIEW | - | Playwright locator scoping and CSS user-select; GPUI resize is tested separately (ui_preview.rs:573). |
| A:171 | feat/preview-pane-polish: Preview Pane Visual Polish | N/A-WEBVIEW | - | CSS variable/colour-mix styling. |
| A:172 | User Theme `--font-family` Can Break Input Rendering in WebKitGTK | N/A-WEBVIEW | - | WebKitGTK rendering bug with generic monospace fallback. |
| A:173 | Quick Open query starting / or ~ navigates directly. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:809 quick_open_path_queries_navigate_directly; picker.rs:270. |
| A:174 | tauri-plugin-log `.target()` vs `.targets()` — Stdout Leaks in Release Builds | N/A-WEBVIEW | - | tauri-plugin-log builder semantics. |
| A:175 | menu closes after any action. | RULE | HONOURED-UNTESTED | GPUI PopupMenu items (ui/menus.rs:99-119) dismiss on activation; test menus.rs only checks clipboard (ui_workspace.rs:565). |
| A:176 | Replace stages then swaps; source==target refused. | RULE | HONOURED-TESTED | fs_ops.rs:653 replace_refuses_an_item_whose_target_is_its_source, :772 replacing_a_folder_swaps_in_the_new_contents. Emit-before-listen is IPC-only. |
| A:177 | 2026-06-12 structural refactors (Modal primitive, store decomposition, search perf) | N/A-INFRA | - | Cargo dev-profile opt-level and Svelte component refactoring; build tooling lesson. |
| A:178 | 2026-06-14 Windows compatibility pass (deferred issues + marquee zoom) | N/A-WEBVIEW | - | CSS zoom coordinate semantics by engine. |
| A:179 | 2026-06-15 Windows feature batch (filter, preview, drives, paste, thumbnails) | N/A-WEBVIEW | - | CSS specificity and Svelte batching. |
| A:180 | 2026-06-16 Windows fixes batch (context menu, history, drives, preview, sort) | N/A-WEBVIEW | - | CSS zoom coordinate maths. |
| A:181 | inline rename box fits long names in every view. | RULE | HONOURED-TESTED (batch PV-a2: the rename floats as the WebView's does, `ui/pane.rs` `PaneView::editor` with `EditPlacement::{Row, Tile}` drawn `deferred` over the row and clipped to the list as the WebView's scroller clips it (`edit_field::Clipped`, review round 1), `ui/pane/edit_field.rs` (one line in Details/List, a wrapping `TextareaState` with `auto_grow` in Tiles, swapped with draft, selection and focus on a view switch), `domain::naming::{rename_box_width, tile_rename_left}`: Details/List an opaque box one 21.75px line tall hugging the measured draft, 32-340px, its text where the name's was (7px lead), centred on the row, growing over the next columns; Tiles a box centred 2px above the kept name block, 64-200px, wrapping and growing in height, kept 8px inside the pane; Enter (any modifier) commits; a pasted break joins the name. Tests: `tests/ui_file_views.rs::{a_rename_box_hugs_the_name_and_grows_over_the_next_columns, a_tiles_rename_box_is_centred_and_wraps_past_200px, a_tall_tiles_rename_box_is_scrolled_into_view (review round 3: a box growing past the list's bottom edge scrolls the list, `TileReveal`), a_rename_switching_into_tiles_keeps_its_draft, a_rename_box_is_one_line_tall_inside_its_row, a_rename_box_is_clipped_to_the_list}` (with layout invariants while renaming), `a_tiles_rename_moves_no_tile_and_stays_inside_the_pane`; `domain::naming::tests::{the_rename_box_hugs_the_name_within_its_bounds, a_tiles_rename_box_is_centred_then_kept_inside_the_pane}`; pixel check pending: coordinator, scenes rename-{details,list,tiles}, rename-long-{details,list,tiles}) | Batch PV-a2: the box floats and sizes to the draft in every view. |
| A:182 | window lifecycle decisions use registry state not label. | RULE | HONOURED-TESTED | batch G/W: windows are keyed by GPUI window id in `AppState::windows`/`workspaces`/`sessions`, never by a label; closing the original window leaves child windows alive, watched, navigable, and able to spawn children (`ui_windows::closing_the_original_window_keeps_the_child_window_alive_and_functional`). |
| A:183 | 2026-07-04 feat/plugin-api-foundation: plugin system (#142) | N/A-WEBVIEW | - | Svelte 5 deep-proxy identity semantics. |
| A:184 | diff view keeps Stage/Unstage actions. | RULE | HONOURED-TESTED | batch SC: the preview's diff carries Stage / Unstage / Discard and hunk actions and follows the file; ui_scm_actions::the_diff_follows_its_file_through_stage_unstage_and_discard, one_hunk_stages_and_unstages_alone. |
| A:185 | bound image decode dims/alloc and file size. | RULE | HONOURED-TESTED | PR1 (review and recheck fixes, rounds 1–7): every preview picture is decoded by the shell's own loaders (`ui::preview::picture::PreviewPicture`, and `DocumentPicture` for an HTML preview's `data:` images), never GPUI's. Guards never trust an estimate: the load reads a bounded header only (`model::picture::probe_file`) for the Pixels row and refuses a header no decode could draw; the SVG root scan (`domain::image_budget::svg_root`, tokenised as XML attributes; a size behind an entity is unknown) only fills that row. The decode does its own single read and is the guard (`load_file`): the format is sniffed from the content (never the name); its plan counts what the decoder holds (`plan_still`: a JPEG decoder's copy of the file and a progressive one's coefficients; `plan_animation`: an animation decoder's canvases, so the plan matches the decoder's own limit and a GIF the probe passes decodes); a still streams from the file into one buffer converted and oriented in place; an animation's canvas comes from its decoder (a WebP naming two `VP8X` canvases is refused) and a running `FrameBudget` counts the file, the decoder's canvases and each frame as it arrives, falling back to the first frame past 256 MB. What a decode keeps is counted from its result: the revisit cache counts each picture as the pixels its decode produced (`DecodedSizes`, `PreviewImageCache::measure`), and an HTML document reserves each `data:` image's produced bytes from its 256 MB budget once decoded (one decode at a time; past the budget that image is dropped, the earlier stay); a document's keys are recorded as their loads start and an evicted document draws nothing more. SVG source is capped at 16 MiB after inflating (SVGZ too) and drawn out of process, since no in-process bound on resvg's work is complete and a failed allocation inside it aborts the process: this binary started in its helper mode (`model::svg_raster`, `--te-svg-raster-v2`, handled in `main` before any UI; any other `--te-svg-raster*` marker exits 64, so a mismatched shell never starts the GUI from a preview) reads the side to draw at and the source on stdin and writes a BGRA frame or a refusal on stdout, which the parent checks against that side and the decode budget; it runs under hard limits, each lowered from what it inherited and never raised (Linux `RLIMIT_DATA` 1 GiB, `RLIMIT_CPU` 20 s, no core dump, not dumpable, killed with its parent, and it exits if its parent, named in its environment, is already gone once that is armed; Windows started suspended and resumed only once in a Job object the parent holds, with a process memory and CPU-time limit, die-on-unhandled-exception and kill-on-close; macOS enforces no memory rlimit, so there the deadline bounds it), with its environment cleared but for its loader's and fonts' variables (`USERPROFILE` on Windows), no network code and no file read beside the SVG. A child that dies at a resource limit (an abort on a failed allocation, `SIGXCPU`/`SIGKILL` from the CPU limit, the Windows fail-fast, no-memory and quota codes) is tried once more at 4096, 2048, then 1024 a side, since a large canvas's layers (nested opacity groups, a mask over opacity) outgrow 1 GiB at 8192; a panic, a refusal, a deadline kill or garbage is not retried. Measured (2026-12-10, debug build): 13–17 ms per SVG for the process (median 14 ms, about 1 ms more with text); inline `data:` icons are drawn one after another. The queue (`model::svg_worker`) runs one child at a time, newest first, drops jobs for pictures no preview shows, kills a running child once no preview shows its picture or at 10 s, and remembers neither as a failure: the next preview to show that picture draws it again. A refusal, a panic, an abort, running out of memory, or a garbage or short answer fails that picture alone ("Cannot preview image") and writes no crash report. Filter work (morphology radius × region, convolution, turbulence) still bounds the raster to 2048, 1024 or 512 a side, else the SVG is refused, as the child's first guess. A JPEG's probe seeks over its metadata segments to its frame header (past stray, fill and stuffed bytes between segments, as zune-jpeg resynchronises) and takes its size from there (camera and editor metadata can push it past the first MiB), refusing exactly the frames the decoder refuses (lossless, differential and arithmetic-coded frames, 12-bit, a height left to `DNL`, a horizontal sampling factor not 1, 2 or 4, a vertical one not 1–4, bad tables), so the Pixels row never promises a picture the decode cannot draw. An in-process codec panic fails its picture without a crash report (`model::crash::contained`: a thread-local scope the panic hook honours). Evictions look pictures up in what the shell recorded (`DecodedSizes` keeps a weak handle to each drawn image; a document keeps its own), never in GPUI's cache, whose lookup starts a load; a retired document starts no load. Markdown draws no images (as the WebView); embedded SVG pictures are budgeted and files beside an SVG are never read; content no decoder reads, and a decode that fails after its header passed, show "Cannot preview image". The crop editor's provisional picture uses the same loader. Tests fail with each check removed: `model::picture::tests`, `domain::image_budget::tests`, `domain::preview_image_cache::tests`, `model::svg_raster::tests` (the protocol refuses short, long, garbage and past-budget answers), `model::svg_worker::tests`, `tests/svg_raster.rs` (the real helper: a real resvg draw, an inherited-environment check, a hung child killed at its deadline and retried when shown again, a child nobody wants killed with the newest job next, a panic with no crash report, out of memory, garbage, short answers and refusals failed with one child, a 4096 canvas past the memory limit drawn at 4096, lower inherited hard limits, a parent already gone, unknown markers exiting 64), `tests/crash_scope.rs` (a contained panic writes no report, any other does), `tests/picture_peak.rs` (counting allocator: a turned JPEG, a 16-bit PNG and a progressive JPEG peak within what their plan counts; a progressive header past the budget is refused before it allocates), `model::picture::tests::a_jpeg_whose_metadata_passes_the_head_still_probes_and_decodes` (17×64 KB APP1, 60× extended XMP, 20× ICC, 18× APP13), `model::picture::tests::the_jpeg_probe_refuses_what_its_decoder_refuses`, `domain::image_budget::tests::a_frame_header_its_decoder_refuses_parses_to_nothing`, `ui_preview::{pictures_are_decoded_within_the_budget, a_hung_svg_never_holds_up_the_next_picture, an_svg_render_past_its_deadline_is_killed_and_retried_on_return, a_panicking_svg_render_fails_only_its_own_picture, a_retired_document_starts_no_picture_load, evicting_a_picture_never_loaded_starts_no_load, html_pictures_are_data_urls_decoded_within_one_document_budget, html_pictures_are_counted_as_drawn_not_as_their_roots_claim, the_revisit_cache_counts_pictures_as_drawn_not_as_their_roots_claim, a_document_evicted_before_its_pictures_load_leaves_none_behind, a_closed_preview_is_forgotten_by_the_svg_worker, a_gif_the_decoder_cannot_draw_says_so, a_picture_whose_decode_fails_says_so}`. Selection-contract part is Svelte-only. |
| A:186 | 2026-07-05 fix/git-graph-polish (#221): zoom clamps and inline graph details | N/A-WEBVIEW | - | Root CSS zoom coordinate spaces. |
| A:187 | long edge keeps its lane, crosses only at destination. | RULE | HONOURED-TESTED | domain/git_graph.rs:993 a_long_edge_keeps_its_lane_and_crosses_only_at_its_destination, :1067 row_geometry_splits_a_lane_change_across_both_rows. |
| A:188 | 2026-07-10 fix/website-downloads-preview-tour (#230): dead download links | N/A-INFRA | - | Website release links. |
| A:189 | 2026-07-10 fix/shortcut-menu-badges (#240): white kbd badges on dark themes | N/A-WEBVIEW | - | CSS var fallback. |
| A:190 | 2026-07-10 fix/address-bar-flash (#233): raw path flashes before the home icon | N/A-WEBVIEW | - | Async IPC fetch per component; GPUI reads home synchronously (app_state.rs:75). |
| A:191 | key-summoned palettes paint opaque on first frame, no entrance animation. | RULE | HONOURED-UNTESTED | picker.rs has no animation/with_animation use. |
| A:192 | an inactive tab's hover pill must not fight the active tab's fillet. | RULE | HONOURED-TESTED | Reclassified 2026-12-07: the GPUI feet painted their circle in the strip's shade, a dark square over the neighbour's pill. Transparent hole and the 10px pill inset (tabs.rs); tests/ui_tabs.rs hovering_an_inactive_tab_shows_only_its_pill (revert-checked). |
| A:193 | 2026-07-10 fix/tab-strip-blend (#238): tab strip shade differed from the tabless bar | N/A-WEBVIEW | - | CSS layering and token fallback. |
| A:194 | 2026-07-10 fix/fullscreen-preview-pan-zoom-center (#236): fullscreen image off-center; no pan/zoom | N/A-WEBVIEW | - | CSS viewport units and zoom. |
| A:195 | 2026-07-10 fix/marquee-zoom-offset (#241): marquee drifted at zoom AGAIN | N/A-WEBVIEW | - | CSS zoom coordinate converters; marquee not ported anyway. |
| A:196 | drop-target highlight is stable while over folder. | RULE | HONOURED-UNTESTED | GPUI uses drag_over styling via hit-test (pane.rs:1197), not dragleave pairs; no UI test. |
| A:197 | shell owns plain/single-Ctrl keys, app owns Alt/Meta/Ctrl+Shift. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| A:198 | 2026-07-10 fix/theme-switch-consistency (#251, #164): theme commit reverted itself | N/A-WEBVIEW | - | Svelte effect teardown semantics. |
| A:199 | 2026-07-10 fix/pane-split-hotkeys (#244): Super/Cmd bindings never fired on Linux | N/A-WEBVIEW | - | WebKitGTK event.metaKey omission; GPUI gets native modifiers and parses cmd/super/win (domain/keybindings.rs:72). |
| A:200 | multi-file drag moves every selected file. | RULE | HONOURED-UNTESTED | GPUI EntryDrag carries Vec<PathBuf> (pane.rs:1186, drop at :1199-1205); ExternalPaths typed. No DnD UI test. |
| A:201 | Round: #255–#266 (2026-07-11) | N/A-WEBVIEW | - | WebKitGTK compositing bug. |
| A:202 | reload arriving mid-load is never dropped; one generation-counted reload. | RULE | HONOURED-UNTESTED | model/git_graph.rs:326 request_reload issues new ticket superseding older (:342 accept); F5 owned by GitGraph context. ui_git_graph.rs:527 covers external refresh only. |
| A:203 | dedup concurrent status scans per repo. | RULE | HONOURED-TESTED | Fixed in Batch GG2: model::status_scan shares one status scan per repository change between the graph and the SCM panel; opened commits' files are cached: tests/ui_git_graph.rs::one_repository_change_scans_the_status_once_for_graph_and_scm, reopening_a_commits_details_reads_its_files_once, model::status_scan::tests::*; review round 1: a change seen while Source Control was hidden no longer weakens a later refresh's floor (`tests/ui_git_graph.rs::a_change_seen_while_scm_was_hidden_does_not_weaken_a_later_refresh`). |
| A:204 | fix/e2e-tauri-real-backend-regressions (#447): tauri-driver specs share one localStorage | N/A-INFRA | - | WebDriver test-harness isolation. |
| A:205 | test/commit-files-lru-nul-escape (#451): literal control bytes make a source file binary | N/A-INFRA | - | Source hygiene/tooling. |
| A:206 | fix/git-repo-folder-icon (#463): "missing" icon was never built, not a regression | SHARED-BACKEND | SHARED | explorer-core vfs.rs:184/525 is_git_repo via .git exists; GPUI reads row.is_git_repo() at ui/pane.rs:1059. |
| A:207 | feat/git-graph-inline-commit-panel (#466): mock backend must mirror the graph mutation, not just record it | N/A-WEBVIEW | - | mock-invoke backend divergence. |
| A:208 | feat/git-graph-inline-commit-panel (#466) — adversarial-review fixes | SHARED-BACKEND | SHARED | explorer-platform git_scm.rs:581 commit rejects tree==parent tree; GPUI calls it at model/git.rs:287; tests/ui_git.rs:383 commit_refusals_are_shown_and_nothing_is_committed. |
| A:209 | fix/tab-title-git-icon (#471): "regression" was an opt-in setting defaulting off since birth | N/A-INFRA | - | Process lesson about triaging reports. |
| A:210 | only visible rows are rendered in every view. | RULE | HONOURED-UNTESTED | GPUI uses uniform_list (ui/pane.rs:1393, :1421); no test asserting rendered row count. |
| A:211 | test/high-load-stress-tests (#472): mock-FS fixtures are shared test state; quantized heap metrics can't detect leaks | N/A-INFRA | - | Test fixture hygiene. |
| A:212 | fix/all-view-modes-e2e-helper (#474): a geometry-based "empty space" click is a time bomb; ALL_VIEW_MODES rot went unnoticed | N/A-INFRA | - | Playwright helper plumbing. |
| A:213 | tab-bar visibility keeps the show-window-controls clause. | RULE | HONOURED-TESTED | `row_held_open` is a required parameter of `domain::titlebar::show_tab_strip`; the domain tests and `the_title_row_shows_only_when_the_strip_has_something_to_show` fail when it is dropped or forced. |
| A:214 | feat/494 preview-info toggle: settings-dialog toggles are 0×0 checkboxes — e2e must click the slider | N/A-INFRA | - | Playwright locator technique; five-touchpoint boolean-setting checklist is Svelte-specific. |
| A:215 | no synchronous disk write on key-press path. | RULE | HONOURED-UNTESTED | GPUI persists no tab state; AppState::update_store (app_state.rs:97) writes small file sync without fsync on bookmark/frecency changes. |
| A:216 | persist only user-changed keys or migrate on default flip. | RULE | HONOURED-UNTESTED | model/settings_file.rs:98 merge_changes writes only keys differing from baseline, so unchanged defaults are not pinned. |
| A:217 | fix/499 changed-files font: `var(--token, fallback)` fails silently when the token is never defined | N/A-WEBVIEW | - | CSS custom property resolution. |
| A:218 | directional pane focus is geometric over split layout. | RULE | HONOURED-TESTED | model/workspace.rs:508 directional_and_cyclic_focus. |
| A:219 | changed-file rows truncate, never wrap, and keep full text. | RULE | HONOURED-UNTESTED | ui/git_graph.rs:664-677 whitespace_nowrap + text_ellipsis; no test. |
| A:220 | active filter expands collapsed folders and distinguishes empty-from-filtered. | RULE | HONOURED-TESTED | batch G: the filter tells no-match from clean (`domain::git::scm_empty_state`); ui_scm::a_stale_filter_over_a_clean_folder_reads_as_clean. Batch SC: matches show inside collapsed tree folders without changing the collapse; ui_scm_actions::a_filter_reveals_matches_in_collapsed_folders (revert-checked). |
| A:221 | hide-remote-only is independent of branch selection and local-only. | RULE | HONOURED-TESTED | domain/git_graph.rs:1195 remote_only_branches_and_the_walk_query; ui_git_graph.rs:879 local_only_and_hide_remote_only_drop_remote_lines. |
| A:222 | detached badge only when HEAD detached, not unborn. | RULE | HONOURED-TESTED | domain/git_graph.rs:1176 detached_indicator_only_while_detached; ui_git_graph.rs:461 a_detached_head_is_flagged. |

## Fix commits (`git log dev`, subjects starting with `fix`)

| Item | Rule / subject | Class | GPUI status | Evidence |
|---|---|---|---|---|
| `008ad2e29` | fix(dnd): restore Linux file drag on WebKitGTK 2.54.4+ and reactive drop-target epoch (#2020) (#2021) | N/A-WEBVIEW | - | Same fix as L:2020-webkitgtk-254-file-drag. |
| `547c951a4` | fix: double-clicking a fullscreen video leaves fullscreen (#2010) (#2013) | RULE | HONOURED-TESTED | Same fix as L:2010-fullscreen-video-double-click (batch PV-b: tests/ui_video_preview.rs clicks_enter_fullscreen_and_toggle_play_and_a_double_click_leaves; domain::video_player clicks_enter_fullscreen_docked_and_toggle_play_in_fullscreen). |
| `4bacb5aa2` | fix: preview containment checks the file-list floor #2005 defines (#2011) (#2012) | N/A-WEBVIEW | - | Same fix as L:2011-webkit-narrow-window-containment. |
| `4c7370e92` | fix: split panes shrink to fit; the workspace never scrolls (#2005) (#2006) | RULE | HONOURED-UNTESTED | Same fix as L:2005-split-panes-shrink-to-fit. |
| `03c98b5ed` | fix: portal-login-deadlock — own the FileChooser bus name before GTK starts (#1995) (#1997) | RULE | FEATURE-NOT-PORTED | Same fix as L:1995-portal-login-deadlock. |
| `d52cb1cd5` | fix: user-theme-stylesheet — serve user themes as a stylesheet instead of a one-shot IPC load (#1996) (#1998) | RULE | HONOURED-TESTED | batch L2: same fix as L:1996-user-themes-as-stylesheet; each file parses independently (`domain::theme::tests::a_broken_user_theme_file_does_not_swallow_the_next`, `tests/ui_themes.rs::a_user_theme_paints_is_listed_and_persists_across_a_restart`). |
| `f60830685` | fix: user-theme-lost-on-reinstall — settings writes before settings.json loads no longer overwrite it (#1986) (#1988) | RULE | HONOURED-TESTED | Same fix as L:1986-settings-write-before-load. |
| `e3b736a5e` | fix: clicking a pane no longer scrolls an overflowing workspace (#1983) (#1984) | RULE | HONOURED-UNTESTED | Same fix as L:1983-pane-click-reveal-scroll. |
| `b42448e66` | fix: every release is GitHub Latest and carries the bridge manifest (#1972) (#1973) | N/A-INFRA | - | Same fix as L:1972-github-latest-on-alpha. |
| `9294fd112` | fix: inline rename is pane-owned, so other panes never cancel it (#1960) (#1962) | RULE | HONOURED-UNTESTED | Same fix as L:1960-rename-per-pane. |
| `0fb88710d` | fix: a window Modal in a hidden tab never owns input (#1959) (#1961) | RULE | HONOURED-UNTESTED | Same fix as L:1959-modal-hidden-tab-ownership. |
| `a7a5bdc13` | fix: delete confirmation is pane-owned, so it never opens in a hidden tab (#1956) (#1958) | RULE | HONOURED-UNTESTED | Same fix as L:1956-delete-dialog-per-pane. |
| `46cec8046` | fix: let light user themes show the window material (#1953) (#1954) | N/A-WEBVIEW | - | Same fix as L:1953-light-theme-translucency. |
| `23984b1ea` | fix: restore green dev CI after plugin restart queue commits (#1955) (#1957) | N/A-INFRA | - | Same fix as L:1955-dev-ci-red-direct-push. |
| `c24d51989` | fix: explain when Windows translucency takes effect (#1950) (#1951) | N/A-WEBVIEW | - | Windows window translucency settings toast, Svelte |
| `62876c04f` | fix: place sidebar section menus at the pointer under zoom (#1945) (#1947) | N/A-WEBVIEW | - | Same fix as L:1945-sidebar-section-menu-zoom. |
| `3bda72fdb` | fix(website): default to the Windows EXE installer (#1948) (#1949) | N/A-INFRA | - | website default Windows installer download |
| `2d711c966` | fix: square shadow wedges at Floating Islands split-pane corners (#1944) (#1946) | N/A-WEBVIEW | - | Same fix as L:1944-split-pane-island-corner-clip. |
| `04e3f64d7` | fix: reload a thumbnail when its file's contents change (#1937) (#1938) | RULE | HONOURED-TESTED | Same rule as L:1937-thumbnail-content-version: tests/ui_thumbnails.rs::an_edited_image_gets_a_fresh_thumbnail. |
| `f8f41aa1b` | fix: clicking a fullscreen video pauses it instead of minimizing (#1926) (#1929) | RULE | HONOURED-TESTED | Same fix as L:1926-fullscreen-video-click (batch PV-b: tests/ui_video_preview.rs clicks_enter_fullscreen_and_toggle_play_and_a_double_click_leaves; domain::video_player clicks_enter_fullscreen_docked_and_toggle_play_in_fullscreen). |
| `c52d99173` | fix: call the trash "Recycle Bin" on Windows (#1919) (#1928) | RULE | HONOURED-UNTESTED | Re-checked 2026-12-06: the WebView delete dialog (`DeleteDialog.svelte`) and sidebar also say "Recycle Bin" on every OS, so the GPUI dialog matches. The trash toast now goes through `domain::trash_label` (`6d5c07617`, unit-tested by `domain::trash_label::tests::windows_says_recycle_bin_and_others_keep_trash`); its wiring changes nothing on Linux, so no test there catches a regression. |
| `b0664a76d` | fix: keep Windows Acrylic/Mica drawn while the window is unfocused (#1903) (#1922) | RULE | FEATURE-NOT-PORTED | Deferred (needs GPUI support): same as L:1903-windows-backdrop-inactive |
| `fcc2dd9c4` | fix: clear plugin start failures once the package is disabled or removed (#1597) (#1915) | RULE | HONOURED-TESTED | Same as L:1597-plugin-stale-start-failure. |
| `c9248d576` | fix: quote PowerShell terminal paths verbatim (#1597) (#1912) | RULE | FEATURE-NOT-PORTED | Same fix as L:1597-powershell-terminal-quoting. |
| `57b78535b` | fix: label every media-thumbnail extension as media (#1597) (#1908) | RULE | HONOURED-UNTESTED | Same fix as L:1597-media-extension-tables. |
| `1ece445ec` | fix: restore the selected tab's accent in Floating Islands (#1891) (#1898) | N/A-WEBVIEW | - | Same fix as L:1891-islands-tab-accent. |
| `8132bf635` | fix: report issue dialog fits small and zoomed windows (#1892) (#1897) | N/A-WEBVIEW | - | Same fix as L:1892-report-dialog-small-window. |
| `3a4b60f62` | fix: keep Google Drive for desktop in the Windows sidebar (#1894) (#1896) | RULE | HONOURED-TESTED | Same fix as L:1894-windows-google-drive-sidebar. |
| `c81fa0a82` | fix: keep the Recycle Bin out of sidebar Recent (#1893) (#1895) | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `model::store::tests::the_trash_folder_never_lists_as_recent`; each fails with the fix reverted. |
| `bd6b75b78` | fix: Hairline Ledger chrome in its monospace; a rule between sidebar and pane (#1879) (#1880) | RULE | FEATURE-NOT-PORTED | Layouts (#2022): the rule between sidebar and pane comes from the ledger's tokens (`sidebar_rule`); its monospace chrome is not ported. |
| `696c8badd` | fix: overlays opened inside the window cover the title bar (#1859) (#1861) | N/A-WEBVIEW | - | Same fix as L:1859-overlays-under-title-bar. |
| `fb6b8b699` | fix: split video marker scenarios to fit WebKit test budgets (#1865) | N/A-INFRA | - | split Playwright WebKit scenarios for budget |
| `283eb119a` | fix: Soft Cards keeps the card gap below the tab strip (#1848) (#1849) | RULE | HONOURED-UNTESTED | Layouts (#2022): Soft Cards' insets and gap come from its stylesheet's tokens; its 34px bar and tab shape are not drawn yet. |
| `7f8d4691f` | fix: avoid executable write race in media preview fixtures (#1840) | N/A-INFRA | - | ffmpeg fixture script text-busy race in Rust tests |
| `92dce83c4` | fix: Windows address-bar autocomplete and exact remote base-branch match (#1597) (#1836) | RULE | HONOURED-TESTED | Fixed in `43a6b034e` (2026-12-06). Guarded by `domain::paths::tests::a_backslash_in_a_posix_name_is_not_a_separator`; each fails with the fix reverted. Backslash still separates on Windows. |
| `399f18757` | fix: audit-frontend-batch frontend leads (#1823) (#1828) | RULE | HONOURED-UNTESTED | Same fix as L:1823-audit-frontend-batch. |
| `2e3b4276e` | fix: native robustness batch (#1827) (#1829) | RULE | HONOURED-TESTED | Same fix as L:1827-native-robustness-batch. |
| `9274a0284` | fix: explain UDisks polkit refusals when mounting a drive (#1660) (#1822) | RULE | FEATURE-NOT-PORTED | Same fix as L:1660-udisks-auth-message. |
| `03923d653` | fix(ci): re-run macOS Smoke once when no hosted runner acquires the job (#1810) (#1813) | N/A-INFRA | - | Same fix as L:1810-macos-runner-not-acquired. |
| `709dc9190` | fix: acknowledge delayed GTK drag selection before stationary release (#1807) | N/A-WEBVIEW | - | vendored wry WebKitGTK drag protocol |
| `3abf67bda` | fix: re-land Set as Wallpaper on macOS 26 displays and Spaces (#1731) (#1782) | RULE | FEATURE-NOT-PORTED | Same fix as L:1731-macos-wallpaper-all-spaces. |
| `3cbbbaf45` | fix: anchor macOS PDF zoom qualification on a PDF control (#1759) (#1760) | N/A-INFRA | - | Same fix as L:1759-macos-pdf-zoom-anchor. |
| `8aefcc39b` | fix: rename word movement stops at every punctuation character (#1746) (#1761) | RULE | UNCLEAR | Same fix as L:1746-rename-word-punctuation. |
| `4b7f0bc7b` | fix: hide custom window controls on macOS (#1756) (#1758) | RULE | HONOURED-TESTED | Same fix as L:1756-macos-duplicate-window-controls. |
| `2b6288874` | fix: Set as Wallpaper reaches macOS 26 displays and Spaces (#1731) (#1745) | RULE | FEATURE-NOT-PORTED | Same fix as L:1731-macos-wallpaper-all-spaces. |
| `16f6b3cb0` | fix: keep selection, preview and focus ring continuous across Ctrl+T (#1729) (#1743) | RULE | HONOURED-TESTED | Same rule as L:1729-new-tab-focus-ring. |
| `31fa14a9f` | bound Ctrl chords work from focused address bar; field keeps plain/edit keys. | RULE | HONOURED-UNTESTED | Workspace-scope actions via key_context (ui/workspace.rs:1426); tests/ui_workspace.rs:663 covers only list keys not hitting files. Ctrl+T from field and macOS Option remap untested |
| `26a1f9307` | fix: no macOS autocorrect bubble in text fields (#1726) (#1740) | N/A-WEBVIEW | - | WKWebView input attributes |
| `493afa49b` | fix: keep light-dark() native in release CSS so user themes work (#1728) (#1737) | N/A-WEBVIEW | - | Same fix as L:1728-user-theme-light-dark. |
| `b2cbba118` | fix: ignore ResizeObserver loop notices in crash handlers (#1725) (#1736) | N/A-WEBVIEW | - | Same fix as L:1725-resize-observer-crash-notice. |
| `2af32d350` | fix: open home, not the AppImage mount, on AppImage launch (#1691) (#1721) | RULE | HONOURED-TESTED | same fix as L:1691-appimage-launch-cwd: model::launch::tests::an_appimage_mount_is_never_the_launch_folder |
| `d9bb4389d` | fix: native drop positions are CSS viewport pixels on every platform (#1704) (#1707) | RULE | FEATURE-NOT-PORTED | Same fix as L:1704-native-drop-position-scale. |
| `353e9c75d` | fix: keep pane reveals responsive in large folders (#1711) | N/A-WEBVIEW | - | CSS/DOM pane motion perf |
| `b4409c7a5` | fix: keep Miller columns inline in split panes under Floating Islands (#1699) (#1700) | RULE | HONOURED-TESTED | Same rule as L:1699-miller-islands-split-panes. |
| `f93864f1b` | fix: build AppImage eligibility test paths from an absolute root (#1697) (#1698) | N/A-INFRA | - | AppImage eligibility test paths absolute |
| `552bb5a22` | fix: keep function names in release panic backtraces (#1682) (#1692) | N/A-INFRA | - | Same fix as L:1682-release-backtrace-symbols. |
| `58b108705` | fix: withhold the drag session marker from external drop receivers (#1656) (#1673) | N/A-WEBVIEW | - | Same fix as L:1656-external-drop-html-marker. |
| `f01d3c7a9` | fix(ci): run the Tiles scroll perf guard in the pinned Playwright container (#1669) | N/A-INFRA | - | CI Playwright container for Tiles perf guard |
| `e31c7f706` | fix: Settings Language models chrome (#1658); CI on Ubuntu 26.04 runners (#1666) | N/A-WEBVIEW | - | Same fix as L:1658-settings-native-controls. |
| `09939b5fa` | fix(ci): Windows clippy needless_bool in ai::cli::executable_file (#1664) | N/A-INFRA | - | Windows clippy lint in ai cli |
| `c3511258e` | fix: unblock dev Rust CI, AVIF thumbnails in every build, Recent count menu (#1662) | N/A-INFRA | - | Rust CI clippy, AVIF thumbnail decoder, Recent count menu |
| `1fe36672a` | fix(test): ai-operations model expects acquisition release to cancel a pending bound spool writer (#1655) | N/A-INFRA | - | ai-operations test model expectation |
| `1f571d601` | fix: terminal matches theme colours and floats on its own island (#1651) (#1652) | RULE | HONOURED-TESTED | Same fix as L:1651-terminal-theme-and-island (batch F). |
| `326b4ce76` | fix: show hairline column separators in Details headers (#1644) (#1646) | N/A-WEBVIEW | - | CSS theme styling |
| `4e693f37e` | fix(ci): fall back to other Ubuntu mirrors when the runner mirror is down (#1647) (#1648) | N/A-INFRA | - | Same fix as L:1647-apt-mirror-fallback. |
| `fd186cb3c` | fix: carry non-UTF-8 file names exactly through a canonical wire path (#1592) (#1641) | RULE | HONOURED-TESTED | Same fix as L:1592-non-utf8-filenames. |
| `c5cab48a3` | fix(ci): use filter-aware Git status in discard regression (#1639) | N/A-INFRA | - | discard regression test uses filter-aware status |
| `d5c629abf` | fix(ci): stabilize GitHub PR subprocess fixtures (#1629) | N/A-INFRA | - | stabilize GitHub PR subprocess fixtures |
| `b18870f4b` | fix(git): hold index.lock across read-plan-write for every libgit2 index writer (#1617) (#1633) | SHARED-BACKEND | SHARED | Same fix as L:1617-index-lock-across-read-plan-write. |
| `d7581ee41` | fix: native status rows match git for intent-to-add, rm --cached and status.renames (#1619) (#1634) | SHARED-BACKEND | SHARED | Same fix as L:1619-native-wsl-status-parity. |
| `be29c3284` | fix: run smudge filter drivers when discarding (#1616) (#1632) | RULE | HONOURED-TESTED | Same fix as L:1616-discard-filter-drivers: ui_scm_actions::discard_runs_smudge_filters. |
| `2cad48461` | fix: make Rust git fixtures portable to macOS and Windows runners (#1625) (#1630) | N/A-INFRA | - | Same fix as L:1625-rust-fixture-platform-portability. |
| `faa60d6e7` | fix: theme order test no longer relies on case-distinct filenames (#1627) (#1628) | N/A-INFRA | - | theme order test avoids case-distinct filenames |
| `8f8b3c251` | fix: git mutation safety — literal paths, exact-case index, contained removals, safe branch sync (#1589, #1590, #1591, #1596, #1604, #1605,… | SHARED-BACKEND | SHARED | Same fix as L:1589-git-pathspec-glob-literal-paths. |
| `166f66581` | fix: file-operation correctness — save-copy aliasing, watcher starvation, symlink moves, theme listing (#1588, #1593, #1594, #1595) (#1623) | RULE | HONOURED-TESTED | Same fix as L:1588-save-copy-same-file. |
| `3552fd73c` | fix: keep warm-pool withdraw_ready available to tests on Windows (#1620) (#1621) | N/A-INFRA | - | warm-pool test availability on Windows |
| `c5fc23bd4` | fix: gate warm-pool withdraw_ready to its macOS/Linux caller (#1612) (#1613) | N/A-INFRA | - | gate warm-pool fn to macOS/Linux |
| `7dab88373` | fix: frontend races and PDF control wrapping (#1579, #1580, #1581, #1582, #1583) (#1609) | N/A-WEBVIEW | - | Same fix as L:1583-pdf-preview-controls-wrap. |
| `c963431f4` | CSV preview strips leading BOM so quoted header parses. | RULE | HONOURED-TESTED | src/domain/preview.rs:326 strip_prefix FEFF; test at :718 with BOM. Other items (amend author, symlink staging) share-crate/not checked |
| `71c5fc8ee` | fix: offer confirmed permanent delete on volumes without a usable trash (#1550) (#1561) | RULE | HONOURED-TESTED | Fixed (#2022/#2028). Same fix as L:1550-no-usable-trash-permanent-delete-fallback. |
| `7ac4cfe93` | fix: AI filter never fails silently (#1522) (#1559) | RULE | HONOURED-TESTED | Same as L:1522-ai-filter-silent-no-op (ui_ai_filter). |
| `0dd7beb02` | fix(icon): fill the tau and stop enlarging the Windows ICO (#1553) (#1556) | N/A-INFRA | - | Same fix as L:1553-filled-tau-app-icon. |
| `dd87b7f36` | fix: gate the plugin queue-worker test counter to Linux (#1546) (#1547) | N/A-INFRA | - | gate plugin test counter to Linux |
| `7ae5a921f` | fix: apply pending plugin queue when profile ownership is acquired late (#1528) (#1540) | RULE | HONOURED-UNTESTED | Same as L:1528-pending-plugin-queue-late-ownership. |
| `7bd8eb059` | fix: drop the CSS filter from plugin file icons (#1530) (#1533) | N/A-WEBVIEW | - | Same fix as L:1530-plugin-icon-filter-scroll. |
| `4fb8fffa5` | fix: run the apt attempt timeout inside sudo so it stops apt and dpkg (#1520) (#1521) | N/A-INFRA | - | Same fix as L:1520-apt-timeout-orphans-dpkg-lock. |
| `097169015` | fix: tolerate unsupported chmod when pasting onto GVfs mounts (#1507) (#1515) | RULE | HONOURED-TESTED | Fixed (#2022). Same fix as L:1507-gvfs-copy-mode-enotsup. |
| `20f870e9f` | fix: delete from GVfs/Google Drive locations (#1508) (#1513) | RULE | HONOURED-TESTED | Fixed (#2022/#2028). Same fix as L:1508-gvfs-google-drive-delete. |
| `db03a19df` | fix: keep zip major bumps out of the cargo Dependabot job (#1497) (#1498) | N/A-INFRA | - | Same fix as L:1497-dependabot-zip-feature-rename. |
| `e251661a5` | fix: draw repository folders in each icon pack's native style (#1490) (#1493) | N/A-WEBVIEW | - | Same fix as L:1490-pack-native-repository-folders. |
| `30d16b589` | fix: compile the Linux launch-path resolver and its test only on Linux (#1488) (#1489) | N/A-INFRA | - | compile Linux launch-path resolver only on Linux |
| `a7bd8fa47` | fix: repository folders show a centred Git emblem clear of peek carets (#1477) (#1481) | N/A-WEBVIEW | - | Same fix as L:1477-repository-emblem-clear-of-peek-caret. |
| `7fcdd4300` | fix: Dependabot npm/cargo update jobs fail every week (#1479) (#1480) | N/A-INFRA | - | Same fix as L:1479-dependabot-bun-and-vendored-links. |
| `68cfc299b` | fix: arch_install asks for sudo before any release work (#1475) (#1476) | N/A-INFRA | - | arch_install script sudo prompt order |
| `6a191e516` | fix: plugin owner record compiles on macOS; tests respect Windows locking (#1460, #1461, #1462) (#1466) | N/A-INFRA | - | plugin owner record compile on macOS, Windows test locking |
| `3b89bf21c` | fix: Linux smoke doc-portal teardown and v1.16 startup gzip cap (#1463, #1456) (#1464) | N/A-INFRA | - | Linux smoke portal teardown and gzip cap |
| `17b277e31` | fix: caret-less peek gives lineage parents a toggle (#1448) (#1451) | RULE | FEATURE-NOT-PORTED | Lineage peek absent in GPUI. Open, blocked on shared prerequisite #19 (host-side entry-lineage provider; plugin JS is not run, ADR 0033). Port with the grouping when the provider lands. |
| `fe727306c` | fix: a reveal that beats the lineage load opens it when grouping lands (#1443) (#1453) | RULE | FEATURE-NOT-PORTED | Lineage peek absent in GPUI. Open, blocked on shared prerequisite #19 (host-side entry-lineage provider; plugin JS is not run, ADR 0033). Port with the grouping when the provider lands. |
| `bc54a2cf3` | fix: macOS Set as Wallpaper reaches every display and Space (#1441) (#1442) | RULE | FEATURE-NOT-PORTED | Same fix as L:1441-macos-wallpaper-all-spaces. |
| `f610821b6` | fix: exit the FileChooser portal backend when idle (#1427) (#1434) | N/A-INFRA | - | Same fix as L:1427-portal-process-lifecycle. |
| `bbf60b4f3` | fix: Quick Open walk survives a busy thread pool and never caches incomplete walks (#1404) (#1407) | SHARED-BACKEND | SHARED | Same fix as L:1404-quick-open-threadpool-busy: platform streaming search. |
| `a7fa7a8e6` | fix: stop the startup frame sampler forcing a WebKit ResizeObserver loop (#1384) (#1399) | N/A-WEBVIEW | - | Same fix as L:1384-webkit-resize-observer-loop. |
| `79f29be55` | fix: keep open command palette live for late Git targets (#1236) (#1398) | RULE | HONOURED-TESTED | Same fix as L:1236-git-palette-live-targets. |
| `209b126b4` | fix: let Less return a List peek column to its compact card (#1360) (#1364) | RULE | HONOURED-TESTED | domain/list_flow.rs stages_are_forgotten_when_their_folder_closes. |
| `91059588c` | fix: place caretless Details Open action at the Name column's right end (#1359) (#1362) | N/A-WEBVIEW | - | Details layout of peek Open action |
| `f2f5b3a0c` | fix: magnify HTML previews instead of reflowing them on zoom (#1361) (#1363) | RULE | HONOURED-TESTED | Same fix as L:1361-html-zoom-reflow (tests/ui_html_preview.rs zoom_magnifies_the_page_without_reflowing_it). |
| `6a4d26aa4` | fix: restore accent-edge row selection; keep clicks off the keyboard ring (#1351) | RULE | HONOURED-TESTED | Same fix as L:1351-pointer-focus-visible-ring. |
| `35d91d2be` | peek collapses after full expansion. | RULE | HONOURED-TESTED | tests/ui_peek.rs list_cards_scroll_under_their_folder_and_more_spills_then_less_returns (Less after full flow). |
| `7a323751a` | folder peek behaviour. | RULE | HONOURED-TESTED | Batch FP, the folder-peek half of #1326: peek file rows drop into their containing folder (tests/ui_peek.rs::drops_into_an_items_own_folder_or_below_itself_follow_the_webview, holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there), List "+N more" spills then flows and Less returns (list_cards_scroll_under_their_folder_and_more_spills_then_less_returns), caret-less Open sits beside the title and stays usable with long names (the_caretless_open_action_sits_at_the_name_end_and_follows_its_column, revert-checked: List's old 12px margin fails it). The Preview half (#1244, #1245, #1299) is the preview rows' (batch PR2). |
| `5ea389e46` | fix: add hover navigation to caretless folder peeks (#1316) (#1321) | RULE | HONOURED-UNTESTED | Hover Open action on caret-less folder rows (ui/pane/peek.rs open_action); no test. |
| `7aec0e7fe` | fix: remove bounding boxes from List folder peeks (#1311) (#1315) | N/A-WEBVIEW | - | Same fix as L:1311-unboxed-list-peeks. |
| `5ce57099c` | fix: migrate obsolete sidebar chord without losing rebindings (#1309, #1310) (#1313) | RULE | HONOURED-UNTESTED | Same fix as L:1309-legacy-sidebar-binding. |
| `924a928e7` | tab peeks. | RULE | HONOURED-TESTED | tests/ui_peek.rs a_restored_tab_reopens_its_peeks_and_a_new_tab_has_none; caretless_rows_toggle_on_click_and_refuse_double_click. |
| `186ea0486` | fix: solid selected tint on an open Tiles folder so axe can measure it (#1304) (#1305) | N/A-WEBVIEW | - | Same fix as L:1304-tiles-tab-solid-selection. |
| `1a1503a20` | fix: seamless selected tab and grid-sized tiles in Tiles peek panels (#1294) (#1296) | RULE | HONOURED-UNTESTED | Same fix as L:1294-tiles-peek-tab-and-tile-size. |
| `8926fb8a6` | fix: route post-dragend native drops to their captured target (#1283) (#1287) | N/A-WEBVIEW | - | HTML5 dragend vs native drop ordering in WebKitGTK |
| `afe5cc888` | fix: cancel pending path-filter reload when merge-base jump starts (#1281) (#1286) | RULE | HONOURED-TESTED | Same fix as L:1281-merge-base-jump-filter-reload-race (`tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`). |
| `af653188c` | fix: spring-load gesture identity, lost-Leave fallback and late-drop routing (#1269) (#1282) | RULE | HONOURED-TESTED | Same fix as L:1269-spring-load-gesture-identity. Batch FP: GPUI has one drag per window and resolves a drop in the frame the user saw (each drop target captured its folder at paint); the drag's end is deferred past the drop handlers (a capture-phase release listener), a drag that ended unseen (released or exited outside the window) ends at the next frame, and a pending delay is disarmed with it: tests/ui_peek.rs::holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there, leaving_a_spring_peek_closes_it_and_nested_springs_close_with_their_outer, files_dragged_in_from_the_os_spring_a_folder_open (revert-checked: a no-op end fails them). The deferral itself is proven: ending synchronously in the capture-phase release listener fails the Tiles gap drop and the List vacated-slot drop in holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there and a_list_folder_whose_card_wraps_stays_open_and_takes_the_drop_in_its_old_slot (a bridge is read only while its peek is open). A Recycle Bin restore drag is a gesture too (ui_trash::a_bin_restore_drag_springs_a_folder_open_and_restores_into_it). Escape (a keystroke interceptor, ahead of any binding) cancels the drag and its springs (escape_cancels_a_drag_and_closes_its_springs), and so does the gesture's pane no longer listing a dragged entry (`sourceGone`: deleted in its folder or an open peek, or a navigation away: a_source_deleted_mid_drag_cancels_the_drag, a_source_inside_an_open_peek_deleted_mid_drag_cancels_the_drag, the_source_pane_navigating_away_cancels_the_drag). The WebView's native-receiver captures (#1283) have no counterpart: no second drop channel exists. |
| `7d4fb2285` | fix: thumbnail-cache invalidation and rename match real cache keys (#1267) (#1276) | SHARED-BACKEND | SHARED | Same as L:1267-thumbnail-cache-key-shape. |
| `3b787b13c` | fix: open command palette tracks late plugin command registrations (#1270) (#1271) | DUP | - | Same fix as L:1270-command-palette-late-registrations. |
| `d7ff25b27` | fix: make native peek overflow check follow ancestor notifications (#1260) (#1261) | RULE | HONOURED-TESTED | Same fix as L:1260-peek-overflow-ancestor-notifications. Batch FP: a root watcher reload marks every reachable open peek without its own watch stale (`PaneState::refresh_unwatched_peeks`), so an evicted peek refreshes through its ancestor: tests/ui_peek.rs::the_newest_sixteen_peeks_are_watched_and_a_root_change_refreshes_the_rest (revert-checked: the 17th peek kept its stale listing). |
| `95191a345` | fix: normalize native Git-watch readiness paths (#1254) (#1256) | N/A-INFRA | - | Same fix as L:1254-native-git-watch-readiness. |
| `ebd351f3f` | permanent delete in Trash view needs confirmation; Linux drag works. | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI (README Not ported / no code). |
| `c53c2edcd` | OS file clipboard path arrays. | SHARED-BACKEND | SHARED | Platform clipboard backend. |
| `23cb322ef` | directories on FAT32 must list. | RULE | HONOURED-UNTESTED | Fix is in Tauri-only src/files/native_directory/windows.rs; GPUI lists via explorer-core vfs.rs:604 std fs::read_dir (works on FAT) |
| `76721ed89` | fix: keep marquee drags from loading previews mid-drag (#1169) (#1192) | RULE | HONOURED-TESTED | Same fix as L:1169-marquee-settled-preview (tests/ui_marquee.rs the_preview_waits_for_the_drag_to_settle). |
| `f1d462625` | clipboard probe timeouts. | SHARED-BACKEND | SHARED | Platform clipboard backend. |
| `41e93cd29` | fix: capture GNOME native drag intent from source focus restoration (#1187) | N/A-WEBVIEW | - | WebKitGTK/GTK drag intent capture |
| `f9d7f055a` | fix: prove Wayland Cut by a per-write token, not matching bytes (#927) (#1184) | SHARED-BACKEND | SHARED | Same as L:877-native-cut-ownership. |
| `124c7f123` | fix: gate Unix child environment tests as a complete module (#1180) | N/A-INFRA | - | gate Unix child_env tests |
| `3a9d03de7` | fix: host.process.run never infers operation custody (#1172) (#1177) | RULE | FEATURE-NOT-PORTED | Same fix as L:1172-process-custody-inference. |
| `d20c05824` | fix: gate unix-only child_env test helper to unblock Windows clippy (#1178) | N/A-INFRA | - | gate unix test helper for Windows clippy |
| `e6531eebf` | durable move record resolves when destination edited. | SHARED-BACKEND | SHARED | batch E (2026-12-07): platform recovery code the shell calls. |
| `0361894c8` | cross-window clipboard writes serialized. | RULE | HONOURED-TESTED | Same rule as L:835: tests/ui_clipboard.rs::a_replaced_cut_is_never_moved. |
| `3e8b70abd` | fix: isolate recovery admission creation test (#1161) | N/A-INFRA | - | isolate recovery admission test |
| `6ace0cc3c` | fix: DOM drop onto a plugin target delivers a recovered session after source dragend (#1095) (#1158) | N/A-WEBVIEW | - | plugin DOM drop after dragend |
| `b8a536be2` | Quick Open must not hold watch demand that stalls navigation. | RULE | HONOURED-UNTESTED | GPUI walker uses AtomicBool cancel (model/quick_open.rs:130) and registers no recursive watches |
| `aa6d802c6` | fix: retired caller's openManaged no longer joins another pane's dialog (#1094) (#1156) | N/A-WEBVIEW | - | Svelte dialog manager ownership |
| `6474b11cb` | fix: parent-alias recovery claims fence paths without claiming object identity (#794) (#1154) | SHARED-BACKEND | SHARED | batch E (2026-12-07): same as L:794. |
| `87b85e284` | fix: fullscreen-preview-pane-width — fullscreen preview no longer resizes the hidden workspace panes (#1153) | N/A-WEBVIEW | - | CSS in-flow dock slot |
| `4b29c3ae5` | fix: renderer-env-leak — app-set WebKitGTK renderer variables leak into launched apps and the terminal (#1141) | N/A-WEBVIEW | - | GPUI sets no WebKitGTK renderer vars |
| `1b66e8852` | fix: size panes in CSS so leaving fullscreen Preview never paints a stale frame (#1061) (#1125) | N/A-WEBVIEW | - | Same fix as L:1061-tile-layout-delivery. |
| `0a9d79785` | fix(linux): disable JSC DFG on WebKitGTK 2.52 to stop renderer GC aborts (smoke flake, #1026) (#1136) | N/A-WEBVIEW | - | WebKitGTK JSC engine bug |
| `300b5abc2` | fix: keep fullscreen text at its docked size and zoom it with the wheel (#1039) (#1127) | N/A-WEBVIEW | - | Same fix as L:1039-fullscreen-text-zoom. |
| `a0061d800` | fix: keep the docked Preview image box independent of Preview info height (#1121) | N/A-WEBVIEW | - | CSS layout |
| `3d7a9db1c` | About command shows running version. | RULE | HONOURED-TESTED | batch ST: `ui_workspace::about_shows_the_running_version_and_environment_and_dismisses` (the palette's About shows the running build's version) |
| `d2258202c` | fix: position Details column menu correctly under zoom (#1084) | N/A-WEBVIEW | - | CSS zoom coordinate mismatch |
| `00351b78b` | fix: stop false 'crashed last time' notice on every startup (#1056) (#1068) | N/A-WEBVIEW | - | Same fix as L:1056-startup-crash-report-false-positive. |
| `67ee4a970` | config watch follows symlinked settings. | RULE | HONOURED-TESTED | Fixed in `25b49008c` (2026-12-06). Guarded by `tests/ui_settings.rs::a_symlinked_settings_json_reloads_when_its_target_changes`, `model::settings_file::watch_dir_tests::a_link_chain_adds_each_target_folder_once`; each fails with the fix reverted. |
| `1becff3b2` | report attachments accept video. | RULE | HONOURED-TESTED | batch G: picked MP4/WebM/MOV attach (magic-checked by the platform); ui_report::a_video_survives_a_failed_report_and_is_sent_on_retry. Copied videos need the clipboard routing (Tauri crate). |
| `5dee86509` | fix: track vendored wry build script changes (#1093) (#1097) | N/A-INFRA | - | track vendored wry build script changes |
| `d2e47c3bf` | advertised shortcuts derive from live bindings. | RULE | HONOURED-UNTESTED | ui/actions.rs:106 chord lookup from live keymap used by menus.rs/palette; no GPUI test for rebound hints |
| `7f0d3b754` | fix: settle tile rows before painting preview exit (#1075) | N/A-WEBVIEW | - | DOM paint ordering |
| `af385e42e` | fix: CI on dev after #1060/#1066/#1067 — software-GL renderer and WebKit menu probe (#1071) (#1077) | N/A-INFRA | - | CI software-GL renderer and WebKit menu probe |
| `b568110a9` | fix: keep WebKitGTK compositing on Linux; CPU painting on GPU-less hosts (#1057) (#1060) | N/A-WEBVIEW | - | Same fix as L:1057-webkit-renderer-repaint-lag. |
| `f60738923` | fix: show display-sized renditions of large images in the Preview pane (#1054) (#1067) | RULE | HONOURED-TESTED | Same fix as L:1054-large-image-preview-lag: tests/ui_preview.rs::a_large_image_previews_a_rendition_and_fullscreen_the_original. |
| `23b724656` | fix: replace the context-menu fade with a clip reveal that doesn't blink (#1062) (#1066) | N/A-WEBVIEW | - | Same fix as L:1062-context-menu-double-open. |
| `882263e1c` | fix: isolate recursive search watches from navigation; release v1.11.6 (#1028) | RULE | HONOURED-UNTESTED | Same fix as L:1028-recursive-watch-navigation-isolation. |
| `3ebfba579` | fix: virtualize the Preview pane folder list for huge folders (#1040) (#1043) | RULE | HONOURED-UNTESTED | Same fix as L:1040-preview-large-folder-lag. |
| `39435d5dc` | fix: generated-theme-contrast — solve Theme from Image text tokens for WCAG AA (#791) (#1042) | RULE | HONOURED-TESTED | batch L2: same fix as L:791-generated-theme-contrast (`domain::theme_from_palette::tests::generated_themes_meet_wcag_aa_on_all_composited_surfaces`). |
| `6958d3d3d` | menu placement of AI command. | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI (README Not ported / no code). |
| `e1d4b8ad3` | fix(plugins): release profile ownership with inherited descriptors (#1037) (#1038) | RULE | HONOURED-UNTESTED | Same as L:1037-plugin-profile-lock-release. |
| `6732c4e8f` | plugin preview fullscreen. | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI (README Not ported / no code). |
| `3122da509` | fix: stop replaying address-bar focus on tab activation (#1006) (#1009) | RULE | HONOURED-TESTED | same rule as L:1006-tab-address-focus: ui_windows::tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection |
| `e0bd2ea42` | fix: keep address bar in view when a lone pane is shorter than the pane minimum (#1005) | N/A-WEBVIEW | - | CSS min-height |
| `151002923` | discover tools outside shell PATH. | RULE | SHARED-BACKEND | Batch IE: the Codex-backed image editing it fixed (`openai_image`) left the app for an installable package in #996. The rule (find a CLI outside a desktop launch's PATH) lives on in `explorer_platform::ai::cli` (`search_bins`, `executable`, #1048), which the shell reaches through `ai_text_generate`. |
| `5b9eaf972` | fix: skip unchanged Arch frontend rebuilds (#989) | N/A-INFRA | - | Same fix as L:989-arch-installer-unnecessary-release-relink. |
| `bde6081d3` | fix: authenticate Arch installer before building (#988) | N/A-INFRA | - | Same fix as L:988-arch-installer-sudo-authentication. |
| `7d13f05d4` | fix: polish crop editor and reduce opening delay (#982) (#984) | RULE | HONOURED-TESTED | Same fix as L:982-crop-editor-ux: tests/ui_image_crop.rs a_pending_capture_shows_loading_and_can_be_cancelled. |
| `72df3bd16` | fix: prepare Arch build dependencies in isolated staging (#981) | N/A-INFRA | - | Arch build deps isolated staging |
| `a10fcf51c` | fix: remove unnecessary workspace scrollbars at fractional zoom (#977) | N/A-WEBVIEW | - | CSS rounding at fractional zoom |
| `09f12a271` | fix: keep minimum video docks and errors usable (#973) | N/A-WEBVIEW | - | video preview layout |
| `af8594065` | fix: provide centered PDF zoom, hand navigation and compact native preview (#728, #729, #730) | RULE | HONOURED-TESTED | Same rules as L:728/L:729; compact controls tested by the_toolbar_is_one_row_at_every_width (tests/ui_pdf_preview.rs). |
| `746ff6440` | fix: drain native driver logs and release owned streams during cleanup (#968) | N/A-INFRA | - | drain native driver logs in e2e cleanup |
| `70f5c0b81` | fix: show immediate progress while pasting clipboard images (#722) (#961) | RULE | HONOURED-TESTED | Same fix as L:722-clipboard-image-progress: tests/ui_clipboard.rs a_clipboard_image_paste_shows_progress_until_it_is_saved. |
| `563bcad25` | fix: keep scaled marquee selection aligned through virtualized scrolling (#756) (#959) | RULE | HONOURED-TESTED | Same fix as L:756-scaled-marquee-scroll-geometry (tests/ui_marquee.rs scrolling_under_a_still_band_reselects). |
| `7d079a119` | fix: downvote dismissed Recent locations without erasing history (#754) (#956) | RULE | HONOURED-TESTED | Same fix as L:754-recent-location-downvote. |
| `19d77d85e` | fix: record and execute complete custom shortcut chords (#759) (#955) | RULE | HONOURED-TESTED | Same fix as L:759-custom-chord-recording. |
| `d9a05427a` | GDrive shortcut hidden when absent. | RULE | HONOURED-TESTED | Superseded by #2056 (listed everywhere); the row only shows for a discovered drive (`drive_rows`), `cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark`. |
| `e72dcecb7` | fix: replace HTML shields with web-document icons (#950) | N/A-WEBVIEW | - | icon visual |
| `b9b1da095` | fix: clear stale empty-folder markers after moves (#678) | RULE | HONOURED-TESTED | Same fix as L:678-empty-folder-marker-invalidation: ui_workspace::a_folder_stops_looking_empty_once_the_app_copies_into_it (mutation-checked), ui_file_views::a_move_clears_the_destination_cue_and_marks_the_emptied_source |
| `78f11845c` | fix: use current atomic update API for latest stable Clippy (#949) (#951) | N/A-INFRA | - | Same fix as L:949-atomic-update-api. |
| `0b4391a3b` | fix: reload a terminated macOS WebContent and gate qualification on recovery (#942) (#944) | N/A-WEBVIEW | - | Same fix as L:942-macos-renderer-loss-reload. |
| `5f67c3bbd` | fix: native Windows file-clipboard I/O so Paste never queues behind PowerShell (#912) (#945) | SHARED-BACKEND | SHARED | Platform clipboard backend. |
| `6da9bd031` | fix: stop config watch handover deadlocking against the notify callback (#913) (#935) | SHARED-BACKEND | SHARED | batch E (2026-12-07): same as L:913. |
| `50946c6d7` | fix: claim a Cut before moving it so only one paste moves it (#871) (#908) | RULE | HONOURED-TESTED | Same rule as L:871: tests/ui_clipboard.rs::a_cut_another_paste_holds_is_not_moved_twice. |
| `a75672a26` | terminal shell shims. | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI (README Not ported / no code). |
| `1d68fa931` | plugin failure attribution. | RULE | HONOURED-TESTED | Failures are attributed to the owning plugin's name (ui_plugins::a_failing_plugin_action_is_reported_under_its_name_and_others_still_work). |
| `7167ded7a` | report draft ownership. | RULE | HONOURED-TESTED | batch G: as L:851. |
| `4c3fec510` | fix: keep frozen dependencies in release builds (#840) | N/A-INFRA | - | frozen deps in release builds |
| `1404dd22d` | Copy then Paste immediately works. | SHARED-BACKEND | SHARED | Platform clipboard backend. |
| `77a0e7cea` | fix: durable move retirement follow-ups (#760) (#790) | SHARED-BACKEND | SHARED | batch E (2026-12-07): same as L:760. |
| `32f831360` | fix: stop a reused symlink inode from disowning a new artifact root (#788) (#789) | SHARED-BACKEND | SHARED | batch E (2026-12-07): same as L:788. |
| `252ef918a` | fix: keep plugin failures with the plugin that caused them (#782) (#783) | RULE | HONOURED-TESTED | Same as L:782-plugin-failure-isolation. |
| `5cef5c6a4` | fix: replace zsh shim files atomically instead of rebuilding the directory (#779) (#780) | RULE | FEATURE-NOT-PORTED | Same fix as L:779-zsh-shim-race. |
| `bbf742dc6` | fix: keep terminal input in order on its way to the PTY (#709) (#775) | SHARED-BACKEND | SHARED | Same fix as L:709-terminal-input-order (batch F). |
| `44d53520e` | fix: bind permanent deletion to the selected object (#739) (#762) | RULE | HONOURED-UNTESTED | Fixed (#2022/#2028). Same fix as L:739-permanent-delete-identity. |
| `6f8b86fde` | rename undo admission. | RULE | HONOURED-UNTESTED | batch E (2026-12-07): see L:749 (`ShellOperations::rename`). |
| `db0bf7ac5` | Trash undo/redo effects. | RULE | HONOURED-UNTESTED | batch E (2026-12-07): see L:740 (`ShellOperations::trash_many`/`restore`). |
| `20b1a4787` | fix: admission-gate cold recovery initializers (#742) | SHARED-BACKEND | SHARED | batch E (2026-12-07): same as L:742. |
| `9ca896d5f` | unmounted volumes listed, mounted before navigation. | RULE | FEATURE-NOT-PORTED | GPUI sidebar.rs:50 removable_drives only lists already-mounted /run/media dirs; no UDisks2 |
| `366648210` | fix: gate settings-budget reader to the unix recovery callers | N/A-INFRA | - | gate settings-budget reader to unix recovery callers |
| `d8af3c6b1` | recovery accounting never blocks ops. | SHARED-BACKEND | SHARED | batch E (2026-12-07): recovery accounting is the platform runtime's. |
| `b7fc71ba3` | retention enforcement not on startup. | SHARED-BACKEND | SHARED | batch E (2026-12-07): startup only subscribes (lists evidence); retention runs on Reclaim space, as the platform's runtime contract requires. |
| `801b30b8f` | fix: withhold Quick Access targets until the home directory resolves (#702) | N/A-WEBVIEW | - | Home directory resolves asynchronously over IPC in the WebView; GPUI knows home synchronously at startup (AppState::home). |
| `6f9558f82` | move whose source removal failed is surfaced not silent success; same-entry by dev/ino (fs_ops.rs:37). | RULE | HONOURED-TESTED | model/fs_ops.rs:876 a_cross_device_move_that_cannot_remove_its_source_still_completes_and_says_so asserts warning; undo/clipboard-survival part N/A |
| `a5099f2d6` | fix: unify the startup readiness parser and bound the attribution residual | N/A-INFRA | - | startup readiness parser and attribution |
| `2b51c819a` | fix: stop double-recording the settings and commands startup marks | N/A-INFRA | - | stop double-recording startup marks |
| `a3e5b51bf` | fix: withhold Quick Access targets until the home directory resolves (#702) | N/A-WEBVIEW | - | Home directory resolves asynchronously over IPC in the WebView; GPUI knows home synchronously at startup (AppState::home). |
| `c0fb75b02` | interrupted restore retryable and non-destructive. | SHARED-BACKEND | SHARED | batch E (2026-12-07): interrupted restore is the platform runtime's `resolve`, reached from File recovery. |
| `13e26b58d` | fix: keep vertical preview file area usable under zoom (#700) | N/A-WEBVIEW | - | CSS zoom layout |
| `e551e5426` | fix: native-failure-timing artifacts survive Bash errexit (#698) | N/A-INFRA | - | native-failure-timing artifacts survive bash errexit |
| `478d40a23` | fix: retain virtualized file-list tab entry | N/A-WEBVIEW | - | DOM virtualization tab order |
| `ea256aafe` | dropping files on a bookmark moves them; folders pin. | RULE | FEATURE-NOT-PORTED | GPUI sidebar.rs has no drop handlers. Feature absent in GPUI (README Not ported / no code). |
| `5f3c50619` | CSV renders as table, bounded, malformed falls back to text. | RULE | HONOURED-TESTED | model/preview.rs:503 loads_text_markdown_csv_and_reports_binary; CSV_ROW_LIMIT domain/preview.rs:228 |
| `3c1a121ad` | open Trash location on Linux without trash:// URI. | RULE | FEATURE-NOT-PORTED | No trash view in GPUI. |
| `0f25eb710` | show frontmatter properties incl. | RULE | HONOURED-TESTED | Markdown frontmatter shows as a properties panel (domain/frontmatter.rs, scalar and list values only): tests/ui_preview.rs::markdown_frontmatter_shows_as_a_properties_panel (revert-checked); domain::frontmatter tests. |
| `9c699ba77` | video preview frame sized to need. | RULE | HONOURED-TESTED | Same rule as L:664-video-preview-resolution (batch PV-b: tests/ui_video_preview.rs a_video_opens_paused_on_its_first_frame_at_the_stage_size, fullscreen_decodes_at_the_larger_size). |
| `cbfeb3b48` | Recycle Bin open falls back. | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI (README Not ported / no code). |
| `a96550529` | unsent report text persists. | RULE | HONOURED-TESTED | batch G: as L:661; ui_report::the_text_survives_a_restart_until_it_is_sent. |
| `beeb9d157` | close menu only after copy completes. | RULE | HONOURED-UNTESTED | Paste-source selection follows `selectPasteSource` (domain/clipboard.rs `select_paste_source`, unit tested); no UI test for this commit's case. |
| `20487baaf` | fix(clipboard): await native copy before closing menu | N/A-WEBVIEW | - | Async Tauri clipboard IPC vs menu lifecycle; GPUI clipboard is in-app synchronous |
| `02d4141a1` | fix(deps): migrate to git2 0.21 APIs | N/A-INFRA | - | Dependency bump in Tauri crate |
| `b2c81b44d` | fix(deps): update lockfile for TypeScript 6 | N/A-INFRA | - | Frontend toolchain only |
| `fda3470c0` | fix(ci): attach Windows smoke tests to WebView2 | N/A-INFRA | - | CI/e2e harness plumbing |
| `6a9033b32` | large-tree walk bounded and cancellable. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/model/quick_open.rs:34 MAIN_SCAN_CAP/DEFERRED_SCAN_CAP + cancel flag; no search cache, no perf test |
| `f6691c7bf` | fix(git-graph): cancel hung network operations (#643) | RULE | HONOURED-TESTED | Batch GG2: fetch, pull and remote delete run under a fresh task id and cancel kills the child: tests/ui_git_graph_network.rs::a_cancelled_f5_fetch_skips_local_sync_and_the_next_fetch_runs, a_cancelled_pull_leaves_the_branch_and_no_undo, deleting_a_remote_branch_pushes_the_delete_and_its_cancel_keeps_the_chip. |
| `9e95a6f6a` | repo icon colour comes from theme not hardcoded. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/ui/icons.rs:49 uses theme folder token; no distinct badge colour |
| `38d13cc60` | fix: give the e2e hooks their own build flag (#457) | N/A-INFRA | - | Same fix as L:457-windows-tauri-smoke-hang. |
| `bd9ae8a79` | fix: build the smoke binary with the frontend embedded (#457) | N/A-INFRA | - | Same fix as L:457-windows-tauri-smoke-hang. |
| `41826693e` | fix: smooth zoomed image preview panning (#639) | N/A-WEBVIEW | - | Compositing/will-change; GPUI preview has no image zoom/pan |
| `b6fb3a7ba` | fullscreen preview covers window from any dock. | RULE | HONOURED-TESTED | Overlay over the whole window: tests/ui_preview.rs::fullscreen_covers_the_window_without_the_pane_chrome, per dock (revert-checked). |
| `c696032a0` | Ctrl+Home/End select first/last, even unselected. | RULE | HONOURED-TESTED | src/domain/navigation.rs:283 first_key_focuses_the_first_row; tests/ui_workspace.rs:295 arrow_keys_move_the_cursor |
| `c0ea4a86a` | drives from mount table. | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): drives from explorer-platform `files::drives::list` (mountinfo, no USER dependency; platform-tested). |
| `9e2b5747d` | fix: correct macOS context-menu placement under zoom (#627) | N/A-WEBVIEW | - | CSS zoom coordinate math in WebView |
| `7abe389c5` | slow listings back off, one pending. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_busy_folder_is_rescanned_at_most_every_two_seconds`, `domain::refresh::tests::events_during_a_rescan_leave_one_pending_refresh`, `domain::refresh::tests::slow_listings_back_off_and_a_healthy_one_restores_the_cadence`; each fails with the fix reverted. Per pane, not global per directory; the first event of a burst fixes the debounce deadline (see the module doc). Review follow-up `ad3dd4c1e`: the pending rescan after an in-flight one is guarded by `tests/ui_workspace.rs::a_change_during_a_slow_rescan_is_picked_up_after_it` (listings take fake time through `AppState::listing_latency`); a listing under 100 ms never backs off (`domain::refresh::tests::a_fast_listing_never_counts_as_slow`). |
| `9e27bbef3` | config reload follows symlink targets. | RULE | HONOURED-TESTED | Fixed in `25b49008c` (2026-12-06). Guarded by `tests/ui_settings.rs::a_symlinked_settings_json_reloads_when_its_target_changes`, `model::settings_file::watch_dir_tests::a_link_chain_adds_each_target_folder_once`; each fails with the fix reverted. |
| `1e78ac387` | fix: group AI context-menu actions (#625) | RULE | HONOURED-TESTED | Same as R:comp-18 (ui_plugins::ai_actions_share_one_submenu_and_none_sit_at_the_top_level). |
| `90ce2bb8c` | fix: refresh Miller columns after folder mutations (#623) | RULE | HONOURED-TESTED | Same rule as L:598-miller-columns-local-mutations (drops_move_into_entries_and_column_folders). |
| `f39b21d6f` | fix: focus address bar in new windows (#622) | RULE | HONOURED-TESTED | batch G: `WorkspaceView::opened` begins the address edit with the whole path selected; ui_windows ctrl_n_opens_this_folder_and_view_with_the_path_selected, typing_over_the_selection_navigates_only_the_new_window, a_late_first_listing_keeps_what_was_typed (revert-checked: three fail without it). |
| `3a907337a` | fix: consolidate Windows installation (#581) | N/A-INFRA | - | Packaging/installer scripts |
| `fed0ebea0` | fix: await pane loads during manager teardown (#614) | N/A-WEBVIEW | - | Svelte tab-manager disposal ordering; GPUI drops entities with tasks |
| `f03fc32c0` | context menu offers Copy Path. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:565 context_menu_copy_path_writes_the_clipboard |
| `7a734c62e` | fix: keep Alt+M T available from terminal focus (#618) | RULE | FEATURE-NOT-PORTED | Terminal not ported |
| `bbff4cd1d` | fix: reload bookmark and folder-view config changes (#613) | RULE | FEATURE-NOT-PORTED | batch E (2026-12-07): the shell reads neither bookmarks.json nor folder-views.json (its bookmarks live in gpui-state.json); ui_settings::only_a_settings_json_change_reloads_settings asserts those names reload nothing. |
| `7f11b38d6` | sidebar Recycle Bin gated by setting. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/ui/sidebar.rs:108 show_recycle_bin (hidden if Trash/files absent); untested |
| `ef02d3e2e` | repo flag only if git validates. | RULE | HONOURED-TESTED | Fixed in `c8d2f9181` (2026-12-06). Guarded by `tests/ui_git.rs::only_folders_git_opens_get_the_repository_icon`; each fails with the fix reverted. |
| `b59c7c76c` | new keystroke invalidates active walk. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/ui/picker.rs:145 cancel.store(true) then fresh walk; no debounce so every keystroke starts a walk |
| `af299ca80` | fix: colour Markdown preview headings (#612) | N/A-WEBVIEW | - | CSS styling of rendered markdown |
| `1716f1a07` | image fits pane without scroll, never upscaled. | RULE | HONOURED-TESTED | src/domain/preview.rs:670 images_scale_down_to_fit_and_never_up |
| `d4520600a` | fix: keep the in-flight report toast from being displaced or overlapped (#596) | RULE | HONOURED-TESTED | batch G: as L:596; ui_report::other_toasts_never_replace_the_in_flight_indicator. |
| `7e57cbe9a` | fix: close the config-autoreload revert race and harden theme resolution (#599) | RULE | HONOURED-TESTED | Same fix as L:599-config-autoreload. |
| `e33d92462` | fix: announce an in-flight issue report with a toast (#596) | RULE | HONOURED-TESTED | batch G: as L:596; ui_report::a_report_closes_at_once_announces_itself_and_names_the_issue. |
| `2442dadd9` | fix: drop the "Recent logs" section from in-app issue reports (#595) | RULE | HONOURED-TESTED | batch G: as L:595. |
| `3823962ef` | fix: upload report images through gh-image (#587) | RULE | FEATURE-NOT-PORTED | Reports not ported |
| `7324c5b0e` | fix: duplicate theme ids and dialog mount crashes no longer soft-lock the app (#585) | RULE | HONOURED-TESTED | batch L2: same fix as L:585-duplicate-theme-id-mount-crash (`tests/ui_themes.rs::a_duplicated_theme_id_lists_once_with_the_last_definition_winning`). |
| `ee9a12f75` | fix: theme-dedupe-dialog-crash-guard (#585) | RULE | HONOURED-TESTED | batch L2: same fix as L:585-duplicate-theme-id-mount-crash (`tests/ui_themes.rs::a_duplicated_theme_id_lists_once_with_the_last_definition_winning`). |
| `46b5ec8e0` | fix: lazy dialog chunk-load failure no longer soft-locks hotkeys (#584) | N/A-WEBVIEW | - | Same fix as L:584-lazy-dialog-import-softlock. |
| `76f25366c` | fix: lazy-dialog-load-failure soft-locks all hotkeys (#584) | N/A-WEBVIEW | - | Same fix as L:584-lazy-dialog-import-softlock. |
| `2789f1529` | fix: make report fallback toast opaque (#582) | N/A-WEBVIEW | - | CSS opacity |
| `6e9c930e1` | fix: let terminal apps own non-core keybindings (#583) | RULE | FEATURE-NOT-PORTED | Terminal not ported |
| `1e5beba4a` | fix: document FileChooser portal enablement (#580) | N/A-INFRA | - | Packaging documentation for Tauri app |
| `7ffa930d6` | fix: instrument preview and directory navigation failures (#572) | N/A-INFRA | - | Log instrumentation only |
| `6a098f000` | fix: prevent badge git status from taking index locks (#565) | SHARED-BACKEND | SHARED | Shared explorer-platform git_badge_status.rs test at :715; GPUI calls get_git_status_sync at src-tauri/crates/explorer-gpui/src/model/git.rs:93 |
| `4e0f394b0` | fix: preserve settings toggle dimensions (#560) | N/A-WEBVIEW | - | CSS flex |
| `1475a8f5a` | fix(ui): style bug report dialog action buttons (#561) | N/A-WEBVIEW | - | CSS styling |
| `fb97cb2b5` | fix: make crash report popup opaque (#559) | N/A-WEBVIEW | - | CSS styling |
| `b811c230d` | abandoned badge scan is cancelled. | RULE | HONOURED-TESTED | src/model/git.rs:368 a_cancelled_badge_load_is_an_error_not_a_classification; ui/pane/git.rs:42 cancel_load |
| `f9ff162d1` | HEAD line pinned to lane 0. | RULE | HONOURED-TESTED | src/domain/git_graph.rs:855 checked_out_line_is_pinned_to_lane_zero; :870 detached |
| `85312a65a` | long paths truncate on one line keeping basename. | RULE | HONOURED-TESTED | Fixed in `c8d2f9181` (2026-12-06). Guarded by `tests/ui_git_graph.rs::a_long_changed_file_path_truncates_on_one_line_keeping_its_name`; each fails with the fix reverted. |
| `7cb13215e` | shared settings.json unknown keys (settingsVersion) survive saves. | RULE | HONOURED-TESTED | src-tauri/crates/explorer-gpui/src/model/settings_file.rs:235 webview_files_load_key_by_key_and_unknown_keys_survive_saves |
| `8164a7fbe` | fix: render the git graph changed-files list in the regular app font (#499) (#536) | N/A-WEBVIEW | - | CSS font-family token |
| `46493ae07` | fix: coalesce tab-state localStorage writes off the interaction path (#481) (#535) | N/A-WEBVIEW | - | localStorage write path |
| `0feb8a951` | fix: show the tab title with a single tab when window controls are enabled (#504) (#532) | N/A-WEBVIEW | - | Custom WebView title bar; GPUI uses native titlebar (ui/mod.rs window_options) |
| `27a73b2e7` | fix: poll boundingBox in preview-pane spec (#483) | N/A-INFRA | - | Playwright spec fix |
| `589c2664d` | fix: poll boundingBox in preview-pane spec — node detaches on auto-dock re-render (#483) | N/A-INFRA | - | Playwright spec fix |
| `b8df4053b` | fix: e2e paste specs use baseURL-relative goto (#475) | N/A-INFRA | - | Playwright spec fix |
| `6c8f33bae` | fix: e2e paste specs use baseURL-relative goto instead of hardcoded :1420 (#475) | N/A-INFRA | - | Playwright spec fix |
| `308f58c2f` | fix: view-switch e2e helpers click below the last entry, not a fixed midpoint (#474) | N/A-INFRA | - | Playwright helper |
| `04ea66415` | fix: gate mock load-repos behind the mockGitCommits query param (#472) | N/A-INFRA | - | Mock/e2e-load harness |
| `0feffaecc` | Details list virtualizes rows. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/ui/pane.rs rows_scroll UniformListScrollHandle (uniform_list); no test |
| `079371db6` | fix: Details view virtualization defeated by missing flex min-height:0 (#469) | DUP | - | Same as 0feffaecc |
| `97e3383cc` | one commit in flight. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/ui/scm.rs:196 ops.lock().await serialises (queues, not rejects); shared nothing-staged guard rejects 2nd non-amend; refresh after commit |
| `ead24ecba` | fix(git): reject a nothing-staged commit instead of creating an empty one (#466) | SHARED-BACKEND | SHARED | explorer-platform git_scm.rs:614 guard; GPUI calls git_scm::commit at src-tauri/crates/explorer-gpui/src/model/git.rs:287 |
| `c2802e606` | fix: enable git-root tab decoration by default — git icon on repo tabs (#471) | RULE | FEATURE-NOT-PORTED | GPUI tab titles (domain/paths.rs tab_title) have no git-root decoration |
| `a9327bef4` | fix: default the git-repo tab-title decoration on (#471) | DUP | - | Same as c2802e606 |
| `3f6b61ed4` | fix: PR details dropdown shows body + comments; Open-on-GitHub beside title; branch row removed (#468) | RULE | HONOURED-TESTED | Batch GG2: the PR dropdown shows body and comments with the GitHub link on the title row and no branch row: tests/ui_git_graph_pr.rs::the_dropdown_shows_the_conversation_and_the_tokenless_fallback, open_on_github_opens_the_pr_page_and_no_branch_row_is_shown. |
| `ad131aeb7` | fix: trim leading blank line from git graph commit messages (#464) | SHARED-BACKEND | SHARED | explorer-platform git_history.rs:300 message.trim_start(); GPUI uses git_history via src/model/git_graph.rs:15 |
| `da31e0a88` | fix: trim leading blank line from git graph commit messages (#464) | DUP | - | Same as ad131aeb7 |
| `247168769` | fix: mac_install.sh builds from source locally instead of downloading a release DMG (#462) | N/A-INFRA | - | Install script |
| `c302f0c5d` | fix: mac_install.sh builds from source instead of downloading a release (#462) | N/A-INFRA | - | Install script |
| `c6e6a2c3a` | fix: git graph background now matches explorer pane surface (#450) | N/A-WEBVIEW | - | CSS surface |
| `b14241e6d` | fix: git graph paints no own background — host explorer pane surface shows through (#450) | N/A-WEBVIEW | - | CSS surface |
| `0f4a34bc2` | fix: e2e-tauri cross-spec localStorage contamination — reset restored graph state in helpers (#447) | N/A-INFRA | - | Native e2e harness |
| `7232f77b7` | post-mutation load never adopts older scan. | RULE | HONOURED-TESTED | src/model/git.rs:374 stale_badge_loads_never_land; ScmState tickets git.rs:211; no summary cache/dedup |
| `52bad18f9` | only checked-out branch highlighted. | RULE | HONOURED-TESTED | src/domain/git_graph.rs:1123 ref_chips_group_tracking_remotes_and_mark_only_the_checked_out_branch; graph cache not ported |
| `7c747ee83` | fix: quickopen downvote focus-trap and keyboard regressions, modal focusable query (#438) | RULE | HONOURED-TESTED | batch ST: `ui_workspace::the_downvote_button_leaves_the_keyboard_in_quick_open` (after a click on the downvote button the arrows, typing, Ctrl+Delete and Escape still work), `quick_open_downvotes_drop_a_result_from_the_recent_list` |
| `86e785922` | one reload path never drops mid-load requests; F5 owned by graph; stash-aware paging. | RULE | HONOURED-TESTED | tests/ui_git_graph.rs:527 an_external_commit_refreshes_the_open_graph, :793 f5_fetches, model/git_graph.rs:772 paging |
| `34661a8a2` | fix: island/SCM panel layout — docked SCM, per-pane visibility, single miller columns (#434) | N/A-WEBVIEW | - | Island/Mica layout mode is WebView CSS architecture |
| `feeb7a289` | fix: memory leak sweep — dispose per-pane scm stores, panel-resize listeners, tab focus listener, breadcrumb timer (#439) | N/A-WEBVIEW | - | Svelte store/DOM listener leaks |
| `00a02b13f` | fix: classify USB hard drives as removable, not fixed (#430) | RULE | FEATURE-NOT-PORTED | GPUI paths are Unix-only; no Windows drive enumeration |
| `35c642de2` | fix: delegate all WSL git to native git, dedup fetches, hold loading state (#425, #426) | RULE | HONOURED-UNTESTED | Same fix as L:426-git-status-cancellation. |
| `411486345` | exact name in deferred dir not penalised. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/model/quick_open.rs:69 !eq_ignore_ascii_case(query); untested |
| `4fa434de8` | fix: pin navigator.platform so mock-based tests pass on Windows dev machines (#428) | N/A-INFRA | - | Playwright harness |
| `c98441bad` | fix: quickfind WSL deep folders - use wsl.exe --exec for find delegation (#423) | RULE | FEATURE-NOT-PORTED | WSL not supported in GPUI |
| `1e956c081` | fix: refresh 'when' guard tolerates tabs without panes (#417) | N/A-WEBVIEW | - | WebView command-registry guard on tab state |
| `d2b9c5886` | fix: fillet stroke ring gets a solid 1px core (#410) | N/A-WEBVIEW | - | CSS rendering |
| `dce5ae6f0` | fix: re-assert webview focus on window activation so shortcuts work (#415) | N/A-WEBVIEW | - | WebView focus quirk; native window focus managed by GPUI |
| `f46ac7c66` | launcher cwd not a start dir. | RULE | HONOURED-UNTESTED | src-tauri/crates/explorer-gpui/src/ui/mod.rs:100 start = CLI arg else home; cwd never used |
| `f79c12042` | fix: Quick Open delegates WSL UNC walks to the distro's find (#414) | RULE | FEATURE-NOT-PORTED | WSL not supported in GPUI |
| `144b5f87f` | graph F5 shows refresh feedback. | RULE | HONOURED-TESTED | tests/ui_git_graph.rs:793 f5_fetches_every_remote_then_reloads asserts Refreshing/Fetched toasts |
| `8d0ff5825` | fix: clipboard read failures surface readably and only when they matter (#401) | RULE | HONOURED-TESTED | A failed clipboard read is reported when nothing pastes: tests/ui_clipboard.rs::an_unreadable_clipboard_is_reported_when_nothing_pastes. |
| `eda51e541` | fix: terminal counter-zooms so xterm selection aligns under app zoom (#419) | N/A-WEBVIEW | - | xterm.js under CSS zoom |
| `1a526c2e2` | fix: terminal keeps primary-modifier clipboard combos on mac (#403) | RULE | FEATURE-NOT-PORTED | Terminal not ported |
| `6ee2fdb60` | fix: terminal cd sync speaks the spawned shell's dialect (#409, #418) | RULE | FEATURE-NOT-PORTED | Terminal not ported |
| `c4f973878` | fix: SCM rows with empty diffs dropped; diffs survive poll refreshes (#395, #396) | SHARED-BACKEND | SHARED | explorer-platform git_scm.rs:317 filter; GPUI calls git_scm::collect_status at src-tauri/crates/explorer-gpui/src/model/git.rs:174 |
| `3c49a9814` | build dirs deferred not skipped. | RULE | HONOURED-TESTED | src/model/quick_open.rs:249 finds_matches_and_skips_hidden_and_vcs_dirs asserts node_modules hit ranks below primary |
| `9d98a9834` | fix: SCM panel no longer invents modified files on Windows (#392) | SHARED-BACKEND | SHARED | explorer-platform git_scm.rs:326 filemode handling; GPUI scm uses git_scm at src-tauri/crates/explorer-gpui/src/model/git.rs:174 |
| `938a54c58` | fix: fullscreen preview stays opaque in island/Mica mode (#391) | N/A-WEBVIEW | - | Mica/island CSS backdrop |
| `b6064b392` | fix: sidebar SCM diffs reach the preview pane (#386) | RULE | HONOURED-TESTED | batch G: SCM rows open their diff in the preview pane; ui_scm::a_clicked_row_shows_its_diff_until_the_explorer_selects (revert-checked). |
| `0bda1c4b4` | cwd direct children always findable. | RULE | HONOURED-TESTED | src/model/quick_open.rs:274 exact_names_and_frecency_rank_first finds root README.md at depth 1 |
| `baaf15ef9` | repo edits refresh SCM/badges live. | RULE | HONOURED-TESTED | src/model/watch.rs:168 repo_watch_reports_an_edit_in_a_subfolder; tests/ui_git.rs:253 a_change_anywhere_in_the_repo_refreshes_the_badges; UNC polling n/a on Unix |
| `87aa3b6f4` | fix: stretched merge edges cross out of the child dot immediately (#390) | RULE | HONOURED-TESTED | Ported in `domain::git_graph::stretched_edge` + `ui/git_graph.rs` (`lanes_canvas`/`expanded_lanes_canvas`); tested in `domain::git_graph::tests::stretched_merge_edges_cross_out_of_child_dot_immediately` and `tests/ui_git_graph.rs::inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`. |
| `8156aee6c` | fix: let Windows Mica/Acrylic show through the islands (#382) | N/A-WEBVIEW | - | WebView transparency/backdrop |
| `a2907cad6` | fix: fullscreen preview clipped to the preview island on Windows (#379) | N/A-WEBVIEW | - | CSS containing block |
| `8ab1d9886` | WSL folders open terminal via wsl.exe. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI (README Not ported). |
| `5c6519675` | SCM rows scoped to browsed folder, separator-tolerant. | RULE | HONOURED-TESTED | domain/git.rs:370 rows_in_dir_scopes_to_the_browsed_folder (POSIX only; GPUI paths are wire strings, Unix-only). |
| `261efaed0` | terminal Ctrl+C copies when selection. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `72eb4bab6` | injected cd echoes must not navigate pane. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `34f6e2730` | open graph follows pane dir, closes outside repo. | RULE | HONOURED-TESTED | Fixed in `c8d2f9181` (2026-12-06). Guarded by `tests/ui_git_graph.rs::the_open_graph_follows_the_pane_to_another_repository_or_closes`; each fails with the fix reverted. |
| `3f9a10c16` | external repo changes reload open graph. | RULE | HONOURED-TESTED | tests/ui_git_graph.rs:527 an_external_commit_refreshes_the_open_graph |
| `ce96adea0` | fix: emit repo roots without trailing separator as cache keys (#369) | SHARED-BACKEND | SHARED | explorer_platform::git_common::workdir_key; GPUI model/git.rs:12,64 uses it. |
| `df1540039` | first-parent edge keeps child colour; fresh colour for uncoloured tip. | RULE | HONOURED-TESTED | domain/git_graph.rs:930 uncoloured_tip_joining_an_existing_branch_gets_its_own_colour; code :168 (#368). |
| `74bf4ff38` | fix: render tab fillets in floating islands mode (#361) | N/A-WEBVIEW | - | CSS tab fillet rendering. |
| `1dfbd99e6` | fix: align fillet stroke ring with tab and baseline hairlines (#360) | N/A-WEBVIEW | - | CSS/SVG tab fillet visual. |
| `e0f9371ed` | fix: tighten padding around tab close button (#363) | N/A-WEBVIEW | - | Pure CSS spacing of WebView tab bar. |
| `79a30a301` | fix: website version 1.3.3 (#358) | N/A-INFRA | - | Website version string. |
| `1b82cf556` | fix: macOS icon matches Square-logo framing (#354) | N/A-INFRA | - | Tauri app icon asset. |
| `f68f93af0` | fix: hardcode /Applications in cask caveat (#353) | N/A-INFRA | - | Packaging text. |
| `b90145ade` | fix: correct macOS quarantine guidance — --no-quarantine no longer exists (#352) | N/A-INFRA | - | Packaging docs. |
| `79d71dbb5` | fix: macOS Gatekeeper guidance — 'damaged' dialog, --no-quarantine (#351) | N/A-INFRA | - | Packaging docs. |
| `335a436c7` | fix: website version 1.3.2 (#350) | N/A-INFRA | - | Website version string. |
| `b21a59cf9` | fix: bump stale hardcoded website version 1.1.0 -> 1.3.1 (#323) | N/A-INFRA | - | Website version string. |
| `7868c323d` | fix: guard Tauri listen() outside Tauri + install crash capture at client entry (#325) | N/A-WEBVIEW | - | Tauri IPC/browser-mock only. |
| `1d4d615c8` | fix: clippy ptr_arg — take &Path instead of &PathBuf in run_seedvr_upscale (#324) | N/A-INFRA | - | Lint-only. |
| `d84286933` | fix: cargo fmt — align with rustfmt 1.8.0 stable (#322) | N/A-INFRA | - | Formatting-only. |
| `f40004d61` | archive extraction caps total declared bytes. | RULE | FEATURE-NOT-PORTED | GPUI has no archive extract (ZIP preview lists only); markdown via TextView. |
| `9757de1ba` | OS clipboard failures show reason. | RULE | HONOURED-TESTED | A Cut the platform refuses is reported and nothing dims: tests/ui_clipboard.rs::a_refused_cut_is_reported_and_nothing_is_dimmed. |
| `4eaddf59f` | fix: SCM row action icons as SVGs with a visible hover pill (#270) | N/A-WEBVIEW | - | CSS/SVG styling. |
| `5d8c98cae` | fix: custom translucent ghost for single-file drags too (#269) | N/A-WEBVIEW | - | DOM drag-image styling. |
| `4ab4dbac1` | fix: multi-file drag ghost opacity lowered to 0.6 (#269) | N/A-WEBVIEW | - | DOM drag-image styling. |
| `ecad14ee7` | fix: active tab side hairlines end at the fillet tangent point (#268) | N/A-WEBVIEW | - | CSS tab visuals. |
| `305772604` | cwd sync must not race tab switches. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `3b3f87747` | fix: multi-file drag ghost shows a fanned stack with a count badge (#258) | N/A-WEBVIEW | - | DOM drag-image visual. |
| `4e18cba6c` | fix: taller folder silhouette so tile folders match thumbnail size (#264) | N/A-WEBVIEW | - | SVG icon styling. |
| `bbca17c4a` | fix: terminal repaints on theme switch under WebKitGTK (#261) | N/A-WEBVIEW | - | WebKitGTK repaint workaround. |
| `1f266798c` | fix: git graph context menu opaque + one-click reopen on other commits (#263) | N/A-WEBVIEW | - | DOM/CSS menu behaviour; GPUI uses popup menus. |
| `c2c582d3d` | app Ctrl shortcuts beat shell in terminal. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `48ea0feac` | inline create editor visible in all three views. | RULE | HONOURED-UNTESTED | ui/pane.rs:741 shared inline editor; tests/ui_workspace.rs:375 covers one view only. |
| `4c20710e3` | fix: hairline border traces the active tab's fillet curves (#262) | N/A-WEBVIEW | - | CSS tab visuals. |
| `8ace34fc8` | fix: cache-hit thumbnails paint full-res immediately, no pixelated fade (#259) | N/A-WEBVIEW | - | DOM img fade; GPUI has no thumbnails. |
| `4775306ed` | fix: recover multi-file drops from WebKitGTK's flattened uri-list (#253) | N/A-WEBVIEW | - | WebKitGTK DataTransfer quirk; GPUI gets ExternalPaths vec (ui/pane.rs:1717). |
| `d0ae8be76` | fix: website file-table column priorities and popup-safe downloads (#254) | N/A-INFRA | - | Website. |
| `d66fce459` | loaded thumbnails persist across layout changes. | RULE | HONOURED-UNTESTED | The cache is an app-global keyed by path and version (ui/thumbnails.rs), so a re-laid-out or re-created tile finds its bitmap. |
| `fdf7d29b2` | Super+Alt split defaults must fire on Linux. | RULE | HONOURED-UNTESTED | GPUI keystroke cmd-alt-l etc. native (domain/commands.rs:538-562); no Linux Super test. |
| `01cb5cd86` | fix: drive letter renders as a normal breadcrumb after the usb icon (#252) | N/A-WEBVIEW | - | Visual styling of Windows drive anchor. |
| `8b8877fc0` | fix: active tab and fillets composite opaquely over background-solid (#243) | N/A-WEBVIEW | - | CSS compositing. |
| `c8b067d96` | fix: theme commits apply first try; terminal follows the painted theme (#251, #164) | N/A-WEBVIEW | - | ThemePicker/Svelte state sync; GPUI has light/dark only. |
| `ade07b3ca` | external URLs host-pinned. | RULE | HONOURED-UNTESTED | batch G: the app's fallback opener refuses anything but https://github.com/ (`ui::report::app_opener`, `update_check::is_github_url`); tests use a recording opener. |
| `1d503adc1` | dir-into-itself refused even if canonicalize fails. | RULE | HONOURED-UNTESTED | model/fs_ops.rs:228 dest.starts_with(source) is checked lexically first; no test for the failure path. |
| `ba0bcff2b` | extraction rejects escaping/symlink entries. | RULE | FEATURE-NOT-PORTED | GPUI has no extract; only ZIP preview listing. |
| `1bc42db42` | loading not cleared by sibling fetch. | RULE | HONOURED-UNTESTED | model/git.rs:20-45 ticket model, stale ticket cannot clear pending. |
| `cdc1655ac` | fix: app shortcuts take precedence over the shell while terminal focused (#249) | RULE | FEATURE-NOT-PORTED | DUP-ish of c2c582d3d. No terminal in GPUI. |
| `d61d9c11b` | Alt+M T toggles terminal. | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `709551b0e` | fix: remove redundant repo-path header from git graph (#245) | N/A-WEBVIEW | - | Visual layout tweak. |
| `fa5efb6f7` | fix: folder drop-target highlight no longer blinks while dragging over it (#242) | N/A-WEBVIEW | - | DOM dragenter/leave ordering. |
| `badb4983c` | fix: marquee coordinate conversions use standardized CSS zoom on every engine (#241) | N/A-WEBVIEW | - | Engine CSS zoom behaviour; no marquee in GPUI. |
| `57d91c031` | split defaults cmd-alt-p/l/;/'. | RULE | HONOURED-UNTESTED | domain/commands.rs:538-562 match. |
| `44f4140c9` | fix: Alt+M T opens the integrated terminal panel when the option is enabled (#237) | RULE | HONOURED-TESTED | Open Terminal Here toggles the integrated panel when it is enabled and opens the user's terminal when it is off (ui_terminal suite; ui_workspace::open_in_terminal_starts_the_users_terminal_at_the_folder). |
| `4b087d270` | fullscreen image centred, pan and cursor-anchored zoom. | RULE | HONOURED-TESTED | Fullscreen images zoom about the centre or the cursor, pan by drag or arrows, and show the zoom readout (domain/image_zoom.rs): tests/ui_preview.rs::a_fullscreen_image_zooms_and_pans. |
| `61b66e823` | fix: tab strip blends seamlessly with the titlebar; unfocused tabs get a visible fill (#238) | N/A-WEBVIEW | - | CSS styling. |
| `539feaf1d` | fix: unfocused tab hover is an inset pill that respects the active tab's fillet (#235) | RULE | HONOURED-TESTED | As A:192: tests/ui_tabs.rs hovering_an_inactive_tab_shows_only_its_pill. |
| `dfb6aeb0a` | fix: remove entrance fades from palette-style surfaces — legible in ~27ms instead of ~150ms (#234) | N/A-WEBVIEW | - | CSS transitions on Svelte modals. |
| `96d21afcd` | fix: cache home directory app-wide so address bar renders its final form on first paint (#233) | N/A-WEBVIEW | - | IPC latency flash. |
| `75216e104` | fix: shortcut cheatsheet badges use theme tokens instead of undefined vars (#240) | N/A-WEBVIEW | - | CSS variable typo. |
| `046526fcf` | long edge keeps lane, crosses at destination. | RULE | HONOURED-TESTED | domain/git_graph.rs:993 a_long_edge_keeps_its_lane_and_crosses_only_at_its_destination |
| `376db103f` | fix: git graph edges stay parallel and cross at the destination (#232) | RULE | HONOURED-TESTED | DUP of 046526fcf. domain/git_graph.rs:993 a_long_edge_keeps_its_lane_and_crosses_only_at_its_destination |
| `b514d3089` | fix: website download links, larger preview, guided feature tour (#230) | N/A-INFRA | - | Website. |
| `e916e7e64` | fix: multi-pane amendments — titlebar tabs, per-pane miller, surface hotkeys, workspace picker (#229) | RULE | HONOURED-TESTED | Per-pane Miller: tests/ui_miller.rs the_choice_is_per_pane_and_new_panes_inherit_it. The titlebar tabs and surface hotkeys are covered elsewhere; the workspace picker is not ported. |
| `7c908162e` | fix: git graph VSCode layout, engine-correct zoom menus, diff highlighting, SCM placement (#227) | N/A-WEBVIEW | - | Engine zoom/layout; syntax highlighting not in GPUI. |
| `ae0bf3c5b` | fix: git graph polish — zoomed menus, inline commit details + file diffs, Ctrl+Alt+G (#221) | RULE | HONOURED-TESTED | Ported inline commit details, monospace per-file diffs, and anchored zoomed menus in `ui/git_graph/{detail.rs,menus.rs}`; tested in `tests/ui_git_graph.rs::inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`, `long_file_names_stay_single_line_at_wide_and_narrow_windows`, `ctrl_alt_g_toggles_the_graph`. |
| `316e8d8b8` | fix: mobile preview overlay covered all but one explorer row (#218) | N/A-INFRA | - | Website. |
| `377cdd833` | fix: security audit Tier 2 — nano-banana injection surface, asset denies, plugin docs (#209) | RULE | HONOURED-UNTESTED | The injection surface is the shared explorer_platform::nano_banana (staged neutral names, --allowed-tools edit_image); the shell passes the prompt as request data only. |
| `9e0a71f9c` | bound image decode dims/alloc. | RULE | UNCLEAR | ui/preview.rs:563 img(path) no explicit limits (model/preview.rs:275 reads header only). Resolve: preview a huge-dimension PNG. |
| `c4ffc6254` | fix: mod palette landed inside portal's cfg gate, breaking non-Linux builds (#204) | N/A-INFRA | - | Tauri crate build gating. |
| `b7e53d755` | fix: terminal opened blank when the prompt raced listener registration (#201) | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `70d244b1f` | fix: harden terminal smoke against PTY-init races (#199) | N/A-INFRA | - | Test harness. |
| `b75bcc31f` | fix: platform-specific asset-protocol scopes — macOS boot crash (#194) | N/A-WEBVIEW | - | Tauri conf asset protocol. |
| `41442cc4f` | fix: CI hardening — perf noise floor, deracing tests (#189) | N/A-INFRA | - | CI/test. |
| `b682a6dfc` | config JSON written 0600. | RULE | HONOURED-TESTED | Already honoured when re-checked on 2026-12-06: `write_atomic` creates the temp file 0600 and keeps the mode. Guarded by `model::settings_file::tests::saves_leave_the_file_owner_only_and_no_temp_behind`, which fails when both the open mode and `set_permissions` are reverted. The 2026-12-05 evidence was stale. |
| `b686b6617` | fix: more prominent tab fillets — 14px radius (#157) | N/A-WEBVIEW | - | CSS. |
| `80a841f83` | large transfers stream with byte progress and mid-file cancel. | SHARED-BACKEND | SHARED | batch E (2026-12-07): byte progress and mid-file cancel are the platform copier's (`ProgressTracker` with the session's cancellation flag); the jobs panel shows the bytes (untested headlessly). |
| `b31b0b3e5` | fix: fillets truly fuse the active tab into the pane (#157) | N/A-WEBVIEW | - | CSS. |
| `9c4a90d94` | fix: perf-check must use the perf vitest config (#170) | N/A-INFRA | - | Test config. |
| `a04284eb3` | validate persisted tab state. | RULE | HONOURED-TESTED | ui_windows::a_tab_showing_the_commit_graph_keeps_it_through_tear_off_and_reopen (a closed graph tab reopens as a graph), model::store::tests::a_malformed_session_opens_fresh_and_keeps_the_store (v2 validation: a session without tab arrays restores nothing and keeps the store); both mutation-checked. View keying (another repository gets a new GitGraphView) was already covered before batch W2 by ui_git_graph::the_open_graph_follows_the_pane_to_another_repository_or_closes, which reverting batch W2 does not fail |
| `e4276bb70` | fix: run perf benches isolated from the unit suite (#147) | N/A-INFRA | - | Test config. |
| `66cb44fa7` | fix: run perf benches isolated from the unit suite (#147) | N/A-INFRA | - | Test config. |
| `472672bbe` | stage-from-diff follows file across index. | RULE | HONOURED-TESTED | batch SC: Stage from the diff follows the file to its staged diff, Unstage back, Discard closes; ui_scm_actions::the_diff_follows_its_file_through_stage_unstage_and_discard (revert-checked). |
| `4ec00e9d7` | fix: macOS clipboard image paste (#162) | SHARED-BACKEND | SHARED | Platform clipboard backend. |
| `703ec8222` | native drag-out URIs percent-encoded. | RULE | FEATURE-NOT-PORTED | GPUI has in-app EntryDrag only, no drag-out. |
| `044673a8f` | fix: terminal/plugin hardening batch (#154) | RULE | FEATURE-NOT-PORTED | No terminal or plugins in GPUI. |
| `56e630899` | fix: guard virtual scheme:// paths out of real-fs operations (#152) | RULE | HONOURED-TESTED | 2026-12-07: AI Organize never offers a `scheme://` location (domain::ai_suggest candidates_skip_the_files_folder_duplicates_and_virtual_locations). Plugin menu actions are also left out of the Recycle Bin (ui::menus::MenuModel::of), a half no test covers. |
| `9d3e44b35` | fix: list-view marquee E2E used the wrong background point (#130) | N/A-INFRA | - | Test only. |
| `a970be650` | fix: multi-item drag-and-drop is one undoable operation (#163) | RULE | HONOURED-TESTED | batch E (2026-12-07): ui_history::one_undo_reverts_a_multi_item_drop. |
| `9a92b0bf7` | fix: mock-invoke coverage for 8 unmocked commands (#117) | N/A-WEBVIEW | - | mock-invoke only. |
| `b67e9f864` | fix: USB drive anchor shows icon then letter, not letter-in-icon (#159) | N/A-WEBVIEW | - | Visual styling. |
| `feefb3084` | fix: hide desktop.ini (and Thumbs.db) by default (#160) | SHARED-BACKEND | SHARED | explorer_core dir_arena.rs:819 hidden names; GPUI lists via PaneModel. |
| `304b53b65` | fix: Windows cd sync sent a corrupting Ctrl+U prefix (#150) | RULE | FEATURE-NOT-PORTED | No terminal in GPUI. |
| `f57df1adb` | fix: plugin enable/disable race leaving a disabled plugin active (#151) | RULE | HONOURED-UNTESTED | 2026-12-07: package actions run one at a time (ui::plugins_dialog busy gate); built-in switches apply synchronously, so the last request wins. No test observes an overlap (the in-memory catalogue answers at once). |
| `434b54306` | fix: don't resurrect a cleared Gemini API key (#153) | RULE | HONOURED-TESTED | 2026-12-07: keys are write-only through the host service and the draft is replaced by its answer; a save after Clear keeps the credential cleared (ui_language_models::an_api_key_is_write_only_and_cleared_from_its_field). |
| `57613bf34` | no lock().unwrap() on std Mutex. | RULE | HONOURED-UNTESTED | GPUI non-test code only uses futures::lock::Mutex (scm.rs:43, app_state.rs:40, git_graph.rs:122), no poisoning. |
| `86e4ea339` | fix: align git status types with backend enum (#111) | N/A-WEBVIEW | - | IPC serialization type alignment; GPUI uses the Rust enum directly. |
| `2b1b7bd73` | fix: remove screenshot-writing E2E specs (#121) | N/A-INFRA | - | Test-harness plumbing. |
| `730108bc6` | fix: slim the folder-preview flap so photos fill the folder (#148) | N/A-WEBVIEW | - | Svelte/CSS folder thumbnail geometry; thumbnails not in GPUI. |
| `e8cd6ef3f` | fix: enlarge folder-preview photos to fill the pocket (#148) | N/A-WEBVIEW | - | CSS visual styling. |
| `de2ded2bd` | fix: match folder-preview thumbnail size to plain folder icons (#148) | N/A-WEBVIEW | - | CSS visual styling. |
| `e58fd6e70` | fix: run perf benches isolated from the unit suite (#147) | N/A-INFRA | - | vitest config plumbing. |
| `aee702ed8` | fix(warm-window): activated windows are real windows — registry-tracked lifecycle (#131) | N/A-WEBVIEW | - | Warm pool of pre-created WebView windows; no native equivalent. |
| `b38ea729e` | colliding tab titles read "name · parent". | RULE | HONOURED-TESTED | src-tauri/crates/explorer-gpui/src/domain/paths.rs:291 tab_titles_disambiguate_collisions_only |
| `323d540d6` | fix(rename): even out the list/details box padding for short names | N/A-WEBVIEW | - | CSS layout of rename input. |
| `70262a451` | fix(rename): hug the text — lower the list/details min width | N/A-WEBVIEW | - | CSS layout of rename input. |
| `a24db7e2e` | fix(rename): content-size the list/details box (snug for short names) | N/A-WEBVIEW | - | CSS layout of rename input. |
| `a0da99e2f` | fix(list): stop long names and the rename box from shifting other columns | N/A-WEBVIEW | - | CSS layout shift; GPUI lays out rows explicitly. |
| `6369ecff5` | fix(rename): narrower tiles box that wraps, nudged in from the pane edge | N/A-WEBVIEW | - | CSS layout of rename input. |
| `2d2927f08` | fix(rename): cap list/details box width; add no-shift + click-away e2e tests | N/A-WEBVIEW | - | CSS layout of rename input. |
| `b38cd2e3e` | fix(rename): content-sized rename boxes; wide tiles box without the stray accent line | N/A-WEBVIEW | - | CSS layout of rename input. |
| `a64a65e19` | fix(linux): drop Windows backslash asset-scope globs that crash the Linux build | N/A-INFRA | - | Tauri config/packaging. |
| `4bf441b63` | plain navigation must not feed frecency/Recent. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::a_file_action_ranks_its_folder`; each fails with the fix reverted. |
| `ecf6c33c2` | fix(explorer): up-one-level shouldn't auto-enter single subfolder | RULE | FEATURE-NOT-PORTED | Auto-enter single subfolder setting absent from GPUI (no auto-enter code in src/); up cannot bounce back. |
| `052f796ce` | fix(icons): move WSL Tux to the address-bar anchor, not the file list | N/A-WEBVIEW | - | Svelte icon placement; WSL paths not in GPUI. |
| `6d8ead01f` | fix(windows): allow deleting files on WSL/UNC paths | RULE | FEATURE-NOT-PORTED | GPUI paths are Unix-only (README known limitations); UNC/WSL delete unsupported. |
| `3527762c7` | fix(explorer): reword drive-removed message; skip auto-enter from breadcrumbs | RULE | FEATURE-NOT-PORTED | Auto-enter single subfolder absent in GPUI; breadcrumb jumps never descend. |
| `aebf309f7` | one canonical path spelling for keys. | RULE | FEATURE-NOT-PORTED | GPUI domain/paths.rs Unix-only; Windows not supported yet. |
| `c7af136e4` | fix(windows): gate context-menu zoom fix to the Chromium engine | N/A-WEBVIEW | - | CSS zoom coordinate quirk of WebView engines. |
| `ed335689d` | fix(windows): batch of explorer UX fixes | RULE | FEATURE-NOT-PORTED | Windows-only batch; GPUI has no Windows path or drive-poll support yet. |
| `ba7810715` | spawned CLIs must not flash consoles on Windows. | RULE | FEATURE-NOT-PORTED | GPUI has no Windows port yet. |
| `24d42625b` | fix(windows): make folder thumbnail photo prominent and clearly in the folder | N/A-WEBVIEW | - | CSS visual styling. |
| `a284dfade` | fix(windows): ffmpeg discovery (winget glob + FFmpeg-path setting) + folder thumbnail tab visible | RULE | HONOURED-TESTED | The FFmpeg-path setting names the decoder for previews and thumbnails; discovery (winget glob) is the platform's ffmpeg_path (batch PV-b: tests/ui_video_preview.rs the_ffmpeg_path_setting_names_the_decoder). |
| `4d8236623` | fix(windows): folder thumbnail uses theme folder colour + fullscreen image centred | N/A-WEBVIEW | - | CSS visual styling. |
| `dac13840a` | fix(windows): round-2 feedback — folder icon, fullscreen symmetry, ffmpeg detection, pointer-based tab drag | N/A-WEBVIEW | - | Mostly CSS/pointer-drag workaround for HTML5 DnD on WebView2. |
| `8f9e017a0` | fix(windows): address feedback — terminal cwd, fullscreen zoom, folder-in-icon, audio thumbs, miller hidden, GDrive label, cross-window tabs | RULE | FEATURE-NOT-PORTED | Its Miller hidden-folder part is honoured (tests/ui_miller.rs hidden_folders_follow_the_hidden_setting); terminal, audio thumbnails and the GDrive label are not in GPUI. |
| `7e8f89040` | Windows system folders hidden unless show-hidden. | RULE | FEATURE-NOT-PORTED | explorer-core dir_arena.rs:826 hides only dotfiles and ~$; Windows not a GPUI target yet. |
| `e58646211` | Esc in filter bar closes it and restores list. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:704 filter_bar_narrows_and_escape_restores |
| `a7d99389d` | fix(windows): use theme card colour for backdrop islands (not flat black) | N/A-WEBVIEW | - | CSS surface colours over native backdrop. |
| `6493a8de4` | fix(windows): keep normal surface colours under Mica/Acrylic | N/A-WEBVIEW | - | CSS transparency handling. |
| `20d117870` | fix(windows): control Acrylic strength via CSS tint (slider now works) | N/A-WEBVIEW | - | CSS tint workaround. |
| `4976d65d9` | fix(windows): tint Acrylic backdrop, apply live, clarify Mica vs Acrylic | N/A-WEBVIEW | - | CSS tint of WebView backdrop. |
| `bb59cb2bb` | fix(windows): system-clipboard paste, follow .lnk shortcuts, rounded new windows | SHARED-BACKEND | SHARED | Platform clipboard backend. |
| `393359df6` | fix(windows): revert image open to plain opener; re-embed icon on change | N/A-INFRA | - | Build/packaging of Tauri app. |
| `4a5e80e01` | fix(windows): image viewer folder navigation + larger taskbar icon | N/A-INFRA | - | Icon asset generation and Tauri opener config. |
| `b76e26494` | spawned CLIs (git) must not flash consoles on Windows. | RULE | FEATURE-NOT-PORTED | GPUI has no Windows port yet. |
| `11ce212e4` | fix(windows): manual hide failed due to mixed path separators | RULE | FEATURE-NOT-PORTED | Manual hide not in GPUI and paths Unix-only. |
| `51b75c1af` | fix(windows dnd): separator-agnostic path equality for no-op drops | RULE | FEATURE-NOT-PORTED | GPUI uses native PathBuf comparison (ui/pane.rs:1722), Unix-only; Windows not ported. |
| `0bd82f8a3` | drop onto source's own folder/itself is a no-op. | RULE | HONOURED-TESTED | model/fs_ops.rs `drop_sources` skips a folder dropped onto itself or a descendant, silently, and the rest proceed; plan_paste makes a move into the source's own folder a no-op (no conflict dialog). Ctrl-copy into its own folder duplicates (" - Copy"), as the Linux WebView path and OS file managers do; the WebView's Windows/macOS pointer drag skips it. tests/ui_peek.rs drops_into_an_items_own_folder_or_below_itself_follow_the_webview, fs_ops.rs drops_skip_only_folders_dropped_into_themselves_or_below (fail with the filter reverted). |
| `db45aab5e` | fix(windows): drive in-app DnD via mouse pointer-drag (not HTML5/OLE) | N/A-WEBVIEW | - | HTML5/OLE DnD workaround in WebView2. |
| `6bc212268` | fix(windows): use HTML5 DnD for in-app drag-and-drop | N/A-WEBVIEW | - | WebView DnD API choice. |
| `03cea04e8` | fix(windows): resolve deferred Windows issues + marquee zoom offset | RULE | FEATURE-NOT-PORTED | Windows batch (UNC, wallpaper, clipboard, marquee); GPUI Unix-only, no marquee. |
| `25d5bb845` | own mutations refresh the listing without watcher/F5. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:412 copy_paste_duplicates_in_place_and_into_folders (ManualWatcher, yet pasted item listed+selected). |
| `fe0b0db92` | fix(release): unbreak macOS + Linux release builds | N/A-INFRA | - | Release pipeline. |
| `d86ee831c` | fix(ci): satisfy clippy 1.96 unnecessary_sort_by in search.rs | N/A-INFRA | - | Lint-only change. |
| `a8fea62a9` | fix(tiles): comfortable floating rename box instead of cramped two-line scroll | N/A-WEBVIEW | - | CSS layout of rename input. |
| `b3d087495` | re-render under stationary cursor must not steal selection. | RULE | HONOURED-UNTESTED | picker.rs rows only on_click (picker.rs:324), no hover-select; new query resets selected=0 (picker.rs:124). |
| `09f5cf017` | fix(build): align tauri crate (2.11.0) with @tauri-apps/api 2.11 | N/A-INFRA | - | Dependency alignment. |
| `8575bd8ad` | settings Esc clears filter then closes; each pane owns its menu (pane.rs:1753). | RULE | HONOURED-TESTED | tests/ui_settings.rs:257 the_palette_command_opens_settings_and_escape_clears_the_filter_then_closes |
| `a185f4ef8` | dismissing conflict dialog = Cancel, never silent overwrite. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:455 a_cut_keeps_only_unmoved_items_and_dismissing_the_prompt_cancels |
| `bd4ada48b` | one drop handled once. | RULE | HONOURED-UNTESTED | ui/pane.rs:1199 folder-row on_drop and pane on_drop (1722); gpui div.rs drop listener does cx.active_drag.take(), so only the deepest fires. No DnD test. |
| `9e79cd049` | rapid A to B applies latest load only. | RULE | HONOURED-TESTED | src/model/pane.rs:613 stale_scans_are_ignored (ticketed apply_load, pane.rs:203) |
| `fc7740af1` | fuzzy scorer survives case-folding length changes, long candidates stay >0. | RULE | HONOURED-TESTED | src/domain/fuzzy.rs:172 unicode_does_not_misalign and :179 very_long_candidates_keep_a_positive_score |
| `02b181f3f` | settings writes are temp+rename. | RULE | HONOURED-UNTESTED | model/settings_file.rs:128 write_atomic; model/store.rs:103-108 json.tmp then rename. |
| `34fa5245c` | fix(backend): git badges in subdirectories, -z parsing, watcher debounce | SHARED-BACKEND | SHARED | explorer-platform git_badge_status.rs:92 parse_porcelain_z and :114 show-prefix; GPUI model/git.rs:11 get_git_status_sync. |
| `41308da28` | fix(backend): search and content-search correctness | RULE | HONOURED-TESTED | Invalid regex is reported in place, not as zero results: tests/ui_search.rs::an_invalid_regex_reports_its_error. The SIGBUS/mmap half lives in explorer-platform content_search (shared). |
| `cf3a23337` | Replace never deletes source or loses old target. | RULE | HONOURED-TESTED | src/model/fs_ops.rs:653 replace_refuses_an_item_whose_target_is_its_source; :772 replacing_a_folder_swaps_in_the_new_contents |
| `4820bb9fa` | fix: hide MS Office temp files (~$) by default | SHARED-BACKEND | SHARED | explorer-core dir_arena.rs:826 is_hidden_name (~$ and dotfiles); GPUI lists via PaneModel (tests/ui_workspace.rs:176). |
| `8b8cb3cd5` | fix: details view name overflow + custom word-nav in rename input | RULE | UNCLEAR | No word-boundary code in GPUI src; depends on gpui_kit Input default Ctrl+Arrow motion. Resolve by reading gpui_kit input word motion or a rename test. |
| `3c79d53b5` | fix filename overflow in details view | N/A-WEBVIEW | - | CSS overflow. |
| `781670d86` | no drop highlight for no-op drop. | RULE | HONOURED-UNTESTED | pane.rs pane background highlights only ExternalPaths (pane.rs:1714), not EntryDrag; folder rows highlight (1196) even over the dragged folder itself (cosmetic). |
| `de435b529` | fix(windows): UNC paths now drag through the plugin | RULE | FEATURE-NOT-PORTED | Native external drag of UNC paths; GPUI Windows/UNC unsupported. |
| `bbfb9c5db` | fix(windows): bookmark dragover advertises a valid dropEffect | N/A-WEBVIEW | - | HTML5 dataTransfer dropEffect. |
| `00579f8f7` | fix(windows): engage native OLE drag and avoid UNC-path panics | RULE | FEATURE-NOT-PORTED | Native OLE drag-out and UNC handling; GPUI Windows unsupported. |
| `834237fa4` | fix: handle UNC paths in breadcrumb/parent-path navigation | RULE | FEATURE-NOT-PORTED | GPUI domain/paths.rs Unix-only (README known limitation). |
| `c9f49b9ee` | fix: handle UNC paths in breadcrumb/parent-path navigation | DUP | - | Same subject and files as C:834237fa4. |
| `26bf1956a` | fix: regenerate Windows ICO with multi-resolution PNG sub-frames | N/A-INFRA | - | App icon asset packaging. |
| `b397f3d8a` | SCM rows scoped to browsed subfolder show up. | RULE | HONOURED-TESTED | src/model/git.rs:447 scm_rows_are_scoped_to_the_browsed_subfolder; tests/ui_git.rs:435 the_panel_follows_the_pane_into_a_subfolder |
| `4a05e6f95` | fix(e2e): target non-empty directory in keyboard and performance tests | N/A-INFRA | - | Playwright spec plumbing. |
| `88ad663e6` | fix(e2e): update SCM diff view and miller column tests for current behavior | N/A-INFRA | - | Playwright spec plumbing. |
| `ae908d7a1` | fix(e2e): update thumbnail size and palette icon tests for xlarge option | N/A-INFRA | - | Playwright spec plumbing. |
| `f08a28e79` | empty/removed-folder escape hatch goes back. | RULE | HONOURED-TESTED | `PaneView::empty_state`'s "Go back" pill calls back() (up() only without history); `ui_workspace::an_empty_folder_shows_the_webviews_empty_state_and_go_back_returns` fails when it goes up (batch DV2). |
| `eaf29e6e1` | fix: show error toast on failed undo and fix paste-overwrite duplicate key crash | RULE | HONOURED-TESTED | batch E (2026-12-07): a refused Undo shows its error toast: ui_history::undo_never_overwrites_what_appeared_since. |
| `b14e80525` | fix: Enter opens selected file in content search when results exist | RULE | HONOURED-TESTED | Enter opens the highlighted match at its line, or re-runs a changed query: tests/ui_search.rs::enter_opens_the_highlighted_match_at_its_line_and_closes, enter_reruns_a_changed_query_instead_of_opening_a_stale_result. |
| `75a4b74d7` | fix: suppress autocomplete pill on content search inputs | RULE | HONOURED-UNTESTED | GPUI inputs have no address-bar autocomplete pill to suppress (ui/content_search.rs uses plain `Input`). |
| `62370dd2b` | fix: enable undo for cross-window drag-and-drop operations | RULE | HONOURED-TESTED | batch G: a cross-window drop is a shared history entry (`Transfer::shared`) and toasts in both windows; ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it undoes from the source window and redoes from the destination (revert-checked: fails with shared=false). |
| `617d7e062` | fix: use FileIcon component for new folder inline input | N/A-WEBVIEW | - | Svelte component reuse. |
| `cbd66be53` | fix: theme picker scroll follows keyboard selection | RULE | HONOURED-TESTED | batch L2: `ThemePicker` scrolls to initial and keyboard-stepped selections (`tests/ui_themes.rs::theme_picker_scroll_follows_keyboard_selection`). |
| `c867e7b52` | fix: match drag ghost font size to tiles view (13px) | N/A-WEBVIEW | - | DOM drag-ghost CSS. |
| `c66d8fb00` | fix: change drag ghost layout to icon on top, text below | N/A-WEBVIEW | - | DOM drag-ghost CSS. |
| `820757a29` | min interval between watcher refreshes of a busy dir. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_busy_folder_is_rescanned_at_most_every_two_seconds`, `domain::refresh::tests::events_during_a_rescan_leave_one_pending_refresh`, `domain::refresh::tests::slow_listings_back_off_and_a_healthy_one_restores_the_cadence`; each fails with the fix reverted. Per pane, not global per directory; the first event of a burst fixes the debounce deadline (see the module doc). Review follow-up `ad3dd4c1e`: the pending rescan after an in-flight one is guarded by `tests/ui_workspace.rs::a_change_during_a_slow_rescan_is_picked_up_after_it` (listings take fake time through `AppState::listing_latency`); a listing under 100 ms never backs off (`domain::refresh::tests::a_fast_listing_never_counts_as_slow`). |
| `53a7fe301` | fix: use global esbuild override instead of invalid $esbuild syntax | N/A-INFRA | - | Dependency config. |
| `324611c8c` | fix: resolve esbuild version mismatch between vite and tsx | N/A-INFRA | - | Dependency config. |
| `b9d580ede` | fix: improve active tab prominence with accent border and dimmed inactive tabs | N/A-WEBVIEW | - | CSS visual styling. |
| `9482140ed` | opening picker must not move selection from pointer. | RULE | HONOURED-UNTESTED | picker.rs has no hover handlers (click only, picker.rs:324); selected starts 0 (picker.rs:124). |
| `d4ec62d0a` | fix: shift large folder icon back panel left for better proportions | N/A-WEBVIEW | - | SVG/CSS icon styling. |
| `db9a30d6b` | fix: SCM panel appears to the left of miller columns island | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `98d3b7c76` | fix: improve inactive tab visibility and active tab contrast | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `194f4788a` | fix: replace plain document icon with lined variant in sidebar | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `c310146f1` | fix: vibrancy island colors derive from theme variables | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `c471f0c95` | fix: remove rounded corners from explorer pane in non-vibrancy mode | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `76ceaea96` | modified PageUp/Down not file nav; Ctrl+PgUp/Dn switch tabs. | RULE | HONOURED-UNTESTED | domain/navigation.rs:135 returns None on ctrl; domain/commands.rs:728 binds ctrl-pagedown/pageup. No test for ctrl case; only shift/alt unchecked |
| `5ed07621a` | fix: uniform border styling across vibrancy islands | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `84740187d` | fix: polish tab border gap alignment and recalculation | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `12627f3c7` | fix: miller island needs flex + min-height for scrolling | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `39437e728` | fix: increase gap between vibrancy islands | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `3c53dff4b` | fix: sidebar island shadow clipped by overflow:hidden | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `9e809ff70` | fix: vibrancy tab white flash and mismatched corner radius | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `a8f0a4144` | fix: vibrancy island colors adapt to light themes | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `8e1934d56` | fix: improve vibrancy tab merge and restore full island rounding | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `0f820e576` | fix: reduce status bar height in vibrancy mode | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `91afa4e64` | fix: status bar background not clearing in vibrancy mode | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `2efc7226f` | fix: marquee selection test uses fewer items to ensure background space | N/A-INFRA | - | No product behaviour |
| `294964625` | fix: prevent arrow key scroll on macOS by capturing keydown early | N/A-WEBVIEW | - | browser default arrow scroll |
| `3036c54bb` | fix: show not-allowed cursor when dragging Recent items outside Bookmarks | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI: dnd |
| `b8e50b91c` | fix: add post-build icon stamp to prevent macOS white plate background | N/A-INFRA | - | No product behaviour |
| `6bd3301f5` | fix: drag ghost shows icon + name using data-drag-icon/data-drag-name | N/A-WEBVIEW | - | DOM drag ghost cloning |
| `c41a541e1` | fix: unify drag ghost into shared createDragGhost, clone source element | N/A-WEBVIEW | - | DOM drag ghost cloning |
| `9191e3fe2` | fix: pointer-drag ghost clones source element and centers on cursor | N/A-WEBVIEW | - | DOM drag ghost cloning |
| `c45ffa6ec` | fix: restore drag-and-drop from Miller columns and Recent into Bookmarks on macOS | RULE | FEATURE-NOT-PORTED | Miller entries are drag sources now (EntryDrag), but the sidebar takes no drops, so dropping into Bookmarks is not ported. |
| `bfa4553b4` | fix: drag-and-drop highlight overflow and Miller column drop targets | N/A-WEBVIEW | - | CSS/Svelte layout of WebView chrome |
| `ef3577970` | fix: eliminate white flash on new window by persisting background color | N/A-WEBVIEW | - | WebView white flash before CSS loads |
| `14c3e2162` | fix: restore macOS support for set as desktop background | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI: other |
| `179d2441f` | fix: miller column rename, hide, and empty cache invalidation | RULE | HONOURED-TESTED | Emptiness answers are dropped for a changed folder, its parent and children (model::miller emptiness_is_per_hidden_setting_and_late_answers_are_dropped). Rename and hide from a Miller menu do not exist: that menu is not ported. |
| `9c86bdd7c` | fix e2e tests always creating screenshots | N/A-INFRA | - | No product behaviour |
| `043d84ac6` | fix: add mock handlers for 8 unmocked Tauri commands | N/A-WEBVIEW | - | mock-invoke gaps |
| `a0a9d181c` | fix: align GitStatusCode frontend type with backend enum | N/A-WEBVIEW | - | IPC type mismatch |
| `29e8a54a0` | fix: replace Mutex lock().unwrap() with proper error handling | N/A-WEBVIEW | - | Tauri-crate mutex poison handling |
| `f1fa15fa0` | fix: improve thumbnail scroll performance on Linux | RULE | HONOURED-TESTED | Same rule as L:593-thumbnail-scroll-jank (bounded, newest-first queue; domain::thumbnails tests). |
| `6a23ab416` | delete confirm key must not leak to list. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:395 permanent_delete_asks_first_and_escape_cancels (Enter confirms, listing asserted) |
| `31857f9e0` | fix: restore app icons lost during macos-vibrancy merge | N/A-INFRA | - | No product behaviour |
| `6a8e848d6` | fix: platform-aware zoom handling for marquee selection on macOS | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `2390084e4` | fix: set mutation cooldown before async backend calls to prevent thumbnail reload on Linux | RULE | HONOURED-UNTESTED | Same as A:025: unchanged keys redraw from the cache. |
| `742a6969e` | fix: enable drag-and-drop into Miller column entries and backgrounds | RULE | HONOURED-TESTED | Same as A:094 (drops_move_into_entries_and_column_folders). |
| `5cd790f38` | fix: show browser default drag ghost on Linux instead of blank canvas | N/A-WEBVIEW | - | WebKitGTK drag image |
| `e8d90c617` | fix: correct zoom coordinate spaces for marquee and drag-drop hit detection | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `1d76df8bd` | stale SCM load must not land. | RULE | HONOURED-UNTESTED | model/git.rs:214 ScmState::apply drops superseded ticket via Tickets::accept; test only covers badges (git.rs:374) |
| `8bc710216` | fix: use fresh emptySummary() instead of reusing constant reference | N/A-WEBVIEW | - | JS shared mutable reference |
| `1071b7c88` | SCM race guard and commit. | RULE | HONOURED-TESTED | tests/ui_git.rs:284 scm_panel_lists_changes_by_section_with_the_branch; model/git.rs:214 ticket guard; diff toggle not ported |
| `a922d8d8a` | fix: bump flaky view-mode-toggle perf threshold from 200ms to 300ms | N/A-INFRA | - | No product behaviour |
| `bda54677b` | fix: sidebar UX polish — toggle, remove activity bar, fix x-button styling (#101) | N/A-WEBVIEW | - | sidebar chrome polish |
| `bf810b19f` | fix: adjust coordinates for CSS zoom in drag-drop, hit detection, and column resize (#88) | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `4f366b2ad` | fix: prevent diff view blinking on refresh (#98) | RULE | HONOURED-TESTED | batch G: as A:022 (no blank on refresh). |
| `c4f120ea6` | badges refresh on repo edits. | RULE | HONOURED-TESTED | tests/ui_git.rs:253 a_change_anywhere_in_the_repo_refreshes_the_badges |
| `ece9df02e` | fix: allow dropping files onto empty space in miller columns (#84) | RULE | HONOURED-TESTED | Same as A:024 (drops_move_into_entries_and_column_folders). |
| `91d49e193` | fix: suppress watcher refresh after local mutations to prevent thumbnail reload (#90) | RULE | HONOURED-UNTESTED | Same as A:025: unchanged keys redraw from the cache. |
| `64ea91b0a` | fix: make miller column headers contiguous with folder entries (#89) | RULE | HONOURED-TESTED | tests/ui_miller.rs toggling_shows_the_ancestor_columns_left_of_the_list asserts the header sits on the first entry. |
| `67f1ceaf2` | SCM rows scoped to cwd. | RULE | HONOURED-TESTED | model/git.rs:447 scm_rows_are_scoped_to_the_browsed_subfolder |
| `aa21ed24b` | fix: eliminate SCM row layout shift on hover | N/A-WEBVIEW | - | CSS hover layout shift |
| `a51964d28` | Enter in message box must not leak (README: inputs outside FILE_LIST context). | RULE | HONOURED-UNTESTED | ui/scm.rs:59 PressEnter handler; no dedicated test seen |
| `bdfa7052e` | fix: overlay X button on sidebar items to prevent hover height change | N/A-WEBVIEW | - | CSS hover layout shift |
| `1c61c2e4b` | fix: eliminate rename input layout shift with negative margin | N/A-WEBVIEW | - | CSS layout shift |
| `911505710` | Recent must not list vanished folders. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::prune_drops_missing_paths_from_both_histories`; each fails with the fix reverted. Pruned off the UI thread on Quick Open, window activation, startup and after delete/move. Review follow-up `634a45828`: one prune in flight; requests meanwhile share one follow-up run (`domain::coalesce`). |
| `48a999321` | delete confirm uses entries captured at request time. | RULE | HONOURED-UNTESTED | ui/pane.rs:578 request_delete passes entries into confirm_delete |
| `ffc471ed3` | fix: SCM row height stays constant on hover | N/A-WEBVIEW | - | CSS hover layout shift |
| `f47f110a1` | delete modal must not linger. | RULE | HONOURED-UNTESTED | ui/pane.rs:597 delete runs off dialog and reports via toast (Deleted) |
| `3c3860740` | inactive-tab panes refresh. | RULE | HONOURED-UNTESTED | ui/workspace.rs:72 keeps all PaneView entities; ui/pane.rs:269 each pane watches own dir |
| `c87163757` | edited file reloads preview. | RULE | HONOURED-TESTED | tests/ui_preview.rs:423 an_edited_file_reloads_after_the_folder_refreshes; model/preview.rs:185 invalidate |
| `d628da500` | Recent hides non-existent paths. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::prune_drops_missing_paths_from_both_histories`; each fails with the fix reverted. Pruned off the UI thread on Quick Open, window activation, startup and after delete/move. Review follow-up `634a45828`: one prune in flight; requests meanwhile share one follow-up run (`domain::coalesce`). |
| `a44bdfc30` | removable drives update on mount/eject. | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): Linux volume monitor wakes the drive list (ui/drives.rs); not covered by a shell test. |
| `503ba7e55` | fix: drag-and-drop into bookmarks from Miller columns, Recent items, and file views on all platforms | RULE | FEATURE-NOT-PORTED | Miller entries are drag sources now (EntryDrag), but the sidebar takes no drops, so dropping into Bookmarks is not ported. |
| `1a6f7ee27` | fix: match rename input font-size to file row label | N/A-WEBVIEW | - | CSS font-size |
| `a191fe490` | fix: drag and drop into bookmarks from all sources on all platforms | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI: dnd |
| `1dafd3dd6` | fix: dismiss progress dialog on cancel | RULE | HONOURED-TESTED | batch E (2026-12-07): a cancelled job leaves the panel at once: ui_history::cancelling_a_job_stops_the_copy. |
| `3583d8ced` | fix: register miller column paths with fs watcher | RULE | HONOURED-TESTED | Same as A:056 (a_watched_column_rereads_after_an_outside_change). |
| `2d7792165` | fix: add post-build icon stamp to prevent macOS white plate background | N/A-INFRA | - | No product behaviour |
| `cb6d36d0a` | fix detail view drag and drop overflow#2 | N/A-WEBVIEW | - | CSS highlight overflow |
| `c24e0e25a` | fixed detailview drag and drop highlight border overflow | N/A-WEBVIEW | - | CSS highlight overflow |
| `b4eaa1212` | fix: spawn new window at parent size, offset 30px to bottom-right | RULE | HONOURED-TESTED | batch G: `ui::cascaded` (parent size, +30/+30); ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected asserts the bounds. Wayland ignores positions; size holds. |
| `b2f8b0268` | fix: create child windows via Rust with background_color to eliminate white flash | N/A-WEBVIEW | - | WebView white flash |
| `e7cf6a5ca` | fix: eliminate white flash on new window by persisting computed   background color | N/A-WEBVIEW | - | WebView white flash |
| `93db9546b` | fix: add macOS support for set as desktop background | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI: other |
| `846fa5e97` | fix drag drop target and marquee hit-testing at non-100% zoom | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `5c016a3ab` | fix previe pane updating only every secondfile change | N/A-WEBVIEW | - | Svelte reactive effect lastPath state |
| `463b70a70` | fix: remove incorrect zoom division for pointer-based drop target detection | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `31258fe5e` | fix: measure actual column header height for marquee hit-test | N/A-WEBVIEW | - | DOM header measurement for marquee |
| `eb7fc289c` | fix: set title on child windows to avoid 'Tauri App' default | N/A-WEBVIEW | - | Tauri default window title |
| `1ae317f46` | fix: pass terminalApp setting from command palette, use open -a on macOS | RULE | FEATURE-NOT-PORTED | Feature absent in GPUI: other |
| `a0253d177` | fix: position toasts relative to content area, not viewport | N/A-WEBVIEW | - | CSS positioning |
| `1a833e78a` | fix: use height 100% instead of 100vh for WKWebView overlay compatibility | N/A-WEBVIEW | - | WKWebView viewport units |
| `89ba0d6a3` | fix: use mousedown instead of pointerdown for Mac drag initiation | N/A-WEBVIEW | - | WKWebView pointer events |
| `9d3f0f217` | fix: revert to onDragDropEvent for Finder drops, add DnD diagnostics | N/A-WEBVIEW | - | Tauri drag-drop event API |
| `4b9210aaf` | fix: use global listen for native drops, fix exit detection with mousemove | N/A-WEBVIEW | - | Tauri drag-drop event API |
| `29e9d92a3` | fix: disable WebView autocomplete on QuickOpen and CommandPalette inputs | N/A-WEBVIEW | - | WebView input autocomplete attribute |
| `f87c30d4a` | fix: disable WebView autocomplete on QuickOpen and CommandPalette inputs | N/A-WEBVIEW | - | WebView input autocomplete attribute |
| `58d449a61` | fix: correct marquee selection hit-test at non-100% zoom | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `ef6adef7d` | fix: correct marquee selection hit-test at non-100% zoom | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `fdb3c7d82` | fix: correct marquee hit-test coordinate math at non-100% zoom | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `bdf660cc0` | fix: scope activity-bar tab queries to the sidebar tablist (#59) | N/A-INFRA | - | No product behaviour |
| `55913e428` | picker selection must not follow stationary pointer. | RULE | HONOURED-UNTESTED | picker.rs:324 rows only have on_click, no hover-select, so cannot jump. |
| `83d78344c` | fix: global preventDefault on dragover/drop blocks webview navigation | N/A-WEBVIEW | - | Browser default file-drop navigation; no native equivalent. |
| `4abef46bc` | fix: re-enable native drag-drop handler so external drops don't hijack the webview | N/A-WEBVIEW | - | Tauri webview drop config only. |
| `afee8eb26` | fix: defer dragState.clear in recent-item dragend for Tauri/WebKitGTK (#36) | N/A-WEBVIEW | - | WebKitGTK dragend ordering workaround. |
| `652c88d0b` | hiding address bar hides back/forward too. | RULE | HONOURED-UNTESTED | workspace.rs:1408 render_nav_bar (incl. back/fwd) only built when show_address_bar. |
| `a3a71e7da` | fix: E2E regressions from #38 CSS nesting and #32 mock drive naming | N/A-INFRA | - | Mock/e2e fix. |
| `832ef0e76` | fix: default user-select: none on UI chrome (#38) | N/A-WEBVIEW | - | CSS user-select; GPUI chrome not selectable. |
| `5ca49d760` | fix: keep tab bar visible with one tab when window controls are on (#34) | RULE | HONOURED-TESTED | ui_chrome::the_title_row_shows_only_when_the_strip_has_something_to_show: with Show Window Controls on, one tab keeps the row (domain::titlebar::title_row_held_open); mutation-checked |
| `51d4a6e47` | fix: normalize bare drive letters in address bar (#33) | RULE | FEATURE-NOT-PORTED | README: domain/paths.rs is Unix-only; no Windows drive handling. |
| `af8580336` | fix: drop package-lock.json to unbreak cross-platform CI builds | N/A-INFRA | - | CI/lockfile. |
| `40ba0775f` | fix: keep top selection in QuickOpen/palette until mouse moves | DUP | - | Same lesson as C:55913e428. |
| `2a83b2603` | fix: handle Node 25 native localStorage in test setup (#29) | N/A-INFRA | - | Vitest setup for Node 25 localStorage; test harness only. |
| `d6bdb63af` | fix: handle Node 25 native localStorage in test setup | N/A-INFRA | - | Test harness. |
| `84ae52ca6` | fix: show home icon and resolve "Root" button on Windows paths | RULE | FEATURE-NOT-PORTED | README known limitation: Unix-only path spelling. |
| `8e8b3d6e7` | fix: handle Windows drive-letter paths in breadcrumb navigation | RULE | FEATURE-NOT-PORTED | domain/paths.rs handles only / separators and / root. |
| `20f7a69e7` | fix: restore Common-Controls v6 manifest dependency for Windows | N/A-INFRA | - | Tauri build manifest. |
| `3f0fff297` | fix: use native decorations on macOS for titlebar, drag, and rounded corners | N/A-WEBVIEW | - | Tauri window config for webview app. |
| `e52ff06b6` | fix: support macOS build (fork breaks WKWebView, platform-gate trash restore) | N/A-INFRA | - | Build/packaging for Tauri app. |
| `414713913` | fix: mark thumbnail images as non-draggable to prevent native image drag | N/A-WEBVIEW | - | DOM img draggable default. |
| `7d1f1b359` | fix: suppress browser drag preview so image drops don't become data URLs | N/A-WEBVIEW | - | HTML5 dataTransfer behaviour. |
| `ffbe23a46` | yazi Left goes to parent even with zero rows. | RULE | HONOURED-UNTESTED | navigation.rs:91 (Left,_) returns Parent before count checks; no empty-folder yazi test (navigation.rs:361 is non-yazi). |
| `1c7d65005` | fix: ArrowLeft goes up even in empty folders (miller+details) | DUP | - | Same as C:ffbe23a46. |
| `04b784b31` | rename only via F2/menu, no click-to-rename. | RULE | HONOURED-UNTESTED | pane.rs:398 Rename command; click handling pane.rs:855 only double-click opens. |
| `d51932385` | folder preview honours hidden setting. | RULE | HONOURED-TESTED | src/domain/preview.rs:802 hidden_children_follow_the_setting; ui/preview.rs:430 visible_children. |
| `330279241` | fix: eliminate tab content flash by seeding explorer entries (#fix/tab-flash-content) | N/A-WEBVIEW | - | Svelte store remount flash; GPUI panes persist as entities. |
| `6e7012013` | fix: arrow select-first works with miller view (#fix/arrow-select-first-v2) | RULE | HONOURED-UNTESTED | Miller columns sit outside the file list's key context, so arrow keys behave the same with them on. |
| `550d44706` | fix: eliminate tab content flash by seeding new explorer with entries | N/A-WEBVIEW | - | Same as C:330279241. |
| `04af5c23a` | fix: remove slow-click-to-rename behavior | DUP | - | Same as C:04b784b31. |
| `fcb04e08a` | fix: folder preview reactively filters hidden files | DUP | - | Same as C:d51932385. |
| `b56f27659` | fix: arrow select-first now works with miller view enabled | DUP | - | Same as C:6e7012013. |
| `b8157490a` | fix: prevent tab flash on mount and add close animation (#fix/tab-open-flash) | N/A-WEBVIEW | - | CSS/Svelte transition. |
| `e9f3c12f1` | first arrow with no selection selects first row. | RULE | HONOURED-TESTED | navigation.rs:283 first_key_focuses_the_first_row; tests/ui_workspace.rs:295. |
| `5a6d6a2ad` | fix: folder preview respects hidden files setting (#fix/folder-preview-hidden) | DUP | - | Same as C:d51932385. |
| `8c847ab91` | preview caps lines. | RULE | HONOURED-TESTED | tests/ui_preview.rs long_code_is_cut_at_200_lines_with_a_note; highlighting is skipped at 50,000 characters (`model::preview::tests::code_files_are_highlighted_and_huge_or_unknown_ones_stay_text`). |
| `30e471b24` | fix: reduce breadcrumb caret spacing for tighter layout (#fix/breadcrumb-caret-spacing) | N/A-WEBVIEW | - | Pure CSS styling. |
| `2400670a1` | fix: prevent tab flash on mount and add close animation | N/A-WEBVIEW | - | Same as C:b8157490a. |
| `d200d7d9c` | fix: any arrow key selects first item when nothing is selected | DUP | - | Same as C:e9f3c12f1. |
| `2f65e0175` | fix: folder preview respects hidden files setting | DUP | - | Same as C:d51932385. |
| `8b668ff1f` | fix: limit preview to 200 lines and skip highlighting large files | DUP | - | Same as C:8c847ab91. |
| `feef5ea1e` | fix: reduce breadcrumb caret spacing for tighter layout | N/A-WEBVIEW | - | Pure CSS styling. |
| `479e8c2c7` | fix: adapt syntax highlighting colors to light/dark theme (#fix/light-theme-preview) | RULE | FEATURE-NOT-PORTED | README: preview has no syntax highlighting. |
| `e925fe206` | chord suffix keys do not type-ahead. | RULE | HONOURED-UNTESTED | Bindings dispatch before on_key_down (README); pane.rs:917 ignores alt/ctrl. ui_git.rs:279 alt-m g only checks panel opens, not absence of type-ahead. |
| `f4dd82399` | fix: reduce delete modal lag and thumbnail flicker in tiles view (#fix/tiles-delete-lag) | N/A-WEBVIEW | - | DOM render performance. |
| `4d9895cc3` | create row shown in empty folder. | RULE | HONOURED-UNTESTED | pane.rs:1588 empty message only when state.edit.is_none(); no empty-dir create test (ui_workspace.rs:375 non-empty). |
| `255f943a6` | fix: adapt syntax highlighting colors to light/dark theme | DUP | - | Same as C:479e8c2c7. |
| `de60f1718` | fix: prevent chord suffix keys from triggering type-ahead navigation | DUP | - | Same as C:e925fe206. |
| `9bae960b5` | fix: reduce delete modal lag and thumbnail flicker in tiles view | N/A-WEBVIEW | - | Same as C:f4dd82399. |
| `cf7126f8a` | fix: allow new folder creation in empty directories | DUP | - | Same as C:4d9895cc3. |
| `ab6ef88e2` | fix: relax flaky perf test thresholds from 200ms to 500ms | N/A-INFRA | - | Test threshold. |
| `43bdba745` | fix: deduplicate Nano Banana output filename (#feat/nano-banana) | RULE | HONOURED-TESTED | Collision-free `_edit`/`_upscaled` names (domain::naming::derived_outputs_take_the_first_free_suffix, ui_image_jobs::generate_starts_the_job_with_the_stored_key_and_shows_its_progress). |
| `65a9aa3c1` | fix: deduplicate output filename when file already exists | DUP | - | Same as C:43bdba745. |
| `5be3712e8` | fix: use fill fit_mode for hyprpaper wallpaper (#fix/hyprpaper-fill-mode) | RULE | FEATURE-NOT-PORTED | No set-wallpaper action in GPUI (grep none). |
| `3eaa6904a` | fix: use fill instead of cover for hyprpaper wallpaper fit_mode | DUP | - | Same as C:5be3712e8. |
| `d84a93897` | fix: remove redundant directory filter from Miller cache (#fix/miller-double-filter) | RULE | HONOURED-TESTED | The cache keeps every folder and the view filters hidden/empty ones, so toggling hidden files needs no re-read. tests/ui_miller.rs hidden_folders_follow_the_hidden_setting. |
| `54f2a1163` | fix: remove redundant directory filter from Miller cache | DUP | - | Same as C:d84a93897. |
| `bf6f667d0` | fs calls must not run on UI thread. | RULE | HONOURED-TESTED | Fixed in `9a87a7155` (2026-12-06). Guarded by `tests/ui_workspace.rs::rename_and_create_run_off_the_ui_thread`, `tests/ui_git_graph.rs::showing_the_graph_finds_its_repository_off_the_ui_thread`, `tests/ui_workspace.rs::a_path_typed_into_quick_open_is_checked_off_the_ui_thread`; each fails with the fix reverted. Also `377cc7430` (graph, fetch and Quick Open path lookups). The sidebar still stats the trash folder and reads the drive roots per render (A:052, deferred). Review follow-up `9f83913fa`: a result applies only to the editor that started it (`tests/ui_workspace.rs::a_late_create_result_leaves_the_next_editor_alone`); `5f2c22d34`: a second graph toggle cancels a pending lookup (`tests/ui_git_graph.rs::toggling_twice_while_the_repository_lookup_runs_leaves_the_list`). Blocking probes still share GPUI's fixed background pool (see the 2026-12-06 review note in the lesson). |
| `f0e25c577` | fix: convert create_directory and rename_entry to async | DUP | - | Same as C:bf6f667d0. |
| `341b3320a` | fix: invalidate Miller columns cache on filesystem changes (#fix/miller-stale-folders) | RULE | HONOURED-TESTED | Same as A:097 (a_watched_column_rereads_after_an_outside_change). |
| `4e1f2f79d` | fix: invalidate Miller columns cache on filesystem changes | DUP | - | Same as C:341b3320a. |
| `644c8390e` | heavy fs ops off UI thread. | RULE | HONOURED-UNTESTED | pane.rs:609 trash/delete via background_executor spawn; transfers run off-thread (README). Exception: rename/create (see C:bf6f667d0). |
| `7259874c7` | fix: convert blocking Rust commands to async to prevent UI freezes | DUP | - | Same as C:644c8390e. |
| `fe7338ca4` | fix: prevent extractError infinite recursion on non-AppError objects (#fix/extract-error-recursion) | N/A-WEBVIEW | - | JS IPC error shape handling. |
| `1e9ccb1a8` | fix: prevent extractError infinite recursion on non-AppError objects | N/A-WEBVIEW | - | Same as C:fe7338ca4. |
| `b73119652` | fix: match Miller column item spacing to ListView | N/A-WEBVIEW | - | CSS styling. |
| `954cdf6d6` | fix:   system folder remove buttons styled correctly (#fix/remove-system-bookmarks) | N/A-WEBVIEW | - | CSS styling. |
| `c2379aa6e` | fix: system folder remove buttons match user bookmark style | N/A-WEBVIEW | - | CSS styling. |
| `e43a66cee` | Videos/Music etc. | RULE | HONOURED-TESTED | Fixed in `6d5c07617` (2026-12-06). Guarded by `tests/ui_workspace.rs::system_folders_can_be_removed_from_bookmarks_and_restored`; each fails with the fix reverted. |
| `87e61ea3b` | fix: allow removing system folders (Videos, Music, etc.) from bookmarks | DUP | - | Same as C:e43a66cee. |
| `60de8d04f` | recents exclude home/root/bookmarks. | RULE | HONOURED-TESTED | store.rs:220 recent_excludes_home_bookmarks_and_dismissed; store.rs:189 filter. |
| `692420314` | fix: exclude /home and / from recent locations | DUP | - | Same as C:60de8d04f. |
| `c4c4d536c` | fix: miller view spacing matches list view (#fix/miller-spacing) | N/A-WEBVIEW | - | CSS styling. |
| `898f305de` | fix: match miller column spacing to list view | N/A-WEBVIEW | - | CSS styling. |
| `1e4fe6791` | Ctrl+F inside Settings focuses its search. | RULE | HONOURED-TESTED | Fixed in `25b49008c` (2026-12-06). Guarded by `tests/ui_settings.rs::ctrl_f_in_settings_focuses_its_search`; each fails with the fix reverted. |
| `58ad6e33c` | fix: Ctrl+F focuses settings search input | DUP | - | Same as C:1e4fe6791. |
| `a905953c2` | recents ranked by frecency, bookmarks excluded. | RULE | HONOURED-TESTED | store.rs:220 recent_excludes_home_bookmarks_and_dismissed asserts order and exclusion; store.rs:180. |
| `b5972ecf2` | fix: sort recent folders by frecency score, exclude bookmarks | DUP | - | Same as C:a905953c2. |
| `f1576f961` | fix: drag folders to bookmarks works again (#fix/drag-to-bookmarks) | RULE | FEATURE-NOT-PORTED | No drop target on sidebar in GPUI (on_drop only in pane.rs). |
| `30470ac12` | fix: defer dragState.clear() so sidebar bookmark drop works | DUP | - | Same as C:f1576f961. |
| `f11b66ba8` | fix: tune fuzzy score multiplier (#fix/quickopen-debug-fuzzy) | DUP | - | Tuning of C:28fbe42be. |
| `c137c8809` | fix: reduce fuzzy score multiplier from 10x to 5x | DUP | - | Tuning of C:28fbe42be. |
| `28fbe42be` | typed query also matches frecency/recent paths outside the walk root. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::quick_open_matches_history_now_and_walks_after_the_debounce`, `model::quick_open::tests::history_matches_reach_outside_the_walked_folder`; each fails with the fix reverted. Review follow-up `634a45828`: the walk landing and the prune on open keep the highlight on its path (`tests/ui_workspace.rs::quick_open_keeps_the_highlight_when_results_land`). |
| `941d7b77f` | fix: use fuzzy scoring for frecency/recent QuickOpen results | DUP | - | Same as C:28fbe42be. |
| `9521811e3` | fix: only show nonzero score components in QuickOpen debug | DUP | - | Part of QuickOpen debug breakdown, see C:3b5f07426. |
| `39ac230e7` | fix: complete score breakdown in QuickOpen debug + fix e2e tests (#fix/quickopen-debug-settings) | DUP | - | Part of C:3b5f07426. |
| `e4bd5fddc` | fix: update e2e tests for Quick Access → Bookmarks rename | N/A-INFRA | - | Test update. |
| `f12b38e34` | fix: show base fuzzy score in QuickOpen debug breakdown | DUP | - | Part of C:3b5f07426. |
| `3b5f07426` | fix: QuickOpen debug mode with score breakdown (#fix/quickopen-debug-settings) | RULE | HONOURED-TESTED | batch ST: `ui_settings::the_quick_open_debug_row_shows_the_score_breakdown` (the Quick Open Debug setting shows each result's nonzero score components), `ui_workspace::quick_open_alt_d_shows_the_score_breakdown` |
| `4d72bc51a` | fix: QuickOpen debug as settings toggle with full score breakdown | DUP | - | Same as C:3b5f07426. |
| `da029d102` | fix: miller columns reactively respect showHidden setting | RULE | HONOURED-TESTED | tests/ui_miller.rs hidden_folders_follow_the_hidden_setting. |
| `7d1d8a288` | fix: miller columns show only directories (#feat/miller-view) | RULE | HONOURED-TESTED | Same as A:112 (toggling_shows_the_ancestor_columns_left_of_the_list). |
| `3e9b587f8` | fix: show only directories in miller columns, not files | DUP | - | Same as C:7d1d8a288. |
| `a16e8b127` | fix: Ctrl+Z works for pastes and multi-file drag (#fix/undo-paste, #fix/undo-multi-drag) | RULE | HONOURED-TESTED | batch E (2026-12-07): ui_history::undo_removes_what_a_paste_created. |
| `b84b78d62` | fix: add undo for copy-paste and batch undo for multi-file ops | DUP | - | Same as C:a16e8b127. |
| `33343e527` | fix: breadcrumb drop should move not copy (#fix/breadcrumb-drop-move) | RULE | FEATURE-NOT-PORTED | No drop target on breadcrumbs in GPUI (on_drop only pane.rs:1199,1717,1722). |
| `4ae846196` | drop onto breadcrumb moves. | RULE | FEATURE-NOT-PORTED | GPUI crumbs (ui/workspace.rs:1173) have no on_drop; only folder rows accept drops (pane.rs:1199, Move). |
| `1ac6b0172` | chord prefix is Alt+M, not Ctrl+M. | RULE | HONOURED-UNTESTED | domain/commands.rs:348 'alt-m b', :396 'alt-m g'; ctrl-m only NewPane as in WebView. |
| `cd92e3582` | fix: revert chord shortcuts from Ctrl+M back to Alt+M | DUP | - | Duplicate of C:1ac6b0172 |
| `cab1c8ae9` | fix: sidebar cleanup — remove buttons, rename, fix icons (#fix/remove-sidebar-buttons) | N/A-WEBVIEW | - | Visual layout choice of Svelte Sidebar; no behaviour contract |
| `127e4b81e` | fix: clean up sidebar — remove buttons, rename, fix icons | N/A-WEBVIEW | - | Same sidebar styling change as cab1c8ae9 |
| `b0da74ad4` | fix: proper screenshots for responsive nav icons (#fix/responsive-icons-screenshot) | N/A-INFRA | - | Screenshot evidence files and lessons text only |
| `f8c44bbad` | fix: add proper narrow/wide screenshots for responsive nav icons | N/A-INFRA | - | Screenshot evidence files only |
| `2a8fbf7ec` | fix: add mock paste operations for browser dev mode (#fix/mock-paste-ops) | N/A-WEBVIEW | - | mock-invoke.ts backend divergence; GPUI has real fs_ops |
| `03f9aa538` | fix: add estimate_size mock and duplicate file for conflict testing | N/A-WEBVIEW | - | mock-invoke.ts only |
| `af31067cc` | conflict dialog shows source/target size+date. | RULE | HONOURED-TESTED | Fixed (#2022, 2026-12-06): see A:118. Tests: ui/dialogs.rs conflict_details_compare_size_and_age_of_both_sides; tests/ui_workspace.rs cut_paste_moves_and_conflicts_prompt. |
| `00039da54` | fix: pass source metadata and format dates in conflict dialog | DUP | - | Duplicate of C:af31067cc |
| `68a9ef926` | git badges render in all three views. | RULE | HONOURED-TESTED | tests/ui_git.rs:191 badges_show_status_letters_and_folder_rollup_in_every_view |
| `c5e0852ef` | fix: add git status badges to all view modes and mock handler | DUP | - | Duplicate of C:68a9ef926 |
| `d051319fb` | fix: remove localStorage dependency from undo-window-close test (#fix/undo-window-close-test) | N/A-INFRA | - | Test-harness-only change |
| `25233b9f4` | fix: remove localStorage dependency from undo-window-close test | N/A-INFRA | - | Test-harness-only change |
| `c883e77ee` | fix: fix undo-window-close test to use persisted helpers | N/A-INFRA | - | Test-harness-only change |
| `0f1998e56` | fix: use persisted helpers in undo-window-close test | N/A-INFRA | - | Test-harness-only change |
| `0746810fc` | Ctrl+Shift+T restores closed tab with its folder. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:596 tabs_open_close_and_reopen |
| `af04fc117` | fix: refresh closedTabStack from localStorage before restore | DUP | - | Duplicate of C:0746810fc |
| `a2d7f5d3a` | dragging a selected row drags the whole selection. | RULE | HONOURED-UNTESTED | ui/pane.rs:1159 `if selected { self.selected_paths() }`; no GPUI drag test. |
| `d68859846` | fix: support multi-file drag and drop | DUP | - | Duplicate of C:a2d7f5d3a |
| `698b1f82b` | nav buttons yield to address bar when narrow. | RULE | UNCLEAR | GPUI truncates crumbs by measured width (workspace.rs:82) but nav-button hiding not seen; resolve by narrowing window. |
| `ac3f5effd` | fix: hide nav icons when address bar space is limited | DUP | - | Duplicate of C:698b1f82b |
| `175b99bcb` | fix: fix alt+m t terminal shortcut printing garbage (#fix/terminal-shortcut-garbage) | RULE | FEATURE-NOT-PORTED | Rule: chord keys must not reach the terminal; GPUI has no terminal |
| `d9d58112f` | fix: change chord shortcuts from Alt+M to Ctrl+M prefix | DUP | - | Duplicate of C:1ac6b0172 (the change that was reverted) |
| `5c22044e6` | filename matches outrank path matches. | RULE | HONOURED-TESTED | src/domain/fuzzy.rs:159 filename_matches_outrank_directory_matches; quick_open.rs:274 |
| `d6da5298e` | fix: weight filename matches higher in QuickOpen scoring | DUP | - | Duplicate of C:5c22044e6 |
| `178784539` | autocomplete lists directories only. | RULE | HONOURED-UNTESTED | ui/workspace.rs:688 `.filter(\|e\| e.file_type()...is_dir())` (symlinked dirs excluded) |
| `45603170f` | fix: address bar autocomplete shows only folders | DUP | - | Duplicate of C:178784539 |
| `095e7941f` | fix: fix new folder sizing in medium/large tiles mode (#fix/new-folder-tile-size) | N/A-WEBVIEW | - | CSS variable sizing |
| `c907cf9e2` | fix: use CSS variables for new folder tile sizing across all sizes | N/A-WEBVIEW | - | CSS variable sizing |
| `53095e456` | fix: remove top margin when title bar is disabled (#fix/titlebar-disabled-margin) | N/A-WEBVIEW | - | Svelte spacer element for custom titlebar |
| `12f0119ca` | fix: remove top spacer when window controls are disabled | N/A-WEBVIEW | - | Svelte spacer element for custom titlebar |
| `4adffee38` | fix: reduce spacing in small tiles mode (#fix/small-tiles-spacing) | N/A-WEBVIEW | - | CSS spacing |
| `f03d2200a` | fix: reduce spacing in small tiles mode for denser layout | N/A-WEBVIEW | - | CSS spacing |
| `909e1528c` | context-menu action dismisses menu. | RULE | HONOURED-UNTESTED | ui/menus.rs:99 uses gpui PopupMenu items which dismiss on click; no test asserts closure after Cut. |
| `6e1a4cf20` | fix: close context menu after Cut/Copy actions | DUP | - | Duplicate of C:909e1528c |
| `e2ed5bb44` | open files by extension MIME on Linux. | RULE | HONOURED-UNTESTED | Fixed (#2022, 2026-12-06): the `opener` crate is gone; `ui/app_state.rs` system_launcher calls explorer-platform `external_apps::open_file` (extension MIME via xdg-mime + gtk-launch, platform-tested). Tests use the recording launcher, so the shell side is untested. |
| `1b8c576d0` | refresh keeps old rows until new listing lands. | RULE | HONOURED-UNTESTED | model/pane.rs:158 reload() only sets pending; no loading reset. Not fingerprint-skipped. |
| `378626121` | fix: resolve all 10 svelte-check type errors | N/A-INFRA | - | Type errors and agent hooks |
| `5de7413c2` | fix: post-edit hook filters type errors to edited file only | N/A-INFRA | - | Agent tooling |
| `2005daccb` | fix: reload thumbnails when size/quality changes | RULE | HONOURED-TESTED | The tile size is part of the key (`ThumbKey.size`), so another size or quality loads anew: tests/ui_thumbnail_size.rs::image_thumbnails_render_at_large_and_extra_large (revert-checked: requesting the small tier at Large times out waiting for the 192px thumbnail) and domain::thumbnails another_size_is_another_key_so_a_resize_loads_anew. |
| `9f7f1f7c9` | fix: move waitForTimeout outside command filter perf measurement | N/A-INFRA | - | Playwright spec only |
| `f4356f393` | fix: scale file icons to fill tile at medium/large sizes | N/A-WEBVIEW | - | CSS sizing |
| `671c1abdc` | menus stay on screen. | RULE | HONOURED-TESTED | ui_plugins::the_menu_and_its_submenu_stay_inside_the_window_at_its_corner, ui_workspace::a_menu_near_the_bottom_is_clamped_twelve_pixels_inside_the_window: the file menu clamps 12px inside the window and the AI submenu attaches beside its row, flipping to the left without room, then snaps 8px inside; mutation-checked |
| `de9fc6c0d` | fix: clamp marquee Y to container height to prevent overflow scrollbars | RULE | HONOURED-TESTED | `Marquee::drag_to` clamps to the list below its floor; tests/ui_marquee.rs a_release_outside_the_list_ends_and_commits, domain::marquee the_band_is_clamped_to_the_container_below_its_floor. |
| `14ebb2e0c` | fix: reduce marquee drag lag at medium/large tile sizes | RULE | HONOURED-TESTED | `Marquee::take_hits` reports only changed hit sets, so unchanged moves touch no selection; domain::marquee take_hits_reports_only_changes. |
| `b35e26de7` | fix: dev.sh default path nukes caches directly instead of via clean-rebuild | N/A-INFRA | - | Dev script |
| `444941d3e` | fix: sync SvelteKit before dev server start to prevent PostCSS errors | N/A-INFRA | - | Dev script |
| `2cfaa5671` | fix: separate display size from backend genSize in ThumbnailImage | RULE | HONOURED-TESTED | Display and generated sizes are separate (`TileSize`, per Thumbnail Size tier): tests/ui_thumbnail_size.rs::image_thumbnails_render_at_large_and_extra_large asserts a 192px bitmap in a 96px square (revert-checked: drawing at the generated size fails it). |
| `13519da66` | fix: pass None for quality in thumbnail test calls | N/A-INFRA | - | Rust test call fix only |
| `a3d087e8d` | rename input owns keys. | RULE | HONOURED-UNTESTED | ui/pane.rs:889 `if !self.focus.is_focused(window) { return; }` skips type-ahead; no test types into rename. |
| `40f13b2bc` | fix: use .targets() to actually suppress stdout logging in release | N/A-INFRA | - | Tauri log plugin config |
| `f2bd56ca0` | fix(e2e): update preview info test to match actual component | N/A-INFRA | - | Playwright spec only |
| `6895e29a4` | fix: only log to stdout in debug/dev builds | N/A-INFRA | - | Tauri log plugin config |
| `149c5ab71` | fix: remove stdout log target to stop terminal noise | N/A-INFRA | - | Tauri log plugin config |
| `1b018fded` | fix: use --icon-folder CSS variable in all remaining components | N/A-WEBVIEW | - | CSS variable |
| `218f24210` | type-ahead match scrolls into view. | RULE | HONOURED-UNTESTED | ui/pane.rs:932-934 reveal_cursor() after type_ahead match |
| `b92c399c9` | fix: scroll to selected entry after type-ahead match | DUP | - | Duplicate of C:218f24210 |
| `4e8ecf005` | fix: remove path display from preview pane | N/A-WEBVIEW | - | Visual layout of PreviewPane |
| `280173c3b` | fix: auto-select first suggestion in address bar autocomplete | RULE | HONOURED-UNTESTED | Superseded by #711 (L:711-address-enter-confirms-typed-path): Enter confirms the typed path, a suggestion applies only when chosen. GPUI ui/workspace.rs update_suggestions clears the highlighted suggestion, matching #71… |
| `75e4ffe22` | heavy dirs found in a deferred, penalised pass. | RULE | HONOURED-TESTED | model/quick_open.rs:249 finds_matches_and_skips_hidden_and_vcs_dirs (asserts node_modules ranks below primary, :265) |
| `167029df9` | pasted items stay selected. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:412 copy_paste_duplicates_in_place_and_into_folders asserts selected == [notes.txt] |
| `0d9a2d6e0` | fix: Ctrl+P quick open typing broken by $effect re-triggering | N/A-WEBVIEW | - | Svelte $effect re-triggering |
| `2c958cfaf` | drop non-existent paths from recents. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::recent_follows_file_opens_and_drops_vanished_folders`, `model::store::tests::prune_drops_missing_paths_from_both_histories`; each fails with the fix reverted. Pruned off the UI thread on Quick Open, window activation, startup and after delete/move. Review follow-up `634a45828`: one prune in flight; requests meanwhile share one follow-up run (`domain::coalesce`). |
| `b6cd8f44b` | same-folder copy auto-names 'name - Copy'. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:412 copy_paste_duplicates_in_place_and_into_folders; fs_ops.rs:552 |
| `92c38331d` | cut entries look dimmed in every view. | RULE | HONOURED-TESTED | Fixed in `6d5c07617` (2026-12-06). Guarded by `tests/ui_workspace.rs::cut_entries_are_ghosted_and_copies_are_not`; each fails with the fix reverted. |
| `ddc8714fa` | fix: use multiline textarea for tiles view rename input | N/A-WEBVIEW | - | DOM textarea wrapping for tile label |
| `5892db517` | blank-area menu differs from file menu. | RULE | HONOURED-UNTESTED | ui/menus.rs:56 file_menu match: [] arm Paste/New/View vs selection arms |
| `a39e1aaae` | fix: make e2e tests view-mode agnostic | N/A-INFRA | - | Playwright specs and selectors |
| `7fb49e5f0` | inline rename in all three views. | RULE | HONOURED-UNTESTED | ui/pane.rs:1242,1437,1503 editing branches in details/list/tiles; tests/ui_workspace.rs:335 f2 covers one view only |
| `81351127b` | fix: restore missing return in getFileExtensionLabel | N/A-WEBVIEW | - | Icon extension label helper for WebView tile icons |
| `28a01319d` | fix: handle long extensions and known extensionless files in icon labels | N/A-WEBVIEW | - | Icon text label; GPUI uses icon glyphs |
| `8ebb0775a` | fix: prevent extensionless filenames from overflowing tile icons | N/A-WEBVIEW | - | CSS overflow |
| `7654edeb3` | fix: prevent tile-item text overflow for long filenames | N/A-WEBVIEW | - | CSS overflow |
| `0b18a53d8` | fix: eliminate navigation race when launched from CLI with stale saved state | RULE | HONOURED-TESTED | ui_windows::a_launch_folder_replaces_a_stale_saved_pane_but_home_does_not: the launch folder (CLI path or cwd) overrides the restored active pane directly, never visiting the stale saved one; home and / do not override (planWindowLaunch) |
| `ed8b42f8e` | arrows work right after navigating. | RULE | HONOURED-UNTESTED | ui/workspace.rs crumb/sidebar paths call navigate_active then focus_active; tests/ui_workspace.rs:271 covers Enter/Up only |
| `de3ac94a2` | fix: remove mica overlay and radial gradient due to banding artifacts | N/A-WEBVIEW | - | CSS rendering artifact |
| `2edadeac6` | fix: darken Horizon and Rapture theme backgrounds for compositor transparency | N/A-WEBVIEW | - | WebView theme CSS; themes beyond light/dark not ported |
| `112119c68` | fix: make Horizon theme background closer to Ghostty | N/A-WEBVIEW | - | WebView theme CSS |
| `bbe1ee481` | fix: suppress hyprpaper stdout/stderr when restarting | RULE | FEATURE-NOT-PORTED | No wallpaper feature in GPUI |
| `ed6cb30a5` | fix: gate eprintln debug output behind debug_assertions | N/A-INFRA | - | Tauri crate logging hygiene |
| `39b17b5b2` | fix: update @tauri-apps/api to 2.10.1 to match tauri crate 2.10.3 | N/A-INFRA | - | Dependency bump |
| `2ec6bccf2` | fix: remove stale .svelte-kit from src-tauri and fix gitignore | N/A-INFRA | - | Repo hygiene |
| `45a050a3e` | frecent/recent paths matched against query and merged. | RULE | HONOURED-TESTED | Fixed in `ff0a983d5` (2026-12-06). Guarded by `tests/ui_workspace.rs::quick_open_matches_history_now_and_walks_after_the_debounce`, `model::quick_open::tests::history_matches_reach_outside_the_walked_folder`; each fails with the fix reverted. Review follow-up `634a45828`: the walk landing and the prune on open keep the highlight on its path (`tests/ui_workspace.rs::quick_open_keeps_the_highlight_when_results_land`). |
| `da3141f5f` | fix: restart hyprpaper instead of IPC for reliable wallpaper changes | RULE | FEATURE-NOT-PORTED | No wallpaper feature in GPUI |
| `3da123d53` | bounded walk. | RULE | HONOURED-UNTESTED | model/quick_open.rs:35-36 MAIN_SCAN_CAP 500k / DEFERRED_SCAN_CAP 200k |
| `25dbea7d0` | simultaneous toasts stack. | RULE | HONOURED-UNTESTED | ui/workspace.rs:321 uses gpui-component Notification which stacks natively; no test. |
| `68973e310` | no small arbitrary cap. | RULE | HONOURED-UNTESTED | quick_open.rs:35 caps at 500k/200k visited entries, large enough; untested |
| `fa156dcc4` | BFS covers big trees, deferred heavy dirs. | RULE | HONOURED-UNTESTED | model/quick_open.rs:89-103 two-pass walk; no large-tree test |
| `c9bd73d1e` | arrow at edge is a no-op. | RULE | HONOURED-TESTED | domain/navigation.rs:259 grid_views_step_by_columns_and_stop_at_edges |
| `8b9cc3708` | fix: remove border-color transition to eliminate curved selection flash | N/A-WEBVIEW | - | CSS transition |
| `9ef425246` | fix: remove redundant focus ring on details view file items | N/A-WEBVIEW | - | CSS outline |
| `6c94f3e0e` | fix: unify selection highlight and focus ring in file list | N/A-WEBVIEW | - | CSS/DOM styling of Svelte list rows |
| `3356987e9` | fix: use img.decode() for truly async image decoding in preview | N/A-WEBVIEW | - | browser img decode API |
| `85db8b0e7` | thumbnail cache key must include requested size. | SHARED-BACKEND | SHARED | The platform thumbnail disk cache keys by size; the shell's memory cache keys by `TileSize` too. |
| `d42938ed3` | fix: revert to thumbnail approach with larger size for preview pane | N/A-WEBVIEW | - | WebView image loading tradeoff |
| `fa795b38f` | fix: use full-resolution images in preview pane | N/A-WEBVIEW | - | WebView asset loading choice, superseded |
| `388f58415` | fix: set up search event listener before starting search | N/A-WEBVIEW | - | Tauri event listen/invoke ordering; GPUI uses in-process task |
| `c44d33e22` | Quick Open walks from active pane dir. | RULE | HONOURED-UNTESTED | src/ui/picker.rs QuickOpen + model/quick_open.rs:1 walker from pane dir; no test asserts root. |
| `52874e08b` | fix(ci): fix release asset quoting in gh release create | N/A-INFRA | - | CI release pipeline |
| `ce8e6fb1e` | fix: install exact package version in arch_install.sh | N/A-INFRA | - | packaging script |
| `7a8649c1b` | only explicit launch path overrides start dir. | RULE | HONOURED-UNTESTED | src/main.rs:4 uses CLI arg only, ignores cwd; no session restore in GPUI. |
| `d7ad597f8` | fix(ci): build frontend separately, skip beforeBuildCommand in cargo tauri | N/A-INFRA | - | packaging |
| `b0908b763` | CLI path arg opens there. | RULE | HONOURED-UNTESTED | src/main.rs:4-8 canonicalizes arg1 into start; ui/mod.rs:100 falls back to home. Untested. |
| `024cfae88` | fix(ci): add node_modules/.bin to PATH in PKGBUILD, drop macOS/Windows for now | N/A-INFRA | - | CI/packaging |
| `1bcd5dd4c` | explicit launch dir wins over saved state. | RULE | HONOURED-UNTESTED | GPUI has no saved state; src/main.rs:4 arg is start path. |
| `6365bc6b9` | fix(ci): use bun install without frozen-lockfile for cross-platform, fix Arch PATH | N/A-INFRA | - | CI/packaging |
| `ba1064627` | fix(ci): install bun manually in arch container, fix builder PATH | N/A-INFRA | - | CI/packaging |
| `6b0203716` | fix(ci): use cargo tauri instead of bunx, drop macOS x86, bump v0.2.1 | N/A-INFRA | - | CI/release |
| `f88faddeb` | drag-select must end when button released outside. | RULE | HONOURED-TESTED | Window-level capture listeners end the drag on any release; a move with no button held abandons it. tests/ui_marquee.rs a_missed_release_ends_the_drag_without_applying_the_move (revert-checked), a_release_outside_the_list_ends_and_commits. |
| `120a9e8d8` | fix: use CSS grid for list view columns to ensure even distribution | N/A-WEBVIEW | - | CSS grid |
| `cf2f8f640` | fix: improve rapture theme text contrast for secondary/tertiary text | N/A-WEBVIEW | - | CSS theme palette |
| `dd1555459` | fix: make details column headers opaque and adjust rapture background | N/A-WEBVIEW | - | CSS styling |
| `b1c02fc25` | fix: revert tile card surface styles to fix marquee selection lag | N/A-WEBVIEW | - | DOM/CSS paint perf |
| `d31c59082` | fix: remove box-shadow transition from tile items to fix marquee lag | N/A-WEBVIEW | - | DOM/CSS paint perf |
| `11694b6b8` | fix(e2e): fix navigation test failures | N/A-INFRA | - | Playwright test plumbing |
| `e147cfb69` | fix: align default dev port to 1420 across vite and tauri configs | N/A-INFRA | - | dev config |
| `987d54c65` | fix: match tile-item font size (13px) with details view | N/A-WEBVIEW | - | CSS styling |
| `f491abc9f` | fix: bundle Inter font and fix tile name clipping | N/A-WEBVIEW | - | webfont and CSS |
| `1156c7931` | fix: remove unused import and add mut to encoder in thumbnails.rs | N/A-INFRA | - | trivial compile fix |
| `8e847cd6c` | fix: reconcile UI facelift and thumbnail changes after merge conflict | N/A-INFRA | - | merge cleanup, no single contract |
| `17b8a3649` | fix: compilation fixes for Rust tests and thumbnail module | N/A-INFRA | - | compile fix |
| `b4e83e3a6` | Esc closes modal. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:395 permanent_delete_asks_first_and_escape_cancels asserts file survives after escape. |
| `0e3484c02` | child window opens at requested path not saved state. | RULE | HONOURED-TESTED | batch G: same as A:164; tests/ui_windows.rs ctrl_n_opens_this_folder_and_view_with_the_path_selected. |
| `52d0022ae` | new window inherits focused window path/view. | RULE | HONOURED-TESTED | batch G: `ui::WindowRequest` carries the pane's path and view; ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected sets the default view to Details after switching the pane to List and asserts List. |
| `366e12792` | fix: null-check dataTransfer in cross-window drag handlers | N/A-WEBVIEW | - | HTML5 DnD API null-check |
| `c0e459b10` | fix: rapture theme folder icon color and details header background (tauri-6u0j) | N/A-WEBVIEW | - | CSS theme |
| `6483db2aa` | fix: make directory listing commands async to prevent UI freeze (tauri-cj2c) | N/A-WEBVIEW | - | Tauri sync-command main-thread rule; GPUI scans on background executor (ui/pane.rs start_load) |
| `af008e067` | undo/redo must refresh all panes. | RULE | HONOURED-TESTED | batch E (2026-12-07): changed folders re-read in every pane (`apply_dir_changes`): ui_history::undo_refreshes_every_pane_showing_the_folder (fails with that refresh reverted). |
| `7880e21fc` | drag between windows works. | RULE | HONOURED-TESTED | batch G: entry drags carry their window; a drop in another window lands there and is shared. An in-app drag moves; one GPUI hands to the OS copies (a path match grants no move, #1283). ui_windows a_drag_between_windows_moves_and_either_window_undoes_it, an_os_drop_of_our_own_drag_is_shared_with_its_window, a_path_match_never_turns_a_foreign_drop_into_a_move, an_os_drop_on_a_folder_row_goes_into_that_folder. Real-compositor check pending. |
| `efcd206ea` | delete is undoable. | RULE | HONOURED-TESTED | batch E (2026-12-07): ui_history::undo_restores_a_trashed_file_and_redo_trashes_it_again. |
| `29091632a` | list key handlers ignore text-input keystrokes. | RULE | HONOURED-UNTESTED | Inline rename/filter use a focused Input entity (ui/pane.rs:700); README says Space types in inputs; no explicit test. |
| `0c4c164f4` | trailing slash completes children of dir. | RULE | HONOURED-TESTED | src/domain/paths.rs:329 address_input asserts split_autocomplete_input("/usr/") gives dir, empty prefix. |
| `5157bea49` | fix: show house icon in address bar breadcrumb for home directory | N/A-WEBVIEW | - | visual only |
| `4422cd756` | marquee may start anywhere in empty list area. | RULE | HONOURED-UNTESTED | List and Tiles have no floor (the container's top); only Details stops at its header (ui/pane/marquee.rs begin_marquee). |
| `b6a94a912` | file changes propagate to other windows. | RULE | HONOURED-TESTED | batch G: `ui::mutations::publish` re-reads every window's affected listings; ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it (both windows' listings after the drop and the undo). |
| `d9c8e661a` | reopen-closed restores window. | RULE | HONOURED-TESTED | batch W: `ClosedTabRecord.from_closed_window` opens a new window with recovered tab(s) and address bar selected; `ui_windows::ctrl_shift_t_reopens_a_closed_window_with_address_selected`. |
| `7bd3e2c2a` | fix: make details view column headers opaque when scrolling | N/A-WEBVIEW | - | CSS styling |
| `28d24f858` | fix: resolve list/tiles view CSS bugs (icon shift, spacing, selection) | N/A-WEBVIEW | - | CSS layout |
| `a49730bbe` | missing dir falls back to parent. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_deleted_open_folder_falls_back_to_its_nearest_existing_ancestor`, `tests/ui_workspace.rs::history_to_a_deleted_folder_lands_on_its_nearest_ancestor`; each fails with the fix reverted. Review follow-up `9f83913fa`: a fallback during an inline edit returns the keyboard to the list and a failed in-flight rename still reports (`tests/ui_workspace.rs::a_folder_vanishing_under_an_inline_edit_keeps_the_keyboard`). |
| `6be671fb8` | fix: Add missing test setup file required by vitest config | N/A-INFRA | - | vitest plumbing |
| `664131923` | fix: Style theme-select option elements with theme colors | N/A-WEBVIEW | - | HTML select CSS |
| `ee3342076` | refresh of vanished current dir navigates to parent. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_deleted_open_folder_falls_back_to_its_nearest_existing_ancestor`, `tests/ui_workspace.rs::history_to_a_deleted_folder_lands_on_its_nearest_ancestor`; each fails with the fix reverted. Review follow-up `9f83913fa`: a fallback during an inline edit returns the keyboard to the list and a failed in-flight rename still reports (`tests/ui_workspace.rs::a_folder_vanishing_under_an_inline_edit_keeps_the_keyboard`). |
| `3b1ceb62b` | fix: clipboard copy/cut freezes window due to $effect infinite loop | N/A-WEBVIEW | - | Svelte rune reactive loop |
| `6edd68936` | fix: make clipboard commands async to prevent UI freeze | N/A-WEBVIEW | - | Tauri sync-command rule |
| `6c9d750f5` | source refreshed after cross-window DnD move. | RULE | HONOURED-TESTED | batch G: the transfer publishes its affected folders to every window; ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it asserts the source window's listing. |
| `14b86200c` | fix: symlink to directory now navigates instead of opening terminal | SHARED-BACKEND | SHARED | explorer-core vfs.rs:385-393 uses effective (followed) stat for is_dir; GPUI lists via OsVfs.scan_dir ui/pane.rs:236 |
| `2ae00948d` | fix: context menu for list/tiles views and second right-click | N/A-WEBVIEW | - | DOM contextmenu event wiring |
| `5162f7b70` | fix: replace '/' text with folder icon in address bar breadcrumbs | N/A-WEBVIEW | - | visual only |
| `7933ab6de` | fix: use relative path for $lib alias in vitest config | N/A-INFRA | - | vitest plumbing |
| `afeaa70f3` | fix: correct marquee selection box offset with CSS zoom | N/A-WEBVIEW | - | CSS zoom coordinate math |
| `ecfd2673b` | fix: prevent browser context menu on double right-click | N/A-WEBVIEW | - | browser default menu |
| `c00b8fe66` | deleting the open dir (e.g. | RULE | HONOURED-TESTED | Fixed in `08681afca` (2026-12-06). Guarded by `tests/ui_workspace.rs::a_deleted_open_folder_falls_back_to_its_nearest_existing_ancestor`, `tests/ui_workspace.rs::history_to_a_deleted_folder_lands_on_its_nearest_ancestor`; each fails with the fix reverted. Review follow-up `9f83913fa`: a fallback during an inline edit returns the keyboard to the list and a failed in-flight rename still reports (`tests/ui_workspace.rs::a_folder_vanishing_under_an_inline_edit_keeps_the_keyboard`). |
| `441c1658d` | dropping a folder on sidebar pins bookmark. | RULE | FEATURE-NOT-PORTED | ui/sidebar.rs has no on_drop (only pane.rs:1199/1717). |
| `0687569f4` | clipboard is app-wide across windows. | RULE | HONOURED-TESTED | batch G/W: the clipboard state is the app-wide `AppState::clipboard` and `OsClipboard` worker shared by every window; two-window overlapping FIFO Copy/Cut, Cut lease, external Copy override, and settled Copy survival after originating window close tested by `ui_windows::cross_window_overlapping_copy_publishes_latest_to_both_windows`, `cross_window_cut_moves_only_latest_and_external_copy_wins`, `settled_copy_publishes_after_originating_window_closes`. Note (review 2026-12-09): these run on the test `OsClipboard` fake and mostly prove the UI agrees with its FIFO; the production clipboard code was not changed by batch W, so real OS ordering across windows is unverified until the coordinator's real-compositor check. |
| `55ef1a533` | fix: prevent tiles view from freezing by progressive rendering | N/A-WEBVIEW | - | DOM progressive rendering; GPUI virtualizes |
| `efe4dbeff` | open-in-terminal uses per-emulator cwd args. | RULE | HONOURED-UNTESTED | Open in Terminal delegates to the shared files::external_apps::open_in_terminal (per-emulator cwd flags); the shell passes the folder and terminalApp. |
| `6949f9ac6` | context menu stays in viewport. | RULE | HONOURED-UNTESTED | ui/menus.rs uses gpui_kit PopupMenu/ContextMenuExt anchored popup; no test. |
| `b7854a5cb` | no unguarded duplicate shortcuts. | RULE | HONOURED-TESTED | src/domain/keybindings.rs:473 conflicts_cover_duplicates_prefixes_and_respect_scopes |
| `09a0d924e` | fix: Prevent triple paste by stopping event propagation | N/A-WEBVIEW | - | DOM event bubbling; GPUI actions dispatch once |
| `b9765cd60` | folder copy in place works. | RULE | HONOURED-UNTESTED | model/fs_ops.rs:472 copy_tree to a pre-resolved unique target; tests only name planning (fs_ops.rs:552) and ui_workspace.rs:412 for a file. |
| `7dc203254` | fix: Use DOM-based hit testing for tiles view marquee selection | N/A-WEBVIEW | - | DOM geometry hit-testing |
| `3679e5b23` | Enter confirms delete dialog. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:395 permanent_delete_asks_first_and_escape_cancels presses enter and asserts file gone. |
| `4888cb5bb` | detect image format by content. | SHARED-BACKEND | SHARED | Format sniffing is explorer-platform `thumbnails::get_thumbnail_data`. |
| `1ee586c1d` | thumbnail loading must not block list. | RULE | HONOURED-TESTED | Same rule as L:593-thumbnail-scroll-jank (bounded, newest-first queue; domain::thumbnails tests). |
| `84aabf9a9` | fix: DnD Quick Access pinning fallback for WebKitGTK/Wayland | N/A-WEBVIEW | - | WebKitGTK HTML5 DnD workaround; contract covered by C:441c1658d |
| `bb1b2f987` | fix: Content search text clipping and horizontal scroll whitespace | N/A-WEBVIEW | - | CSS layout |
| `80140c3dc` | fix: Increase file header height and improve result item layout | N/A-WEBVIEW | - | CSS layout |
| `ec13ac37c` | fix: Add missing tauri-plugin-clipboard-x-api npm dependency | N/A-INFRA | - | JS dependency |
| `890866da4` | paste accepts files copied by other apps. | RULE | HONOURED-TESTED | Files another program copied paste as a Copy: tests/ui_clipboard.rs::files_another_program_copied_paste_as_a_copy. |
| `167792bab` | reopening search dialog resets state. | RULE | HONOURED-TESTED | The dialog is a fresh entity per open; Escape drops it with its pending pause and search: tests/ui_search.rs::escape_closes_and_stops_the_search. |
| `4d8c64499` | fix: Restore file headers in content search results | N/A-WEBVIEW | - | rendering regression |
| `5ed3e1224` | stream results in time-batched chunks. | RULE | HONOURED-UNTESTED | Results render through a virtual `list` and stream in as the platform's batched events (domain/content_search.rs `Results::ingest`); no timing test. |
| `5d5906883` | fix for wayland compatibility | N/A-WEBVIEW | - | WebKitGTK-specific env vars |
| `d75a97892` | fix: Use CSS-based rounded corners for transparent window | N/A-WEBVIEW | - | CSS radius on transparent webview window |
| `08e3d437d` | while recording a chord keys do not trigger commands. | RULE | HONOURED-UNTESTED | ui/keybindings.rs in-progress editor (WIP, untracked tests); not verified. |
| `7c9e5e92f` | fix: Update E2E tests for correct selectors and thresholds | N/A-INFRA | - | Playwright plumbing |
| `8961618bc` | Ctrl+H toggles hidden. | RULE | HONOURED-TESTED | tests/ui_workspace.rs:186 toggle_hidden_shows_dotfiles_in_every_pane |
| `9ce5e90bc` | details columns resizable with min width. | RULE | HONOURED-UNTESTED | ui/pane.rs:1379 ColumnResize drag; no test. |

## Path-scoped CLAUDE.md rules

| Item | Rule / subject | Class | GPUI status | Evidence |
|---|---|---|---|---|
| R:comp-01 (`src/lib/components/CLAUDE.md`) | Component rules: Root `CLAUDE.md` holds the cross-cutting rules (three view modes, refresh split, no state in component scope). Rules for | N/A-INFRA | - | Docs index only |
| R:comp-02 (`src/lib/components/CLAUDE.md`) | extra Details columns resolve lazily not in scans. | RULE | HONOURED-TESTED | batch E (2026-12-07): Length and Date opened resolve lazily as rows draw (`ui/resolutions.rs`), never in scans: ui_details_metadata::a_rewritten_video_shows_its_new_length. |
| R:comp-03 (`src/lib/components/CLAUDE.md`) | hover highlights immediate, no easing. | RULE | HONOURED-UNTESTED | No with_animation/Animation::new anywhere in src/ui (grep) |
| R:comp-04 (`src/lib/components/CLAUDE.md`) | File-list views and panes: - Pane focus is **state, not DOM focus**: `ExplorerPane` gates its window-level keydown listener on `windowTabsM… | N/A-WEBVIEW | - | DOM focus vs state e2e-locator guidance; GPUI uses focus handles and model active pane |
| R:comp-05 (`src/lib/components/CLAUDE.md`) | File-list views and panes: - Recently active window tabs stay mounted as hidden, inert `.pane-tree.retained` layers (`domain/retained-tabs.… | N/A-WEBVIEW | - | Retained mounted DOM layers; no GPUI equivalent |
| R:comp-06 (`src/lib/components/CLAUDE.md`) | cursor jumps reveal row first. | RULE | HONOURED-UNTESTED | ui/pane.rs:467 reveal_cursor uses scroll_to_item(Nearest) on uniform list; no Ctrl+End scroll test found |
| R:comp-07 (`src/lib/components/CLAUDE.md`) | File-list views and panes: - Never size painted layout from a ResizeObserver measurement committed in a later frame: the pane canvas fills… | N/A-WEBVIEW | - | ResizeObserver frame-delay is DOM-specific |
| R:comp-08 (`src/lib/components/CLAUDE.md`) | File-list views and panes: - Panel resize handles are one component, `ResizeHandle.svelte` (#1925): add a new one with an `edge`, never pri… | N/A-WEBVIEW | - | Svelte component/CSS reuse contract |
| R:comp-09 (`src/lib/components/CLAUDE.md`) | marquee must not trail pointer in image folders. | RULE | HONOURED-UNTESTED | GPUI paints the band as one quad per frame; there is no composited layer to resize. |
| R:comp-10 (`src/lib/components/CLAUDE.md`) | repo-folder badge distinct from folder icon. | RULE | HONOURED-TESTED | batch SC2: a repository folder takes the theme's `--icon-git-badge` and its glyph `--icon-git-badge-glyph` (default `--background-solid`), read together from each theme (`ThemeTokens::git_badge` / `git_badge_glyph`); ui_git::repository_folders_draw_the_git_folder_and_glyph_in_every_view_and_theme (light, dark, aurora, hacker, horizon: the body differs from the ordinary folder and across themes, horizon lavender not its red), domain::theme::tests::the_repository_glyph_is_the_background_unless_a_theme_overrides_it |
| R:comp-11 (`src/lib/components/CLAUDE.md`) | compact repo badge geometry in all views. | RULE | HONOURED-TESTED | batch SC2: since #1490 the badge is the branch glyph on the Git-coloured folder (`domain::file_icons::RepositoryGlyph`, `repositoryEmblem` geometry), drawn by `ui::icons::entry_icon` in Details, List and Tiles; ui_git::repository_folders_draw_the_git_folder_and_glyph_in_every_view_and_theme (centred within 6%, left of 80%, clear of the Tiles caret), domain::file_icons::tests::the_repository_glyph_is_centred_on_the_body_and_clear_of_the_corner (three discs, no corner badge) |
| R:comp-12 (`src/lib/components/CLAUDE.md`) | Details view: - Details header column menus use `fixedMenuPosition` to convert pointer, viewport and rendered menu dimensions through  | N/A-WEBVIEW | - | WebKit zoom offset and DOM event bubbling workaround; Details column menu itself not ported |
| R:comp-13 (`src/lib/components/CLAUDE.md`) | header-only bounded image resolution, never in eager scans. | RULE | HONOURED-TESTED | Same as L:994-details-image-resolution: header-only read per drawn row, bounded cache (ui_details::resolution_shows_the_image_header_size, domain::image_resolution::tests) |
| R:comp-14 (`src/lib/components/CLAUDE.md`) | Details image metadata (#994): A virtual cursor jump can unmount the old focused row before FileList focuses its replacement. A null relate… | N/A-WEBVIEW | - | DOM focus/relatedTarget semantics on virtualized rows |
| R:comp-15 (`src/lib/components/CLAUDE.md`) | columns independent, defaults ordered. | RULE | HONOURED-TESTED | Length, Resolution and Date opened are separate `Column`s with their own width slot and their own `columnVisibility` key (`domain::details_columns`); header, rows and widths iterate one `shown_columns` projection. tests/ui_details.rs length_resizes_through_its_own_separator (Size and Resolution keep their width), length_resolution_and_date_opened_follow_their_toggles (hiding Resolution leaves Length; revert-checked by mapping Resolution onto Length's toggle); domain::details_columns defaults_show_every_column_but_date_opened, a_saved_object_missing_keys_keeps_their_defaults. |
| R:comp-16 (`src/lib/components/CLAUDE.md`) | Overlays, menus and dialogs: - A full-window overlay mounted under `.main-content` (a dialog, or a menu's dismissing `position: fixed; inse… | N/A-WEBVIEW | - | DOM stacking and WebKit :has() cost |
| R:comp-17 (`src/lib/components/CLAUDE.md`) | Overlays, menus and dialogs: - Fixed overlays under root CSS zoom are engine-specific: `fixedFromClient` and `fixedFromRect` divide once on… | N/A-WEBVIEW | - | CSS zoom engine differences |
| R:comp-18 (`src/lib/components/CLAUDE.md`) | AI plugin actions in shared submenu. | RULE | HONOURED-TESTED | 2026-12-07: AI actions share one `AI ›` submenu (ui_plugins::ai_actions_share_one_submenu_and_none_sit_at_the_top_level). |
| R:comp-19 (`src/lib/components/CLAUDE.md`) | Theme from Image in AI submenu for single image. | RULE | FEATURE-NOT-PORTED | Not ported |
| R:comp-20 (`src/lib/components/CLAUDE.md`) | hints follow overrides. | RULE | HONOURED-UNTESTED | ui/picker.rs:338 uses actions::shortcut -> keybindings::effective(store overrides); no test asserting it |
| R:comp-21 (`src/lib/components/CLAUDE.md`) | Overlays, menus and dialogs: - Progress toasts must bypass the generic opacity entrance animation so accepted long-running work is visible… | N/A-WEBVIEW | - | WebKit CSS animation bug workaround |
| R:comp-22 (`src/lib/components/CLAUDE.md`) | Overlays, menus and dialogs: - The floating update notice uses the shared `modal-card` and `btn` control chrome; import `components/modal.c… | N/A-WEBVIEW | - | CSS import ordering |
| R:comp-23 (`src/lib/components/CLAUDE.md`) | About shows packaged version and closes with modals. | RULE | FEATURE-NOT-PORTED | No About command in GPUI (grep) |
| R:comp-24 (`src/lib/components/CLAUDE.md`) | archived files leave Untracked via .gitignore. | RULE | HONOURED-TESTED | batch SC: Archive calls the shared `git_archive_untracked`; ui_scm_actions::archive_keeps_the_path_under_an_ignored_archive (`.archive/drafts/plan.md`, `/.archive/` in .gitignore, nothing new in Untracked). |
| R:comp-25 (`src/lib/components/CLAUDE.md`) | drop on bookmark row moves files, folders pin. | RULE | FEATURE-NOT-PORTED | sidebar.rs has no drop handling (grep drag/drop) |
| R:comp-26 (`src/lib/components/CLAUDE.md`) | Previews: Preview content loading and video frames: `src/lib/state/CLAUDE.md`. Markdown frontmatter: `src/lib/domain/CLAUDE.md`. | N/A-INFRA | - | Docs pointer only |
| R:comp-27 (`src/lib/components/CLAUDE.md`) | Previews: - Zoomed image previews update their `transform` for every pointer move. Keep the compositor hint scoped to `.preview-im | N/A-WEBVIEW | - | CSS compositor hint; GPUI has no image zoom/pan |
| R:comp-28 (`src/lib/components/CLAUDE.md`) | dock never starves file list. | RULE | HONOURED-TESTED | Fixed in `629b0cad0` (2026-12-06). Guarded by `tests/ui_preview.rs::a_vertical_dock_never_starves_the_file_list`; each fails with the fix reverted. |
| R:comp-29 (`src/lib/components/CLAUDE.md`) | Previews: - Markdown preview content is inserted with `{@html}` in `PreviewPane.svelte`, so its element styles require `:global(.. | N/A-WEBVIEW | - | Svelte scoped CSS vs {@html} |
| R:comp-30 (`src/lib/components/CLAUDE.md`) | PDF arrows page before pan/sibling. | RULE | HONOURED-TESTED | PDF arrows page before pan/sibling; the guard is in the viewer's shared key path (tests/ui_pdf_preview.rs fullscreen_arrows_leave_a_focused_link_or_button_alone, fullscreen_arrows_select_pages_and_clamp). |
| R:comp-31 (`src/lib/components/CLAUDE.md`) | parse full CSV before limiting records. | RULE | HONOURED-TESTED | src/domain/preview.rs:716 csv_parses_quotes_newlines_and_bom; :747 csv_rows_are_capped_and_the_total_is_reported |
| R:comp-32 (`src/lib/components/CLAUDE.md`) | HTML preview inert, whole document. | RULE | HONOURED-TESTED | Batch PV-a2: the page is laid out by Blitz in the helper child (no script engine; `model::html_raster::DataOnly` answers only `data:` pictures and fonts and refuses stylesheets, frame documents and every other URL at once: `model::html_raster::tests::the_sandbox_answers_only_data_pictures_and_fonts`, `only_data_pictures_and_inline_styles_load`); the reader fallback is TextView::html (no script engine); model/preview.rs bypasses line truncation (`tests/ui_html_preview.rs::html_renders_as_a_document_and_text_files_stay_source`) |
| R:gg-01 (`src/lib/components/git-graph/CLAUDE.md`) | Git graph rules: These cover the whole feature: `GitGraphView.svelte`, `GitAuthorAvatar.svelte` and this directory, `state/git-graph-*.ts | N/A-INFRA | - | Scope index; graph refresh in GPUI covered by DUP of watcher items (ui/git_graph.rs:160 watch) |
| R:gg-02 (`src/lib/components/git-graph/CLAUDE.md`) | merge-base on exact refs. | RULE | HONOURED-TESTED | Ported `domain::git_graph::branch_ref` (`refs/heads/` and `refs/remotes/`) + `ui/git_graph/filter.rs`; tested in `domain::git_graph::tests::author_filter_and_exact_branch_refs`, `tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`, and `tests/ui_git_graph.rs::merge_base_jump_pages_through_700_commits_to_reveal_fork_point`. |
| R:gg-03 (`src/lib/components/git-graph/CLAUDE.md`) | step by first parents not lanes. | RULE | HONOURED-TESTED | src/domain/git_graph.rs:1090 stepping_follows_first_parents_and_skips_other_lines_and_stashes |
| R:gg-04 (`src/lib/components/git-graph/CLAUDE.md`) | only true base-update merges muted. | RULE | HONOURED-TESTED | Batch GG2: open PRs (head, base, base remote) feed base-update merge muting: tests/ui_git_graph_pr.rs::base_update_merges_are_muted_from_the_open_prs. |
| R:gg-05 (`src/lib/components/git-graph/CLAUDE.md`) | History and lineage: - Graph reference disclosures capture the scroller's actual position when opened. A native scroll notification can arr… | N/A-WEBVIEW | - | Native scroll notification ordering of DOM popover |
| R:gg-06 (`src/lib/components/git-graph/CLAUDE.md`) | Mutations, undo and network operations: - Git-graph undo snapshots come from the Rust mutation command, stay session/repository-scoped in `… | SHARED-BACKEND | SHARED | explorer_platform::git_graph_ops::undo_head_move (HEAD check); GPUI model/git_graph_ops.rs:133 ops::undo; test :301 delete_branch_records_an_undo_that_restores_it |
| R:gg-07 (`src/lib/components/git-graph/CLAUDE.md`) | Mutations, undo and network operations: - Git-graph tabs remount on activation once evicted from the retained-tab set; their snapshot cache… | N/A-WEBVIEW | - | Retained-tab remount cache of WebView; GPUI graph is per-pane entity |
| R:gg-08 (`src/lib/components/git-graph/CLAUDE.md`) | network phase cancellable, pull fail-closed. | RULE | HONOURED-TESTED | Batch GG2: one network operation at a time with fresh ids (ui::git_network), the fast-forward phase is not cancellable and a late cancel keeps its undo: tests/ui_git_graph_network.rs::a_second_network_operation_is_refused_while_one_runs, a_pull_cancelled_after_its_fast_forward_began_still_lands_with_its_undo, the_banner_follows_its_operation_through_cancelling_and_finishing; review round 1: a cancelled Delete + remote keeps the local delete and its undo (`tests/ui_git_graph_network.rs::a_cancelled_delete_plus_remote_keeps_the_local_delete_and_its_undo`), and outcomes toast in the window after the graph is hidden (`a_pull_outliving_its_graph_still_toasts_in_the_window`). |
| R:gg-09 (`src/lib/components/git-graph/CLAUDE.md`) | PR mutations confirmed and repo-pinned. | RULE | HONOURED-TESTED | Batch GG2: mutations go through the platform's git_pr_action behind confirmations naming the repository; badges are re-read before the repository stops being busy: tests/ui_git_graph_pr.rs::create_pr_from_a_branch_chip_reports_its_url_and_badges_it, merge_needs_confirmation_sends_its_method_and_drops_the_merged_badge, approve_needs_confirmation_and_the_dropdown_shows_the_approval; review round 1: busy holds until the badge re-read lands (`tests/ui_git_graph_pr.rs::the_outcome_waits_for_the_badge_re_read`). |
| R:gg-10 (`src/lib/components/git-graph/CLAUDE.md`) | failed PR mutation may have succeeded. | RULE | HONOURED-TESTED | Batch GG2: pending work and outcomes live per repository (ui::git_pr) and survive a remount; uncertain failures need a check before retry; queued merges never claim merged: tests/ui_git_graph_pr.rs::a_pending_approval_survives_a_remount_and_reports_its_outcome, an_uncertain_approval_cannot_retry_until_github_is_checked, a_queued_merge_remains_an_open_pr_and_never_claims_it_merged; review round 1: outcomes are keyed per folder (`directory_key`) and kept while a graph shows the repository (`ui::git_pr::tests::*`, `tests/ui_git_graph_pr.rs::a_shown_graph_keeps_its_repositorys_pr_state`). |
| R:gg-11 (`src/lib/components/git-graph/CLAUDE.md`) | GitHub PR mutations (ADR 0005, ADR 0006): PR CLI subprocess tests must execute the checked-in shell launcher, with their mutable response s… | N/A-INFRA | - | Test fixture plumbing |
| R:gg-12 (`src/lib/components/git-graph/CLAUDE.md`) | avatar failures fall back; consent separate. | RULE | HONOURED-TESTED | Batch GG2: display and Gravatar consent are separate persisted preferences, hidden avatars start no lookups, failures keep the initials: tests/ui_git_graph_avatars.rs::gravatar_consent_is_separate_and_hidden_avatars_look_nothing_up, resolved_avatars_replace_the_initials_and_failures_keep_them; the disk cache's atomic publish and prune rules stay the platform's; review round 1: hidden from the start, no lookup at all (`tests/ui_git_graph_avatars.rs::hidden_avatars_from_the_start_look_nothing_up`); failures expire after 5 minutes and are bounded, scrolled-away requests give way to drawn rows (`domain::git_avatar::tests::failures_are_bounded_and_expire`, `rows_scrolled_away_give_way_to_newly_drawn_rows`). |
| R:gg-13 (`src/lib/components/git-graph/CLAUDE.md`) | Native tests: Native graph fixtures must wait for the reset view's `.file-list` before their repository is deleted, because reset navi | N/A-INFRA | - | Native e2e fixture plumbing |
| R:state-01 (`src/lib/state/CLAUDE.md`) | State-layer rules: Root `CLAUDE.md` holds the refresh split (WHEN=`refresh-manager`, WHETHER=`pane-watch`, HOW=`pane-refresh`) and the no-s | N/A-INFRA | - | Index paragraph |
| R:state-02 (`src/lib/state/CLAUDE.md`) | State-layer rules: - `git-graph-*.ts`, `git-pr-*.svelte.ts`, `git-avatar-cache.ts` → `src/lib/components/git-graph/CLAUDE.md` | N/A-INFRA | - | Pointer |
| R:state-03 (`src/lib/state/CLAUDE.md`) | State-layer rules: - `image-resolution.ts` (Details metadata) → `src/lib/components/CLAUDE.md` § Details view | N/A-INFRA | - | Pointer |
| R:state-04 (`src/lib/state/CLAUDE.md`) | State-layer rules: - `drive-opening.ts` (Linux volumes, ADR 0025) → `src-tauri/src/files/CLAUDE.md` | N/A-INFRA | - | Pointer |
| R:state-05 (`src/lib/state/CLAUDE.md`) | State-layer rules: - `startup-timing.ts`, `window-session.ts` startup marks → `e2e-tauri/CLAUDE.md` § Native qualification | N/A-INFRA | - | Pointer |
| R:state-06 (`src/lib/state/CLAUDE.md`) | State-layer rules: - `terminal-key-handler.ts` → `src/lib/domain/CLAUDE.md` (terminal key ownership) | N/A-INFRA | - | Pointer |
| R:state-07 (`src/lib/state/CLAUDE.md`) | stale watcher event must not refresh new dir. | RULE | HONOURED-UNTESTED | ui/pane.rs:269 watch task dropped via _watch=None; refresh() uses tickets from state.reload; no navigate-race test |
| R:state-08 (`src/lib/state/CLAUDE.md`) | Miller source column refreshes after mutation. | RULE | HONOURED-TESTED | Same rule as L:598-miller-columns-local-mutations (drops_move_into_entries_and_column_folders, revert-checked). |
| R:state-09 (`src/lib/state/CLAUDE.md`) | restore by opaque IDs, trash change republished. | RULE | FEATURE-NOT-PORTED | Trash view not ported (brief) |
| R:state-10 (`src/lib/state/CLAUDE.md`) | cap 20 rows, cancel superseded walk. | RULE | HONOURED-TESTED | Local rows render at once, the walk waits 150 ms and new input drops the old stream (#600/#651/#1007): tests/ui_workspace.rs::quick_open_matches_history_now_and_walks_after_the_debounce, quick_open_keeps_local_rows_while_walking_and_new_input_leaves_the_old_walk. The start folder is in the recent list (quick_open_offers_the_folder_the_window_opened_on). |
| R:state-11 (`src/lib/state/CLAUDE.md`) | title follows active path from creation. | RULE | HONOURED-UNTESTED | ui/workspace.rs:133 focus_active at construction sets title; :314 on Navigated; only pure format tested (domain/paths.rs:308 window_titles) |
| R:state-12 (`src/lib/state/CLAUDE.md`) | new window focuses address bar after initial path. | RULE | HONOURED-TESTED | batch G/W: as f39b21d6f; the path is known before the first listing, so selection happens at creation, survives mid-load settings changes, cancels on Ctrl+T during slow startup, and a late listing never refocuses (`ui_windows::a_late_first_listing_keeps_what_was_typed`, `opening_a_tab_during_slow_new_window_startup_cancels_address_selection`, `new_window_address_selection_survives_settings_change_during_slow_load`). |
| R:state-13 (`src/lib/state/CLAUDE.md`) | Windows: titles, launch and startup: - Startup marks belong to one owner: `window-session` records `mount`/`settings-ready`/`commands-ready… | N/A-INFRA | - | Native qualification instrumentation |
| R:state-14 (`src/lib/state/CLAUDE.md`) | one owner of kind precedence. | RULE | HONOURED-UNTESTED | domain/preview.rs PreviewKind used by model/preview.rs:226; Svelte untracked-read part N/A |
| R:state-15 (`src/lib/state/CLAUDE.md`) | video frame guarded by full revision. | RULE | HONOURED-TESTED | Video frames come from the preview's own player, keyed by the full revision like L:607 (batch PV-b: tests/ui_video_preview.rs a_rewritten_video_reopens_from_its_start). |
| R:state-16 (`src/lib/state/CLAUDE.md`) | Previews: Rendering rules for previews (HTML, CSV, PDF, Markdown, image zoom, docks): `src/lib/components/CLAUDE.md` § Previews. | N/A-INFRA | - | Pointer |
| R:domain-01 (`src/lib/domain/CLAUDE.md`) | Domain-layer rules: `domain/` is pure logic with no framework dependencies. Rules for domain modules that live with their main consumer: | N/A-INFRA | - | Index |
| R:domain-02 (`src/lib/domain/CLAUDE.md`) | Domain-layer rules: - `zoom.ts` (`fixedFromClient`, `fixedFromRect`, `fixedMenuPosition`), `marquee-rect.ts`, `overlays.ts`, `retained-tabs. | N/A-INFRA | - | Pointer |
| R:domain-03 (`src/lib/domain/CLAUDE.md`) | Domain-layer rules: - `git-graph*.ts` (lineage from `assignLayout`) → `src/lib/components/git-graph/CLAUDE.md` | N/A-INFRA | - | Pointer |
| R:domain-04 (`src/lib/domain/CLAUDE.md`) | Domain-layer rules: - `quick-open-ranking.ts` → `src/lib/state/CLAUDE.md` § Quick Open | N/A-INFRA | - | Pointer |
| R:domain-05 (`src/lib/domain/CLAUDE.md`) | terminal owns keys except allowlist. | RULE | HONOURED-TESTED | batch F: see L:496 and L:608 (`tests/ui_terminal.rs`). |
| R:domain-06 (`src/lib/domain/CLAUDE.md`) | peek header stable across stages. | RULE | HONOURED-TESTED | domain/list_flow.rs opening_never_moves_the_header_at_any_row_and_height; spill_takes_the_column_and_the_next_then_more. |
| R:domain-07 (`src/lib/domain/CLAUDE.md`) | feedback matches source kind. | RULE | FEATURE-NOT-PORTED | No bookmark drop surface in sidebar.rs |
| R:domain-08 (`src/lib/domain/CLAUDE.md`) | only scalar frontmatter becomes panel, else plain Markdown. | RULE | HONOURED-TESTED | Only scalar and flat-list frontmatter becomes the panel; anything else stays plain Markdown: domain::frontmatter tests; tests/ui_preview.rs::markdown_frontmatter_shows_as_a_properties_panel. |
| R:domain-09 (`src/lib/domain/CLAUDE.md`) | Launch parameters: Read every one-shot launch query parameter through `launchRequest` in `domain/window-launch-plan.ts` so a recovered docu | N/A-WEBVIEW | - | Renderer-recovery reload replay; native process has no document reload |
| R:themes-01 (`src/lib/themes/CLAUDE.md`) | Theme rules: - Repository-folder Git badges read `--icon-git-badge` from each active theme; keep it distinct from `--icon-folder` (th | DUP | - | Duplicate of R:comp-10 |
| R:themes-02 (`src/lib/themes/CLAUDE.md`) | Theme rules: - Keep the badge's compact corner geometry (`FileIcon.svelte`) and its `--icon-git-badge` / `--icon-git-badge-glyph` the | DUP | - | Duplicate of R:comp-11 |
| R:themes-03 (`src/lib/themes/CLAUDE.md`) | tinted git names >=4.5:1 on list. | RULE | HONOURED-TESTED | src/domain/theme.rs:294 git_status_colours_are_readable_on_the_list |
| R:tauri-01 (`src-tauri/CLAUDE.md`) | Native crate rules: All Tauri commands must be `async fn` (root `CLAUDE.md`). Most modules sit flat in `src/`, so rules for some of them liv | N/A-INFRA | - | Tauri command rule |
| R:tauri-02 (`src-tauri/CLAUDE.md`) | Native crate rules: \| Module \| Rules \| \| --- \| --- \| \| `git_*.rs`, `github.rs`, `git_avatar.rs` \| `src/lib/components/git-graph/CLA… | N/A-INFRA | - | Index |
| R:tauri-03 (`src-tauri/CLAUDE.md`) | Native crate rules: Window creation paths (Rust main, fresh child, parked warm window: `main.rs`, `window_launch.rs`, `warm_pool.rs`) must s | DUP | - | Same lesson as R:state-11 |
| R:tauri-04 (`src-tauri/CLAUDE.md`) | orderly exits disarm unclean-exit marker. | RULE | FEATURE-NOT-PORTED | No crash/session marker in GPUI |
| R:tauri-05 (`src-tauri/CLAUDE.md`) | Crate and test layout: - Rust test modules included with `#[path]` from production modules belong in `src-tauri/test_support/`, not Cargo's… | N/A-INFRA | - | Test layout |
| R:tauri-06 (`src-tauri/CLAUDE.md`) | Crate and test layout: - The native crate is a desktop application library with no Rust doctest examples; keep `[lib] doctest = false` so s… | N/A-INFRA | - | Build config |
| R:tauri-07 (`src-tauri/CLAUDE.md`) | Portable tests: Unix subprocess fixtures must execute checked-in launchers and read generated scripts as shell input. A concurrent fork  | N/A-INFRA | - | Test fixture plumbing |
| R:tauri-08 (`src-tauri/CLAUDE.md`) | Portable tests: Cross-platform batch-worker tests must derive absolute paths from `tempfile` instead of Unix literals such as `/drive/a` | N/A-INFRA | - | Test portability |
| R:tauri-09 (`src-tauri/CLAUDE.md`) | Portable tests: Gate a platform-only Rust test module as a whole, including its imports and helpers. Gating only its test functions can  | N/A-INFRA | - | Test gating |
| R:tauri-10 (`src-tauri/CLAUDE.md`) | Portable tests: Tauri Rust listeners (`app.listen`) are not a lossless test oracle: an emit contending with any other emit on the same a | N/A-WEBVIEW | - | Tauri event bus test issue |
| R:tauri-11 (`src-tauri/CLAUDE.md`) | Portable tests: Use private XDG config/data/cache directories for the native library suite: rename completion consults installed provena | N/A-INFRA | - | Test isolation |
| R:tauri-12 (`src-tauri/CLAUDE.md`) | PTY tests (`terminal.rs`): PTY output and exit notifications come from independent threads. Native tests that inspect the complete transcri… | N/A-INFRA | - | Terminal test plumbing |
| R:tauri-13 (`src-tauri/CLAUDE.md`) | Git discard tests (`git_discard.rs`): External-filter discard tests must check index/worktree cleanliness with native Git. libgit2 does not… | N/A-INFRA | - | Test fixture advice; discard not ported |
| R:tauri-14 (`src-tauri/CLAUDE.md`) | autoreload must observe symlink target. | RULE | HONOURED-TESTED | Fixed in `25b49008c` (2026-12-06). Guarded by `tests/ui_settings.rs::a_symlinked_settings_json_reloads_when_its_target_changes`, `model::settings_file::watch_dir_tests::a_link_chain_adds_each_target_folder_once`; each fails with the fix reverted. |
| R:tauri-15 (`src-tauri/CLAUDE.md`) | removing recursive ancestor must not drop nested watches. | SHARED-BACKEND | SHARED | batch E (2026-12-07): the platform's config watcher owns retargets and nested-root restoration. |
| R:tauri-16 (`src-tauri/CLAUDE.md`) | GTK drag receiver acknowledgement: Vendored Wry must acknowledge accepted filesystem URI receipt as well as later motion: GTK delivers sele… | N/A-WEBVIEW | - | Vendored Wry/GTK WebView drag transport |
| R:files-01 (`src-tauri/src/files/CLAUDE.md`) | Files backend rules: `system::open_recycle_bin` (`src-tauri/src/system.rs`) and `search_cache.rs` sit outside this directory but their rule… | N/A-INFRA | - | Index |
| R:files-02 (`src-tauri/src/files/CLAUDE.md`) | Quick Open search cache and recursive watches (#600, #651, #1007; ADR 0013, ADR 0014): The frontend half (20-row cap, debounce, stream inva… | N/A-INFRA | - | Pointer |
| R:files-03 (`src-tauri/src/files/CLAUDE.md`) | cached walks only while invalidation watch is live. | RULE | HONOURED-TESTED | batch ST: Quick Open uses the platform's `SearchCacheWatch` through `model::quick_open::Coverage`: `coverage::an_external_change_invalidates_the_cached_listing`, `a_root_whose_watch_failed_is_not_covered`, `searching_another_root_releases_the_previous_one`, `a_watch_installed_for_a_replaced_root_is_released` |
| R:files-04 (`src-tauri/src/files/CLAUDE.md`) | cancel releases watch demand. | RULE | HONOURED-TESTED | batch ST: `coverage::a_cancelled_search_leaves_a_slow_registration_and_keeps_no_coverage` (cancellation reaches watch admission: the waiter leaves a blocked registration and the late watch is not kept), `dropping_the_stream_cancels_the_walk` |
| R:files-05 (`src-tauri/src/files/CLAUDE.md`) | recheck demand per root. | SHARED-BACKEND | SHARED | batch ST: per-root demand checks during multi-root recovery live in the platform's `search_observation` (#2046), which the shell uses through `SearchCacheWatch`; the shell's `Coverage` holds one root at a time, so it has no multi-root recovery of its own |
| R:files-06 (`src-tauri/src/files/CLAUDE.md`) | Real-watcher timing tests (#1152): Real-watcher timing tests must also wait for the backend watch and frontend listener to be ready, then a… | N/A-INFRA | - | Test harness plumbing |
| R:files-07 (`src-tauri/src/files/CLAUDE.md`) | trash:// view lists and restores. | RULE | FEATURE-NOT-PORTED | GPUI has no trash view (only sidebar link to XDG Trash/files) |
| R:files-08 (`src-tauri/src/files/CLAUDE.md`) | open system trash view per platform via FileManager1. | RULE | FEATURE-NOT-PORTED | No Open-in-System-File-Manager for trash in GPUI |
| R:files-09 (`src-tauri/src/files/CLAUDE.md`) | never proof trash view via gio/xdg-open. | RULE | FEATURE-NOT-PORTED | Not ported: no external trash launch in GPUI |
| R:files-10 (`src-tauri/src/files/CLAUDE.md`) | restore name from PKEY_FileName. | RULE | FEATURE-NOT-PORTED | GPUI has no trash restore; Unix-only paths |
| R:files-11 (`src-tauri/src/files/CLAUDE.md`) | only mounted drives navigable, no per-poll refetch. | RULE | HONOURED-UNTESTED | ui/sidebar.rs:51 removable_drives lists /run/media\|/media dirs only (mounted); no UDisks/rclone/live push, re-read each render sidebar.rs:171 |
| R:files-12 (`src-tauri/src/files/CLAUDE.md`) | Linux volumes (#677, #888; ADR 0025): ADR 0025 governs Linux volume mount authority, eligible targets, path validation, and mount timeout/c… | N/A-INFRA | - | Docs/evidence process for volume work |
| R:renderer-01 (`src-tauri/src/renderer_owner/CLAUDE.md`) | Renderer recovery rules: macOS and Linux recover a terminated web process through one shared path (`renderer_owner::on_renderer_terminated`… | N/A-WEBVIEW | - | WebKit/WKWebView renderer process loss; GPUI has no web process |
| R:clipboard-01 (`src-tauri/src/clipboard/CLAUDE.md`) | accepted clipboard write publishes invalidation. | RULE | HONOURED-TESTED | Writes go to the process-wide platform worker and the shell mirrors its revision (domain/clipboard.rs `Mirror`): tests/ui_clipboard.rs::a_replaced_cut_is_never_moved, a_cut_dims_its_items_and_one_paste_moves_them. |
| R:clipboard-02 (`src-tauri/src/clipboard/CLAUDE.md`) | mixed image/file clipboard routing. | SHARED-BACKEND | SHARED | Routing and availability are the platform's `clipboard/content.rs`; report attachments stay in the Tauri app. |
| R:nfd-01 (`src-tauri/src/native_file_drag/CLAUDE.md`) | unknown copy intent cancels drop not move. | RULE | FEATURE-NOT-PORTED | GPUI has no native OS drag-out; in-app EntryDrag always Move pane.rs:1722 |
| R:nfd-02 (`src-tauri/src/native_file_drag/CLAUDE.md`) | verified file:// URIs on drag-out. | RULE | FEATURE-NOT-PORTED | GPUI has no native drag-out of files; only ExternalPaths drop in pane.rs:1717 |
| R:wallpaper-01 (`src-tauri/src/wallpaper/CLAUDE.md`) | Wallpaper platform checks: Modules enabled by `cfg(any(target_os = "macos", test))` also compile in Windows library tests. A helper used on… | N/A-INFRA | - | Lint/CI platform validation; GPUI has no wallpaper module |
| R:e2e-01 (`e2e/CLAUDE.md`) | Browser Playwright test rules: These specs run against `mock-invoke.ts` and are blind to backend timing (root `CLAUDE.md`, three test tiers… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-02 (`e2e/CLAUDE.md`) | Locators and readiness: - Pane focus is state: assert on `.explorer-pane.active`, not on `document.activeElement`. Retained tabs stay mount… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-03 (`e2e/CLAUDE.md`) | Locators and readiness: - Settings browser tests must target named controls (for example `.color-theme-select`), not `select.first()`: asyn… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-04 (`e2e/CLAUDE.md`) | Locators and readiness: - Column visibility tests must assert mounted row cells as well as headers: they render independently. Require none… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-05 (`e2e/CLAUDE.md`) | Locators and readiness: - Multi-step WebKit interaction tests must wait for an opened modal to become hidden after Escape before focusing t… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-06 (`e2e/CLAUDE.md`) | Locators and readiness: - Keep clock-exact debounce coverage in fake-timer domain tests: an E2E runner may stall between synthetic keystrok… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-07 (`e2e/CLAUDE.md`) | Locators and readiness: - Modal evidence (for example About, #755) must finish CSS animations (`page.screenshot({ animations: "disabled", .… | N/A-WEBVIEW | - | CSS animation in WebView screenshots |
| R:e2e-08 (`e2e/CLAUDE.md`) | Locators and readiness: - Marquee tests read the band through `getBoundingClientRect()`, which includes the transform, and sample pixels at… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-09 (`e2e/CLAUDE.md`) | Clocks: Playwright `page.clock.install()` still advances with real time. Tests that assert exact elapsed or remaining labels mus | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-10 (`e2e/CLAUDE.md`) | Clocks: Tiles Folder Peek motion probes must control both rAF and `performance.now()` through Playwright's clock. Six wall-clock | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-11 (`e2e/CLAUDE.md`) | Peek and List geometry: Spring peek state becomes observable before its List card finishes opening. Synthetic drag probes that target row e… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-12 (`e2e/CLAUDE.md`) | Peek and List geometry: List peek lineage includes the card's outer folder as well as nested groups. Geometry assertions must select the gu… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2e-13 (`e2e/CLAUDE.md`) | HTML preview CSP: For HTML preview CSP browser tests, route the forbidden image to a valid fixture and assert it never reaches the route p | N/A-INFRA | - | Playwright CSP test oracle; harness only |
| R:e2e-14 (`e2e/CLAUDE.md`) | Scenario budgets: The video-marker theme matrix splits view-mode markers, preview transitions and large-Tiles refresh into independent tes | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-01 (`e2e-tauri/CLAUDE.md`) | Native (Tauri-binary) test rules: Build and run commands are in root `CLAUDE.md`. The native suite's `bun run check:e2e:tauri` is a CI step… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-02 (`e2e-tauri/CLAUDE.md`) | Native qualification (ADR 0021): Native qualification must bind resource sampling to the verified manifest binary, retain run-specific driv… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-03 (`e2e-tauri/CLAUDE.md`) | WebDriver sessions and probes: - A native WebDriver command can block until WebKitWebDriver deletes the session. Diagnose that interval wit… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-04 (`e2e-tauri/CLAUDE.md`) | WebDriver sessions and probes: WebKitWebDriver may evaluate `browser.execute` in an isolated JavaScript world. Use DOM events/state to comm… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-05 (`e2e-tauri/CLAUDE.md`) | WebDriver sessions and probes: Native crop oracles measure loaded first-frame pixels and intrinsic preview dimensions. Use bounded load/err… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-06 (`e2e-tauri/CLAUDE.md`) | WebDriver sessions and probes: For Windows native transfer waits, use one renderer-side observer through `executeAsync` to correlate the re… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-07 (`e2e-tauri/CLAUDE.md`) | WebDriver sessions and probes: Native Git-watch readiness probes read `e2eGitWatches` by `directoryKey`, the same key published by `api/git… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-08 (`e2e-tauri/CLAUDE.md`) | child metadata change reaches watched parent. | RULE | HONOURED-TESTED | Batch FP: a root watcher reload marks every reachable open peek without its own watch stale (`PaneState::refresh_unwatched_peeks`), so an evicted peek refreshes through its ancestor: tests/ui_peek.rs::the_newest_sixteen_peeks_are_watched_and_a_root_change_refreshes_the_rest (revert-checked: the 17th peek kept its stale listing). |
| R:e2etauri-09 (`e2e-tauri/CLAUDE.md`) | WebDriver sessions and probes: Native graph fixtures must wait for the reset view's `.file-list` before their repository is deleted, becaus… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-10 (`e2e-tauri/CLAUDE.md`) | Clipboard probes: PR native smoke checks stay Linux-only. New native specs are discovered by the full WDIO glob on dev-push Windows runs;  | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-11 (`e2e-tauri/CLAUDE.md`) | Clipboard probes: Independent Windows native clipboard probes must await PowerShell asynchronously. The first shell/module launch can exha | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-12 (`e2e-tauri/CLAUDE.md`) | Clipboard probes: Windows PowerShell 5.1 emits a `ConvertFrom-Json` array as one pipeline object. Assign it directly to `[string[]]`; wrap | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:e2etauri-13 (`e2e-tauri/CLAUDE.md`) | Clipboard probes: The #1194 smoke artifact reached the PowerShell-ready marker, then stalled in `Get-Clipboard -Format FileDropList` for t | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-01 (`tests/CLAUDE.md`) | Vitest suite rules: The default home for every fix's regression test (root `CLAUDE.md`, three test tiers). Browser-test rules: `e2e/CLAUDE.m | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-02 (`tests/CLAUDE.md`) | Workers and deadlines: The unit suite defaults to four workers to bound concurrent cold transforms; explicit Vitest worker overrides remain… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-03 (`tests/CLAUDE.md`) | Workers and deadlines: The graph-lineage unit file includes a wall-clock hover budget, and the 5,001-activation registry churn file a deadl… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-04 (`tests/CLAUDE.md`) | Teardown: `createWindowTabsManager().dispose()` is asynchronous: await it in test teardown so explorer directory-listener cleanup  | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-05 (`tests/CLAUDE.md`) | Compiler and typecheck probes: The native suite's public TypeScript command uses incremental compiler metadata under node_modules/.cache. R… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-06 (`tests/CLAUDE.md`) | Compiler and typecheck probes: Compiler regression probes resolve TypeScript's CLI through Node package resolution from the test module. Re… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-07 (`tests/CLAUDE.md`) | Compiler and typecheck probes: `tests/child-env-compile.test.ts` (Windows metadata check for the child-env compiler regression, #1179): see… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:tests-08 (`tests/CLAUDE.md`) | Website relay imports: The root Vitest suite imports the report relay from `website/`; keep its `@vercel/blob` runtime and compatible Undic… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:webapi-01 (`website/api/CLAUDE.md`) | Report relay rules: The relay is deployed independently of the app; deploy it alongside app changes that depend on it. The attachment rules  | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:webapi-02 (`website/api/CLAUDE.md`) | Attachments (ADR 0029): User-report images and videos are hosted as public Vercel Blobs before the relay creates the GitHub issue. Producti… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:webapi-03 (`website/api/CLAUDE.md`) | Tokens and spam counters: The public report relay under `website/api/` uses `GITHUB_ISSUE_TOKEN` only for issue creation. Production spam c… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:webapi-04 (`website/api/CLAUDE.md`) | Root test harness: The root Vitest suite imports the report relay from `website/`; keep its `@vercel/blob` runtime and compatible Undici ma | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:ci-01 (`.github/workflows/CLAUDE.md`) | CI trigger policy: Only `ci.yml` and the Linux matrix entry in `e2e-tauri.yml` run on PRs into dev; PRs into main run only `release-gate.ym | N/A-INFRA | - | CI/release pipeline process |
| R:ci-02 (`.github/workflows/CLAUDE.md`) | CI trigger policy: Every workflow that runs on dev pushes (ci.yml, e2e-tauri.yml, macOS Smoke and the path-scoped suites) declares the same | N/A-INFRA | - | CI/release pipeline process |
| R:ci-03 (`.github/workflows/CLAUDE.md`) | CI trigger policy: Trigger changes and required-check changes must be coordinated. Before publishing removal of macOS Smoke's PR trigger, r | N/A-INFRA | - | CI/release pipeline process |
| R:ci-04 (`.github/workflows/CLAUDE.md`) | CI trigger policy: Run `bunx vitest run tests/ci-trigger-policy.test.ts` to validate admission. | N/A-INFRA | - | CI/release pipeline process |
| R:ci-05 (`.github/workflows/CLAUDE.md`) | CI trigger policy: PRs into `main` run no CI (#1367): their code already passed its dev push. `release.yml`'s `dev-ci-gate` (`scripts/relea | N/A-INFRA | - | CI/release pipeline process |
| R:ci-06 (`.github/workflows/CLAUDE.md`) | CI trigger policy: After a release is published, `release.yml`'s `homebrew` job writes `Casks/tauri-explorer.rb` to `<owner>/homebrew-tap`, | N/A-INFRA | - | CI/release pipeline process |
| R:ci-07 (`.github/workflows/CLAUDE.md`) | CI trigger policy: `ci-auto-rerun.yml` (`workflow_run`, so the default-branch copy runs) re-runs a failed first attempt's failed jobs once, | N/A-INFRA | - | CI/release pipeline process |
| R:ci-08 (`.github/workflows/CLAUDE.md`) | CI trigger policy: ci.yml has no report-only jobs (#1802): each runner slot waits in the queue, and a seconds-long job once waited 13 minut | N/A-INFRA | - | CI/release pipeline process |
| R:ci-09 (`.github/workflows/CLAUDE.md`) | CI trigger policy: `e2e-shard-timings.yml` (weekly) pushes nothing: the repository does not let GITHUB_TOKEN open PRs. It uploads the regen | N/A-INFRA | - | CI/release pipeline process |
| R:ci-10 (`.github/workflows/CLAUDE.md`) | Tauri Linux apt packages (#1371): Every job that needs Tauri's Linux system libraries installs them through `.github/actions/tauri-linux-de… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-11 (`.github/workflows/CLAUDE.md`) | Browser jobs in the Playwright container (#1367): `chromium`, `chromium-view-modes` and `webkit-tests` run in `mcr.microsoft.com/playwright… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-12 (`.github/workflows/CLAUDE.md`) | Shared browser-test bundle (#1381): The `e2e-build` job builds the frontend once per run with `E2E_BROWSER_BUILD=1 bun run build` and uploa… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-13 (`.github/workflows/CLAUDE.md`) | Shared browser-test bundle (#1381): It is the production bundle with E2E hooks off, as on the dev server, plus a chunk at the exact URL of… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-14 (`.github/workflows/CLAUDE.md`) | Dev-push impact map (#1386): On dev pushes (only: not PRs, main pushes, the schedule or dispatch, none of which publish) both Chromium jobs… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-15 (`.github/workflows/CLAUDE.md`) | Dev-push impact map (#1386): PRs pick the map with `scripts/impact-map-source.mjs`: the newest unexpired `e2e-impact-map` artifact whose pr… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-16 (`.github/workflows/CLAUDE.md`) | PR test selection (#1175): On `pull_request`, ci.yml's `changes` job narrows each tier from the PR merge diff (`HEAD^1...HEAD`) and nothing… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-17 (`.github/workflows/CLAUDE.md`) | PR test selection (#1175): `vitest related` follows imports only. Tests that read files as text are found by the selector's text scan (path… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-18 (`.github/workflows/CLAUDE.md`) | PR test selection (#1175): Inert changes (#1974). Browser tiers ignore the root install scripts (`arch_install.sh`, `mac_install.sh`) and a… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-19 (`.github/workflows/CLAUDE.md`) | E2E test-impact map (#1368): `e2e-impact-map.yml` (nightly on dev, and manual dispatch) runs every Chromium spec with `E2E_COVERAGE=1 ALL_V… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-20 (`.github/workflows/CLAUDE.md`) | E2E test-impact map (#1368): On PRs the `changes` job installs dependencies with `--ignore-scripts` (TypeScript finds each hunk's function… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-21 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): ci.yml runs the unit tests, each Rust suite (fmt, clippy, tests) and each browser shard through `scripts/test-ca… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-22 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Inputs stay `$TURBO_DEFAULT$` plus exclusions: explicit include globs also hash git-ignored files such as `src-t… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-23 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Each exclusion must cover only files the target never reads. `tests/test-cache.test.ts` asks Turborepo which fil… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-24 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Trust: GitHub's artifact service, rather than a workflow boolean or an outside-checkout directory, enforces owne… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-25 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Artifacts use `trusted-test-cache-v3-<os>-<arch>-<image>-<image version>-<target>-<run>-<attempt>`. Restore comp… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-26 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): A run becomes queued/in progress again during reruns, so verify the producing attempt's provenance through GitHu… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-27 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Restore keeps looking across artifacts and attempts until the record's target, task and hash match the request a… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-28 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Each saved artifact contains `result.json` and `entries.tar` to preserve entry creation times through zip transp… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-29 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Reading the cache: every cached job's step summary has one line per target, and each required gate (`frontend`:… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-30 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Suspected stale hit: check out the commit and run `node scripts/test-cache.mjs explain --task ci:<target>` with… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-31 (`.github/workflows/CLAUDE.md`) | Test-result cache (#1176): Bypassing: dispatch CI manually with `test_cache` unticked to re-run every target once. That run is read-only, s… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-32 (`.github/workflows/CLAUDE.md`) | macOS signing (#1671): `release.yml`'s macOS entry and the manual `macos-signing-check.yml` both build through `scripts/macos-release-build… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-33 (`.github/workflows/CLAUDE.md`) | Windows signing (#1978): `release.yml`'s Windows build signs the MSI and NSIS installers through SignPath Foundation only when the reposito… | N/A-INFRA | - | CI/release pipeline process |
| R:ci-34 (`.github/workflows/CLAUDE.md`) | Native E2E target cache (ADR 0022): Per ADR 0022, the native E2E target cache (`e2e-tauri.yml`) is keyed by the exact Rust compiler identit… | N/A-INFRA | - | CI/release pipeline process |
| R:pkg-01 (`packaging/CLAUDE.md`) | Packaging rules: The Linux FileChooser portal is selected through the user's `~/.config/xdg-desktop-portal/portals.conf`; do not add depr | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-01 (`docs/CLAUDE.md`) | Documentation rules: Code-map and lesson conventions are in root `CLAUDE.md` § Documentation. | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-02 (`docs/CLAUDE.md`) | Documentation rules: Install instructions have executable contracts: `tests/portal-filechooser-documentation.test.ts` (the FileChooser setu… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-03 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - Architecture passes resume from the ledger's `Covered through` commit, not the previous… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-04 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - Keep architecture recurrence counts separate from corrections made inside a feature PR.… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-05 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - PR bodies are mutable evidence: attribute post-merge integration results to the commit/… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-06 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - Audit feature completion at the tested interaction: a native folder-hover spring probe… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-07 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - Recheck closed follow-ups for explicit residuals: #1269 closed while #1283 retained lat… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-08 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - A closed destination follow-up can remove its old revision policy entirely: #1287 route… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
| R:docs-09 (`docs/CLAUDE.md`) | Architecture passes (`architecture-pressure.md`): - Closed-tab peek restoration keeps only bounded membership in memory, not listing/watch… | N/A-INFRA | - | Test/CI/docs process; no product behaviour |
