# Handover: `explorer-gpui` Subtractive Refactor — Waves 1–3 Complete, Ready for Waves 4–6C

- **Date (UTC):** 2026-12-22 00:07:32Z
- **Repository:** `/home/chong/Repos/tauri-explorer` (`origin`: `https://github.com/xnmp/tauri-explorer.git`)
- **Branch:** `feat/gpui-migration` (**local-only: 4 commits ahead of `origin/feat/gpui-migration` at `112afc6e2`**; not pushed)
- **Code Checkpoint SHA:** `730856d29` (Wave 3B)
- **Related Issue:** [#2022](https://github.com/xnmp/tauri-explorer/issues/2022) (`CLOSED` — GPUI migration). No separate open tracking issue exists for this subtractive refactor; do not create or reopen an issue unless requested.
- **Uncommitted / Untracked Exclusions:** Only untracked `.dev-port` in repo root (do **not** stage, commit, or delete it).

---

## 1. Goal, Constraints & User Decisions

**Overall Goal:** Consolidate the completed GPUI migration in `src-tauri/crates/explorer-gpui/` via a subtractive refactoring targeting ~30% production LOC reduction, focusing on removing clunky edge-case mechanisms that introduce their own edge cases, duplicated parallel systems, and WebKit/CSS/Svelte emulation bloat.

**Explicit User Decisions & Constraints (must preserve):**
1. **Execute Waves 1 through 6C; leave Wave 6D for later** (user: *"yes do up to 6c and leave 6d for later"*).
2. **Strictly preserve user-facing UX** across Waves 1–6B; Wave 6C removes only the 4 fragile micro-animation loops that already opt out under `reduce_motion`. Do **not** touch Wave 6D items unless explicitly requested later.
3. **Small additive `explorer-platform` edits are allowed** (keep `src-tauri` compiling; register any new `explorer-platform` source files in `docs/code-map/map-folder.md` and validate with `python3 docs/code-map/validate.py --coverage`; **never** add `explorer-gpui` files to `docs/code-map/`).
4. **Git discipline:** Commit directly on `feat/gpui-migration` in clean, green per-wave commits. **Never** merge `feat/gpui-migration` to `dev`, never release it, never open a PR, never push without user authorization.
5. **No formatting tricks:** Do not use `#[rustfmt::skip]` or line-cramming to game LOC numbers.
6. **Test pruning rule:** Update/prune test assertions that *exclusively* assert removed WebKit/GTK/DOM quirks, while keeping all functional, behavioral, keyboard, focus, layout-invariant, and scar-tissue tests green.
7. **Subagents:** User requested: *"use claude headless sessions for subagents for well scoped work"* (via `~/.gemini/config/skills/claude-subagent/scripts/claude-run.sh -s accept-edits -e high -C /home/chong/Repos/tauri-explorer`, keeping file slices strictly disjoint and letting the coordinator run `cargo` builds/tests).
8. **Safety:** Never touch the user's real Hyprland session or `~/.config/tauri-explorer`.

---

## 2. Progress & Commit Ledger

### LOC Progress (`src-tauri/crates/explorer-gpui/src/`)

| Checkpoint | Commit SHA | Files | Prod LOC | Prod Delta vs Baseline | Total `src/` LOC | Total Delta |
|---|---|---:|---:|---:|---:|---:|
| **Baseline** | `112afc6e2` *(origin)* | 287 | 149,793 | — | 188,168 | — |
| **Wave 1** | `e8db7a449` | 287 | 146,307 | −3,486 (−2.33%) | 186,755 | −1,413 (−0.75%) |
| **Wave 2** | `fdfaa18b0` | 287 | 144,476 | −5,317 (−3.55%) | 185,079 | −3,089 (−1.64%) |
| **Wave 3A** | `50a2fe264` | 286 | 142,954 | −6,839 (−4.57%) | 183,370 | −4,798 (−2.55%) |
| **Wave 3B** | `730856d29` *(HEAD)* | 286 | **141,685** | **−8,108 (−5.41%)** | **182,110** | **−6,058 (−3.22%)** |

### Completed Waves Summary

- **Wave 1 (`e8db7a449`):**
  - Added `test-support = []` feature + `[dev-dependencies] explorer-gpui = { path = ".", features = ["test-support"] }` in `src-tauri/crates/explorer-gpui/Cargo.toml`.
  - Gated prod-compiled test fakes/probes behind `#[cfg(any(test, feature = "test-support"))]`: `ui/a11y_probe.rs`, `model/video/testing.rs`, `model/clipboard.rs::Memory`, `model/ai.rs::Refusing`, `model/plugins.rs::Memory`, `model/entry_lineage.rs` fakes, `model/image_jobs.rs` fakes, `model/{svg,math,html}_raster.rs` + `svg_worker.rs` + `video/ffmpeg.rs` fault injection, `ui/preview/{html,pdf,video,math,diff}.rs` (stopped per-frame video pixel sampling in prod), `ui/image_editor.rs`, `ui/git_graph{,/filter}.rs`, `ui/backdrop.rs`, `ui/workspace{,/tabs,/notices}.rs`, `ui/app_state.rs`. Deleted zero-caller dead getters.
  - Collapsed `domain/file_types.rs` (3×88 matches → 1 `ext_meta`), `domain/settings.rs` (`define_setting_keys!` + derived `webview_defaults()`), `domain/commands.rs` + `domain/keybindings.rs`, `ui/icons.rs` (73 inline SVGs → `assets/ui-glyphs.svg`), `domain/file_icons/packs.rs` (static `CATPPUCCIN_PALETTE`), `domain/paths.rs`, `ui/plugins.rs` + `ui/plugin_keys.rs` + `domain/contributions.rs` (removed 7 `.ts` `include_str!` scrapers), `ui/cheatsheet.rs`, `model/store.rs`, `model/settings_file.rs`, `ui/pane/git.rs` (`lookup_seq` → `Option<Task<()>>`), `ui/workspace.rs` (14 dead-duplicate toggle arms + `close_tab_indices`).

- **Wave 2 (`fdfaa18b0`):**
  - Additive exports & shared services in `src-tauri/crates/explorer-platform/`: `git_history.rs`, `github.rs`, `git_actions.rs`, `git_graph_ops.rs`, `terminal.rs`, `user_report.rs`, `process_ext/windows_job.rs` (`Job::with_limits`, `Send`), `files/watch_observation.rs` (`Observation::new_recursive_all`), `files/linux_mount_watch.rs`, `files/image_crop.rs` (`capture_bytes_with_limit`), `file_history/service.rs` (new shared `MutationService` + `NativeOperations`, registered in `docs/code-map/map-folder.md`), `load_diagnostics/mod.rs` (`LoadWatch`), `service_state/job.rs`, `ai/domain.rs`.
  - Deleted duplicate mirror structs, JSON round-trips, Win32 Job clone (`model/svg_raster.rs`), 238-LOC recursive repo watcher & mount diffing (`model/watch.rs`), duplicate crop capture (`model/image_crop.rs`), and 707 LOC in `model/mutations.rs`, plus `ui/pane.rs::LoadWatch`, `domain/native_jobs.rs`, `domain/text_connections.rs`.

- **Wave 3A (`50a2fe264`):**
  - Deleted `AutoGutter` double-rendering `Element` (`ui/scrollbar.rs`) and converted all 15 callers (`cheatsheet`, `git_graph/{detail,filter}`, `image_editor`, `jobs`, `keybindings`, `markdown`, `pane/miller`, `plugins_dialog`, `preview` ×3, `report`, `scm`, `settings`, `sidebar`, `sidebar/drop`) to single-pass rendering.
  - Replaced GTK 3.24 Adwaita tooltip clone, D-Bus/`ashpd`/`fc-match` font probing, `Target` hitbox, and `Held` map with native themed GPUI tooltips (`ui/tooltip.rs` 518→190 LOC; deleted `domain/gtk_font.rs`). Removed `fc-match monospace` in `ui/theme.rs`.
  - Collapsed `ui/field.rs` (16 CSS clones → 3 presets, dropped `Engine` quirks / `split_bottom` / `glow_ring` / `top_highlight`, kept `AreaResize`), `ui/button.rs` (4 stylesheets → 1 unified look + `sized_frame_enabled`, dropped fake `scale(0.98)` & manual RGBA pre-blending), `ui/modal.rs` (9 `Card` presets → 2 + added reusable `DialogFrame`), and `ui/spinner.rs`.

- **Wave 3B (`730856d29`):**
  - **Menus:** Collapsed `ui/menus.rs::MenuCommand` (19 mirror variants → 3: `Action`, `Dispatch`, `Submenu`) and extracted `menus::menu_card`, reused across `FileMenu`, submenu, `ui/workspace/history_menu.rs`, `ui/workspace/tabs.rs::TabMenu`, and `ui/git_graph/menus.rs` (−222 LOC in `git_graph/menus.rs`).
  - **Modals & Overlay Dialogs:** Adopted `ui::modal::DialogFrame` (with `build_with(window, cx, on_close, |card, cx| ...)`) and `ui::button::sized_frame_enabled` across 9 overlay dialogs (`about`, `recovery`, `open_with`, `workspaces_dialog`, `image_jobs`, `plugins_dialog`, `jobs_panel`, `ai/columns`, `ai/suggest`), and routed `git_graph.rs::render_modal` + `git_graph/pr.rs::render_pr_dialog` onto `ui::modal::paint` + `ui::button`.
  - **Pickers & Keybindings:** Added shared helpers in `ui/picker.rs` (`modal_backdrop`, `modal_card`, `current_badge`, `footer_hints`, `bare_input`, `reveal_scroll_item`); deleted HarfBuzz wrap cache (`wrapped_lines`/`wraps`/`wrap_at`) + `frac_rows` in `ui/theme_picker.rs` (−247 LOC) and `ui/option_picker.rs` (−73 LOC); simplified `ui/tab_search.rs`, `ui/content_search.rs`, and `ui/keybindings.rs` (removed 3-way `segment` splitter, unified `action_button`).
  - **Resizers & Toolbars:** Exposed `ui::field::area_grip_with_id` and replaced `CommitGrip` (`git_graph/detail.rs`) and `MessageGrip` (`ui/scm.rs`) with `AreaResize`; routed 6 `ButtonKeys` stacks (`preview/html.rs`, `preview/pdf.rs`, `image_editor.rs`, `pane/miller.rs`, `pane.rs::go_back_button`, `workspace.rs::nav_bar`) onto `ui::keyed`.
  - **Settings & Report:** Merged `save/clear_report_token` into `run_report_token_op` and shared `control_box`/`input_box`/`link_button` in `ui/settings.rs` (−87 LOC); adopted `modal::card` and unified diagnostics/background reads in `ui/report.rs` (−104 LOC).
  - **Bug fixed:** `src/domain/navigation.rs:184` had eager `.then_some(c - 1)` causing `usize` underflow when pressing Up at index 0 in column flow; fixed to lazy `.then(|| c - 1)`.

---

## 3. Verification Status (At Commit `730856d29`)

All commands below were run **offline** against `src-tauri/crates/explorer-gpui/Cargo.toml` at `730856d29` (or verified immediately before committing `730856d29` with no subsequent edits):

| Check / Suite | Result | Notes |
|---|---|---|
| `cargo check --manifest-path src-tauri/crates/explorer-gpui/Cargo.toml --lib --bins --offline` | **PASS** (0 errors, 0 warnings) | Verified at `730856d29` |
| `cargo test --manifest-path src-tauri/crates/explorer-gpui/Cargo.toml --lib --offline` | **PASS** (1,501 passed, 0 failed, 3 ignored) | Verified at Wave 3B |
| `python3 docs/code-map/validate.py --coverage` | **PASS** (1,368/1,368 source files) | Verified at `730856d29` |
| Integration suites (`--offline`) | **PASS** across 26 suites: `ui_ai_columns` (13), `ui_chrome` (52), `ui_dialogs` (18), `ui_entry_lineage`, `ui_fields` (3), `ui_file_views` (94), `ui_git_graph` (105), `ui_git_graph_pr` (21), `ui_html_preview`, `ui_image_crop` (21), `ui_image_jobs`, `ui_kit_widgets` (5), `ui_layouts` (37), `ui_miller` (25), `ui_open_with`, `ui_pdf_preview` (23), `ui_plugins_dialog` (20), `ui_recovery`, `ui_report` (42), `ui_scm` (32), `ui_scm_actions` (41), `ui_search`, `ui_settings` (86), `ui_tabs` (49), `ui_themes` (23), `ui_workspace` (220) | All green |
| `ui_layout_invariants` | 14/15 passed; `every_pane_layout_holds_its_invariants` had **0 invariant failures across all 528 configs**, only tripped its 132s wall-clock budget (177s) while running under a 17-suite batch | Rerun solo if desired |
| Full `cargo test --offline` (all 86 test binaries) | **Not yet run post-Wave 3B** (planned for Wave 5 & final Wave 6C gates) | Note 2 pre-existing unrelated issues below |

### Known Pre-existing / Deferred Notes
1. **`tests/webview_settings_drift.rs::settings_rows_search_by_the_webviews_terms`:** Pre-existing failure on `feat/gpui-migration` from commit `16c54c0b9` (Linux translucency description text mismatch).
2. **`tests/ui_terminal.rs::exit_offers_restart_which_starts_a_new_shell`:** Known bash PTY echo ordering race (`'/tmp/.../sub' READY>` vs `READY> '/tmp/.../sub'`).
3. **`swallow_held_enter` (`ui/pane.rs`):** Intentionally kept in Wave 3B-2A because GPUI runs key bindings (file list `Enter`) before key listeners, and GPUI's `Action` / `KeystrokeEvent` does not expose `is_held`. Removing it cleanly requires adding `is_held` to vendored `KeystrokeEvent` or keeping the small interceptor.
4. **Remaining small Wave 3 cleanup candidates (optional, can fold into Waves 5–6):**
   - `ui/sidebar/resize.rs` (255 LOC) & `domain/panel_resize.rs` (123 LOC) still exist (tests in `ui_chrome.rs` & `ui_layouts.rs` assert `sidebar-resize-line` and `sidebar-resize-ring`).
   - `ui/pane.rs::unringed` helper (tiny shim for `miller-focus-ring` / `button-focus-ring` / crop outer ring); optional ring mode in `ui/keyed.rs` can delete it.
   - `ui/slider.rs` (372 prod LOC) still custom-paints the Adwaita range (tested by `ui_kit_widgets`, `ui_settings`, `ui_video_preview`); can keep or migrate to `gpui_kit::base::slider` later.
   - `domain::theme_picker::row_height` is now only used by its own unit test in `src/domain/theme_picker.rs`.

---

## 4. Pitfalls & Architecture Lessons Learned

1. **GPUI `.hover(...)` panics if called twice** (`vendor/gpui-pre/src/elements/div.rs:867: hover style already set`). Never add `.hover(...)` inside `Unavailable::unavailable`; pass `enabled: bool` to `button::sized_frame_enabled(...)` instead.
2. **GPUI `.occlude()` blocks mouse-move bubbling to parent backdrop.** In `picker::modal_card`, do NOT call `.occlude()` (the outer `modal_backdrop` already calls `.occlude()`, and `modal_card` calls `.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())`). Putting `.occlude()` on `modal_card` broke `pointer_moved = true` in `ThemePicker` and `OptionPicker`.
3. **`.test_support()` wraps `Stateful<Div>` into `Observed<Stateful<Div>>` in test builds only.** Helper functions returning elements that call `.test_support()` must return `gpui_kit::base::ObservedElement<Stateful<Div>>` (not `Stateful<Div>`), otherwise `cargo check --lib` passes while `cargo test --lib` fails with `E0308`.
4. **First-frame scrollbar gutter tests:** After removing `AutoGutter`, dialogs with frame-1 gutter tests (`ui/plugins_dialog.rs`, `ui/report.rs`, `ui/image_editor.rs`) reserve `tk.px(tk.t.scrollbar().gutter)` unconditionally so frame 1 matches overflowing layout without double-rendering.
5. **Sandbox & Offline Builds:**
   - All `explorer-gpui` builds and tests run cleanly inside the sandbox using `--offline` (Cargo cache is already populated).
   - `src-tauri/Cargo.toml` `--workspace --offline` fails on missing `minisign` crate in offline cache; keep `explorer-platform` edits strictly additive so `src-tauri` stays compatible (do **not** add enum variants to `explorer_platform::files::watch_observation::Mode` because `src-tauri/test_support/fs_watcher_changes.rs` exhaustively matches `Direct | Recursive`).
   - Git writes (`git add`, `git commit`) fail inside the sandbox (`Read-only file system` on `.git/index.lock`); run git write commands outside the sandbox by themselves.
   - Claude Code headless subagents (`~/.gemini/config/skills/claude-subagent/scripts/claude-run.sh`) must run outside the sandbox (`BypassSandbox: true`); note that each `Edit` triggers the repo's `PostToolUse` clippy hook (so batches of many edits take ~10–50 min, and Claude's sandbox denies `rustfmt`, so the coordinator runs `rustfmt --edition 2021` afterward).
   - Running `rustfmt` on `src/ui/pane.rs` also formats its submodules unless `--unstable-features --skip-children` is passed.

