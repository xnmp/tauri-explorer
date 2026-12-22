# Subtractive-refactor survey: feat/gpui-migration (read-only, 2026-12-12)

Paths are relative to `src-tauri/crates/explorer-gpui/` unless stated otherwise. Line numbers are at HEAD `795f2f109`.
Line estimates count non-test code plus the tests that exist only to pin a deleted mechanism. "Net" means after any small replacement code.

## Ranking

| # | Area | Est. lines deleted (net) | Risk | Coverage of the remaining behaviour |
|---|---|---|---|---|
| 1 | Watch registration stack (DV2, PV-a2-W1) | 900-1,300 (about 500 src, the rest tests) | Medium | Good: ui_workspace, ui_miller, ui_peek, ui_git and ui_git_graph drive ManualWatcher |
| 2 | Folder-preview watches (DV2 rounds 2-3) | about 550 (220 src, about 300 tests, plus a lesson) | Low-Med (scope cut) | The deleted tests are the spec. The listing-driven refresh stays tested |
| 3 | Unreleased-GPUI format migrations, history seed and hand-over | 350-450 | Low (no GPUI users) | store.rs, history.rs and settings_file unit tests. Most of the deleted tests pin migrations |
| 4 | Cross-window TransferRegistry (W) | about 330 | Very low | ui_windows transfer and tear-off tests |
| 5 | HTML parse budget (PV-a2 round 2) | about 470 | Medium | ui_html_preview. A crash or deadline in the child already gives "cannot preview" |
| 6 | SVG: in-child filter planning plus the out-of-process side ladder | 200-250 (delete one of the two) | Medium | svg_worker and picture tests |
| 7 | Math crash bisect and timeout split (PV-a-R3) | about 120 | Low | ui_markdown_math |
| 8 | Peek and Miller listing caches, three debounce policies | 250-350 | Medium | Good: model unit tests, ui_peek, ui_miller |
| 9 | Raster decode budget (PR1, A:185 rounds 1-7) | 1,200-1,600 if decode moves into the helper child | High (macOS child has no memory limit; perf) | picture_peak, model::picture |
| – | Inherent or skip | Terminal (TM), video, spring-load, #2122 config_merge, PICK2 | – | – |

---

## 1. Watch registration stack (DV2 rounds 1-3, PV-a2 rounds 2-3)

Review rounds added these mechanisms, each with the failure it prevents:
- `model/watch.rs:70-136` `RegistrationLocks`/`RegistrationPermit`, plus `PendingWatch::key` (`:43-67`) and the keyed branch of `AppState::spawn_registration` (`ui/app_state.rs:827-850`). Prevents: a hung mount holding one blocking thread per request. This lock **created** open residual DV2-R2: a stuck first registration strands every later one for the same path. The permit's Drop (round 2) was added in turn to fix waiters spinning after a panic.
- `ui/watch_slot.rs` (102 lines): `Phase::{Registering, Listening, Refused}` and `landed()`. Prevents: a change made between a view's first read and its async watch landing going unheard. Every site now does a second read when its watch lands.
- Reconcilers copied per view: `ui/pane/miller.rs:211-250` and `ui/pane/peek.rs:250-290` (near-identical), `ui/pane/git.rs:150-200` (repo) and `:290-330` (peeked repos), `ui/git_graph.rs:113-170` (graph leases), `ui/mod.rs:200-230` (config). Each repeats "retain wanted && !refused, register missing, re-read on landing, debounce".
- `model/git_graph.rs:248-293` `RepoCoverage`/`CoverageMark` (Rc/Weak tokens) and its use at `ui/git_graph.rs:131-160` and `ui/pane/git.rs:174-182`. Prevents: a cached graph vouched for by a lease that landed after a gap. It exists only because the lease registers asynchronously after the snapshot.
- `model/watch.rs:172-430`: `follow`, `Followed`, `Ctl::{Lost, Appeared}` generations, parent watch, and the 500 ms identity poll. Prevents: a watch losing its root on rm/rename/recreate. This **re-implements** the platform's shipped `explorer-platform/src/files/watch_observation.rs` (`Notice::Lost/Restored`, `maintain`, parent coverage). Quick Open already uses that file through `SearchCacheWatch` (`model/quick_open.rs:25`). The GPUI config watch reuses the platform too (`model/config_watch.rs:88`); only directory watches do not.

Simpler design:
- (a) **Delete RegistrationLocks.** The blocking pool is the platform's growing pool (`ui/app_state.rs:424`), and listings already take one thread per load on a hung mount (lesson `2022-gpui-watcher-refresh-cadence.md`), so the lock protects half the problem and caused DV2-R2.
- (b) **One ordering everywhere.** Use the pane's existing watch-then-read (`ui/pane.rs:915-960`): await the registration, then read. On a hung mount the read would hang anyway. This makes the landing re-read unnecessary rather than handled, and deletes `watch_slot::landed`, the `Phase` cell and `RepoCoverage`. A graph read waits on its lease, so every cached snapshot is covered by construction.
- (c) **One `WatchSet` reconciler** shared by miller, peek, git-peek and graph leases, instead of five copies.
- (d) Back `NotifyWatcher` with `watch_observation::Observation` and delete `follow` and its generations.

