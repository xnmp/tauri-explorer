# GPUI shell parity ledger (#2022)

This ledger triages every browser Playwright spec in `e2e/` (320 files) and every file in `e2e-tauri/specs/` (65 files) against what the native GPUI shell (`src-tauri/crates/explorer-gpui/`) implements today. The GPUI shell lives on branch `feat/gpui-migration` for user testing only; it is not merged to `dev` and not released. Statuses are judged from the spec titles and the shell's feature inventory, not from running the specs; every Ported row was re-checked against its spec's test titles. Date: 2026-12-05; statuses updated 2026-12-07 (batch F), 2026-12-07 (batch G: windows, Report Issue, SCM filter/diff/history) 2026-12-07 (content parity: previews, SCM, graph, peek, cheatsheet, sidebar) 2026-12-07 (plugins and AI over the shared backend, ADR 0033: package web UI is N/A (WebView) by design) and 2026-12-07 (batch H: image jobs, the job surfaces and durable package jobs, Open in Terminal, manual-hide in peek and Miller, per-window focus ring; ADR 0033 accepted) and 2026-12-07 (layout themes: the WebView's layout stylesheets resolved natively, Switch Layout..., user layouts; the context-menu and tab-outline island specs were wrongly N/A (WebView): layouts are drawn natively now, so they are Partial or Gap) and 2026-12-07 (batch IE: the image editor and clipboard-image progress).

Every open row below (Gap or Partial) is tracked to zero in [gpui-parity-backlog.md](gpui-parity-backlog.md); update both in the same commit.

Statuses: **Ported** (behaviour exists; GPUI headless test named where one covers it), **Partial** (core exists, spec checks details the shell lacks), **Gap** (not implemented), **N/A (WebView)** (exists only because of the WebView/DOM/CSS architecture; no meaning in a native shell). Spec-level judgement: a spec with several cases takes the status of its weakest significant case. "Unverified" in a note means the behaviour may exist but no GPUI test covers it.

## Summary

| Suite | Total | Ported | Partial | Gap | N/A (WebView) |
|---|---|---|---|---|---|
| Browser (`e2e/`) | 320 | 88 | 148 | 47 | 37 |
| Native (`e2e-tauri/specs/`) | 65 | 15 | 31 | 13 | 6 |

## Verified outside the spec triage

- **Command registry:** every command present in both shells has the same id and default shortcut (scripted diff of `src/lib/state/commands/*.ts` against `domain/commands.rs`). The git graph commands (`git.showGraph`, `git.fetch`, `gitGraph.refresh`, `gitGraph.selectOlderOnLine`/`selectNewerOnLine`, `gitGraph.undo`) are ported with their ids and defaults; graph-scoped ones bind in a `GitGraph` key context so F5/Ctrl+Z keep their file-list meaning elsewhere. Shortcut-bearing WebView commands absent from GPUI all belong to unported features (paste image and the like); Report Issue (`help.reportIssue`, Alt+I) is ported; the Miller column commands (`view.toggleMillerColumns` Alt+M E, `view.millerLayers0`-`3`, `view.toggleMillerHideEmpty`) are ported. The Settings (`general.openSettings`, Ctrl+,), Keyboard Shortcuts (`general.openKeybindings`) and cheatsheet (`help.shortcuts`, Ctrl+/) commands are ported, and user overrides regenerate the GPUI keymap, so every shortcut hint shows the effective binding.
- **Release binary on a real compositor** (Hyprland, NVIDIA Vulkan and lavapipe software Vulkan): listing, Details view, type-ahead, inline rename, Shift+F10 context menu with live shortcut hints, tabs, dual pane and measured breadcrumbs render as in `screenshots/feat/gpui-migration/`.
- **Headless suite:** 1,148 tests pass (`cargo test --no-fail-fast`, 2026-12-07, batch H: 636 unit tests, the rest integration; batch H added `ui_image_jobs.rs` 12 and `platform_image_jobs.rs` 1, which runs the real platform job runner against a stub CLI). Before batch H: 492 `gpui_kit::test` integration tests in 30 suites (the plugins and AI port added `ui_ai_filter.rs` 9, `ui_plugins.rs` 14, `ui_plugins_dialog.rs` 8, `ui_language_models.rs` 4 and `platform_ai_plugins.rs` 1, which drives the real shared AI service through a loopback provider in a private XDG profile) plus 618 unit tests (`cd src-tauri/crates/explorer-gpui && cargo test`, 2026-12-07). The git suites drive real temp repositories (git CLI) and assert refs, HEAD, index and files afterwards.
- **Paste, move and Replace safety:** two independent adversarial reviews tried to break these paths, and every confirmed finding has a regression test that fails without its fix. Rules and remaining limits are in `docs/lessons/2022-gpui-paste-replace-safety.md` and the crate README.

## Biggest gaps

Gap specs grouped by feature area (grouped by keyword in the notes column; the remainder is listed as Other).

Browser specs:

- Other (breadcrumb drop, file picker, legacy tab-title settings, etc.): 3 specs
- Plugins: 1 spec (plugin icons and Details columns). Plugin web UI (file views, tiles, drop targets, Preview targets, a package's own job Retry) is N/A (WebView) under ADR 0033
- Folder Peek: 2 specs (spring-open during drags; lineage guides)
- Git graph (PR features and avatars out of scope; merge-base, header zoom/columns, gutter resize, network cancellation, branch-status badges): 13 specs
- Bug/crash reports and diagnostics: 3 specs (slow-load diagnostics and the rest of the diagnostics family)
- AI features: 1 spec (AI-generated Details columns: the folder-agent service `ai_agent_run` and a Details column provider are not wired)
- Git status, palette and badges: 4 specs
- Previews (PDF, video, syntax highlighting, math): 8 specs
- Themes and layouts: 6 specs (layout themes, theme from image, interaction theme controls)
- Undo/redo and recovery: 1 spec (an edited durable move record, which needs the opt-in `durable-recovery` feature)
- Multiple windows and window chrome: 3 specs (tab transfer, warm windows, macOS controls)
- Updater: 3 specs
- Google Drive: 2 specs

Native specs:

- Undo/redo and recovery: 1 spec (move retirement, which needs `durable-recovery`)
- Multiple windows and window chrome: 3 specs (warm windows, tab transfer)
- Other (breadcrumb drop, file picker, About, Quick Open/recent downvote, special-folder badges, etc.): 2 specs
- Previews (PDF, video): 4 specs
- Git graph: 3 specs
- Git status, palette and badges: 1 spec

## Context menu items shown disabled (batch D)

The file list's menu offers `ContextMenu.svelte`'s whole item set in its
order (`ui/menus.rs`). No item is drawn disabled for an unported feature
any more: Open in Terminal (background menu) opens the user's terminal
(2026-12-07, batch H). The `AI ›` row opens the AI plugins' submenu (AI
Rename, AI Organize, Nano Banana, Upscale), and shows only when an AI
action applies (ADR 0033). Set as Desktop Background, Hide/Unhide, Extract
Here, Extract to Folder, Compress to ZIP and Create Symlink are ported
(second parity run, 2026-12-07; polish spec item 49). Built-in plugins'
ungrouped actions follow after a divider. Not offered at all: file views
(Git graph) in the View section, lineage options, Create Theme from Image,
and the List Columns / Tiles Icon Size submenus.

## Browser specs (`e2e/*.spec.ts`)

| Spec | Status | GPUI coverage / notes |
|---|---|---|
| `about-command.spec.ts` | Ported | About from the palette shows the running build's version and the platform's environment facts; Escape, Close and a click outside dismiss it, and it reopens (ui_workspace::about_shows_the_running_version_and_environment_and_dismisses). The version is this shell's own crate version |
| `activity-bar.spec.ts` | Partial | Bookmarks/Recent sections exist; the SCM panel is independent of the sidebar (`ui_git.rs`), but Settings has no row for it |
| `address-bar.spec.ts` | Partial | address_bar_navigates_to_a_typed_path; completion present; hiding the bar in Settings retires Ctrl+L (hiding_the_address_bar_retires_ctrl_l); no error state |
| `address-bar-shortcuts.spec.ts` | Partial | Ctrl+L and Ctrl+A editing work; address_bar_navigates_to_a_typed_path; Ctrl+T from field unverified |
| `ai-context-menu.spec.ts` | Partial | The `AI ›` row opens a submenu (hover, click, Right; Left/Escape close it) holding Suggest rename…, Suggest destination…, Edit with Nano Banana (one raster image) and Upscale Image (one JPG/PNG/WebP), none at the top level, closed on reopen (ui_plugins::ai_actions_share_one_submenu_and_none_sit_at_the_top_level, the_ai_submenu_opens_and_runs_from_the_keyboard; ui_image_jobs::the_ai_submenu_offers_the_image_items_only_for_images_they_accept); Create Theme from Image is not ported |
| `ai-filter.spec.ts` | Ported | Alt+Enter over the default text profile, invented names dropped, first match selected, Escape restores; editing returns to the substring filter; a pending request shows the folder and Escape cancels it; empty request and no matches toast; no model explains and sends nothing (ui_ai_filter::*). The listing is the pane's, so all three views show it (an independent review checked List and Tiles). Switching panes by mouse or keyboard ends it there (activating_another_pane_ends_the_ai_filter_of_the_pane_it_leaves, a_keyboard_pane_switch_ends_the_ai_filter_of_the_pane_it_leaves) |
| `ai-generated-column.spec.ts` | Gap | No AI columns: the folder-agent service (`ai_agent_run`) is not wired and the Details view has no plugin column provider |
| `ai-organize.spec.ts` | Ported | Over the default text profile instead of a Gemini key (ADR 0033): candidates are the pane's folders then bookmarks; a choice moves the file through the transfer path; a failed move stays with Retry; no model points to Settings (ui_plugins::a_suggested_destination_moves_the_file, a_failed_move_stays_visible_with_retry, without_a_model_the_dialog_points_to_settings) |
| `ai-rename.spec.ts` | Ported | Over the default text profile instead of a Gemini key (ADR 0033): suggestions from the platform's `clean_suggestions`, a choice renames through the entry plan, no model points to Settings, switching AI Rename off removes its item (ui_plugins::choosing_a_suggested_name_renames_the_file, without_a_model_the_dialog_points_to_settings; ui_plugins_dialog::built_in_switches_and_ai_rename_settings_persist) |
| `audit-frontend-batch.spec.ts` | Partial | Context-menu hints come from the live keymap, which rebinding regenerates (unverified by a test); the failed-unstage toast and SCM hover checks are absent |
| `auto-update.spec.ts` | Gap | No updater |
| `breadcrumb-drop.spec.ts` | Gap | No breadcrumb drop targets |
| `breadcrumb-truncation.spec.ts` | Ported | Truncates to the measured strip width with home anchor (verified in release binary) |
| `bug-report.spec.ts` | Partial | Report Issue (Alt+I, palette) over the platform `user_report` with this shell's version, through a recording sender in tests (tests/ui_report.rs): bug/feature, title-only reports, optimistic close with the "Submitting report…" progress toast that other toasts never replace and that retires before the outcome (a_report_closes_at_once_announces_itself_and_names_the_issue, other_toasts_never_replace_the_in_flight_indicator), uncertain submissions keep the draft and open nothing, definite failures open GitHub's form with the draft and never a truncated one (a_definite_failure_opens_github_with_the_draft, a_draft_github_cannot_take_is_kept_for_a_retry), picked images with names, removal, type/empty/size/total/magic limits without draft loss, attachments forwarded (picked_images_are_listed_checked_and_sent), attachment-failure toasts. Attach from clipboard over the platform's `clipboard::report` (a_copied_video_attaches_from_the_clipboard_and_is_sent, the_clipboard_button_is_inert_when_empty_and_shows_a_refusal, a_refused_clipboard_read_shows_its_message). Not ported: image thumbnails in the list (a placeholder square), the clickable issue link (the toast names the issue), the themed-button pixel checks, Open Logs Folder |
| `clipboard-image-progress.spec.ts` | Partial | Batch IE (`9e1100211`): Paste and Paste Image show the pending card from before the clipboard probe until the write settles, then refresh the captured destination and toast; probe and read failures are reported apart from an empty clipboard (ui_clipboard::a_clipboard_image_paste_shows_progress_until_it_is_saved, the_image_paste_card_fits_a_narrow_window, paste_image_reports_what_went_wrong, a_failed_image_probe_is_reported_and_ends_the_progress); pixel check pending (the harness cannot hold a clipboard read) |
| `clipboard-paste.spec.ts` | Partial | A copied image pastes as a file when the clipboard holds no files (tests/ui_clipboard.rs a_copied_image_pastes_as_a_file); no paste-text-as-file |
| `code-preview-font.spec.ts` | Partial | Code previews and Markdown fences are syntax-highlighted (syntect grammars in the hljs GitHub palettes; `PreviewContent::Code` for highlight.js's registered languages under 50,000 characters) and wrap like `.preview-text` (`code_and_text_wrap_inside_the_preview_and_code_is_highlighted`); grammars syntect lacks (Kotlin, Swift, SCSS, INI/TOML) render plain in the base colour |
| `command-palette-late-registration.spec.ts` | Ported | The open palette re-lists on a registry change (ui_plugins::a_plugin_command_appears_in_and_then_leaves_an_already_open_palette) |
| `compress-refresh.spec.ts` | Partial | Compress and extract refresh the listing through the published affected folders (ui_workspace::compress_and_extract_run_over_the_platform_archive_engine); no cross-window refresh check |
| `conflict-dialog-details.spec.ts` | Partial | cut_paste_moves_and_conflicts_prompt; conflict dialog lacks file detail comparison |
| `content-search.spec.ts` | Ported | tests/ui_search.rs: typing_searches_file_contents_after_the_pause, the_filter_narrows_received_results, match_case_narrows_the_results, arrows_move_the_highlight_and_wrap, enter_opens_the_highlighted_match_at_its_line_and_closes, escape_closes_and_stops_the_search, a_busy_file_collapses_behind_a_more_row_that_expands; regex via an_invalid_regex_reports_its_error and the model tests |
| `context-menu-actions.spec.ts` | Partial | Compress to ZIP, Extract Here (refuses to overwrite), Extract to Folder, Cancel from the jobs panel, Create Symlink, Set as Desktop Background and Hide/Unhide (ui_workspace: compress_and_extract_run_over_the_platform_archive_engine, a_cancelled_compression_leaves_nothing_and_says_so, create_symlink_links_the_entry_beside_it, set_as_desktop_background_goes_through_the_wallpaper_backend, hide_and_unhide_follow_the_manual_hidden_file); Open in Terminal starts the user's terminal at the folder with `terminalApp` through the terminal seam, and Open Terminal Here does while the integrated terminal is off (ui_workspace::open_in_terminal_starts_the_users_terminal_at_the_folder) |
| `context-menu-island-position.spec.ts` | Partial | Layouts (#2022): the menu is a GPUI overlay above every island, opened at the pointer in Floating Islands (parity scene `islands-context-menu`); modal cards paint the opaque card. The native-material variants are N/A (no native material in this shell) |
| `context-menu-single-open.spec.ts` | Ported | Context menu opens on right-click in all views |
| `context-menu-zoom-placement.spec.ts` | Partial | Context menu and zoom exist; pointer-placement clamping at zoom unverified |
| `copy-path-context-menu.spec.ts` | Ported | context_menu_copy_path_writes_the_clipboard |
| `crash-notice.spec.ts` | Partial | The shell records panics into its own crash folder (`model/crash.rs`, `explorer_platform::crash_report`) and offers the newest unseen report once in the CrashNotice banner (`a_crash_report_is_offered_once_in_the_notice_banner`, headless-verified; pixel check pending); Report… opens Report Issue with the crash attached and the draft titled after it (ui_report::the_crash_banner_reports_through_report_issue); no unclean-exit (session marker) reports |
| `crash-notice-rejection.spec.ts` | Ported | A failure the app recovers from records no crash and the next launch shows no banner (ui_report::a_recovered_error_is_not_a_crash). Rust has no unhandled rejection; only the panic hook writes crash files |
| `cross-pane-selection.spec.ts` | Gap | Selection is per pane; no cross-pane combined selection |
| `csv-preview.spec.ts` | Partial | csv_shows_a_table_and_malformed_csv_stays_text; drawn as the WebView's table (no stripes, 28px rows, solid sticky header, shared column template: `csv_rows_are_plain_28px_lines_under_a_solid_header`); 200-row bound; wide-column horizontal reach unverified |
| `custom-chord-recording.spec.ts` | Partial | Two-step chords record with the prefix shown and run after both keys (a_recorded_chord_runs_after_both_keys); explicit unbindings persist as `null`; chord labels reach the palette and cheatsheet; window blur cancels recording (unverified). No export/import, no recorder timeout or outside-click cancel, no terminal |
| `default-file-icons.spec.ts` | Gap | No icon picker or per-type file icons |
| `delete-dialog-retained-tab.spec.ts` | Partial | Delete dialog exists; hidden-tab ownership not covered |
| `delete-restore.spec.ts` | Partial | Trash delete with confirm; no undo or restore UI |
| `details-column-menu-zoom.spec.ts` | Ported | the_column_menu_opens_at_the_pointer_at_any_zoom (at 80/100/130% zoom), the_menu_stays_onscreen_and_toggles_each_column |
| `details-column-separators.spec.ts` | Partial | A 1px `--divider` hairline inset 20% at each column edge (it had zero height before: a percentage padding resolved against the column width; `header_separators_draw_a_hairline_at_each_column_edge`, headless-verified; pixel check pending); hover tint on the resize strip |
| `details-length-column.spec.ts` | Ported | length_resolution_and_date_opened_follow_their_toggles, length_resizes_through_its_own_separator; values from `media_duration` (ui_details_metadata::videos_show_their_length_and_other_rows_stay_blank, a_rewritten_video_shows_its_new_length) |
| `details-opened-column.spec.ts` | Partial | Hidden by default and toggled from the menu; opening fills the cell and saves the shared `open-history.json` (ui_details_metadata::opening_a_file_fills_its_date_opened_and_saves_the_history, a_failed_launch_records_no_open), sorting both ways (sorting_by_date_opened_keeps_never_opened_files_last); "survives reload" only through the saved document, a rename keeps it and a delete forgets it (date_opened_follows_a_rename_and_a_delete_forgets_it) |
| `details-opened-os-sources.spec.ts` | Ported | ui_details_metadata::the_os_recent_files_record_fills_date_opened_unless_turned_off (setting off blank, on the OS time, a newer in-app open wins) |
| `details-resize-contract.spec.ts` | Partial | Column resize exists; blur/queued-sample drag contract unverified |
| `details-resolution-focus.spec.ts` | Partial | focusing_a_wide_grid_keeps_the_name_and_ring_in_view; cell text now comes from `explorer_platform::files::image_resolution` (`resolution_shows_the_image_header_size`) |
| `details-resolution-ring.spec.ts` | Ported | focusing_a_wide_grid_keeps_the_name_and_ring_in_view (focus ring and name inside the pane after a sideways scroll) |
| `details-resolution-scroll.spec.ts` | Partial | keyboard_moves_keep_the_grid_scrolled_sideways (horizontal offset kept across moves; a sideways wheel no longer scrolls rows vertically); resolution text blocked on #2023 |
| `details-resolution-virtual-scroll.spec.ts` | Partial | keyboard_moves_keep_the_grid_scrolled_sideways (Ctrl+End/Ctrl+Home across a 300-row virtual list keep the offset); resolution text blocked on #2023 |
| `details-sort-by-length.spec.ts` | Partial | Header click and reverse, palette "Sort by Length", sort with the column hidden (ui_details_metadata::clicking_length_orders_rows_by_duration_and_again_reverses, sort_by_length_works_with_the_column_hidden); the per-folder sort does not persist across reloads (no sort does); the plugin case is N/A |
| `details-virtualization.spec.ts` | N/A (WebView) | DOM row windowing contract |
| `directory-snapshot-navigation.spec.ts` | Ported | lists_folders_first_and_hides_dotfiles; navigation tests |
| `dual-pane.spec.ts` | Ported | dual_pane_split_focus_and_transfer; Ctrl+Shift+D, F6 move, Ctrl+Shift+F5 copy |
| `empty-folder-markers.spec.ts` | Partial | Empty folders are probed lazily as rows draw (listings carry no emptiness) and ghosted with hidden and cut entries in Details, List, Tiles and Miller (`hidden_empty_and_cut_entries_are_ghosted_in_every_view`, headless-verified; pixel check pending); Hide/Unhide work for the pane's own listing, and Toggle Manually Hidden Files shows hidden entries ghosted (ui_workspace::hide_and_unhide_follow_the_manual_hidden_file); peeked levels, the peek filter's kept folders and Miller columns leave them out too (ui_peek::manually_hidden_entries_stay_out_of_peeked_levels, the_filter_keeps_no_folder_for_a_manually_hidden_match; ui_miller::manually_hidden_folders_leave_their_column) |
| `empty-folder-move.spec.ts` | Partial | Dimming exists; marker clearing after move in all views unverified |
| `file-drag-carrier.spec.ts` | Partial | Drag-out carries paths; carrier mechanics are WebView-specific |
| `file-list-backward-focus.spec.ts` | N/A (WebView) | DOM Shift+Tab focus traversal engine |
| `file-list-focus.spec.ts` | N/A (WebView) | DOM composite focus and tabindex model |
| `file-operations.spec.ts` | Partial | Rename/copy/cut/delete covered by ui_workspace tests; no clipboard banner or undo |
| `file-picker.spec.ts` | Gap | No file picker mode |
| `file-recovery.spec.ts` | Partial | Notice, dialog, Inspect and Restore over the platform runtime (ui_recovery::an_interrupted_replacement_is_listed_inspected_and_restored, the_palette_command_opens_file_recovery); no Retry button for a failed subscription (Refresh and the error show instead), no focus restoration after an action, widths unverified |
| `file-recovery-edited-move.spec.ts` | Gap | No file recovery |
| `filelist.spec.ts` | Partial | click_modifiers_toggle_and_extend_selection; no view-switch clipboard styling checks |
| `filelist-ctrl-home-end.spec.ts` | Ported | Ctrl+Home/End covered in all views; arrow_keys_move_the_cursor_and_yazi_keys_open_and_leave |
| `filter-auto-select.spec.ts` | Ported | filter_selection_follows_the_query; clearing or no match clears selection |
| `floating-islands.spec.ts` | Partial | Layouts (#2022): islands resolved from `floating-islands.css` (`domain::layout`; golden values in `domain::layout::tests::floating_islands_resolves_its_stylesheet_values`), each region an island at every zoom and in a narrow window (`tests/ui_layouts.rs::floating_islands_places_each_region_as_an_island`), the tab owning the window through the island seam raster (strip shade, hole, rounded surface corners, lift and key shadows, one outline; `domain::island_seam` tests), first tab clearing the surface corner (`tabStripPadding`). Missing: tab slide animation frames (GPUI tabs do not slide), the band before the first tab giving room back in narrow windows, overflow fades under the scroll buttons |
| `folder-peek-caret-option.spec.ts` | Partial | Caretless click toggles and selects, refused double-click notice with 60s cooldown, carets setting and palette toggle live, hover Open action, restored tabs keep peeks (`tests/ui_peek.rs` `caretless_rows_toggle_on_click_and_refuse_double_click`, `a_restored_tab_reopens_its_peeks_and_a_new_tab_has_none`); Open placement under Name-column resize unverified |
| `folder-peek-details.spec.ts` | Ported | `tests/ui_peek.rs` `a_caret_opens_a_folder_in_place_indented_under_it`, `nested_peeks_are_remembered_and_empty_folders_say_so`; per-level sort in `model::peek` unit tests |
| `folder-peek-filter.spec.ts` | Partial | Filter keeps folders with a match up to 3 levels deep (bounded walk, `domain::folder_peek::filter_keeps` unit tests); no UI test |
| `folder-peek-interactions.spec.ts` | Partial | Ctrl+A root-only, two-step Escape, collapse pruning, operation roots, drop on nested rows (a folder dropped into itself or below is skipped, the rest proceed, as on Linux: `drops_into_an_items_own_folder_or_below_itself_follow_the_webview`), type-ahead at root, split pane independent (`tests/ui_peek.rs`); marquee takes nested rows and skips status rows (`tests/ui_marquee.rs` `details_band_takes_peeked_rows_and_skips_status_rows`); no Tab-order or compress checks |
| `folder-peek-list.spec.ts` | Partial | Cards in the column flow with scroll, guides, +N more, grip resize (remembered), keyboard through cards (`tests/ui_peek.rs` `list_cards_scroll_under_their_folder_and_more_spills_then_less_returns`, `list_arrows_walk_into_a_card_and_stop_at_the_column_end`), fade masks on scrolled edges (`list_card_edges_fade_only_where_rows_are_scrolled_past`; the pane surface fades in over the rows, since GPUI has no alpha mask); no assistive tree, grip untested |
| `folder-peek-loading.spec.ts` | Partial | Loading only after 150ms, remembered listing while revalidating (`model::peek` unit tests); no UI test |
| `folder-peek-renderer.spec.ts` | N/A (WebView) | Lazy renderer focus ownership; the native views are not loaded lazily |
| `folder-peek-setting.spec.ts` | Partial | Setting on: column flow; off: classic row-major List honouring the column count and max width, live (`tests/ui_peek.rs` `folder_peek_off_lays_list_out_row_major`); no List Columns submenu or Set List View Column Count command |
| `folder-peek-spring-load.spec.ts` | Gap | Drops into permanent peeks work; temporary spring-open peeks during a drag are not ported |
| `folder-peek-tiles.spec.ts` | Partial | Tile carets, panels below/above/stacked, kept sides, band split, sized grids, stacked label with Close, spatial arrows (`tests/ui_peek.rs` `tiles_show_an_open_folder_in_a_panel_below_its_tile`, `domain::tile_panels` unit tests); tab-and-page outline with fillets, fading accent and hover emphasis, tab tiles open toward their panel (`an_open_tiles_folder_joins_its_panel_in_one_outline`, `domain::tile_outline` unit tests); the far-edge grip drags the band's height (`a_tile_panels_grip_sits_on_its_far_edge_and_drags_its_height`; no keyboard separator); peeked repositories show their own Git statuses (`a_repository_peeked_from_outside_shows_its_entries_statuses`); no motion, stacked-panel ribbons or parent highlight, panel fade masks, or above-band scroll anchoring |
| `folder-peek-toggle.spec.ts` | Ported | `tests/ui_peek.rs` `turning_folder_peek_off_restores_the_flat_listing` |
| `folder-preview-virtualization.spec.ts` | Partial | Folder and ZIP children use uniform_list (windowed); no 5000-entry test |
| `folder-thumbnails.spec.ts` | Partial | At Large/Extra Large a folder with images shows up to three photos from the platform's folder preview; an imageless folder keeps a plain icon of the same glyph size; Small/Medium never preview (ui_thumbnail_size folder tests); a watched folder refreshes its preview when a photo is rewritten or a first image added (ui_thumbnail_size::folder_previews_follow_changes_inside_the_folder); no photo tilt (GPUI cannot rotate) and no emblems on the flap |
| `gdrive-folder-icon.spec.ts` | Gap | No Google Drive support |
| `git-command-palette.spec.ts` | Ported | the_palette_offers_live_git_targets_only_with_a_graph (branch checkout/merge, commit checkout/cherry-pick/rebase/jump, stash targets from the shown graph) |
| `git-graph.spec.ts` | Partial | ui_git_graph.rs: inline detail expansion + metadata + per-file diffs (`inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`), author filter & branch search (`filter_popover_branch_search_authors_and_persistence`), lineage tracing (`lineage_tracing_lights_first_parent_chain_on_hover_and_select_and_toggles`), F5 local-branch sync (`f5_local_branch_sync_fast_forwards_reports_diverged_and_protects_linked_worktree`), column/gutter resize & Parent column (`gutter_and_column_resize_drag_keyboard_zoom_and_retire`, `header_columns_align_across_zooms_parent_toggle_and_horizontal_scroll`), snapshot cache (`snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5`); pixel check pending (`scripts/parity/run.sh --no-build --dry-run` aborted exit 3 `SAFETY ABORT: hyprctl clients failed` in sandbox). PR badges/CI logs belong to Batch GG2 |
| `git-graph-author-avatars.spec.ts` | Gap | Git graph: network avatars and GitHub PR features are out of scope for the port |
| `git-graph-avatar-narrow-layout.spec.ts` | Gap | Git graph: network avatars and GitHub PR features are out of scope for the port |
| `git-graph-base-update-merges.spec.ts` | Partial | Logic + toggle ported (`domain::git_graph::base_update_merge_oids`, `tests/ui_git_graph.rs::base_update_merge_muting_is_independent_and_persists`); inert in production until Batch GG2 supplies open PRs (`R:gg-04` stays `FEATURE-NOT-PORTED`); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-branch-line-jump.spec.ts` | Partial | `ctrl_up_and_down_follow_the_selected_line`, `branch_line_jump_skips_stashes_noops_at_ends_and_keeps_file_selection` (stash skip, root no-op, palette commands, pane selection preserved); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-branch-status.spec.ts` | Partial | `branch_status_badges_are_trunk_aware_and_independent_of_merge_muting` (`merged` from real trunk classification + `squashed`/`stale` badges, independent of merge muting); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-cache-remount.spec.ts` | Partial | `model::git_graph::GraphSnapshotCache` stale-while-revalidate + `snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5`, `reopening_a_hidden_graph_includes_external_and_scm_commits` (synchronous frame-0 hydration + background refresh, cached 750-commit pagination, F5/SCM/watcher eviction); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-changed-files-font.spec.ts` | Partial | `ui/git_graph/detail.rs` uses regular app font on changed-files rows and monospace on `graph-file-diff-lines` (`inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-changed-files-overflow.spec.ts` | Partial | `changed_files_overflow_stays_bounded_and_scrolls_to_last_file` (bounded 320px `graph-detail-files` scroller reveals 28th file at bottom); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-commit-panel.spec.ts` | Partial | `ui/git_graph/detail.rs` inline commit box on Uncommitted Changes + `inline_commit_panel_stages_and_commits_from_uncommitted_row` (staged/changes/untracked groups, inline working diffs, `Commit (N)`, `Ctrl+Enter`, reload); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-detached-head.spec.ts` | Ported | a_detached_head_is_flagged; checkout_switches_to_the_rows_branch (badge stands until HEAD is reattached) |
| `git-graph-detail-layout.spec.ts` | N/A (WebView) | DOM observer feedback between inline details and rows; GPUI details are a separate bottom panel |
| `git-graph-file-path-filter.spec.ts` | Ported | a_file_path_filter_keeps_only_commits_touching_it |
| `git-graph-flag.spec.ts` | Ported | Off on a fresh profile; the Settings row offers the graph command and persists `enableGitGraph` (the_git_graph_flag_gates_its_command) |
| `git-graph-header-layout.spec.ts` | Partial | `header_columns_align_across_zooms_parent_toggle_and_horizontal_scroll` (80%/100%/150% zoom alignment, Parent column toggle, horizontal scroll & clamp, column menu) + `chip_scoped_and_scroll_anchored_reference_menus`; pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-hide-remote-only.spec.ts` | Ported | local_only_and_hide_remote_only_drop_remote_lines |
| `git-graph-long-file-names.spec.ts` | Partial | `a_long_changed_file_path_truncates_on_one_line_keeping_its_name`, `long_file_names_stay_single_line_at_wide_and_narrow_windows` (dir-prefix elision, single-line basename at 1280px & 700px); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-merge-base.spec.ts` | Partial | `merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`, `merge_base_jump_pages_through_700_commits_to_reveal_fork_point` (UI picker local & remote refs via `branch_ref`, filter clear, multi-page reveal across 700 commits, `#1281` sync debounce cancel, watcher retirement); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-pr-actions.spec.ts` | Gap | Git graph: network avatars and GitHub PR features are out of scope for the port |
| `git-graph-pr-conversation.spec.ts` | Gap | Git graph: network avatars and GitHub PR features are out of scope for the port |
| `git-graph-pr-mutation-repair.spec.ts` | Gap | Git graph: network avatars and GitHub PR features are out of scope for the port |
| `git-graph-reference-scroll.spec.ts` | Partial | `chip_scoped_and_scroll_anchored_reference_menus`, `keyboard_scrolling_dismisses_scroll_anchored_reference_menu` (chip-scoped branch/remote/tag menus, `#263` one-click backdrop switch, `···` disclosure -> scoped actions inheriting scroll anchor, `#1082` duplicate-scroll preservation & real/keyboard-scroll dismissal); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-graph-undo.spec.ts` | Partial | `undo_covers_branch_rename_stays_repo_scoped_and_keeps_file_undo_outside_graph`, `merge_then_undo_restores_the_branch`, `deleting_an_unmerged_branch_needs_force_and_can_be_undone`, `deleting_a_tag_can_be_undone`, `undo_is_refused_when_the_branch_moved_since`, `undo_with_nothing_recorded_says_so`, `hiding_the_graph_mid_operation_keeps_its_undo` (pull undo belongs to Batch GG2); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `git-network-cancellation.spec.ts` | Gap | No pull/push and no Cancel UI for graph network operations (fetch is uncancellable from the UI) |
| `git-open-issues.spec.ts` | Ported | Git: Open Issues in Browser opens the selected remote's (origin first) github.com issues page through `AppState::url_opener`; a non-GitHub remote, no remote or no repository toasts "No GitHub remote found for this folder" and opens nothing (ui_git_issues::opens_the_repos_github_issues_page, origin_wins_over_other_remotes, a_non_github_remote_toasts_and_opens_nothing, a_repo_without_remotes_toasts_and_opens_nothing, outside_a_repository_toasts_and_opens_nothing, the_command_is_always_available) |
| `git-palette-live-targets.spec.ts` | Ported | an_open_palette_updates_its_targets_and_keeps_the_highlight |
| `git-repo-icon-theme.spec.ts` | Partial | Git-repo folder icon exists; per-theme badge variants not checked |
| `git-repository-badge.spec.ts` | Partial | Git-repo folder icon exists; no branch glyph badge |
| `git-status.spec.ts` | Ported | Badges in a repo, folder roll-up and none outside a repo (`badges_show_status_letters_and_folder_rollup_in_every_view`, `no_badges_outside_a_repository`); toggled from the palette or the Settings row, which share one setting |
| `git-status-chips.spec.ts` | Partial | Chips in all three views and the setting-off case (`ui_git.rs`), light/dark tones with contrast (`domain/theme.rs` unit test); name tint is rendered but unverified by a test, and ignored entries (dimmed, no chip) are never reported by the badge backend |
| `google-drive-sidebar.spec.ts` | Partial | Cloud & Remote lists the GVfs/rclone Google Drive on every platform with the Google mark (`cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark`, #2056); the spec's refresh/reload cases are unverified here |
| `graph-gutter-resize.spec.ts` | Partial | `gutter_and_column_resize_drag_keyboard_zoom_and_retire` (pointer drag at 80%/150% zoom, inverted Author drag, mid-drag retire without persistence, keyboard Arrow/Home/End preserving selection); pixel check pending (`run.sh --dry-run` exit 3 in sandbox) |
| `hover-responsiveness.spec.ts` | N/A (WebView) | CSS animated hover settling |
| `html-document-icons.spec.ts` | Gap | No per-type document icons |
| `html-preview.spec.ts` | Partial | HTML source renders through TextView::html; no isolated document, zoom or fit-to-width |
| `icon-shadow-filter.spec.ts` | N/A (WebView) | CSS filter on icons |
| `image-crop.spec.ts` | Ported | Batch IE (`9e1100211`): Crop Image… opens the editor; drags, keys, pixel fields, zoom and pan, Reset, Save copy and confirmed Replace save exactly the selected pixels (tests/ui_image_crop.rs; parity scenes crop-editor, crop-editor-narrow) |
| `image-editor.spec.ts` | Ported | Batch IE: the core editor without packages saves the captured crop (ui_image_crop::dragged_edges_save_exactly_the_selected_pixels); the plugin-editor cases mount a package's Svelte tool: N/A (WebView) under ADR 0033 |
| `image-generation-progress.spec.ts` | Partial | Batch IE also asserts the estimate text, the panel's bottom-right placement, the Ctrl+J listing and the bar-less Complete row; pixel check pending (a job needs a provider; the harness has no network or keys). The progress panel ("Image generation", "Background Operations" beside file jobs) shows each image job with "Nm Ns elapsed", a bar and "Estimate · ~Ns remaining" / "longer than usual" capped at 95% (keyed cohort median, then the kind's, then 2 min), freezes the elapsed time at Complete and drops the bar; Ctrl+J lists the same job (ui_image_jobs::generate_starts_the_job_with_the_stored_key_and_shows_its_progress; domain::native_jobs::the_estimate_uses_the_matching_cohort_and_stays_overdue_until_a_result). The trace pane, title-generator storage, directory observers, plugin file selection and plugin chord cases are package SDK surfaces: N/A (WebView) under ADR 0033 |
| `image-preview-fit.spec.ts` | Ported | images_show_with_their_pixel_size (contained in right and bottom docks, aspect kept) |
| `image-preview-fullscreen.spec.ts` | Partial | clicking_an_image_goes_fullscreen_where_arrows_step_files, a_fullscreen_image_zooms_and_pans (zoom, pan, the press never reaches the list); checkerboard-click and opaque-surface cases unverified |
| `image-preview-pan-performance.spec.ts` | N/A (WebView) | Compositor-backed CSS transform pan |
| `image-resolution.spec.ts` | Partial | Resolution reads "W × H px" from `explorer_platform::files::image_resolution`, keyed by path and content version (`resolution_shows_the_image_header_size`, headless-verified; pixel check pending); the column menu toggle persists (length_resolution_and_date_opened_follow_their_toggles); no sort by resolution |
| `inline-mutation-lifetime.spec.ts` | Partial | new_folder_and_new_file_shortcuts_create_on_enter; navigation-lifetime edge cases unverified |
| `inline-new-file.spec.ts` | Ported | new_folder_and_new_file_shortcuts_create_on_enter |
| `inline-new-folder.spec.ts` | Ported | new_folder_and_new_file_shortcuts_create_on_enter |
| `integrated-titlebar.spec.ts` | Gap | No integrated title bar |
| `interaction-theme-controls.spec.ts` | Gap | No custom theme controls |
| `island-panel-layout.spec.ts` | Partial | Terminal island (`tests/ui_layouts.rs::the_terminal_is_an_island_in_floating_islands`); split panes as separate islands with the layout gap (`split_panes_are_separate_islands`); Miller columns stay inline per pane (`ui_miller`). The SCM panel docks flat as before; Miller island hoisting is not ported |
| `jobs-panel.spec.ts` | Partial | "File Operations" after the 1.5 s gate with progress, Complete and Cancel (ui_history::a_long_copy_shows_in_the_jobs_panel_and_completes, cancelling_a_job_stops_the_copy); image jobs join it as "Background Operations" and package job costs show on completed rows (ui_image_jobs); Show image (reveal) not ported; layout invariants for the image rows (ui_image_jobs::the_job_surfaces_keep_their_rows_inside_them_at_any_width) |
| `keybindings-settings.spec.ts` | Ported | Dedicated editor from the palette, grouped commands, search and no-results, click to record, Escape and Cancel end recording, conflicts block until Override, per-row Reset and Reset All, customized rows offer Reset, persistence across restart (`ui_settings.rs`: a_rebound_key_runs_the_command_and_the_old_key_no_longer_does, a_conflict_is_reported_and_override_displaces_the_other_command, escape_cancels_recording_and_reset_restores_defaults, the_editor_search_filters_and_reports_no_results) |
| `keyboard.spec.ts` | Partial | Ctrl+A/C/X/V, F2, Delete, Ctrl+Alt+Left Back, F5 Refresh bound identically; no Ctrl+Z undo |
| `keyboard-traversal.spec.ts` | N/A (WebView) | DOM Tab order across regions |
| `language-models-settings.spec.ts` | Partial | Add/edit/delete profiles, protocol, API root, environment credential, default, save with revision and conflict, check and test generation, write-only key replace/clear (ui_language_models::*). Choices are segmented controls, not selects; the 320px keyboard pass and field-level validation messages (the service's are shown) are not ported |
| `layout-themes.spec.ts` | Partial | Switch Layout... previews live, reverts on Escape, saves on Enter; the legacy islands toggle and Compact toggle keep their ids; a user layout from the layouts folder applies and reloads (`tests/ui_layouts.rs`); a missing or broken layout falls back to Default with the reason in the Settings row (`domain::layout::tests`); every built-in rotates through the layout-invariant sweep. Missing: Compact's row and chrome heights, Soft Cards' and Hairline Ledger's component restyles (tab shapes, the ledger's monospace, row insets), the fallback notice's Reset button |
| `lazy-dialog-failure.spec.ts` | N/A (WebView) | Lazy JS chunk load failure |
| `lazy-dialog-lifetime.spec.ts` | N/A (WebView) | Lazy JS chunk dialog teardown |
| `lazy-git-graph.spec.ts` | N/A (WebView) | Lazy JS chunk loading of graph |
| `lineage-peek.spec.ts` | Gap | No lineage peek |
| `lineage-prompt-labels.spec.ts` | Gap | No lineage or AI prompt labels |
| `linked-folder-tile-size.spec.ts` | Partial | Symlink indicator exists; tile-size icon parity unverified |
| `linux-removable-volumes.spec.ts` | Partial | Removable Drives listed; no mount/unmount or polkit flow |
| `linux-volume-review-evidence.spec.ts` | Partial | Removable Drives listed; no mount flow or UDisks handling |
| `list-column-flow.spec.ts` | Partial | List is column-major with horizontal scroll; no windowing or wheel mapping |
| `list-layout-stable.spec.ts` | Partial | List renders; rename layout-shift behaviour unverified |
| `list-peek-in-place.spec.ts` | Partial | Card, spill with +N more, full flow and Less (`domain::list_flow` unit tests, `tests/ui_peek.rs`); marquee clips card rows to their card (`tests/ui_marquee.rs`); marquee across the spill's column break untested |
| `list-peek-lineage.spec.ts` | Gap | Folder Peek not implemented |
| `listing-revisions.spec.ts` | Partial | watched_folder_refreshes_after_a_debounced_change; no revision metadata |
| `macos-vibrancy.spec.ts` | Gap | No macOS vibrancy |
| `macos-window-controls.spec.ts` | Gap | No custom window controls |
| `markdown-math.spec.ts` | Gap | No KaTeX/math rendering in TextView |
| `markdown-preview.spec.ts` | Ported | space_toggles_the_preview_which_follows_the_selection (.md takes the Markdown preview, rendered by gpui-component TextView; `screenshots/feat/gpui-migration/gpui-preview-right-markdown.png`), other text stays plain |
| `markdown-preview-colours.spec.ts` | Partial | Headings take `--accent-light` (h1 1.4167em over a divider, h2 1.25em) through TextView's block hook (`ui/markdown.rs`, `markdown_headings_and_code_blocks_draw_like_the_webview`, headless-verified; pixel check pending); link colours stay TextView's; tables (left-aligned, as `th, td { text-align: left }` makes them), blockquotes (tertiary text on a 3px accent bar) and task lists drawn as the WebView's (`markdown_tables_quotes_and_task_lists_draw_like_the_webview`) |
| `markdown-preview-navigation.spec.ts` | Partial | Ticketed loads make fast arrowing end on the final file (unit test); revisit typesetting unverified |
| `marquee-compositor-only.spec.ts` | Ported | The band frames the drag in Details, List and Tiles at 100% and 150% (`tests/ui_marquee.rs` `*_marquee*` acceptance tests assert its bounds); its transform-only layers are a WebKitGTK repaint workaround with no GPUI counterpart |
| `marquee-compositor-only-scrollbar.spec.ts` | N/A (WebView) | Band layers sized to a classic-scrollbar client box (Chromium flag); GPUI draws the band as one quad clamped to the list |
| `marquee-preview-settle.spec.ts` | Ported | `tests/ui_marquee.rs` `the_preview_waits_for_the_drag_to_settle` (live selection, preview keeps its pre-drag subject until release); rows take no hover highlight during the drag (untested) |
| `marquee-selection-acceptance.spec.ts` | Ported | `tests/ui_marquee.rs`: forward and reverse drags in Details, List and Tiles at 100%/150% select exactly the entries the band overlaps, and a release with no move since the press commits at the release point |
| `miller-columns.spec.ts` | Ported | tests/ui_miller.rs toggling_shows_the_ancestor_columns_left_of_the_list (appear, hidden at 0, header contiguous with entries, bounds), drops_move_into_entries_and_column_folders (background drop) |
| `miller-columns-mutations.spec.ts` | Partial | A moved sibling leaves its source column at once (tests/ui_miller.rs drops_move_into_entries_and_column_folders, via drag). Column entries have no context menu, so Delete/Cut from one is not ported |
| `miller-resize.spec.ts` | Ported | tests/ui_miller.rs dragging_the_edge_resizes_within_bounds_and_persists |
| `miller-to-bookmarks.spec.ts` | Ported | Column entries are drag sources (tests/ui_miller.rs drops_move_into_entries_and_column_folders drags one); the sidebar itself takes no drops (see file-drag) |
| `modal-focus-trap.spec.ts` | N/A (WebView) | DOM focus trap primitive |
| `modal-hidden-tab-ownership.spec.ts` | N/A (WebView) | WebView modal-ownership across hidden tabs |
| `modal-input-ownership.spec.ts` | Partial | Dialogs capture input; plugin dialogs not applicable |
| `modal-navigation.spec.ts` | Partial | Settings hands off to the shortcut editor, Escape (filter first) and the backdrop close, focus returns to the list, and the palette replaces an open dialog; the shell has no dirty or busy child dialogs for the spec's guards to protect |
| `modal-opening.spec.ts` | N/A (WebView) | Composited CSS entrance animations |
| `multi-item-dnd-undo.spec.ts` | Ported | ui_history::one_undo_reverts_a_multi_item_drop ("Moved 4 items to alpha", one Ctrl+Z restores all) |
| `nano-banana.spec.ts` | Ported | Edit with Nano Banana in the AI submenu for one image opens the dialog (model, prompt, collision-free `_edit` name), Generate starts the platform job with the stored key, disabling the plugin removes the item, Ctrl+J opens the Jobs Panel, the Plugins dialog's Nano Banana section has the masked, write-only Gemini API Key field (Save with it untouched keeps the key, Clear removes it) (ui_image_jobs: generate_starts_the_job_with_the_stored_key_and_shows_its_progress, the_ai_submenu_offers_the_image_items_only_for_images_they_accept, without_a_key_the_dialog_points_to_the_key_field_and_starts_nothing, the_jobs_panel_lists_jobs_and_clears_completed_ones) |
| `native-ai-presentation.spec.ts` | Partial | Durable package jobs from the shared bridge (snapshot, `plugin-jobs:changed`) merge under the host's revision rules: a recovering job shows "Recovering original operation" without a bar, Cancel waits for the bridge and reads "· cancellation requested", a forged owner or a stale update changes nothing, Complete lands, a refused Dismiss shows its reason and keeps the row, a late acknowledged result replaces settled history (ui_image_jobs::package_jobs_recover_without_fabricated_progress_and_dismiss_through_the_bridge; domain::native_jobs tests). Costs format exactly (US$0.08, ≈<US$0.01). Not ported: Show image (job reveal); the settled-reason text is the record's error, unverified against the operations ledger |
| `navigation.spec.ts` | Ported | type_ahead_enter_and_up_round_trip; Back/Forward/Up; F5 Refresh bound (untested) |
| `navigation-hover-feedback.spec.ts` | Partial | Breadcrumbs navigate; CSS hover settling not applicable |
| `navigation-shortcut-tooltips.spec.ts` | Partial | Nav tooltips show the effective shortcut, so rebound and unbound commands are advertised correctly; unverified by a test |
| `new-features.spec.ts` | Partial | Status bar, bookmarks and nav buttons covered; nav-button and status-bar rows in Settings (nav_bar_button_rows_add_and_remove_buttons); themes are light/dark/system only and there is no reset-all-settings |
| `new-features-3.spec.ts` | Partial | Filter bar, Shift+Delete and Space preview toggle covered; Markdown fences are highlighted, plain code previews are not |
| `new-tab-preview.spec.ts` | Partial | #1729 hold while a listing is pending (unit test); Ctrl+T seeded-selection frames unverified |
| `new-tab-selection.spec.ts` | Partial | tabs_open_close_and_reopen; per-frame selection retention unverified |
| `new-window-address-bar-focus.spec.ts` | Partial | New Window opens with its address bar focused and the path selected, typing replaces it (ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected, typing_over_the_selection_navigates_only_the_new_window), a late first listing keeps the typing (a_late_first_listing_keeps_what_was_typed); the URL-parameter launch and the Ctrl+T/tab-switch keyboard-browsing cases are unverified |
| `non-utf8-names.spec.ts` | Ported | non_utf8_names_keep_their_identity_through_copy_and_delete |
| `numeric-settings.spec.ts` | Partial | Number rows clamp to their bounds (recent_items_stepper_clamps_to_its_bounds) and malformed preview widths normalize (preview_settings_persist_and_malformed_values_are_repaired); no List column-count setting |
| `open-with.spec.ts` | Partial | The WebView's chooser over the platform's catalogue: lists, keyboard, Cancel, list/launch failures, empty catalogue, disabled with a reason for folders and multiple files, input kept during a launch, a late catalogue reopens nothing (tests/ui_open_with.rs); zoom/theme/narrow geometry pending visual check |
| `overlay-stacking.spec.ts` | N/A (WebView) | DOM layering over title bar |
| `palette-icon-view.spec.ts` | Partial | Tiles view via palette; no tile-size commands |
| `palette-page-keys.spec.ts` | Partial | PageUp/PageDown supported; spec's 10-row jump and clamp unverified |
| `palette-synonyms.spec.ts` | Ported | "hotkeys" lists Keyboard Shortcuts (ui_workspace::a_palette_synonym_finds_the_keyboard_shortcuts_command); keywords are the WebView's |
| `pane-creation-motion.spec.ts` | N/A (WebView) | Animated reveal coordination in the DOM |
| `pane-creation-perf.spec.ts` | N/A (WebView) | DOM layout settling during animated pane creation |
| `pane-dialogs.spec.ts` | N/A (WebView) | Window child dialog lifetime per pane |
| `pane-focus-direction.spec.ts` | Ported | Alt+L/'/P/; directional focus, Cmd+Alt splits; dual_pane_split_focus_and_transfer |
| `pane-materialization.spec.ts` | N/A (WebView) | DOM initial-paint bounding of 64 panes |
| `pane-resize-lifetime.spec.ts` | Partial | Resizable splits exist; ratio persistence unverified |
| `pane-session-lifecycle.spec.ts` | Partial | Persisted store; per-tab restore of split panes unverified |
| `pane-tabs.spec.ts` | Partial | Tabs, panes, Ctrl+W order covered; no tab renaming |
| `pane-viewport.spec.ts` | N/A (WebView) | CSS fractional-zoom scrollbar fit |
| `panel-resize-contract.spec.ts` | Partial | The sidebar's edge drags in design pixels at 100% and 150% and saves `sidebarWidth` on release, clamps to 180..400, and takes Left/Right/Home/End once focused without moving the file selection (`tests/ui_chrome.rs` `dragging_the_sidebar_edge_resizes_it_and_saves_the_width`, `the_sidebar_handle_resizes_from_the_keyboard`, 2026-12-07); pane splits resizable. Blur, failed-capture and zoom-change retirement, the SCM/Miller keyboard handles and the inline-panel shrink order are unported |
| `paste-copy-same-folder.spec.ts` | Ported | copy_paste_duplicates_in_place_and_into_folders |
| `pdf-fullscreen-arrows.spec.ts` | Gap | No PDF viewer (out of scope for the preview port) |
| `pdf-preview.spec.ts` | Gap | No PDF viewer (out of scope for the preview port) |
| `pdf-preview-narrow-controls.spec.ts` | Gap | No PDF viewer (out of scope for the preview port) |
| `peek-refinements.spec.ts` | Partial | Caretless hover Open action in Details and List; long-title truncation unverified |
| `performance.spec.ts` | N/A (WebView) | WebView startup and render timing budgets |
| `plugin-failure-isolation.spec.ts` | Ported | A failing contribution toasts `<Plugin>: <message>` and another plugin still runs (ui_plugins::a_failing_plugin_action_is_reported_under_its_name_and_others_still_work); Theme from Image itself is not ported |
| `plugin-file-drop.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (file drop targets are package Svelte components) |
| `plugin-file-icons-columns.spec.ts` | Gap | The contribution registry has no icon or Details-column kinds yet; the demo's `demo://` provider is not ported |
| `plugin-file-tile.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (an SDK Svelte component) |
| `plugin-file-tiles.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (an SDK Svelte component) |
| `plugin-file-view-eligibility.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (plugin file views); a saved package view shows the listing |
| `plugin-file-views.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (file views, Preview-info sections and targets are package UI) |
| `plugin-job-retry.spec.ts` | Ported | A failed built-in image job offers Retry (keyboard-reachable button): a started retry replaces the failed entry, a refused one keeps it with the reason and Retry enabled again (ui_image_jobs::retry_replaces_a_failed_job_and_a_refused_retry_keeps_it; model::background_jobs tests). A package's own Retry is its frontend's `jobRetry` callback: N/A (WebView) under ADR 0033 |
| `plugin-preview-target-fullscreen.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (Preview targets are package UI) |
| `plugin-system.spec.ts` | Partial | Enabling the demo offers Demo: Hello and Demo: Greet Selection, disabling removes them (ui_plugins::enabling_the_demo_offers_its_command_and_menu_item_and_disabling_removes_them); Install Plugin… opens the picker (ui_plugins_dialog::install_plugin_picks_a_package_file_and_lists_it), but a picker failure shows in the dialog, not a toast; the `demo://` folder is not ported |
| `plugins-installed-packages.spec.ts` | Ported | Rows with name, description, "Version x", a switch and Remove; enable, disable and remove reach the shared lifecycle; the empty state; a start failure on its row (ui_plugins_dialog::*). Every row says its interface runs in the WebView app (ADR 0033) |
| `plugins-settings-menu.spec.ts` | Partial | Settings → Open Plugins, the palette's Plugins, Escape, the filter, rows inside the dialog at 480-1600px (ui_plugins_dialog::settings_opens_plugins_and_escape_closes_it, the_dialog_keeps_its_rows_inside_it_at_any_width); no Gemini API key rows (the AI built-ins use the default text profile) |
| `preview-auxiliary-info.spec.ts` | Ported | the_palette_toggles_preview_and_preview_info; reload via preview_settings_persist_and_malformed_values_are_repaired |
| `preview-available-height.spec.ts` | Partial | Dock height clamped 120..600; no cap against available window height |
| `preview-command.spec.ts` | Partial | space_toggles_the_preview_which_follows_the_selection, space_types_into_the_address_bar_then_toggles_back_in_the_list, space_inside_a_type_ahead_extends_the_name_instead, the_palette_toggles_preview_and_preview_info; Miller entries take no keyboard focus, so Enter/Space on one is not ported |
| `preview-containment.spec.ts` | Partial | Image fit, bounded text and the frontmatter panel (markdown_frontmatter_shows_as_a_properties_panel); narrow-dock frontmatter stacking, zoom levels and SCM diffs unverified |
| `preview-content-regressions.spec.ts` | Partial | Plain text in theme colour, Pixels describe the original; shared base size for markdown unverified |
| `preview-fullscreen-docks.spec.ts` | Partial | clicking_an_image_goes_fullscreen_where_arrows_step_files (overlay covers the window, dock keeps its geometry); window resize during fullscreen untested |
| `preview-image-resolution.spec.ts` | Ported | images_show_with_their_pixel_size (Pixels row from the file header) |
| `preview-image-revisit.spec.ts` | Partial | A changed file reloads (an_edited_file_reloads_after_the_folder_refreshes); no revisit cache, so a revisit re-reads |
| `preview-image-stable-info.spec.ts` | Partial | Info sits beside the header in vertical docks; identical image rect and scrollable long info unverified |
| `preview-info-vertical-dock.spec.ts` | Partial | Info is one row beside the header in Top/Bottom docks; plugin target and too-small-dock cases unported |
| `preview-lifetime.spec.ts` | Ported | a_stale_load_never_replaces_the_current_selection (unit), images_leave_the_cache_when_the_preview_moves_on; drag listeners are a DOM concern |
| `preview-pane-position.spec.ts` | Partial | dock_commands_move_the_pane_and_show_it (cycle and direct docks), bottom height drag persists; auto re-dock on window resize untested |
| `preview-resize-contract.spec.ts` | Partial | Drag commits once on release; keyboard resize, blur/scroll retirement and dock-switch drafts unported |
| `preview-selection-stability.spec.ts` | Partial | Previous image held while the next loads, text never keeps the image (unit test); no spinner |
| `quick-open-large-directory.spec.ts` | Partial | Walk is explorer-platform streaming search, capped at 20 rows; latency unmeasured |
| `quick-open-search-debounce.spec.ts` | Ported | tests/ui_workspace.rs quick_open_matches_history_now_and_walks_after_the_debounce, quick_open_keeps_local_rows_while_walking_and_new_input_leaves_the_old_walk |
| `quickopen-debug.spec.ts` | Ported | Footer shows Alt+D; Alt+D toggles the saved quickOpenDebug and each row's score breakdown (ui_workspace::quick_open_alt_d_shows_the_score_breakdown) |
| `quickopen-downvote.spec.ts` | Ported | Row button (shown on the hovered or selected row, with the WebView's tooltip) and Ctrl+Delete soft-downvote a result: it leaves the Recent list at once, others stay, frecency falls but is kept (ui_workspace::quick_open_downvotes_drop_a_result_from_the_recent_list; store::a_downvote_lowers_the_score_now_and_recovers_with_use) |
| `recent-count-menu.spec.ts` | Partial | The Recent header menu lists 3/5/10/15/20 plus the current count, checks the current one, and changes and saves recentItemsCount (ui_workspace::the_recent_header_menu_changes_how_many_recents_are_listed); the Bookmarks header menu's Restore exists; menu placement at zoom unverified |
| `recent-location-downvote.spec.ts` | Partial | Dismissing a Recent row downvotes it with dismissal, persisted, and the next file action restores it (store::a_downvote_lowers_the_score_now_and_recovers_with_use); recovery after a file preview and the per-view browse/reload cases unverified |
| `recycle-bin-feedback.spec.ts` | Partial | Recycle Bin opens trash dir; no distinct icon or launcher-failure toast |
| `recycle-bin-sidebar.spec.ts` | Ported | Recycle Bin sidebar entry opens XDG trash |
| `redo.spec.ts` | Ported | ui_history::ctrl_z_reverts_a_rename_and_ctrl_y_reapplies_it (Ctrl+Y and Ctrl+Shift+Z, on disk and listed, "Undo: Renamed …" toast) |
| `rename-ai-autocomplete.spec.ts` | Ported | Tab takes the suggestion, Enter renames; a click fills without committing; no model or the setting off: no suggestion (ui_plugins::tab_takes_the_rename_suggestion_and_enter_renames, clicking_the_suggestion_fills_the_field_without_committing, no_model_or_the_setting_off_means_no_suggestion_and_rename_still_works) |
| `rename-click-away.spec.ts` | Ported | In-window blur commits a changed name; app switch keeps the editor (inline_edits_survive_the_window_losing_focus) |
| `rename-per-pane.spec.ts` | Partial | f2_renames_selecting_only_the_stem; same-folder-two-pane ownership unverified |
| `report-fallback-opacity.spec.ts` | Partial | Toasts are painted on the solid window background (`ui/workspace/notices.rs`), so the fallback toast is opaque by construction; pixel check pending |
| `report-trails.spec.ts` | Partial | Recent errors are previewed, off on every open, sent only when ticked as exactly the previewed text, and not offered for a feature (ui_report::recent_errors_are_opt_in_and_sent_as_previewed); the app installs the platform's `RingLog`, so lines are redacted (home as ~). Recent actions: commands (by WebView id) and navigations (by kind) recorded into the platform's `recent_actions`, offered opt-in for bugs and sent as previewed (ui_report::recent_actions_record_commands_and_navigations_by_kind) |
| `resizable-preview.spec.ts` | Ported | dragging_the_edge_resizes_within_bounds_and_persists (drag, min 160, max 600, persisted) |
| `resize-handle.spec.ts` | Partial | The sidebar's handle follows the contract: a 10px strip reaching 3px over the list (a press there resizes, not a marquee), a 1px divider at rest, a 3px accent bar after 250ms of hover or while dragged (`ui/sidebar/resize.rs`, `tests/ui_chrome.rs`). In Floating Islands it is the gutter (#1925): it reaches across the gap, stops the radius short of the ends, draws nothing at rest and a 3x24 grip centred in the gap (`LayoutTokens::resize`; `tests/ui_layouts.rs::islands_keep_their_corners_and_gutters_clear`). The preview, terminal and Miller handles still use gpui-kit's band |
| `row-thumbnails.spec.ts` | Ported | rowThumbnails: 58px Details rows, 62px List slots (58px entries) in column flow and classic List, 48px thumbnails with icon fallbacks, the Date cell under its header, the cursor on the pitch, and off restores 32/30px (tests/ui_row_thumbnails.rs); videos keep their icon (no video frames in this shell) |
| `scm-diff-view.spec.ts` | Partial | A clicked row shows its staged/unstaged diff in the preview (name, badge, coloured lines, repo-relative path), switching rows updates it and an explorer selection closes it (ui_scm::a_clicked_row_shows_its_diff_until_the_explorer_selects); status reloads re-check it so outside edits show (an_outside_edit_updates_the_diff_shown); a slow diff under reload storms is coalesced, never starved (model::git::tests::a_reload_in_flight_is_coalesced_and_never_starved). No hunk staging or preview action buttons |
| `scm-file-history.spec.ts` | Ported | Show history for a row opens the pane's graph filtered to that file (ui_scm::show_history_filters_the_graph_to_the_file); untracked rows offer none |
| `scm-filter.spec.ts` | Partial | Fuzzy filter with no-match versus clean under a stale query, Escape clears, Commit unaffected (ui_scm::the_filter_narrows_fuzzily_and_escape_restores_the_list, a_stale_filter_over_a_clean_folder_reads_as_clean, filtering_never_changes_what_a_commit_takes); no tree view |
| `scm-merge-conflict.spec.ts` | Partial | Conflict rows, in-progress banner and blocked commit (`a_merge_conflict_shows_the_banner_and_blocks_the_commit`); no Abort / Continue |
| `scm-operations.spec.ts` | Partial | Stage/unstage moves rows and changes the real index, commit clears the box and records the message, Enter commits, amend, branch name, external change refresh, clean tree (`ui_git.rs`); no archive, Trash, Initialize Repository, discard or hunk staging |
| `scm-panel.spec.ts` | Partial | Per-pane panel, sections with counts, status letters, commit needs a message (`ui_git.rs`); the Tree/List toggle groups rows under collapsible folders, row buttons show on hover, status letters take the WebView's mixed colours (`the_scm_panel_draws_and_groups_like_the_webview`); no row selection or arrow keys (so no buttons on a selected or focused row) or Initialize Repository; the loading state is unverified |
| `scm-subfolder.spec.ts` | Ported | `the_panel_follows_the_pane_into_a_subfolder` (changes, untracked and staged rows scoped), `scm_rows_are_scoped_to_the_browsed_subfolder` |
| `selection.spec.ts` | Ported | click_modifiers_toggle_and_extend_selection; Ctrl+A/Escape; marquee drag, missed release (buttonless move), release outside the list, blur and right-press cancel (`tests/ui_marquee.rs`) |
| `separate-shortcut-settings.spec.ts` | Partial | Settings and the shortcut editor are separate dialogs with their own palette commands, linked from Settings (settings_links_to_the_editor_and_editor_rows_align); bindings live in gpui-state.json, so Settings edits cannot clobber them. No export/import; small-window keyboard access unverified |
| `settings-search.spec.ts` | Ported | Search keeps only matching rows and hides empty sections; Escape clears, then closes (the_palette_command_opens_settings_and_escape_clears_the_filter_then_closes) |
| `settings-toggle-styling.spec.ts` | Partial | Switches use the WebView's metrics and accent fill, rows span the dialog with aligned controls (settings_rows_span_the_dialog_and_controls_align); the Premium Theme Effects setting itself is not ported |
| `shortcuts-cheatsheet.spec.ts` | Ported | Ctrl+/ and the palette open it with live (rebound) bindings grouped by category (ctrl_slash_opens_the_cheatsheet_with_live_bindings); the card is 80vh times the zoom, as the WebView renders it (the_cheatsheet_is_80vh_times_the_zoom_and_centred); key names as the WebView shows them (Del, Esc, arrows) |
| `show-hidden-context-menu.spec.ts` | Ported | toggle_hidden_shows_dotfiles_in_every_pane; View menu Show hidden files |
| `sidebar-recent.spec.ts` | Ported | Recent folders by frecency in sidebar |
| `single-tab-window-controls.spec.ts` | Ported | Minimise, maximise and close draw in-app on Linux and Windows under any decoration mode (`ui/window_chrome.rs`, `window_controls_draw_under_server_decorations`, headless-verified; pixel check pending); the single tab shows beside them. Show Window Controls off hides the row for one tab and keeps it, without controls, for two tabs or a split tab (`domain::titlebar`, `tests/ui_chrome.rs` `the_title_row_shows_only_when_the_strip_has_something_to_show`, 2026-12-07) |
| `slow-load-diagnostics.spec.ts` | Gap | Report Issue exists, but the shell has no slow-load watchdog or report formatter (`domain/load-diagnostics.ts`), so no slow-load section |
| `sorting.spec.ts` | Partial | Name/Size/Modified header sort; no Type sort or palette sort commands |
| `special-folder-badges.spec.ts` | Partial | Special folders carry their kind badge bottom-left in every view through the shared icon renderer (domain::special_folders badge geometry tests); clearance from the caret and the Git chip, and per-pack variants, unverified headlessly |
| `special-folder-icons.spec.ts` | Partial | System-folder colours exist; no per-pack special-folder icons |
| `special-folder-icons-everywhere.spec.ts` | Partial | Home and system folders coloured; no pack-native special icons |
| `split-tab-title.spec.ts` | Partial | Disambiguated titles; focus-following pane highlight unverified |
| `startup-phase-ready.spec.ts` | N/A (WebView) | JS startup phase markers |
| `startup-ready.spec.ts` | N/A (WebView) | JS startup readiness reporting |
| `statusbar-selection.spec.ts` | Ported | Status bar counts, breakdown, total size, selection summary |
| `tab-outline-matrix-compact.spec.ts` | Gap | Compact's tab heights are not drawn yet |
| `tab-outline-matrix-default.spec.ts` | Partial | Default's flat seam (base row, fillets, outline gap) is quads (`tests/ui_tabs.rs`); the slide frames are not ported (tabs do not slide) |
| `tab-outline-matrix-islands.spec.ts` | Partial | The islands seam raster at rest with 1 and 3 tabs and at 100%/140% zoom (`domain::island_seam` tests; parity scenes `islands-tabs-3`, `islands-zoom100`); hover and the slide frames are not ported |
| `tab-outline-matrix-ledger.spec.ts` | Partial | The ledger's square seam colours come from its tokens; its tab shape and monospace are not ported |
| `tab-overflow.spec.ts` | Partial | tests/ui_tabs.rs crowded_tabs_shrink_to_icons_and_keep_the_controls_reachable, tab_search_appears_only_once_tabs_crowd, an_overflowing_strip_reveals_the_active_tab_through_every_change, arrows_and_the_wheel_browse_tabs_without_activating_them, tab_search_filters_by_path_and_activates_an_offscreen_tab, tab_search_keys_pointer_dismissal_and_placement, holding_a_dragged_tab_at_an_edge_scrolls_to_distant_tabs, every_active_tab_stands_on_both_feet (first/last fillets, painted colours), hovering_an_inactive_tab_shows_only_its_pill; the tab slide-in animation and the edge fade are not ported |
| `tab-state-write-coalescing.spec.ts` | N/A (WebView) | localStorage write coalescing |
| `tab-switch-retained.spec.ts` | Partial | Tabs switch; scroll offset and row reuse retention unverified |
| `tab-title-git-root.spec.ts` | Ported | Branch glyph and repo › folder, just the repo at its root (ui_git::a_tab_inside_a_repository_shows_the_repo_then_the_folder); the tabTitleGitRoot setting off gives plain names (ui_git::the_git_root_tab_title_setting_turns_it_off) |
| `tab-title-git-root-legacy-settings.spec.ts` | Gap | No git repo tab icon or settings migration |
| `terminal-panel.spec.ts` | Ported | Alt+M T opens a live shell and toggles it without ending it, also from a focused terminal; only Quick Open, the palette, Ctrl+PageUp/Down and the toggle chord leave a focused terminal (Ctrl+C/F, Alt+M B stay); the palette follows theme previews and commits; Alt+T inserts quoted paths and focuses it; Hide; cwd-sync rows default on (tests/ui_terminal.rs, ui_themes::the_terminal_palette_follows_previews_and_commits, domain::terminal_keys). xterm DOM checks are N/A |
| `terminal-resize-contract.spec.ts` | Partial | The top edge follows the pointer, commits terminalPanelHeight on release and the grid and PTY follow (ui_terminal::the_grid_fits_the_panel_and_the_shell_sees_the_size); turning the flag off ends the shell; keyboard resizing of the separator and zoom variants not ported |
| `test-ctrlp.spec.ts` | Ported | quick_open_navigates_to_a_nested_folder |
| `test-paste-select.spec.ts` | Ported | Pasted items get selected; copy_paste_duplicates_in_place_and_into_folders |
| `text-preview-fullscreen.spec.ts` | Partial | double_clicking_text_goes_fullscreen_and_the_close_button_exits; Up/Down scroll in fullscreen; no wheel zoom |
| `theme-accessibility.spec.ts` | Partial | Every WebView theme is drawn from its own CSS; the WCAG gate (domain::theme text_meets_wcag_aa_on_every_surface) covers light and dark only |
| `theme-duplicate-id.spec.ts` | Ported | Two user files defining one id list once with the last definition winning and painting; no soft-lock (ui_themes::a_duplicated_theme_id_lists_once_with_the_last_definition_winning) |
| `theme-from-image.spec.ts` | Gap | Palette extraction (median cut) lives in the Tauri crate (src-tauri/src/palette.rs), not explorer-platform; needs that extraction first |
| `theme-from-image-selection.spec.ts` | Gap | No theme-from-image (see theme-from-image.spec.ts) |
| `theme-no-flash.spec.ts` | N/A (WebView) | Pre-paint theme application in WebView |
| `theme-picker.spec.ts` | Ported | Switch Theme... over every bundled and user theme: commit applies first time and saves, Escape reverts an arrowed preview, Page Up/Down move five and clamp, filtering pages within matches and an empty result stays usable (tests/ui_themes.rs) |
| `themed-scrollbars.spec.ts` | Partial | The thin pill scrollbar (`ui/scrollbar.rs`, spec § 12) sits on the file lists, palette, Quick Open, Search in Files, Settings, keybinding editor and cheatsheet (`every_scroller_carries_the_thin_scrollbar`, headless-verified; pixel check pending); peek cards and panels, Miller columns, the sidebar and the preview have none; no "hover of the scroller" thumb state (gpui-base only distinguishes bar and thumb hover) |
| `thumbnail-cache.spec.ts` | Partial | Tiles thumbnails come from an app-global cache keyed by path and (mtime, size), so a preview toggle or a new tab redraws cached bitmaps; no flash/fade test |
| `thumbnail-content-refresh.spec.ts` | Ported | tests/ui_thumbnails.rs an_edited_image_gets_a_fresh_thumbnail |
| `thumbnail-crop-refresh.spec.ts` | Ported | A replaced file gets a fresh thumbnail (an_edited_image_gets_a_fresh_thumbnail); a confirmed crop Replace redraws the tile and the preview without a watcher event (ui_image_crop::replacing_asks_first_and_refreshes_what_shows_the_image, batch IE) |
| `thumbnail-loads.spec.ts` | Partial | A queued key is requested once, waiters leave with keys that fail or drop out of the queue, and on-screen bitmaps are never evicted past capacity (domain::thumbnails tests); Folder Peek panels and scroll-away are not exercised |
| `thumbnail-size.spec.ts` | Ported | thumbnailSize Small/Medium/Large/Extra Large drives icon size, column width and columns per row, saved and kept across a restart; Large/Extra Large draw 192/256px thumbnails; a thumbnail landing during a press keeps the selection and preview (tests/ui_thumbnail_size.rs); the per-folder size override is not ported |
| `tilde-expansion.spec.ts` | Ported | address_bar_navigates_to_a_typed_path; quick_open_path_queries_navigate_directly |
| `tiles-fullscreen-exit-frames.spec.ts` | N/A (WebView) | Fullscreen preview exit frame sequencing |
| `tiles-perf-logging.spec.ts` | N/A (WebView) | DOM onscroll handler wiring |
| `tiles-preview-layout.spec.ts` | Partial | Fullscreen keeps the dock slot as a spacer so panes keep their size; tile-track reflow unverified |
| `tiles-rename-no-shift.spec.ts` | Partial | Tiles view and rename exist; layout-shift check unverified |
| `tiles-scroll-perf.spec.ts` | N/A (WebView) | WebView scroll jank measure |
| `translucency-opacity.spec.ts` | Gap | The window material follows the setting (`ui/translucency.rs`), but surfaces stay opaque and there is no opacity setting |
| `trash-drag-restore.spec.ts` | Partial | Bin rows dropped on a folder in another pane restore there by ID, an occupied name is refused (ui_trash::dragging_bin_rows_onto_a_folder_restores_them_there); bookmarks take no drops yet |
| `trash-view.spec.ts` | Partial | In-pane Recycle Bin with origins, restore, refusal and confirmed purge (tests/ui_trash.rs); Details only (no List/Tiles), no Enter explanation for trashed folders |
| `update-notice.spec.ts` | Gap | No updater |
| `update-notice-theme.spec.ts` | Gap | No updater |
| `upscale.spec.ts` | Ported | Upscale Image for one JPG/PNG/WebP (not GIF or other files) opens the dialog with a prefilled `_upscaled` name and sends the chosen factor; the Plugins dialog's Upscale section has the masked fal.ai API Key field (ui_image_jobs::upscale_sends_the_chosen_factor, the_ai_submenu_offers_the_image_items_only_for_images_they_accept) |
| `user-report-draft-persistence.spec.ts` | Partial | A pending report is sent once and a newer draft survives it, on disk (ui_report::a_pending_report_is_sent_once_and_a_newer_draft_survives_it), text survives a restart until sent (the_text_survives_a_restart_until_it_is_sent), failures keep text and attachments (a_video_survives_a_failed_report_and_is_sent_on_retry); the draft store's races are unit-tested (model::user_report). Submit disabled while reads run across close/reopen is unit-tested only; text drag into the description is unverified |
| `user-report-small-window.spec.ts` | Ported | Header and footer stay inside a 480×360 window at 125% and only the body scrolls (ui_report::the_dialog_fits_a_small_window); pixel check pending |
| `user-report-video.spec.ts` | Partial | A picked video survives close and a failed report and is sent on retry (ui_report::a_video_survives_a_failed_report_and_is_sent_on_retry); size limits explained locally (domain::user_report tests). A copied video attaches through the platform's clipboard routing (ui_report::a_copied_video_attaches_from_the_clipboard_and_is_sent) |
| `user-theme-stylesheet.spec.ts` | Ported | A user theme in <config>/themes paints, is listed, and draws before the first frame after a restart; edits and removal redraw live (ui_themes::a_user_theme_paints_is_listed_and_persists_across_a_restart, editing_or_removing_the_active_user_theme_redraws_live) |
| `video-click-fullscreen.spec.ts` | Gap | No video player (out of scope for the preview port) |
| `video-indicators.spec.ts` | Gap | No video markers |
| `video-preview.spec.ts` | Gap | No video player (out of scope for the preview port) |
| `video-preview-resolution.spec.ts` | Gap | No video player (out of scope for the preview port) |
| `virtualization-windowing.spec.ts` | N/A (WebView) | DOM virtualization contract |
| `window-keyboard.spec.ts` | Partial | Bindings are user-rebindable and window blur cancels recording; a focused terminal owns its keys (ui_terminal); terminal-conflict rules for user bindings unverified |
| `window-material.spec.ts` | Partial | `explorer_platform::translucency`'s material maps onto `WindowBackgroundAppearance` (vibrancy/acrylic → Blurred, Mica → MicaBackdrop, off or none → Opaque) at window creation and on change (unit-tested; no window opened). Surfaces are painted opaque, so the material is not visible until they adopt the 0.82 coverage |
| `window-tab-close-lifetime.spec.ts` | Partial | tabs_open_close_and_reopen; remaining-directory publication unverified |
| `window-tab-drag-lifetime.spec.ts` | Ported | tests/ui_tabs.rs a_release_reorders_and_a_still_press_is_a_click, escape_cancels_a_drag_and_the_later_release_does_nothing, a_new_press_replaces_the_drag_and_another_button_cancels, closing_tabs_under_a_drag_ends_it (the strip's unmount: a changed tab count or a hidden row ends the drag) |
| `window-tab-drag-polish.spec.ts` | Ported | tests/ui_tabs.rs dragging_a_tab_moves_the_others_aside_then_drops_it_there (live displacement, dimmed placeholder, ghost with icon), escape_cancels_a_drag_and_the_later_release_does_nothing, the_tab_menu_closes_others_to_the_right_duplicates_and_reopens, closing_the_active_middle_tab_activates_its_right_neighbour; the drop glide is not animated |
| `window-title.spec.ts` | Ported | Title is "{folder} - Tauri Explorer", per window (ui_windows::each_window_title_follows_its_own_folder) |
| `windows-fixes.spec.ts` | Partial | Back/Forward exist; no history popup menu; List sort rule unverified |
| `zip-preview.spec.ts` | Ported | folders_and_zips_list_children_under_a_collapsed_root (folder-list format, single-root and chain descent) |
| `zoom-positioning.spec.ts` | Partial | Zoom exists; overlay positioning under zoom unverified |

## Native specs (`e2e-tauri/specs/*.ts`)

| Spec | Status | GPUI coverage / notes |
|---|---|---|
| `clipboard-cross-window.spec.ts` | Partial | One window only; the Cut lease and external-Copy precedence are the platform worker's (a_cut_another_paste_holds_is_not_moved_twice, a_replaced_cut_is_never_moved) |
| `clipboard-image-progress.spec.ts` | Partial | Batch IE (`9e1100211`): the platform's clipboard image paste behind the pending card, tested over the clipboard double; a real OS clipboard holding an image (R) and the pixel check are pending |
| `config-autoreload.spec.ts` | Ported | settings.json through the platform's `config_watch` (tests/ui_settings.rs a_symlinked_settings_json_reloads_when_its_target_changes, only_a_settings_json_change_reloads_settings); theme and bookmark files are not read by this shell |
| `content-search.spec.ts` | Ported | tests/ui_search.rs runs real ripgrep over temp files: typing_searches_file_contents_after_the_pause (recursive), a_busy_file_collapses_behind_a_more_row_that_expands, enter_reruns_a_changed_query_instead_of_opening_a_stale_result |
| `context-clipboard.spec.ts` | Ported | tests/ui_clipboard.rs (on the in-process clipboard double): a_cut_dims_its_items_and_one_paste_moves_them, files_another_program_copied_paste_as_a_copy, a_replaced_cut_is_never_moved; tests/clipboard_interop.rs drives the real worker on a private X11 clipboard |
| `cross-device-move-history.spec.ts` | Partial | ui_history::a_move_across_filesystems_is_undone (a file to /dev/shm and back); the folder case is untested |
| `directory-identity.spec.ts` | Partial | Wire-path identity covered; shared pane identity/watch registration not |
| `directory-listing-errors.spec.ts` | Partial | "Unable to access folder" state with Go back; untested in GPUI suite |
| `directory-listing-handoff.spec.ts` | Partial | watched_folder_refreshes_after_a_debounced_change; first-scan handoff not covered |
| `directory-watch-lifetime.spec.ts` | Partial | Directory watcher exists; lease reclamation across windows not applicable |
| `directory-watch-recovery.spec.ts` | Partial | Watcher refresh exists; recreated-directory reattach unverified |
| `empty-folder-move.spec.ts` | Partial | Empty-folder dimming exists; move cue refresh unverified |
| `external-job-timeout.spec.ts` | Ported | The real platform runner times out a Nano Banana job whose CLI (a stub first on `PATH`) outlives it, reaps the process, publishes no output or staging file, and reports "timed out" through the window's channel (tests/platform_image_jobs.rs, `e2e-hooks` dev feature for the short timeout); the failed row shows the reason in the progress panel and Ctrl+J (ui_image_jobs::retry_replaces_a_failed_job_and_a_refused_retry_keeps_it) |
| `file-batch-outcome.spec.ts` | Partial | Delete undo/redo through the platform (ui_history::undo_restores_a_trashed_file_and_redo_trashes_it_again); partial-failure batches and restores through missing parents are platform behaviour without a shell test |
| `file-drag.spec.ts` | Partial | Drag to folders/panes and Miller entries/columns; no peek drop targets in the spec sense, no cancel-retry coverage |
| `file-forward-history.spec.ts` | Partial | Forward operations reserve history and settle on the platform runtime even if their window closes (`model/mutations.rs`); ui_history::a_new_operation_discards_redo. Renderer-publication cases are N/A |
| `file-history-lifetime.spec.ts` | Partial | Per-window histories (ui_history::each_window_undoes_only_its_own_operations), retired with the window; work started in a closed window still settles and refreshes the others (closing_the_window_mid_transfer_still_refreshes_and_ends_the_job, closing_the_window_right_after_a_delete_still_refreshes); a drag between windows is a shared entry either window undoes (ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it) |
| `file-list-focus.spec.ts` | Partial | Keyboard navigation and F2 exist; DOM Tab focus model not applicable |
| `file-move-recovery.spec.ts` | Partial | A multi-item move is one undo (ui_history::one_undo_reverts_a_multi_item_drop); durable move records need the opt-in `durable-recovery` feature, as in the app |
| `file-ops.spec.ts` | Ported | new_folder_and_new_file_shortcuts_create_on_enter; f2_renames_selecting_only_the_stem; trash delete |
| `file-recovery.spec.ts` | Partial | Restore through the dialog (ui_recovery), conflict Cancel keeps the copied prefix undoable (ui_history::cancelling_at_a_conflict_keeps_the_prefix_undoable); renderer-channel cases are N/A; overwrite journaling needs `durable-recovery` |
| `folder-peek-watch.spec.ts` | Partial | Open peeks are watched (16 newest) and rescanned after a 150ms debounce; no native or UI test |
| `gated-describe.ts` | N/A (WebView) | Shared WebDriver helper, no tests |
| `git-author-avatar.spec.ts` | Gap | Git graph: no network avatars (out of scope) |
| `git-cache-lifetime.spec.ts` | Partial | Stale-while-revalidate `GraphSnapshotCache` hydrates frame 0 synchronously and refreshes in background, with eviction on watcher, F5, SCM commit/stage, and graph mutations (`tests/ui_git_graph.rs::reopening_a_hidden_graph_includes_external_and_scm_commits`, `snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5`); hidden-watch lease and native E2E / pixel check pending |
| `git-graph-pull.spec.ts` | Gap | Git graph: no pull (out of scope) |
| `git-watch-renderer-crash.spec.ts` | N/A (WebView) | Renderer crash lease reclaim; no renderer process |
| `git-watch-window-lifetime.spec.ts` | Ported | Closing a window releases its folder and repository watches and the other window keeps listing and watching (ui_windows::closing_a_window_releases_its_watches_and_the_other_keeps_working); the renderer-reload case is N/A |
| `helpers.ts` | N/A (WebView) | Shared WebDriver helper, no tests |
| `hostile-filenames.spec.ts` | Partial | Non-UTF-8 identity covered; quoted/emoji/URL-hostile names untested |
| `image-crop.spec.ts` | Ported | Batch IE (`9e1100211`): the platform crop encoder and save on the spec's fixtures: exact pixels per format, ICNS/SVG/AVIF kept, EXIF orientation, verified Replace, changed-source and bad-name refusal (tests/platform_image_crop.rs) behind the editor (tests/ui_image_crop.rs) |
| `installed-plugin-file-view.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (Trace Explorer's view is package UI; its backend and jobs would run) |
| `linux-trash-opener.spec.ts` | Partial | Recycle Bin opens trash dir; opener fallbacks not covered |
| `listener-races.spec.ts` | Partial | Large listing and Quick Open stream exist; IPC listener race n/a |
| `local-mutation-lifetime.spec.ts` | Partial | Create/watch exist; navigation-lifetime of mutation unverified |
| `miller-column-freshness.spec.ts` | Ported | tests/ui_miller.rs a_watched_column_rereads_after_an_outside_change (ManualWatcher; the real watcher has its own test in model/watch.rs) |
| `move-retirement.spec.ts` | Gap | Discard and Reclaim space exist in File recovery, but cross-volume durable move records need the opt-in `durable-recovery` feature; untested |
| `new-window-address-selection.spec.ts` | Partial | Ctrl+N and the palette's New Window select the inherited path in a focused field of a window at the opener's size offset 30 px (ui_windows tests, headless platform windows); warm windows and the held-listing gate are N/A; tab tear-off and closed-window restore are not ported |
| `open-with.spec.ts` | Partial | Cancel launches nothing and a deleted file reports its error (tests/ui_open_with.rs); the real launch receipt and association checks need a real launch, which headless tests never do |
| `pane-lifetime.spec.ts` | Partial | Panes close/restore; SCM store and watch reclaim not applicable |
| `panel-layout.spec.ts` | N/A (WebView) | Inline WebView panels and separator keys |
| `pdf-preview.spec.ts` | Gap | No PDF viewer (out of scope for the preview port) |
| `permanent-delete.spec.ts` | Ported | permanent_delete_asks_first_and_escape_cancels; no Undo offered |
| `preview-resize.spec.ts` | Partial | Pointer resize and fullscreen ported; zoomed pointer and keyboard resizing unported |
| `scaled-marquee.spec.ts` | Partial | Hit testing uses painted window-pixel bounds, so app zoom needs no conversion (headless tests at 150%); no run under real compositor scaling |
| `search-watch-isolation.spec.ts` | Partial | Quick Open now covers its last searched root with `explorer_platform::files::search_watch::SearchCacheWatch` and releases it when another root is searched (`model::quick_open` coverage tests: an external change invalidates the cached listing; a retarget releases the old root); isolation from the directory watches under load is unverified |
| `session-cancellation.spec.ts` | Gap | No operation cancellation or jobs |
| `shared-ai-services.spec.ts` | N/A (WebView) | ADR 0033: plugin web UI is not hosted natively (the spec drives Trace Explorer's and Image Generation's web UI); the text service itself is exercised by tests/platform_ai_plugins.rs |
| `smoke.spec.ts` | Partial | Palette opens (command_palette_runs_the_chosen_command); no chrome check |
| `terminal-input-order.spec.ts` | Ported | Real PTY: typed key bursts and pastes reach the shell in order through the platform's sequencer (ui_terminal::typed_keys_run_in_the_shell_and_its_output_is_painted, ctrl_v_pastes_clipboard_text_into_the_shell_not_files) |
| `terminal-key-ownership.spec.ts` | Ported | Ctrl+Q and other Explorer keys go to the terminal application (domain::terminal_keys only_core_navigation_leaves_a_focused_terminal; ui_terminal::a_focused_terminal_owns_explorer_shortcuts_but_not_core_navigation) |
| `terminal-resize.spec.ts` | Partial | A drag resizes the grid and the PTY (stty size matches) with the shell usable afterwards; zoomed drags and keyboard resizing unverified |
| `terminal.spec.ts` | Ported | Real PTY: Alt+M T opens a live shell in the explorer's folder, typed commands run and print, Alt+M T from inside hides it and keeps the session, exit offers Restart, closing the window ends the shell (tests/ui_terminal.rs) |
| `theme-switch.spec.ts` | Ported | The first palette toggle flips the theme and the second flips it back (the_toggle_theme_command_and_ctrl_zero_go_through_the_same_settings) |
| `trash-view.spec.ts` | Ported | ui_trash::delete_trashes_the_item_and_the_bin_lists_and_restores_it (exact name and bytes, destination refreshed) |
| `video-companion-audio.spec.ts` | Gap | No video player (out of scope for the preview port) |
| `video-preview-lifecycle.spec.ts` | Gap | No video player (out of scope for the preview port) |
| `video-preview.spec.ts` | Gap | No video player (out of scope for the preview port) |
| `warm-window-lifetime.spec.ts` | Gap | No warm window pool |
| `warm-window.spec.ts` | Gap | No warm window pool |
| `watcher-refresh-coalescing.spec.ts` | Partial | 150 ms debounce exists; slow-listing backoff untested |
| `watcher-refresh.spec.ts` | Ported | watched_folder_refreshes_after_a_debounced_change |
| `window-chrome.spec.ts` | Partial | Native window; maximize/restore not tested |
| `window-transfer-lifetime.spec.ts` | Gap | No tab detach or window transfer |
| `window-transfer-rejection.spec.ts` | Gap | No tab detach or window transfer |