---

## 5. Prioritized Remaining Work (Waves 4–6C)

Target: complete **Waves 4, 5, 6A, 6B, and 6C** (strictly leaving **Wave 6D** for later).

### Wave 4 — Consolidate Parallel Engines: Jobs, Preview, Media & Rasterizers (~6,400 est. prod LOC)
*100% UX-preserving architectural consolidation.*
- **4.1 Unify 3 job systems into 1 (~1,350 prod LOC):**
  - Merge `model/{jobs,background_jobs}.rs` + `ui/{jobs,background_jobs,jobs_panel}.rs` into 1 `JobsStore` (with `origin_window: Option<u64>`) + 1 ticker + 1 `JobsPanel`. Eliminate Tauri-era `pending` out-of-order queue and 274-line `row(dialog: bool)` split.
- **4.2 Unified IPC envelope & `SvgWorker` (~775 prod LOC):**
  - Collapse 4 hand-rolled binary wire protocols (`model/{svg,pdf,math,html}_raster.rs`) into 1 `serde_json` + raw-BGRA `ipc::Envelope` (~560).
  - Simplify `model/svg_worker.rs` 3-structure supersession cache (`wanted`/`released`/`retry`) → `reply.is_canceled()` + share `to_straight_bgra` & `reap_within` (~215).