Estimate: (a) 110 src + 60 test lines; (b) 200 src + 250 test; (c) 120 src; (d) 230 src + 300 test, with about 80 of adapter code.

Risk:
- (b) makes a Miller column, peek or preview wait for its watch before its first paint. That costs one `stat` plus an inotify add, and only a hung mount changes what the user sees.
- (d) needs the ManualWatcher test seam kept.

Coverage: the hung, refused and change-while-registering tests in ui_miller, ui_peek, ui_git, ui_git_graph and ui_settings keep asserting the outcomes.

## 2. Folder-preview watches (DV2 rounds 2 and 3, DV2-R3)

The chain of mechanisms, each patching the one before:
1. An LRU of 12 per-tile watches.
2. That thrashed into a repaint loop, so a frame-settled set was added: `ui/pane/thumbnail.rs:40-140` and `domain/folder_preview.rs:111-140` `preview_watch_set`.
3. Landing re-reads then caused a redraw loop, so an mtime comparison was added.
4. Coarse-timestamp filesystems defeated the mtime comparison, so it became an emptiness-probe plus preview comparison (`thumbnail.rs:160-215`).
5. Refused watches retried every frame, so a refused memory capped at 64 was added (`thumbnail.rs:55-70`, `listing_reloaded` at `ui/pane.rs:883`).
6. Watches past the cap are open residual DV2-R3.

Simpler: drop per-preview-folder watches. Previews refresh on the parent's listing reload, keyed by the folder's `modified` value, which `FolderThumbnail.svelte:69` also does. Tiles past 12 already live this way (DV2-R3).

Lost: a photo rewritten in place inside an unopened subfolder updates on the next parent reload or F5. The WebView watches each visible preview folder (`FolderThumbnail.svelte:94-101`), so this is a recorded parity cut.

Estimate: about 220 src lines, plus `ui_thumbnail_size.rs:624-918` (about 300 test lines) and lesson `2022-gpui-preview-watch-thrash.md`.

## 3. Migrations for unreleased GPUI builds; history seed and hand-over

The GPUI shell has never shipped (branch only), so these protect earlier builds of the branch itself:
- **History hand-over.** Mechanisms: `model/history.rs:285-365` (`Job.seed`, `seed_at`, `Link.connected`, `Landed::{Show, Superseded}{hand_over}`), `model/history.rs:74-112` `Lists::seed`, `model/store.rs:119-126` and `:437-447` (`handed_over`, a file that mirrors the history until the database is reached), and `ui/app_state.rs:1651-1760` (seed plumbing). Prevents: losing the history in gpui-state.json when the shared database is first reached, or is unavailable.
  Simpler: the database owns the history. On failure the session runs in memory and nothing mirrors it. Keep the FIFO `Link`, because one in flight with the newest reply winning is real.
- **Legacy settings promotion.** `model/settings_file.rs:299-380` (`Legacy::{Obsolete, Pending, Keep}`, `promote`, fill-only retry), `ui/app_state.rs:491-520` and `Store.legacy_settings`.
- **Keybinding stamp relocation.** `model/store.rs:129-140` and `:389-408`: moving `keybindingsVersion` out of gpui-state.json for "bc1e7fcee builds", and the separate stamp file that exists because older builds dropped unknown fields. `Store.unknown` (flatten) now prevents that.

Estimate: 350-450 lines. Risk: only the maintainer's own GPUI profile loses its history. The WebView history is untouched.

## 4. TransferRegistry (W, #2007 port)

`domain/tab_transfer.rs:1-237` is a three-stage Pending/Claimed/Adopted/Cancelled machine with a TTL and a 256-entry cap. It is used only by `ui/mod.rs:482-575` `transfer_tab`, which runs begin, claim, adopt, confirm and remove **synchronously in one call on the UI thread**. All windows share one `App`, so no other actor can interleave.

The WebView needs the machine because its windows are separate JS contexts. The GPUI port re-imposed it. The only way to exercise a "mid-claim" state is the test hook `AppState::arm_transfer_claim_hook` (`ui/app_state.rs:1235-1243`, `:166-169`, `:1318`; used at `tests/ui_windows.rs:2238`).

Simpler: check that the target is ready, call `adopt_tab`, then call `remove_transferred_tab`.

Estimate: about 200 src + 130 test lines (keep `release_target`, `resolve_outside_drop` and the window-rect helpers). Risk: very low.

## 5. HTML parse budget (PV-a2 round 2)