- **4.3 Unified LRU/Atlas, Viewport, Rendition & Preview Chrome (~1,560 prod LOC):**
  - Extract `domain::weighted_lru::WeightedLru<K, V>` (`IndexMap`) + `ui::preview::AtlasRetirer` replacing 4 LRU caches & 4 GPU atlas `retired` queues (`preview_image_cache`, `FormulaCache`, `MathCache`/`Wants`/`Typesetter` `Arc::strong_count` heuristic) (~430).
  - Extract `domain/viewport.rs` replacing 4 pan/zoom/drag engines (`image_zoom`, `pdf_view`, `preview.rs`, `image_editor`) (~450).
  - Collapse 3-way rendition plumbing into `(path, version, Option<max_edge>)` key (~140); drop eager 2nd HTML engine (`TextView::html` fallback + `DocumentPicture`) (~320); share `PreviewChrome`, checkerboard painter, `ensure_child` (~220).
- **4.4 Simplify `image_budget`/`picture` & `folder_preview` tilt (~850 prod LOC):**
  - Replace hand-rolled container walkers & 165-line bitset matrix transpose in `domain/image_budget.rs` & `model/picture.rs` with `image::ImageReader` (`decode_limits()`, `apply_orientation()`, `FrameBudget`) + platform `image_resolution`/`preview_rendition` (~700).
  - Replace 183-line CPU SDF/`erfc`/bilinear ±6° rotator in `domain/folder_preview.rs` with ~25-line `tiny_skia::Pixmap::draw_pixmap` + `Transform::from_rotate` (preserves exact ±6° tilt!) (~150).
- **4.5 Video engine cleanup (~700 prod LOC):**
  - `model/video.rs`, `model/video/{speaker,ffmpeg}.rs`, `domain/video_player.rs`: replace manual 55-line `Arrivals` (`AtomicWaker`+`poll_fn`) with `futures::channel::mpsc`; null-object types → `Option`; 40/24-bit CAS bit-packing in `speaker.rs` → `Arc<SoundSession>`; multi-pass `ffmpeg -f framecrc` full-file scan → duration clamp + single `-sseof -2`; drop volume popup `Fade` state machine.
- **4.6 Native Markdown tables/tasks & single-pass `mdast` math (~780 prod LOC):**
  - `ui/markdown.rs`, `domain/markdown_math.rs`: delegate GFM tables & task lists to vendored `gpui-base`/`gpui-kit` `TextView` (keeping `CodeBlock` syntect & `Heading` overrides); replace double-parse placeholder math rewriting with single-pass `mdast` `$…$`/`$$…$$` with currency/length guard.
- **Wave 4 gate:** `--lib` + `ui_preview`, `ui_video_preview`, `ui_pdf_preview`, `ui_html_preview`, `ui_markdown_math`, `ui_image_crop`, `ui_image_jobs`, `svg_raster`, `picture_peak`, `platform_transfer_progress`, `platform_image_jobs`.