Layered guards on one failure (a pathological document):
- `model/html_parse.rs:1-417`: the `Guard` sink that counts depth and nodes, with 4 KiB chunked feeding.
- A second depth check, `html_raster.rs` `deeper_than` with MAX_DEPTH (around line 384).
- A 64 MiB layout stack (`html_raster.rs:340-355`).
- Underneath all three, the helper child with its 10 s deadline kill (`model/svg_worker.rs:122-123`, `:485-540`) and RLIMIT_DATA on Linux.

Simpler: rely on the process boundary. A slow parse is killed at the deadline. A stack overflow kills only the child and shows "cannot preview".

Estimate: about 470 lines. Risk:
- A hostile page occupies the Document lane for up to 10 s.
- The specific message "nested too deeply" becomes generic.
- macOS has no memory limit, but a stack overflow is still contained by the child.

## 6. SVG: two side-reduction mechanisms

- **In-child planning.** `domain/image_budget.rs:383-460` (`FilterUse`, `filter_cost`, `svg_plan`, `SVG_FILTER_SIDES` 2048/1024/512) and `model/picture.rs:663-774` (`filter_uses` walk).
- **Out-of-process ladder.** Since round 6 the parent also redraws at a smaller side after a resource-limit death (`model/svg_worker.rs:103-110`, `:439+`).

Both answer "this SVG is too costly at full size", so keep one:
- The ladder alone needs the CPU-limit death (SIGXCPU) to count as retryable.
- Planning alone deletes the ladder and protocol v2's side field.

Also unneeded for an unreleased binary: the "other marker version exits 64" handling (`MARKER_FAMILY`, `svg_raster.rs:33-35`).

## 7. Math bisect (PV-a-R3)

`ui/preview/math.rs:44` `MAX_TIMEOUTS` and `:373-416`: a crash is bisected, a timeout is re-sent one formula at a time, and a document spends at most 4 deadlines. `SvgWorker::run_reporting` exists to tell a timeout from a crash.

Simpler: drop the rare case. Any failure of a child fails that batch's formulas, which show their source. Per-formula KaTeX errors already come back individually from the child.

Estimate: about 60 src + 60 test lines. Risk: one crashing formula greys out its batch.

## 8. Peek and Miller listing caches

`model/miller.rs:1-250` (`MillerListings`: tickets, `dirty`, evict, probes with tickets) and `model/peek.rs:1-589` (`PeekSession`: tickets, `stale`, evict, delayed Loading) are two ticketed, invalidated per-folder listing caches.

There are three watcher-debounce policies: the pane's `Cadence` (`domain/refresh.rs`), Miller's `REFRESH_DELAY` timers (`ui/pane/miller.rs:253+`) and peek's `PEEK_REFRESH_DELAY` timers (`ui/pane/peek.rs:292+`).

Simpler: one owner. A shared `FolderListings` cache (ticket, stale, LRU) keyed by path, serving both features, and one debounce policy.

Estimate: 250-350 lines. Risk: Miller's "newest wins" (#1642) and peek's delayed Loading must both survive. The tests are good.

## 9. Raster decode budget (PR1, A:185 rounds 1-7)

`domain/image_budget.rs` (689 src lines: JPEG SOF walk that "resynchronises like zune-jpeg", GIF/WebP/APNG frame walks, `plan_still`/`plan_animation`, `FrameBudget`), `model/picture.rs` in-place RGBA/orient/transpose (`:499-660`), and `tests/picture_peak.rs` (a counting allocator).

This re-derives each decoder's peak memory so the decode can run in-process. Decoding in the existing helper child would make that the boundary's job: it already handles SVG, PDF, math and HTML.

Not top-ranked:
- macOS children have no memory limit (`svg_raster.rs:605-618`), so the planning is the only guard there.
- Per-image spawn cost is 13-17 ms in debug, plus piping BGRA frames back.

## Inherent or skip

- **TM (terminal):** xterm.js protocol parity (mouse modes, keys, DECSET 1004). The vendored gpui-pre patch already *deleted* a workaround (`keep_os_drags_hoverable`).
- **Video (`1be97ac98`):** ffmpeg child reaping and audio-device generations are real OS concurrency.
- **#2122 config_merge:** the lock covers the shells and the byte compare covers editors (`explorer-platform/src/config_merge.rs:24-31`); both are needed. Optional small cut: the 8-attempt inner loop (`:138-171`) duplicates the outer backoff retries in `config-merge-sync.ts:56-64` and `AppState::settings_saved`. Saves about 20 lines.
- **#2124:** a move only. `model/shared_config.rs` already reuses the platform.
- **Spring-load (FP):** timers are owned Tasks and the epochs are identity only. Mostly inherent.
- **PICK2/PQO:** `Origin` plumbing is semantics, and the "oracle" is test-only. `domain/row_window.rs` (119 lines) re-implements uniform_list's windowing for fractional row edges. It is a small win if uniform_list's fractional heights match the pixels, but that is unproven.