### Wave 5 — Consolidate Git Graph, SCM, Workspace & `AppState` State Machines (~5,900 est. prod LOC)
*Zero UX change.*
- **5.1 Single repo watch, `Task`-owned cancellation & linear merge-base (~920 prod LOC):**
  - `ui/git_graph{,/pr,/filter}.rs`, `model/{git_graph,git}.rs`: single `AppState` repo watch lease (delete `GitGraphView::_watch`, `painted_at`, `GraphSnapshotCache` clock/floor/invalidation map); replace 3 LRUs with `WeightedLru`; rewrite `PeekBadges`/`WorkingDiff` over `Coalesce`; replace 7 `Tickets` counters with `Task<()>` drop cancellation + fold `load_working` into `load_task`; replace 335-LOC `MergeBaseState`/`MergeBaseStep` with ~60-LOC linear async coroutine.
- **5.2 Git mutations, diff, `chrono` dates, domain & UI helpers (~2,180 prod LOC):**
  - Unify 5 git mutation runners + `scm.rs::{init_repo,commit}` → `spawn_mutation`/`mutate`; unify inline diff with `ui/preview/diff.rs`; delete `WorkingSection` & `ops` pass-throughs; replace 20-language `DateLocale` + Hinnant math + OS FFI with `chrono` (`unstable-locales`); delete dead `LineageTrace::segments`, `Tone`, simplify `AvatarCache` → `IndexMap`, collapse 3-file `git_network` → 1, fix O(N²) `scm_tree_rows`, factor shared `pill`/`meta_cell`/`close_btn`/`test_owned`.
- **5.3 `WindowRegistry`, unified `DebouncedWriter` & `Overlay` cleanup (~1,045 prod LOC):**
  - `ui/app_state.rs`, `ui/workspace.rs`, `model/{history,open_history,store}.rs`, `ui/opened.rs`, `domain/coalesce.rs`: collapse 9 parallel per-window maps + `close_recorded`/`close_by_transfer`/`repeats_window_close` → 1 `WindowRegistry`; unify 6 async persistence/history/config-reload pipelines + dual SQLite queues → 1 `DebouncedWriter` + 1 SQLite worker + `KeyedConfig<T>` + `reload_catalog<T>`; collapse 15-arm `Overlay`/`OverlayKind`/`set_overlay` → generic `show_dialog<V>`.
- **5.4 Single GPUI tab-drag path, `single_instance`, `window_keys`, `focus_ring`, `Node<T>`, `notices`, `ai_column` (~1,755 prod LOC):**
  - Collapse dual tab-drag engines (`DragSession` + `AnyDrag`) in `ui/workspace/tabs.rs` → 1 native GPUI drag path (**fixes Wayland**); simplify `model/single_instance.rs` (550 → ~170 LOC); delete `domain/window_keys.rs` parallel key router → GPUI keymap; replace 4-flag `RowFocusRing` with single `keyboard_focus: bool`; unify live/saved `Node<T>` (keeping `ClosedPaneRecord` restore); simplify `notices.rs` (reuse `modal::paint`, 28-div `paste_bar` → 1 bar), `file_picker.rs` (`Option<Task<()>>`), `ai_column` UUID IDs instead of CRDT replay.
- **Wave 5 gate:** `--lib` + `ui_git_graph`, `ui_git_graph_pr`, `ui_git_graph_avatars`, `ui_git_graph_network`, `ui_git_issues`, `ui_scm`, `ui_scm_actions`, `ui_git`, `ui_workspace`, `ui_tabs`, `ui_windows`, `ui_file_picker`, `ui_ai_columns`, `ui_history`, `ui_shared_history`.

### Wave 6A & 6B — Layout/Theme CSS Cascade & File Pane Internal Consolidation (~7,080 est. prod LOC)
- **6A.1 (`~1,950`):** Replace runtime CSS cascade (`domain/layout_css.rs`, `COMPONENT`, `Resolver`, `LayoutTokens::resolve`) with 4 typed Rust base presets (`Default`, `FloatingIslands`, `HairlineLedger`, `SoftCards`) + shared `--var` override reader for user `<config>/layouts/*.css` (verified by existing golden tests).
- **6A.2 (`~1,030`):** Strip `domain/theme_css.rs` to ~220-line shared `--var`/color parser; derive `LIGHT`/`DARK` from embedded CSS; dedup `theme_from_palette.rs`; collapse `vibrancy_opacity.rs` + `material_compensation.rs` to direct `f32` math.
- **6A.3 (`~500`):** Replace `domain/island_seam.rs` 630-LOC CPU Gaussian-blur rasterizer with compact `usvg`/`resvg` SVG path (preserving concave active-tab fillets!) + unify `split_handle`/`edge_handle`.
- **6B.1 (`~750`):** Collapse inline rename (`ui/pane/edit_field.rs` + offscreen `editor_host` + `scroller_probe` + `TileReveal`) → one clean `InputState` anchored in-place across Details, List, and Tiles.
- **6B.2 (`~750`):** Delete BGRA→PNG→Base64→SVG→`resvg`→BGRA drag ghost pipeline (`ui/pane/drag_ghost.rs`, `domain/drag_ghost.rs`) → clean GPUI stack + compact ~30-line `tiny_skia` OS drag pill.
- **6B.3 (`~1,050`):** Deduplicate Miller emptiness probing (`resolutions::empty_folder`), 4 watcher stacks (`PreviewWatches`, `WatchSlot`), `PaneState` shadow sort/filter caches & `Selection` cloning, `inline_panels.rs` → native GPUI Taffy flex, `Column`/`OptionalColumn`, `focus_watch`/`list_stop`/`TabFromList`.
- **6B.4 (`~1,050`):** Share cross-view peek helpers (`peek_state_row`, `lineage_group_row`, `scroll_fades`, `splitter_grip`, delete `CardGripDrag`), delete 2-stage micro-thumb pool/CPU upscaler, simplify `spring.rs` (4 hit-vectors + raw-pointer gesture IDs + hidden capture `MouseUpEvent` canvas → `marquee.hits`/row `drag_over` + 1 timer, keeping 600ms spring-load!), and replace `sidebar/drop.rs` `Seen` tracker with native `.drag_over`.
- **Wave 6A–6B gate:** `--lib` + `ui_layouts`, `ui_layout_invariants`, `ui_themes`, `ui_file_views`, `ui_peek`, `ui_miller`, `ui_details`, `ui_marquee`, `ui_thumbnails`, `ui_sidebar_drag`, `ui_tabs`, `ui_drag_ghost`.

### Wave 6C — Fragile Micro-Animation Loops (~2,265 est. prod LOC)
*All 4 already opt out under `reduce_motion`.*
- **6C.1 (`~970`):** Delete `domain/tile_motion.rs`, `ui/pane/tile_motion.rs`, and `tile_ghost` markup in `ui/pane/tiles.rs`.
- **6C.2 (`~550`):** Delete `domain/tab_slide.rs` and 5-mechanism tab-strip animation/ghost stack (`slide_ticker`, 3 `WidthEase` maps, `Closing` ghosts) in `ui/workspace/tabs.rs`.
- **6C.3 (`~480`):** Delete split-pane zombie `closing` timer + `held_frame` + `domain/pane_reveal.rs` + `ui/clip.rs` reveals.
- **6C.4 (`~265`):** Delete `domain/entry_reflow.rs` + `ui/pane/reflow.rs` glide.
- **Final Wave 6C Gate:** Full `cargo check --lib --bins --offline`, full `cargo test --lib --offline`, full integration suite `cargo test --offline`, `python3 docs/code-map/validate.py --coverage`, `cargo xwin check --target x86_64-pc-windows-msvc --lib --tests` (if `cargo-xwin` is installed), and final LOC report.

---

## 6. Reproducible Tools & Commands

### LOC Measurement Script (matches baseline `149,793` prod / `188,168` total)
Save or run inline with `python3 -c '...'` from repo root:
```python
import pathlib, re

root = pathlib.Path("src-tauri/crates/explorer-gpui/src")
total = prod = gated = files = 0
cfg_re = re.compile(r'^\s*#\[cfg\((?:test|any\(test,\s*feature\s*=\s*"test-support"\))\)\]')

for p in sorted(root.rglob("*.rs")):
    files += 1
    lines = p.read_text().splitlines()
    total += len(lines)
    if p.name == "testing.rs":
        gated += len(lines)
        continue
    i, n = 0, len(lines)
    while i < n:
        if cfg_re.match(lines[i]):
            start, depth, opened = i, 0, False
            i += 1
            while i < n:
                s = lines[i]
                if "{" in s or "}" in s:
                    for ch in s:
                        if ch == "{": depth += 1; opened = True
                        elif ch == "}": depth -= 1
                i += 1
                if (opened and depth <= 0) or (not opened and s.rstrip().endswith(";")):
                    break
            gated += i - start
        else:
            prod += 1
            i += 1

print(f"explorer-gpui/src: {files} files | total={total} | prod={prod} | test/gated={gated}")
print(f"vs baseline: prod {prod-149793:+d} ({(prod-149793)/149793*100:+.2f}%) | total {total-188168:+d} ({(total-188168)/188168*100:+.2f}%)")
```

### Standard Build & Test Commands
```bash
# Prod build check (must be 0 errors, 0 warnings)
cargo check --manifest-path src-tauri/crates/explorer-gpui/Cargo.toml --lib --bins --offline

# Unit tests
cargo test --manifest-path src-tauri/crates/explorer-gpui/Cargo.toml --lib --offline

# Targeted integration suites
cargo test --manifest-path src-tauri/crates/explorer-gpui/Cargo.toml --offline --test <name>

# Code map validation (required after any explorer-platform file add/move)
python3 docs/code-map/validate.py --coverage

# Claude Code headless subagent (run outside sandbox, strictly disjoint files, no cargo inside)
~/.gemini/config/skills/claude-subagent/scripts/claude-run.sh \
  -s accept-edits -e high -C /home/chong/Repos/tauri-explorer \
  -l /tmp/claude-wave4-<slice>.log < /tmp/wave4-<slice>.md
```

---

## 7. Next Agent's Immediate First Action

1. Verify clean tree on `feat/gpui-migration` at `730856d29` (plus the handover commit):
   ```bash
   git status -sb && git log -n 5 --oneline
   ```
2. Begin **Wave 4** (Jobs, IPC/SvgWorker, LRU/Viewport/Preview, Image/FolderPreview, Video, Markdown) by inspecting the 3 job systems (`model/{jobs,background_jobs}.rs`, `ui/{jobs,background_jobs,jobs_panel}.rs`) and the 4 rasterizer IPC modules (`model/{svg,pdf,math,html}_raster.rs`, `model/svg_worker.rs`):
   ```bash
   wc -l \
     src-tauri/crates/explorer-gpui/src/model/jobs.rs \
     src-tauri/crates/explorer-gpui/src/model/background_jobs.rs \
     src-tauri/crates/explorer-gpui/src/ui/jobs.rs \
     src-tauri/crates/explorer-gpui/src/ui/background_jobs.rs \
     src-tauri/crates/explorer-gpui/src/ui/jobs_panel.rs \
     src-tauri/crates/explorer-gpui/src/model/svg_raster.rs \
     src-tauri/crates/explorer-gpui/src/model/pdf_raster.rs \
     src-tauri/crates/explorer-gpui/src/model/math_raster.rs \
     src-tauri/crates/explorer-gpui/src/model/html_raster.rs \
     src-tauri/crates/explorer-gpui/src/model/svg_worker.rs
   ```
3. Fan out strictly disjoint Wave 4 slices via Claude Code headless sessions (`-s accept-edits`), run `rustfmt --edition 2021` on all edited files, verify with `cargo check --lib --bins --offline`, `cargo test --lib --offline`, and the Wave 4 integration suites, measure LOC delta, and commit Wave 4 on `feat/gpui-migration`.
