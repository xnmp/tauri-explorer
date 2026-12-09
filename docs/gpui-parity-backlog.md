# GPUI parity backlog (#2022)

Generated 2026-12-07 from `docs/gpui-parity-ledger.md`, `docs/gpui-polish-spec.md`, `docs/gpui-scar-tissue-ledger.md`, `docs/gpui-lessons-index.tsv`, the crate README's "Not ported yet" list and ADR 0033. Branch `feat/gpui-migration` only: no dev merge, PR or release until the user has tested it.

## 1. Goal and rule

**Goal:** full UX and visual parity of the native GPUI shell with the WebView app.

**Rule:** every item below ends **Ported** (with the proof named in its "Done when" column) or **N/A with a stated reason the maintainer accepted**. A batch that defers an item puts it back in this file, with the reason. Nothing is deleted from this file; a finished item keeps its row and gets a status and a commit.

Statuses used here: `Open`, `In progress (<batch agent>)`, `Ported (<commit>)`, `N/A accepted (<reason>, <who>)`, `Deferred (<reason>)`, `Reopened (was N/A)`. A row is never silently removed.

**Done-when codes** (every item carries one; the batch default is shown in the batch heading):

- **T**: a headless `gpui_kit::test` in `src-tauri/crates/explorer-gpui/tests/ui_*.rs` (or a unit test over `domain/`/`model/`) that fails without the change. Name it in the commit and in the item's status.
- **P**: a pixel check through the capture harness (`examples/capture_pointer`, `scripts/`, comparison PNGs under `screenshots/feat/gpui-migration/compare/`) against the WebView capture. A headless layout assertion alone does not satisfy P; "headless-verified; pixel check pending" is not done.
- **R**: a run on the real thing that headless tests cannot see (a real compositor, a second window, the OS drag, a Windows or macOS host). Attach the evidence path.
- Native-suite rows (`LN:`) also need the behaviour the `e2e-tauri/specs/` file asserts, judged against the real backend, not a mock.

### Totals

| Source | Open items | Detail |
|---|---|---|
| Parity ledger, Browser (`e2e/`) | 190 | 49 Gap, 141 Partial |
| Parity ledger, Native (`e2e-tauri/specs/`) | 44 | 13 Gap, 31 Partial |
| **Parity ledger total** | **234** | 62 Gap, 172 Partial; each appears exactly once in section 3 as `LB:`/`LN:` |
| Polish spec residuals (`PS-`) | 30 | from items 1-50; plus the closed residuals in section 8 |
| README "Not ported yet" residuals (`RM-`) | 34 | those with no ledger row of their own; ones that mirror a ledger row say so |
| Reopened N/A rows (`RN-`) | 2 | `context-menu-island-position`, `tab-outline-matrix-islands` |
| Pixel-check-pending Ported items (`PX-`) | 5 | Ported in the ledger or polish spec, but not pixel-verified |
| Scar tissue: not yet HONOURED-TESTED or SHARED-BACKEND | 449 | 242 FEATURE-NOT-PORTED, 185 HONOURED-UNTESTED, 21 UNCLEAR, 1 VIOLATED |
| **All items** | **754** | |

Recomputed 2026-12-10, when batch PR1 took in W2 and ST: the parity ledger has 200 open rows (Browser 33 Gap and 127 Partial, Native 8 Gap and 32 Partial; Ported 123 and 17), and the TSV has 389 scar rows not yet HONOURED-TESTED or SHARED-BACKEND (183 FEATURE-NOT-PORTED, 187 HONOURED-UNTESTED, 18 UNCLEAR, 1 VIOLATED). Recomputed again 2026-12-10, when batch GG2 took in PR1: 199 open ledger rows (Browser 27 Gap and 133 Partial, Native 6 Gap and 33 Partial; Ported 123 and 18), and 378 scar rows not yet HONOURED-TESTED or SHARED-BACKEND (173 FEATURE-NOT-PORTED, 187 HONOURED-UNTESTED, 18 UNCLEAR, 0 VIOLATED). The table above stays the 2026-12-07 baseline the batch sizes were planned from. Recomputed again when batch PV-a (PDF, Markdown math, HTML zoom; its PV-a rows moved from Gap to Partial pending their pixel checks) took in GG2, after its review round 1: the parity ledger's summary has 198 open rows (Browser 23 Gap and 136 Partial, Native 5 Gap and 34 Partial; Ported 124 and 18), and the TSV has 369 scar rows not yet HONOURED-TESTED or SHARED-BACKEND (166 FEATURE-NOT-PORTED, 186 HONOURED-UNTESTED, 17 UNCLEAR, 0 VIOLATED).

Scar tissue counts come from `docs/gpui-lessons-index.tsv` (1,702 rows; RULE rows whose status is not HONOURED-TESTED). The ledger's own Counts table says 447 (196 untested, 227 not ported, 23 unclear, 1 violated); the TSV has one more lesson row and different tallies, so the TSV is treated as authoritative here and the scar ledger's counts need a refresh in the first batch that touches it. `N/A-WEBVIEW`, `N/A-INFRA`, `DUP` and `SHARED-BACKEND` scar rows are not open work. The scar ledger's "Must fix" table (one VIOLATED row left, A:203) is the same row counted here.

Other counts: ledger rows Ported 103 (Browser 88, Native 15, not in this file) and N/A (WebView) 48 (section 6). `docs/handoffs/gpui-migration-2026-12-07.md` does not exist yet; the latest handoff is `docs/handoffs/gpui-migration-2026-12-05.md`, and the later batch reports are recorded in the ledger headers, the polish spec and the README, which this file covers.

## 2. Batch order

Biggest user-visible gaps first. Counts are `ledger + polish/README/other + scar` items; scar rows in a feature batch are mostly FEATURE-NOT-PORTED or UNCLEAR rows that the same work closes, so they cost little extra. The `T` batches at the end only add tests for behaviour that already exists (HONOURED-UNTESTED).

| Order | Batch | Title | Ledger | Other | Scar | Total | Default proof |
|---|---|---|---|---|---|---|---|
| 1 | **L** | Layouts, island mode and appearance | 8 | 4 | 7 | 19 | T+P |
| 2 | **W** | Multi-window and tab transfer | 10 | 2 | 13 | 25 | T+R |
| 3 | **W2** | Window chrome, title bar and platform materials | 5 | 2 | 11 | 18 | T+R |
| 4 | **IE** | Image editor, clipboard images and image jobs | 7 | 1 | 4 | 12 | T+P |
| 5 | **PV** | PDF, video, audio and math viewers | 13 | 1 | 19 | 33 | T+P |
| 6 | **GG** | Git graph: layout, commit panel and reference UX | 15 | 6 | 7 | 28 | T+P |
| 7 | **GG2** | Git graph: network, avatars and PR features | 9 | 2 | 11 | 22 | T+P |
| 7b | **GG3** | Git graph: pixel residuals (harness, 2026-12-08) | 0 | 9 | 0 | 9 | T+P |
| 8 | **SC** | Source control panel | 6 | 8 | 17 | 31 | T+P |
| 9 | **SC2** | Git status badges, chips and repository icons | 4 | 0 | 2 | 6 | T+P |
| 10 | **PR1** | Preview pane and dock | 12 | 3 | 3 | 18 | T+P |
| 11 | **PR2** | Preview content and thumbnails | 13 | 5 | 4 | 22 | T+P |
| 12 | **FP** | Folder Peek extras | 14 | 4 | 12 | 30 | T+P |
| 13 | **ST** | Settings, keybindings, palette and Quick Open | 17 | 5 | 7 | 29 | T |
| 14 | **DD** | Drag and drop, clipboard and conflicts | 7 | 0 | 21 | 28 | T+R |
| 15 | **DV** | Details, List and Tiles view residuals | 20 | 3 | 7 | 30 | T+P |
| 16 | **DV2** | Icons, sorting and Miller columns | 7 | 3 | 0 | 10 | T+P |
| 17 | **NV** | Navigation, tabs, panes, address bar and zoom | 14 | 5 | 8 | 27 | T |
| 18 | **NV2** | Sidebar, resize contracts and keyboard focus | 4 | 2 | 9 | 15 | T |
| 19 | **FO** | File operations, jobs, trash and undo | 12 | 2 | 15 | 29 | T |
| 20 | **FO2** | Recovery, listing and watcher lifetimes | 14 | 0 | 3 | 17 | T |
| 21 | **TM** | Terminal | 2 | 4 | 19 | 25 | T+R |
| 22 | **PL** | Plugins, AI and extensions | 5 | 0 | 13 | 18 | T |
| 23 | **RD** | Reports, diagnostics, crash and updater | 10 | 6 | 15 | 31 | T |
| 24 | **OS** | OS integration: volumes, Google Drive, Open with, macOS | 9 | 0 | 16 | 25 | T+R |
| 25 | **WP** | Windows, WSL and path portability | 0 | 0 | 27 | 27 | T+R |
| 25b | **RN2** | Reopened N/A rows (2026-12-09) | 0 | 14 | 0 | 14 | T |
| 26 | **PX** | Polish residuals and the pixel-check pass | 1 | 14 | 11 | 26 | P |
| 27 | **T1** | Test hardening: file-list-views, dnd, marquee | 0 | 0 | 23 | 23 | T |
| 28 | **T2** | Test hardening: file-ops, selection, miller-columns | 0 | 0 | 23 | 23 | T |
| 29 | **T3** | Test hardening: watcher-refresh, file-ops, trash | 0 | 0 | 23 | 23 | T |
| 30 | **T4** | Test hardening: keyboard-focus, folder-peek, breadcrumbs-address | 0 | 0 | 23 | 23 | T |
| 31 | **T5** | Test hardening: sidebar-bookmarks, keyboard-focus, tabs-panes | 0 | 0 | 23 | 23 | T |
| 32 | **T6** | Test hardening: plugins, preview, thumbnails | 0 | 0 | 23 | 23 | T |
| 33 | **T7** | Test hardening: keybindings, scm, palette-commands | 0 | 0 | 23 | 23 | T |
| 34 | **T8** | Test hardening: quick-open, startup-session, settings | 0 | 0 | 24 | 24 | T |
| | | **Sum** | 238 | 77 | 455 | 770 | |

Batch L is already in progress and is first. `W`/`W2` (windows), `IE`, `PV` follow because they are whole missing features. `PX` (polish residuals and the pixel pass) runs last before the test-hardening batches, but its pixel checks should be done by each batch for its own items as it lands.

## 3. Batches

Columns: **ID** (`LB:` browser ledger row, `LN:` native ledger row, `PS-` polish, `RM-` README, `RN-` reopened, `PX-` pixel pending), **Spec / ref**, **Status**, **Current note** (the ledger text, shortened; the ledger has the full note), **Done when**. For a Gap, done means the whole spec behaviour is Ported. For a Partial, done means every missing detail named in the note is Ported and the spec's remaining "unverified" checks have a test.

### Batch L: Layouts, island mode and appearance

Batch L, in progress: layout themes (Default, Soft Cards, Floating Islands, Hairline Ledger, Compact, user layouts), island chrome, tab outlines per layout, theme controls, theme from image, translucency. Layouts are resolved from the WebView's own stylesheets (`domain::layout`, README § Layout themes); what is left is listed per row. Items: 8 ledger, 4 polish/README/other, 7 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:floating-islands` | `e2e/floating-islands.spec.ts` | Deferred (tab slide frames: the shell opens and closes tabs without a slide animation, so there are no frames to hold; the narrow-window band before the first tab: needs `tabStripStart`'s room measurement and a seam raster whose top-left corner narrows to the first foot (#1785), `domain::island_seam` draws a fixed corner; the overflow fades under the scroll buttons: not drawn) | Islands and the tab seam resolved from the stylesheet and drawn (T: `tests/ui_layouts.rs`, `domain::island_seam`; P: island scenes, `compare.py --geometry`). Batch L2: a split pane's own navigation bar (`split_panes_each_have_their_own_navigation_bar`; `islands-split` pane 1 top now passes), hover leaves the seam and outline alone (`hovering_a_tab_leaves_the_island_seam_and_outline_unchanged`), an overflowing strip keeps the seam under the selected tab (`an_overflowing_strip_keeps_the_seam_under_the_selected_tab`). The seam and body no longer raster again at every window size (the layout sweep went from 211 s to 34 s, `docs/lessons/2022-gpui-layout-sweep-raster-cost.md`; the rerun island scenes' geometry is unchanged). Geometry (19 scenes, `screenshots/feat/gpui-migration/parity/layouts-2026-12-08/`): zoom100, default-main, ledger-main, compact-main pass; the island failures are root-caused in `findings.json` there: top corner radii -0.9..-1.0 (GPUI's arc antialiases ~0.5 device px inside Skia's at every corner, plus up to 1 device px of sub-pixel snapping at 140%; zoom100 passes every corner), light themes 3-4 levels darker outside corners (GPUI's blurred-rounded-box shadow approximation is denser at corners than Skia's), the selected tab 2 device px short at its foot (the tab sits 1 device px left at the same width, and the raster fillet ends ~0.5 px sooner), split pane 2 mis-detected (the active pane's accent glow paints denser, so the detector takes the surface edge for its top). Not root-caused: a neighbour's shadow through a translucent fill (GPUI does not clip a box's outer shadow outside the box; needs renderer support), the terminal stroke's blue channel, the preview/terminal grips reaching the gutter (unchanged, not re-examined) | Ported; T+P |
| `LB:interaction-theme-controls` | `e2e/interaction-theme-controls.spec.ts` | Ported (`ui_themes::custom_theme_controls_stay_keyboard_operable_in_a_narrow_window`) | ThemePicker stays within narrow (480×640) windows, keyboard-navigates custom user themes, and paints the selected row in `--accent` with `--text-on-accent` foreground; Enter commits and closes | Ported; T+P |
| `LB:island-panel-layout` | `e2e/island-panel-layout.spec.ts` | Ported (`tests/ui_layouts.rs::split_panes_each_have_their_own_navigation_bar`, `floating_islands_hoists_miller_columns_without_the_sidebar`) | Terminal and split-pane islands (T). Each split pane has its own navigation bar in its frame; clicking a bar's button, crumb or address focuses its pane first. Without the sidebar (and with one pane), Floating Islands hoists the active pane's Miller columns into a left island (`hoists_miller`, true for the islands base). P: `islands-split` pane 1 top passes (was 119.5 vs 64); new scene `islands-miller` draws the island at the WebView's place (pane edge matches; only the shared radius residue fails), `screenshots/feat/gpui-migration/parity/layouts-2026-12-08/` | Ported; T+P |
| `LB:layout-themes` | `e2e/layout-themes.spec.ts` | Ported (`tests/ui_layouts.rs::compact_density_draws_every_chrome_height`, `hairline_ledger_draws_its_ruled_square_components`, `soft_cards_draws_card_tabs_and_washed_rows`, `tests/ui_settings.rs::a_missing_layout_explains_its_fallback_and_resets_to_default`) | Switch Layout..., user layouts with reload, fallback reasons, the islands and Compact toggles (T). Batch L2: Compact's row and chrome heights; Soft Cards' and Hairline Ledger's component restyles (bar and tab shapes, ledger monospace and rules, row insets and selection, sidebar markers, address bar, column header, status bar) from `LayoutTokens` (golden: `domain::layout::tests::compact_density_tightens_every_chrome_height`, `hairline_ledger_restyles_its_components`, `soft_cards_restyles_its_components`); the fallback notice's Reset to Default. After review: Soft Cards' active tab keeps `.tab.active`'s 2px top in the card's edge colour (`active_top_width`), Hairline Ledger has no hover pill and the pill takes `--radius-sm` (`the_hover_pill_follows_the_layout`), the ledger's section headers pad 14px, and under a material Soft Cards' body is transparent and the Details header is the pane's surface (`domain::layout::tests::material_windows_follow_the_layouts_material_rules`). P: `ledger-main` and `compact-main` pass geometry; `softcards-main`/`-split` failed the island count in the run: the WebView's card edge composites over the backdrop (its fill is painted by children inside the border) and GPUI's composited over the fill, 13 levels brighter (root cause in `screenshots/feat/gpui-migration/parity/layouts-2026-12-08/findings.json`). Fixed since (`Panel::edge_fill`, `tests/ui_layouts.rs::soft_cards_card_edges_lie_over_the_window_body`), not re-captured; the detector finds islands by an outline brighter than their fill, which neither app's Soft Cards sidebar has, so those scenes need an expectation without it | Ported; T+P |
| `LB:theme-accessibility` | `e2e/theme-accessibility.spec.ts` | Ported (`domain::theme::tests::text_meets_wcag_aa_on_every_surface`) | Every bundled WebView theme (12 themes, premium off and on) passes WCAG 2.1 AA across background, card, card_secondary, acrylic, hover, selection, tile outline, status `-text`, recovery notice, focus stroke, and Git status tints | Gaps in note Ported; T+P |
| `LB:theme-from-image` | `e2e/theme-from-image.spec.ts` | Ported (`domain::theme_from_palette::tests`, `tests/ui_themes.rs::theme_from_image_generates_writes_and_applies_a_theme`) | Built-in `Theme from Image` plugin extracts dominant colors via `explorer_platform::palette::extract_palette` (#2068), builds a WCAG AA theme stylesheet via `domain::theme_from_palette`, writes `<config>/themes/img-*.css`, reloads and applies live, and offers `Create Theme from Wallpaper` | Ported; T+P |
| `LB:theme-from-image-selection` | `e2e/theme-from-image-selection.spec.ts` | Ported (`tests/ui_themes.rs::theme_from_image_is_hidden_for_non_images_multi_selection_and_virtual_paths`) | Context menu item `Create Theme from Image` (`Applies::OneImage`) is hidden for non-images, directories, multi-selections, and virtual paths (`demo://`, `trash://`) | Ported; T+P |
| `LB:translucency-opacity` | `e2e/translucency-opacity.spec.ts` | Ported (`domain::vibrancy_opacity::tests`, `tests/ui_layouts.rs::translucency_opacity_setting_and_toggle_follow_platform_material`) | Ported `domain::vibrancy_opacity`, `domain::material_compensation`, `translucencyOpacity` (20–100%, default 55), Settings rows (hidden on Linux, opacity hidden when off), `Toggle Translucency` command (its new-windows toast on Windows only, as `toggleTranslucency`), CSS relative-color `@supports` + material coverage resolution in `LayoutTokens`, and translucent panel fills (`domain::material_compensation::tests`, `domain::layout::tests::translucency_opacity_drives_material_coverage_and_acrylic_compensation`). P (batch L2 run, `screenshots/feat/gpui-migration/parity/layouts-2026-12-08/`): islands-main, -dark, -light pass their fill, stroke and shadow checks on the opaque path; the translucent path has no Linux capture (the harness host has no native material) | Ported; T+P |
| `RM-18` | Layouts (README not-ported) | Ported (`tests/ui_layouts.rs::floating_islands_hoists_miller_columns_without_the_sidebar`) | Miller island hoisting (see `LB:island-panel-layout`; P: `islands-miller`). | T+P |
| `RM-36` | Context menu (ledger context-menu section) | Ported (`tests/ui_themes.rs::theme_from_image_generates_writes_and_applies_a_theme`) | `Create Theme from Image` is offered in the AI submenu for single real image files (`Applies::OneImage`). | T+P |
| `RN-1` | `e2e/context-menu-island-position.spec.ts` (ledger N/A audit) | Ported (`tests/ui_layouts.rs::the_context_menu_opens_at_the_pointer_above_later_islands`) | The menu is an overlay above every island, opened at the pointer (P: `islands-context-menu`, only the shared radius residue fails); the headless test opens it over the pane island and checks it paints over the islands drawn after it. | T+P |
| `RN-2` | `e2e/tab-outline-matrix-islands.spec.ts` (ledger N/A audit) | Deferred (slide frames: the shell's tabs do not slide; see `LB:floating-islands`) | The island seam raster at rest (T: `domain::island_seam`; P: `islands-tabs-3`, `islands-zoom100`). Batch L2: hover changes nothing outside the hovered tab, in dark and light at 100% and 140% (`tests/ui_layouts.rs::hovering_a_tab_leaves_the_island_seam_and_outline_unchanged`); an overflowing strip keeps the seam under the selected tab (`an_overflowing_strip_keeps_the_seam_under_the_selected_tab`; the shell's shrinking tabs fit 12, so the test opens 40). | T+P |
| `L2-1` | Premium breadcrumb pills (batch L report) | Ported (`domain::layout::tests::premium_breadcrumbs_are_accent_pills`, `tests/ui_layouts.rs::premium_breadcrumbs_draw_as_accent_pills`) | Breadcrumb segments use `--breadcrumb-bg`, `--breadcrumb-hover-bg`, `--breadcrumb-active-bg`, `--breadcrumb-radius`, `--breadcrumb-gap` when Premium Theme Effects is on (a theme's `initial` reads as unset; a layout's `[data-region="toolbar"] button` radius outranks `.crumb`). | T+P |
| `L2-2` | Settings migration from `macOsVibrancy`/`windowsBackdrop` (batch L report) | Ported (`model::settings_file::tests::legacy_macos_vibrancy_and_windows_backdrop_migrate_layout_translucency_and_opacity`) | Legacy `macOsVibrancy`, `windowsBackdrop`, and `windowsBackdropOpacity` migrate into `layoutTheme`, `translucency`, and `translucencyOpacity` (`settings-migration.ts` v2/v3) | T |

Scar rows (7):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1552-horizon-git-folder-red` | HONOURED-TESTED (batch L2: `domain::theme::tests::repository_folder_git_tint_stays_distinct_from_critical_and_folder_in_every_builtin_theme`) | themes-zoom | #1552 — Horizon repository folders read as errors |
| `L:791-generated-theme-contrast` | HONOURED-TESTED (batch L2: `domain::theme_from_palette::tests::generated_themes_meet_wcag_aa_on_all_composited_surfaces`) | themes-zoom | 791 — Generated-theme text contrast |
| `C:d52cb1cd5` | HONOURED-TESTED (batch L2: `domain::theme::tests::a_broken_user_theme_file_does_not_swallow_the_next`, `tests/ui_themes.rs::a_user_theme_paints_is_listed_and_persists_across_a_restart`) | themes-zoom | fix: user-theme-stylesheet — serve user themes as a stylesheet instead of a one-shot IPC load (#1996) (#1998) |
| `C:39435d5dc` | HONOURED-TESTED (batch L2: `domain::theme_from_palette::tests::generated_themes_meet_wcag_aa_on_all_composited_surfaces`) | themes-zoom | fix: generated-theme-contrast — solve Theme from Image text tokens for WCAG AA (#791) (#1042) |
| `C:7324c5b0e` | HONOURED-TESTED (batch L2: `tests/ui_themes.rs::a_duplicated_theme_id_lists_once_with_the_last_definition_winning`) | themes-zoom | fix: duplicate theme ids and dialog mount crashes no longer soft-lock the app (#585) |
| `C:ee9a12f75` | HONOURED-TESTED (batch L2: `tests/ui_themes.rs::a_duplicated_theme_id_lists_once_with_the_last_definition_winning`) | themes-zoom | fix: theme-dedupe-dialog-crash-guard (#585) |
| `C:cbd66be53` | HONOURED-TESTED (batch L2: `tests/ui_themes.rs::theme_picker_scroll_follows_keyboard_selection`) | themes-zoom | fix: theme picker scroll follows keyboard selection |

### Batch W: Multi-window and tab transfer

Tab tear-off and transfer between windows (#2007), warm windows, reopen closed window, session windows, per-window lifetimes. Items: 10 ledger, 2 polish/README/other, 13 scar. Default proof: **T+R**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:new-window-address-bar-focus` | `e2e/new-window-address-bar-focus.spec.ts` | Partial (real-compositor check pending: coordinator; T: `ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected`, `typing_over_the_selection_navigates_only_the_new_window`, `a_late_first_listing_keeps_what_was_typed`, `tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection`, `opening_a_tab_during_slow_new_window_startup_cancels_address_selection`, `new_window_address_selection_survives_settings_change_during_slow_load`) | New Window focuses address bar with path selected; typing replaces it; late listings and mid-load settings changes keep focus/selection; Escape/Ctrl+T/tab-switch (click & Ctrl+Shift+Tab) across Details/List/Tiles preserve keyboard browsing and cancel slow-load selection | Gaps in note Ported; T+R |
| `LB:pane-session-lifecycle` | `e2e/pane-session-lifecycle.spec.ts` | Partial (real-compositor check pending: coordinator; T: `ui_windows::restored_inactive_tab_loads_on_first_activation_across_views`, `restored_split_tab_loads_both_panes_and_survives_tab_switch`, `pane_close_and_restore_rejoins_split_with_working_navigation`) | Persisted session store (`domain::window_session`, `Store.session`), deferred loading of restored inactive/split tabs on first activation (`PaneView::new_deferred`), and split-pane close/reinsert into the same tab (#229) across Details, List and Tiles | Gaps in note Ported; T+R |
| `LB:window-tab-close-lifetime` | `e2e/window-tab-close-lifetime.spec.ts` | Partial (real-compositor check pending: coordinator; T: `ui_windows::closing_the_active_tab_publishes_remaining_directory_and_rapid_undo_survives`) | Closing the active tab publishes the remaining directory synchronously and rapid Ctrl+Shift+T restores it without delayed cleanup removing the restored tab | Gaps in note Ported; T+R |
| `LN:clipboard-cross-window` | `e2e-tauri/specs/clipboard-cross-window.spec.ts` | Partial (real-compositor check pending: coordinator; T: `ui_clipboard::a_cut_another_paste_holds_is_not_moved_twice`, `a_replaced_cut_is_never_moved`, `ui_windows::cross_window_overlapping_copy_publishes_latest_to_both_windows`, `cross_window_cut_moves_only_latest_and_external_copy_wins`, `settled_copy_publishes_after_originating_window_closes`) | Two-window FIFO overlapping Copy/Cut serialization, Cut lease & external-Copy precedence, and settled Copy publication surviving originating window close across `AppState::clipboard` and `OsClipboard`. Honesty note (review 2026-12-09): the two-window tests run against the test `OsClipboard` fake, whose FIFO publication they mostly prove the UI agrees with; batch W did not change the production clipboard code (`model::clipboard::Platform`, the platform worker), so the real OS ordering, Cut lease and external-Copy precedence across windows still need the coordinator's real-compositor check. | Gaps in note Ported; T+R |
| `LN:file-history-lifetime` | `e2e-tauri/specs/file-history-lifetime.spec.ts` | Partial (real-compositor check pending: coordinator; T: `ui_history::each_window_undoes_only_its_own_operations`, `an_undo_invoked_as_its_window_closes_is_still_carried_out`, `closing_the_window_mid_transfer_still_refreshes_and_ends_the_job`, `closing_the_window_right_after_a_delete_still_refreshes`, `shared_history_admits_undo_once_and_syncs_redo_across_windows`, `shared_undo_settles_after_invoking_child_window_closes`, `shared_copy_undo_survives_child_close_and_cycles_redo_through_trash`, `ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it`) | Synchronous inverse admission in `Mutations::execute` (mutation-checked: moving admission into the async block fails only `an_undo_invoked_as_its_window_closes_is_still_carried_out`, where the window closes before the Undo work is first polled), single shared-inverse admission with busy propagation and peer duplicate rejection, settlement after invoking child window closes, and exact Copy Undo/Redo cycling through real XDG trash | Gaps in note Ported; T+R |
| `LN:new-window-address-selection` | `e2e-tauri/specs/new-window-address-selection.spec.ts` | Partial (real-compositor check pending: coordinator; T: `ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected`, `typing_over_the_selection_navigates_only_the_new_window`, `a_late_first_listing_keeps_what_was_typed`, `vertical_and_desktop_tab_tear_off_gestures_select_moved_path`, `ctrl_shift_t_reopens_a_closed_window_with_address_selected`) | Ctrl+N, palette New Window, vertical/desktop tab tear-off, and Ctrl+Shift+T closed-window restore all select the path in a focused address bar without late-listing reselection (headless platform windows; warm-pool path deferred to maintainer N/A decision) | Gaps in note Ported; T+R |
| `LN:warm-window-lifetime` | `e2e-tauri/specs/warm-window-lifetime.spec.ts` | N/A (decided by coordinator 2026-12-09) | The WebView pre-warms a hidden window only to hide WebKit web-process start-up; the GPUI shell has no web process to warm, and its headless debug Ctrl+N first frame takes about 16 ms (`ui_windows::measure_new_window_creation_to_first_paint`: median 16.34 ms, p95 22.91 ms, n=10). A release-build real-compositor timing is still pending (coordinator). | Ported; T+R |
| `LN:warm-window` | `e2e-tauri/specs/warm-window.spec.ts` | N/A (decided by coordinator 2026-12-09) | The WebView pre-warms a hidden window only to hide WebKit web-process start-up; the GPUI shell has no web process to warm, and its headless debug Ctrl+N first frame takes about 16 ms (`ui_windows::measure_new_window_creation_to_first_paint`: median 16.34 ms, p95 22.91 ms, n=10). A release-build real-compositor timing is still pending (coordinator). | Ported; T+R |
| `LN:window-transfer-lifetime` | `e2e-tauri/specs/window-transfer-lifetime.spec.ts` | Partial (real-compositor check pending: coordinator; T: `domain::tab_transfer::tests::*`, `ui_windows::concurrent_same_path_windows_stay_independent`, `last_tab_transfer_closes_source_after_adoption_and_preserves_watchers`, `tear_off_preserves_split_and_eight_pane_layouts_and_watchers`, `tab_drag_to_another_window_transfers_tab_and_closes_last_tab_source`, `a_tab_released_just_below_its_strip_stays_even_over_an_overlapping_window`, `a_tab_showing_the_commit_graph_keeps_it_through_tear_off_and_reopen`, `titlebar_and_native_close_retire_only_the_requested_window`) | Atomic 3-stage cross-window tab transfer (#2007), vertical/desktop tab tear-off preserving split and 8-pane layouts and watchers, last-tab source retirement after adoption, and single-window titlebar/native close retirement. A release inside the source window resolves to the source before any overlapping window (`domain::tab_transfer::release_target`); between two overlapping other windows the newest wins, since the WebView's `windowAtScreenPos` walks Tauri's unordered window map (no z-order either). Residual for the coordinator's real-compositor check: on Wayland GPUI's `bounds().origin` is the requested origin, never updated by the compositor, so cross-window hit-testing runs on positions the compositor may not have honoured; the WebView is no better there (tao reports every Wayland window at (0,0) and WebKitGTK's `screenX` is surface-relative), so check what a release over a second window does on Hyprland in both shells. Transfer, tear-off, closed-tab restore and the session keep each pane's commit graph (`SavedNode::Leaf::git_graph`, as `persistTab` keeps `gitGraph`, #272); a window opened on a graph pane focuses the graph, not the address field it replaces. Residual, matching the WebView (not ported on purpose): a moved or reopened pane starts a fresh back/forward history and follows the Miller setting rather than its own override, because the WebView's `PersistedNode` carries only path, `gitGraph`, `fileView` and `lineageHidden` | Ported; T+R |
| `LN:window-transfer-rejection` | `e2e-tauri/specs/window-transfer-rejection.spec.ts` | Partial (real-compositor check pending: coordinator; T: `domain::tab_transfer::tests::*`, `ui_windows::rejected_tab_transfers_retain_source_and_leave_targets_untouched`) | Missing, destroyed, hidden, non-explorer picker, unready, self-transfer, and closing-on-receipt targets reject or roll back via `TransferRegistry::release_claim`, leaving source tab + split panes + watchers intact. Of these, "hidden", "unready", "non-explorer picker" and "closing-on-receipt" are reachable only in tests: nothing in the shell yet registers a hidden or picker window (`AppState::register_non_explorer_window`), marks a window unready (`set_window_transfer_state`) or closes one on receipt (`arm_transfer_claim_hook` is a test seam), so those branches guard states the app does not currently produce. | Ported; T+R |
| `RM-29` | Windowing (README not-ported) | Partial (real-compositor check pending: coordinator; T: `ui_windows::ctrl_shift_t_reopens_a_closed_window_with_address_selected`, `closing_the_last_window_leaves_it_restorable_once`, `quitting_keeps_every_window_for_the_next_launch_and_pushes_no_closed_window`) | Reopening a closed window (single-tab Ctrl+W and multi-tab window close) via Ctrl+Shift+T in another window, selecting the recovered path in a focused address bar (`AppState::closed_tabs`, `from_closed_window`). Quitting pushes nothing (the WebView snapshots only on Ctrl+W, never on quit). The last window to close (close button, or Ctrl+W on its last tab) is not pushed either: the next launch restores it from the session, so it is restorable once. Differences from the WebView, kept deliberately: the WebView's native close never pushes a closed-window record (GPUI pushes one while other windows stay open, per this row), and its Ctrl+W on the last tab of the last window both pushes the tab and saves it in `explorer-tabs`, so its next launch restores it twice (main window state plus Ctrl+Shift+T); GPUI does not reproduce that duplicate. | T+R |
| `RM-30` | Windowing (README not-ported) | Partial (real-compositor check pending: coordinator; T: `ui_windows::session_restores_multiple_windows_and_child_windows_skip_restore`, `quitting_keeps_every_window_for_the_next_launch_and_pushes_no_closed_window`, `session_writes_leave_the_ui_thread_in_order_and_quitting_writes_the_last`, `a_closed_windows_late_session_record_does_not_revive_it`, `model::store::tests::writer_never_replaces_a_newer_snapshot_with_an_older_one`) | Persisting live windows to `gpui-state.json` (`Store.session`) and restoring all saved windows on cold launch (`ui::open_session_windows`, CLI path override, child windows skip restore). Quitting (`App::shutdown`, through an `on_app_quit` observer that runs before GPUI releases the windows: `AppState::app_quitting`) keeps every open window and writes the final state synchronously. Session changes are written once per effect cycle off the UI thread (`AppState::schedule_session_write`, `model::store::Writer` drops a snapshot older than the one on disk). A view that outlives its window can no longer record it back into the session. | T+R |

Scar rows (13):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `A:122` | HONOURED-TESTED (batch W: `ui_windows::closing_a_tab_in_one_window_is_restorable_in_another`; mutation-checked 2026-12-09: restoring from a per-window copy of the stack taken when the window opened, the WebView's stale-storage failure, fails it) | multi-window | fix/undo-window-close: Cross-Window Tab Restore |
| `A:164` | HONOURED-TESTED (batch W: `ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected`, `session_restores_multiple_windows_and_child_windows_skip_restore`) | multi-window | tauri-8gpm: New Window Inherits from Last Focused Window |
| `A:182` | HONOURED-TESTED (batch W: `ui_windows::closing_the_original_window_keeps_the_child_window_alive_and_functional`) | multi-window | 2026-07-03 perf/warm-window-pool: adversarial re-verification of the warm-window pool |
| `C:f39b21d6f` | HONOURED-TESTED (batch G/W: `ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected`, `typing_over_the_selection_navigates_only_the_new_window`, `a_late_first_listing_keeps_what_was_typed`, `tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection`) | multi-window | fix: focus address bar in new windows (#622) |
| `C:b4eaa1212` | HONOURED-TESTED (batch G: `ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected`) | multi-window | fix: spawn new window at parent size, offset 30px to bottom-right |
| `C:0e3484c02` | HONOURED-TESTED (batch W: `ui_windows::session_restores_multiple_windows_and_child_windows_skip_restore`) | multi-window | fix: child windows skip saved-state restoration, use URL path |
| `C:52d0022ae` | HONOURED-TESTED (batch G: `ui_windows::ctrl_n_opens_this_folder_and_view_with_the_path_selected`) | multi-window | fix: new windows inherit path/viewMode from last focused window |
| `C:7880e21fc` | HONOURED-TESTED (batch G: `ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it`, `an_os_drop_of_our_own_drag_is_shared_with_its_window`) | multi-window | fix: cross-window drag-and-drop via localStorage fallback (tauri-5dq0) |
| `C:b6a94a912` | HONOURED-TESTED (batch G: `ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it`) | multi-window | fix: cross-window file change notifications via BroadcastChannel |
| `C:d9c8e661a` | HONOURED-TESTED (batch W: `ui_windows::ctrl_shift_t_reopens_a_closed_window_with_address_selected`) | multi-window | fix: Ctrl+Shift+T opens new window when restoring from closed window |
| `C:6c9d750f5` | HONOURED-TESTED (batch G: `ui_windows::a_drag_between_windows_moves_and_either_window_undoes_it`) | multi-window | fix: refresh source pane after cross-window drag-and-drop |
| `C:0687569f4` | HONOURED-TESTED (batch W: `ui_windows::cross_window_overlapping_copy_publishes_latest_to_both_windows`, `cross_window_cut_moves_only_latest_and_external_copy_wins`, `settled_copy_publishes_after_originating_window_closes`; these prove the windows share one app-wide clipboard state, but against the test fake's FIFO: the production clipboard code was unchanged by batch W) | multi-window | fix: make clipboard app-global via Tauri inter-window events |
| `R:state-12` | HONOURED-TESTED (batch G/W: `ui_windows::a_late_first_listing_keeps_what_was_typed`, `opening_a_tab_during_slow_new_window_startup_cancels_address_selection`, `new_window_address_selection_survives_settings_change_during_slow_load`) | multi-window | Windows: titles, launch and startup: - New-window address-bar focus likewise has fresh and warm paths: fresh c |

Residuals from the batch W re-review (2026-12-09), not yet ported:

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `W-R1` | single instance and store writes (`model/store.rs` `write_atomic`/`load`) | Partial (real-compositor check pending: coordinator, on X11 and on a Wayland compositor: `explorer-gpui --new-tab <dir>` while the last-focused window is minimised opens the tab and brings that window back, as `window_launch.rs` un-minimises it; batch W2 and its review fixes, T: `model::single_instance::tests::a_second_launch_hands_its_folder_to_the_first`, `a_dead_owner_never_blocks_the_next_launch`, `another_profile_runs_its_own_instance`, `malformed_requests_are_dropped`, `a_never_reading_owner_does_not_swallow_the_launch`, `a_stuck_owner_is_named_with_how_to_clear_it`, `only_a_request_the_main_thread_takes_is_answered`, `a_stalled_owner_opens_each_launch_once`, `a_launch_queued_before_the_owner_serves_opens_once`, `an_abandoned_request_is_never_opened_late`, `a_retry_of_a_taken_launch_is_answered_without_reopening`, `a_launch_during_the_owners_quit_takes_over_when_it_exits`, `an_owner_exiting_mid_claim_hands_the_profile_over`, `a_failing_accept_backs_off`, `ui_windows::a_handed_over_launch_opens_a_window_with_the_path_selected`, `a_handed_over_new_tab_launch_opens_in_the_last_focused_window` (now with another app focused, so the focus history decides), `a_quitting_app_refuses_handed_over_launches`, `model::atomic_file::tests::concurrent_writers_never_share_a_temp_file`, `model::store::tests::a_corrupt_store_is_kept_aside_and_reported`, `an_unreadable_store_is_left_alone_and_not_saved_over`, `open_sweeps_temp_files_a_crashed_write_left`, `ui_windows::a_corrupt_state_file_is_kept_aside_and_toasted_once`, `an_unreadable_state_file_is_never_saved_over`, `model::launch::tests::a_non_utf8_path_argument_opens_that_folder`, `a_missing_relative_path_stays_absolute`, `an_appimages_relative_path_argument_is_the_starting_folders`, `an_inherited_owd_does_not_move_another_executables_argument`, `domain::wire::tests::verbatim_windows_paths_become_plain_when_that_names_the_same_file`; all mutation-checked except the accept back-off's sleep call, whose test covers only the pure `backoff` schedule) | Medium. GPUI has no single-instance guard (the WebView uses Tauri's single-instance plugin, forwarding to the running app), and every write used one fixed `gpui-state.json.tmp`, so two shell processes renamed each other's half-written temp file and `Store::load` silently fell back to defaults. Batch W2, Linux only like the WebView's routing: the first process of a profile takes an `flock` on `$XDG_RUNTIME_DIR/tauri-explorer-gpui-<FNV-1a of the canonical config dir>.lock` and listens on the `.sock` beside it (`model::single_instance`); a later launch sends its resolved folder (`model::launch::forwarded_request`, the WebView's `resolve_request`). Review fixes: a hand-off counts only when the owner answers `ok`, which it does once its main thread took the request (`Delivery::accept`, refused while quitting: `ui::take_launch`, `route_launch`); a request the listener gave up on (4 s) can no longer be taken, so the forwarder's retry is the only one opened. On quit the owner stops serving and unlinks its socket (`Serving::stop` in `on_app_quit`) but keeps the lock until the process exits, so its quit-time state write is never shared. A launch that gets no answer or no connection retries the lock for 10 s and takes over from an owner that exits meanwhile; if the owner neither answers nor exits within about 10 to 15 s, the launch exits 1 (`Claim::Unanswered`) rather than run a second process on the same profile (the WebView's plugin, which has a D-Bus reply, would hang instead): every launch then fails until the stuck process is closed, and each says so on stderr and through the log facade, naming the owner's PID (written in the lock file) and `kill <pid>` to clear it (`unanswered_message`). The shell has no persistent log of its own (its logger is the in-memory Report Issue ring, installed later in `ui::run`), so stderr, which reaches the terminal or the session journal, is the record; no desktop notification. Re-review fixes: the listener reads one connection at a time, so a request could wait in the kernel's queue past its sender's 5 s and be retried, and both copies were opened (a stalled main thread, or a second launch during a slow cold start before `ui::run` serves). Now every attempt of one launch carries one random id, and the owner answers a retry of a taken id (the last 64) without reopening; and `Delivery::accept` takes a request only while its sender is still connected (poll and peek for hang-up), so a launch that gave up and exited 1 never opens late. Only a missing runtime dir still runs alone. A failing `accept` (EMFILE) backs off 20 ms to 1.28 s instead of spinning. Arguments are read with `args_os` as wire text (ADR 0031), so a non-UTF-8 path opens its folder instead of panicking. A relative path argument under an AppImage is resolved against `$OWD` (AppRun changes into `$APPDIR/usr` first), trusted only when the executable is inside `$APPDIR`, since children inherit `$APPIMAGE`, `$APPDIR` and `$OWD` (a shell started from the AppImage instance's terminal resolves against its own cwd); the WebView has the same gap (its `launch_dir` joins the cwd), so this is ahead of it. A path that does not exist keeps its absolute form instead of the raw argument, and on Windows a canonical `\\?\` path is made plain (`wire::without_verbatim_prefix`, dunce's rules) so the launch folder can match home and the session; that Windows path was compiled and unit-tested only on Linux. A `--new-tab` hand-off activates its target, and GPUI's activation already restores a minimised window (Windows `SW_RESTORE`, macOS `makeKeyAndOrderFront`, X11 `_NET_ACTIVE_WINDOW`; Wayland leaves it to the compositor), hence the pending check. Every write of `gpui-state.json`, the report draft and `manual-hidden.json` takes its own temp file (`model::atomic_file::write`); `Store::open` sweeps temp files a crashed write left (older than 60 s, so another process's live write is safe), moves a file that does not parse to `gpui-state.json.corrupt-<ms>` and toasts it once, and leaves a file it cannot read (permissions, EISDIR, EIO) where it is, toasting that this session's changes will not be saved (`Opened::persist`) | Single instance like the WebView (second launch forwards its path), unique temp names, and a corrupt store kept aside instead of silently reset; T |
| `W-R2` | macOS last window (`QuitMode`, `on_reopen`) | Open | Low, latent. GPUI's default on macOS keeps running after the last window closes and the shell has no `on_reopen`, so the Dock icon opens nothing. Whoever adds reopen must reopen the session's window (or push it on the closed stack) or that window is lost | Matches the WebView's macOS reopen; T+R on macOS |
| `W-R3` | window-by-window close requests (logout flows) | Open | Low. If every window gets a close request before the process quits, only the last restores automatically; the others come back once through Ctrl+Shift+T | Decide from the WebView's behaviour; T |
| `W-R4` | graph dropped while `enable_git_graph` is off | Open | Low. A restored tab whose graph was skipped because the setting is off is persisted without it, so turning the setting back on does not bring it back | Keep the graph in the persisted node while hidden; T |
| `W-R5` | failed deferred session write | Open | Low. Not retried until the next change (`session_dirty` already cleared); the UI thread can wait on the `Writer` mutex during an in-flight background write | Retry or keep dirty on failure; T |

### Batch W2: Window chrome, title bar and platform materials

Integrated title bar, macOS controls and vibrancy, window material, Windows caption path, startup. Items: 5 ledger, 2 polish/README/other, 11 scar. Default proof: **T+R**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:integrated-titlebar` | `e2e/integrated-titlebar.spec.ts` | Partial (real-compositor check pending: coordinator, a macOS build: with Integrated Title Bar on, the traffic lights sit over the tab row, the first tab starts 82px in, the native title text is hidden; off, the native title bar is above the tabs; batch W2 T: `ui_window_chrome::the_integrated_title_bar_holds_the_row_and_clears_the_traffic_lights`, `the_integrated_title_bar_applies_to_windows_built_after_the_change`, `settings_offer_the_integrated_title_bar_on_macos_and_the_controls_elsewhere`, `window_options_follow_the_platform_and_the_integrated_title_bar`, `domain::titlebar` tests; all mutation-checked) | macOS-only setting (`integratedTitleBar`, Appearance, palette toggle; "requires restart"): a window built with it gets `TitlebarOptions { appears_transparent: true }` (full-size content, traffic lights at their default spot, no title text), holds its title row for one tab and starts the strip past the 70px traffic-light inset (`tabStripPadding` from the inset, so 12px). A live window keeps the style it was built with. It also sets `app_owns_titlebar_drag`, as gpui-component's `TitleBar::window_options` requires of a self-drawn bar: the row moves the window itself (`start_window_move`, `titlebar_double_click`), so AppKit must not drag it too or delay its clicks (review fix, asserted in `window_options_follow_the_platform_and_the_integrated_title_bar`). Code paths for macOS compiled only on Linux | Ported; T+R |
| `LB:macos-vibrancy` | `e2e/macos-vibrancy.spec.ts` | Partial (real-compositor check pending: coordinator, a macOS build with Translucency on: the desktop shows through the Default layout uniformly; batch W2 T: `ui_window_chrome::the_default_layout_fades_the_window_uniformly_under_vibrancy` (tab, strip, navigation bar, header, pane, sidebar coverage at 55/20/100%; mutation-checked against the kit root's opaque fill and the tab painted over the strip), `domain::layout` material tests) | Under the macOS material the Default layout's window body is transparent and every surface paints its opaque colour at the Translucency Opacity coverage. Two fixes made that visible: `ui::open_window` clears gpui-component's root fill (it painted the theme background under the whole window), and a translucent title bar draws the strip shade with the active tab as a hole (`ui::layout::raster_seam`) instead of an opaque tab over an opaque strip | Ported; T+R |
| `LB:macos-window-controls` | `e2e/macos-window-controls.spec.ts` | Partial (real-compositor check pending: coordinator, a macOS build: only the traffic lights, never the custom three; batch W2 T: `ui_window_chrome::macos_shows_no_custom_window_controls_even_with_the_setting_on`, `settings_offer_the_integrated_title_bar_on_macos_and_the_controls_elsewhere`; mutation-checked) | macOS never draws the custom minimise / maximise / close and Settings hides Show Window Controls there (`AppState::window_os`, so the rule runs on any host). macOS paths compiled only on Linux | Ported; T+R |
| `LB:window-material` | `e2e/window-material.spec.ts` | Partial (real-compositor check pending: coordinator, a macOS and a Windows 11 build: the material shows; toggling Translucency changes only new windows; batch W2 T: `ui_window_chrome::a_window_keeps_the_material_it_was_built_with`, `ui::translucency` tests) | The material is fixed at window creation (`WindowOptions::window_background`; vibrancy/acrylic to Blurred, Mica to MicaBackdrop, none to Opaque); toggling Translucency no longer calls `set_background_appearance` on live windows, matching the WebView's "requires restart" (#1757). The surfaces now adopt the coverage and the root no longer paints over the material. Windows residual: GPUI applies `MicaBackdrop` through `DWMWA_SYSTEMBACKDROP_TYPE` only on build 22621+, and `Blurred` is the legacy accent-policy acrylic (not system acrylic), so Windows 10 and early 11 differ from the WebView (see `W2-R1`) | Gaps in note Ported; T+R |
| `LN:window-chrome` | `e2e-tauri/specs/window-chrome.spec.ts` | Partial (real-compositor check pending: coordinator, maximise and restore through the Maximize button and the title row on a real compositor; the buttons' Minimize / Maximize-Restore / Close tooltips, which GPUI's test platform does not show; batch W2 T: `ui_window_chrome::the_window_controls_are_named_and_sit_flush_right`) | Native client-side controls flush right, 34px each, with tooltips named as the WebView's `title`; Maximize reads Restore while maximised (`window_chrome::maximize_label`). The test platform's `zoom`/`minimize` are unimplemented, so the geometry change is the real-compositor check | Gaps in note Ported; T+R |
| `PS-1a` | Window chrome (spec s1, s2) (polish #1) | Partial (Windows-host check pending: coordinator, the caption buttons on a Windows build: hover, press, Snap Layouts on Maximize, and Close) | The buttons carry `WindowControlArea` Min/Max/Close, so Windows hit-tests them natively (HTMINBUTTON/HTMAXBUTTON/HTCLOSE) and only Linux handles the click in GPUI. Compiled only on Linux; no Windows run was possible here | T+R |
| `PS-1b` | Tab strip, title bar (polish #35 notes) | Ported (pixel-checked 2026-12-09, run `2026-12-09-222847`: tabs-3 and tabs-crowded match the WebView, the active tab within ~2px; T for the start: `ui_window_chrome::the_strip_gives_its_aligned_start_back_to_crowded_tabs`, `the_integrated_title_bar_holds_the_row_and_clears_the_traffic_lights`, `domain::tab_strip` strip_start tests; mutation-checked) | Ported `tabStripStart`: the strip starts past the surface's corner (16px in Default) while its tabs fit at a comfortable width and gives that room back to 12px as they crowd; the aligned start now measures from the strip's own left edge (12px after the traffic-light inset). The ~5px left shift in the 2026-12-07 capture is not explained by that (both apps start at 16px for three tabs) and needs a geometry run. The #1b2023 vs #1b1f23 shade (one green unit) depends on the user's theme, which this batch may not read; `tab_strip_shade` composites black at 40% over the card-over-background with rounding, as Chromium does | T+R |

Scar rows (11):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1006-tab-address-focus` | HONOURED-TESTED (batch W2: ui_windows::tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection: launch address focus is a one-shot of WorkspaceView::opened (WindowRequest::focus_address), never replayed on tab open or switch; mutation-checked by replaying begin_address_edit on activation) | startup-session | #1006 — Launch address-bar focus replayed on tab activation |
| `L:1691-appimage-launch-cwd` | HONOURED-TESTED (batch W2: model::launch::tests::an_appimage_mount_is_never_the_launch_folder, ordinary_folders_are_launch_folders: model::launch ports is_launcher_artifact_cwd (root, exe folder, $APPDIR or any .mount_* with AppRun) for the launch folder and handed-over launches) | startup-session | #1691 — AppImage launches opened their own mount |
| `L:1757-unified-translucency` | HONOURED-TESTED (batch W2: ui_window_chrome::a_window_keeps_the_material_it_was_built_with, the_default_layout_fades_the_window_uniformly_under_vibrancy, ui::translucency tests: one Translucency setting maps each platform's material (vibrancy/acrylic to Blurred, Mica to MicaBackdrop, none to Opaque) at window creation; a live window keeps its material (requires restart); the kit root's opaque fill no longer hides it) | window-chrome | #1757: one Translucency setting across platforms |
| `L:1903-windows-backdrop-inactive` | FEATURE-NOT-PORTED (batch W2: Deferred (needs GPUI support): DWM draws Mica/system acrylic only while the frame is active; the fix answers WM_NCACTIVATE(FALSE) with DefWindowProcW(WM_NCACTIVATE, TRUE), but GPUI's Windows window procedure owns WM_NCACTIVATE and the shell has no hook short of subclassing GPUI's HWND) | window-chrome | #1903: Windows Acrylic/Mica went solid when the window lost focus |
| `C:b0664a76d` | FEATURE-NOT-PORTED (batch W2: Deferred (needs GPUI support): same as L:1903-windows-backdrop-inactive) | window-chrome | fix: keep Windows Acrylic/Mica drawn while the window is unfocused (#1903) (#1922) |
| `C:2af32d350` | HONOURED-TESTED (batch W2: same fix as L:1691-appimage-launch-cwd: model::launch::tests::an_appimage_mount_is_never_the_launch_folder) | startup-session | fix: open home, not the AppImage mount, on AppImage launch (#1691) (#1721) |
| `C:3122da509` | HONOURED-TESTED (batch W2: same rule as L:1006-tab-address-focus: ui_windows::tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection) | startup-session | fix: stop replaying address-bar focus on tab activation (#1006) (#1009) |
| `C:a04284eb3` | HONOURED-TESTED (batch W2: ui_windows::a_tab_showing_the_commit_graph_keeps_it_through_tear_off_and_reopen (a closed graph tab reopens as a graph), model::store::tests::a_malformed_session_opens_fresh_and_keeps_the_store (v2 validation: a session without tab arrays restores nothing and keeps the store); both mutation-checked. View keying (another repository gets a new GitGraphView) was already covered before batch W2 by ui_git_graph::the_open_graph_follows_the_pane_to_another_repository_or_closes, which reverting batch W2 does not fail) | startup-session | fix: adversarial-review findings — closed graph-tab kind, v2 validation, view keying (#167) |
| `C:5ca49d760` | HONOURED-TESTED (batch W2: ui_chrome::the_title_row_shows_only_when_the_strip_has_something_to_show: with Show Window Controls on, one tab keeps the row (domain::titlebar::title_row_held_open); mutation-checked) | window-chrome | fix: keep tab bar visible with one tab when window controls are on (#34) |
| `C:671c1abdc` | HONOURED-TESTED (batch W2: ui_plugins::the_menu_and_its_submenu_stay_inside_the_window_at_its_corner, ui_workspace::a_menu_near_the_bottom_is_clamped_twelve_pixels_inside_the_window: the file menu clamps 12px inside the window and the AI submenu attaches beside its row, flipping to the left without room, then snaps 8px inside; mutation-checked) | window-chrome | fix: context menu and submenus always appear fully within the window |
| `C:0b18a53d8` | HONOURED-TESTED (batch W2: ui_windows::a_launch_folder_replaces_a_stale_saved_pane_but_home_does_not: the launch folder (CLI path or cwd) overrides the restored active pane directly, never visiting the stale saved one; home and / do not override (planWindowLaunch)) | startup-session | fix: eliminate navigation race when launched from CLI with stale saved state |

Residuals found by batch W2 (2026-12-09), not yet ported:

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `W2-R1` | Windows materials (`window-material.spec.ts`, #1757, #1903) | Deferred (needs GPUI support) | GPUI's Windows backend applies `MicaBackdrop` through `DWMWA_SYSTEMBACKDROP_TYPE` only on build 22621 or later (nothing below), and maps `Blurred` to the legacy `SetWindowCompositionAttribute` accent acrylic rather than system acrylic, which also goes solid when the window is inactive. The WebView uses system Mica/Acrylic on Windows 11 and keeps them while unfocused (`WM_NCACTIVATE`, L:1903). Fixing it needs GPUI to expose the backdrop type and the frame's active state, or an HWND subclass the shell does not own | GPUI exposes system backdrops and inactive drawing; a Windows-host check |

### Batch IE: Image editor, clipboard images and image jobs

Crop and edit, image paste with progress, the Nano Banana and Upscale providers, thumbnail refresh after an edit. Batch IE ran 2026-12-07 (`9e1100211`): 4 items ported, 4 back with their remaining proof (P for transient or provider-bound surfaces, R for the real clipboard), 5 scar rows tested, `C:151002923` moved to SHARED-BACKEND. Items: 7 ledger, 1 polish/README/other, 4 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:clipboard-image-progress` | `e2e/clipboard-image-progress.spec.ts` | Partial (batch IE, `9e1100211`) | Paste and Paste Image (Ctrl+Shift+V) show the WebView's pending card ("Pasting clipboard image into …", the full path, the striped indeterminate bar) from before the clipboard probe until the write settles, then refresh the captured destination and toast; probe and read failures are reported apart from an empty clipboard (T: `ui_clipboard::a_clipboard_image_paste_shows_progress_until_it_is_saved`, `the_image_paste_card_fits_a_narrow_window`, `paste_image_reports_what_went_wrong`, `a_failed_image_probe_is_reported_and_ends_the_progress`). Left: P. The card shows only while a paste is in flight, and the harness cannot hold a real clipboard read (it needs a slow clipboard source in the cage, or a hold hook in the shell) | Ported; T+P |
| `LB:image-crop` | `e2e/image-crop.spec.ts` | Ported (`9e1100211`) | Crop Image… for one croppable image: edge, corner and selection drags, keyboard steps, pixel fields (commit on blur or Enter, Up/Down and spin buttons), zoom, Fit and pan, Reset, Save copy and confirmed Replace through the platform encoder (T: `tests/ui_image_crop.rs`; P: parity scenes `crop-editor` 0.928 and `crop-editor-narrow` 0.867, from a local run of those two scenes; the committed full-run summary predates them) | Ported; T+P |
| `LB:image-editor` | `e2e/image-editor.spec.ts` | Ported (`9e1100211`) | The core editor without packages: no AI edit button or tool group, Right edge ArrowLeft, Save copy writes 511×384 (T: `ui_image_crop::dragged_edges_save_exactly_the_selected_pixels`, `the_keyboard_reaches_every_control_and_stays_inside`; P: `crop-editor`). Cases 2 and 3 mount a package's Svelte editor tool: N/A (WebView) under ADR 0033 | Ported; T+P |
| `LB:image-generation-progress` | `e2e/image-generation-progress.spec.ts` | Partial (batch IE, `9e1100211`) | Batch IE asserts the estimate text, the panel at the bottom right, the Ctrl+J listing and the bar-less Complete row (`ui_image_jobs::generate_starts_the_job_with_the_stored_key_and_shows_its_progress`). Left: P, since a job needs a provider and the harness runs without network or keys. The progress panel ("Image generation", "Background Operations" beside file jobs) shows each image job with "Nm Ns elapsed", a bar and "Estimate · ~Ns remaining" / "longer than usual" capped at 95% (keyed cohort median, then the kind's, then 2 min), freezes the elapsed time at Complete and drops the bar; Ctrl+J lists the same … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:thumbnail-crop-refresh` | `e2e/thumbnail-crop-refresh.spec.ts` | Ported (`9e1100211`) | Confirmed Replace rewrites the image, and the Tiles thumbnail and the preview redraw from the new pixels without a watcher event (T: `ui_image_crop::replacing_asks_first_and_refreshes_what_shows_the_image`, which samples the drawn images). P: `crop-editor`; the tile and preview draw through the renderers the `images-tiles` and `preview-image` scenes check | Gaps in note Ported; T+P |
| `LN:clipboard-image-progress` | `e2e-tauri/specs/clipboard-image-progress.spec.ts` | Partial (batch IE, `9e1100211`) | Paste and Paste Image save the clipboard image through the platform's `clipboard_paste_image` behind the pending card (T as `LB:clipboard-image-progress`, over the in-process clipboard double). Left: R, a real OS clipboard holding an image on a private display (the platform's fake backend serves no image reads), and P | Ported; T+P |
| `LN:image-crop` | `e2e-tauri/specs/image-crop.spec.ts` | Ported (`9e1100211`) | The real platform encoder and save behind the editor: every raster format to its exact pixels, ICNS/SVG/AVIF kept, EXIF-oriented originals cropped upright, verified Replace, a changed source and a bad copy name refused (T: `tests/platform_image_crop.rs`, 9 tests on the native spec's fixtures; `tests/ui_image_crop.rs`). P: `crop-editor` | Ported; T+P |
| `PS-14a` | Toasts (spec s11) (polish #14) | Partial (batch IE, `9e1100211`) | The image-paste card is drawn (T: see `LB:clipboard-image-progress`). Left: P, as there. | T+P |

Scar rows (4):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:681-format-preserving-crop` | HONOURED-TESTED (batch IE) | image-editor | #681: format-preserving crop codecs |
| `L:982-crop-editor-ux` | HONOURED-TESTED (batch IE) | image-editor | #982: crop editor controls and opening responsiveness |
| `C:151002923` | SHARED-BACKEND (batch IE) | image-editor | fix: discover Codex for desktop-launched image editing (#990) |
| `C:7d13f05d4` | HONOURED-TESTED (batch IE) | image-editor | fix: polish crop editor and reduce opening delay (#982) (#984) |

### Batch PV: PDF, video, audio and math viewers

Preview viewers the shell lacks. PDF and video are in scope (maintainer decision 2026-12-09: full feature parity). Items: 13 ledger, 1 polish/README/other, 19 scar (batch PV-a added the residual rows `LB:html-preview-r1` and `-r2`). Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:html-preview` | `e2e/html-preview.spec.ts` | Partial (pixel check pending: coordinator, scenes preview-html) | Ported: the document draws through the TextView's HTML reader, which runs no script and loads only `data:` images, as a page laid out 1280px wide (or the pane's width) on white and scaled (`domain::html_zoom`, `ui/preview/html.rs`): Fit by default, zoom out/in through the browser stops, Fit and 100% buttons, the magnification label, sideways scrolling, zoom about the visible centre, a reload keeping the zoom and another file starting at Fit, the fullscreen button (`tests/ui_html_preview.rs`: `html_renders_as_a_document_and_text_files_stay_source`, `selection_and_navigation_proceed_while_an_html_read_is_pending`, `wide_documents_fit_by_default_and_zoom_on_request`, `zoom_magnifies_the_page_without_reflowing_it`, `zooming_in_keeps_the_visible_centre`, `zooming_keeps_the_line_at_the_visible_centre` (review round 1: down the page too, from a mid-document scroll, measured once the page is laid out at the new scale), `fullscreen_shows_the_page_at_the_window_width`; `domain::html_zoom` unit tests). The spec's frame checks have native counterparts: no script engine exists to escape (`contentDocument === null`, `data-html-escaped`), and remote images are refused before any request (`tests/ui_preview.rs::html_pictures_are_data_urls_decoded_within_one_document_budget`). What needs a CSS engine is `LB:html-preview-r1` (Open, batch PV-a2); keyboard focus on the bar (`LB:html-preview-r2`) was ported in review round 1 | Ported; T+P |
| `LB:html-preview-r1` | `e2e/html-preview.spec.ts` (residual) | Open | Planned: render HTML with Blitz (pure-Rust HTML/CSS: stylo + taffy, drawn to an image) in the helper's document lane; batch PV-a2. Today gpui-component's TextView reads HTML markup but applies no `<style>` sheet, box widths, grid or media queries, so the spec's `h1` colour `rgb(21, 110, 99)`, the 1200px `.wide` box, #1361's three cards per row and the `.wide-only` breakpoint at 1500px cannot be asserted. The shell's analogue (the 1280px layout wraps text identically at every zoom) is tested | Ported once the shell lays HTML out with CSS; T+P |
| `LB:html-preview-r2` | `e2e/html-preview.spec.ts` (residual) | Ported (review round 1: the zoom bar's buttons are Tab stops with the PDF toolbar's focus ring element; Enter and Space press the focused one and go no further, `tests/ui_html_preview.rs::the_zoom_bar_buttons_work_from_the_keyboard`) | Residual of `LB:html-preview` | Ported; T+P |
| `LB:markdown-math` | `e2e/markdown-math.spec.ts` | Partial (pixel check pending: coordinator, scenes preview-markdown-math) | Ported: the WebView's delimiters found by `domain::markdown_math` (unit tests incl. an mdast round trip), formulas typeset in the out-of-process helper (`model::math_raster`, tag `TEMATH1`) and drawn inline or as centred blocks that scroll sideways (`tests/ui_markdown_math.rs`: `the_spec_document_draws_three_formulas_and_leaves_prices_and_code_alone`, `a_formula_wider_than_the_pane_scrolls_inside_its_block`, `a_formula_katex_rejects_shows_its_source`; helper: `tests/svg_raster.rs` math cases). Renderer: katex-native 0.1.1 (KaTeX's own layout algorithm, ported as katex-rs, with KaTeX's CSS metrics and fonts, drawn as SVG by resvg), chosen over mitex+typst (Typst's layout, not KaTeX's: different spacing, fonts and supported macros, and a far larger dependency tree) and ReX (unmaintained, a small subset of TeX, no KaTeX fonts), because the spec's parity target is KaTeX output; no JS engine. The spec's "KaTeX fonts loaded" check is the drawn formulas' ink (the fonts are embedded in the helper). A formula wider or taller than 4096 device pixels is refused by the helper's side cap and shows its source in red, where the WebView would scroll any width. Review round 1: a preview holds the pictures it was given (its working set, at most 256 MiB, `MathCache::with_document_budget`), so the shared cache's eviction never makes it ask again (`a_cache_smaller_than_the_document_settles`, `two_windows_over_the_cache_bound_both_settle`); formulas past the working set show their source with "(too large to display)", asked for once (`a_document_past_its_working_set_shows_the_rest_as_source`); a request the helper crashes on is retried in halves, so only the formula at fault fails (`one_formula_that_crashes_the_helper_fails_alone`); formulas with no width or a negative one (`\rlap`, `\mathllap`, negative `\kern`/`\hspace`/`\mkern`, `\relax\relax`, `\char65536`) draw from their ink bounds or as an empty box, and a second `\tag` gives KaTeX's "Multiple \tag" (katex-rs 0.3.0 drops that macro error; `model::math_raster` unit tests). Divergence: a zero-width formula's picture reserves its ink's width, where KaTeX lets the ink overlap its neighbours | Ported; T+P |
| `LB:pdf-fullscreen-arrows` | `e2e/pdf-fullscreen-arrows.spec.ts` | Partial (pixel check pending: coordinator, scenes preview-pdf, preview-pdf-compact, preview-pdf-minimal, preview-pdf-bottom) | Ported (`tests/ui_pdf_preview.rs`: `fullscreen_arrows_select_pages_and_clamp` at fit and zoomed, `fullscreen_arrows_select_pages_from_the_preview_too`, `fullscreen_arrows_leave_a_focused_link_or_button_alone`, `page_keys_zoom_keys_and_docked_arrows_step_files`; `domain::pdf_view` key tests). The settings-dialog part holds because a modal owns the keyboard in the shell (no PDF key path runs while it has focus) | Ported; T+P |
| `LB:pdf-preview` | `e2e/pdf-preview.spec.ts` | Partial (pixel check pending: coordinator, scenes preview-pdf, preview-pdf-compact, preview-pdf-minimal, preview-pdf-bottom) | Ported: pages drawn by hayro in the out-of-process helper (`model::pdf_raster`, tag `TEPDFP1`) at the measured viewport's device size, one page at a time, re-drawn only when the shown scale moves 2% (`tests/ui_pdf_preview.rs`: `pages_fit_centred_and_zoom_about_the_centre`, `a_zoomed_page_pans_by_hand_and_the_wheel_zooms_at_the_pointer`, `a_lost_pan_ends_and_later_motion_moves_nothing`, `a_drag_from_a_link_pans_and_a_click_opens_it`, `a_link_that_cannot_open_shows_a_toast`, `a_broken_internal_link_shows_an_error_instead_of_the_page`, `a_malformed_pdf_reports_an_error_and_draws_no_page`, `a_page_click_goes_fullscreen_where_keys_page_and_zoom`, `a_narrow_pane_fits_the_page_and_recentres_on_resize`, `a_late_read_of_an_old_revision_never_shows`; helper: `tests/svg_raster.rs` `a_pdf_is_read_and_drawn_in_the_helper`, `a_crashing_or_hanging_pdf_fails_alone`, `a_dropped_page_job_kills_its_child`). Review round 1: a page zoomed past the helper's 16 device pixels a unit is drawn at the cap and shown magnified (`a_tiny_page_draws_at_every_zoom`, a 40x50 page at 130% and 800%); a page error clears on any zoom or Fit (`fit_after_a_failed_page_draws_it`); the parent checks each link's page against the page count (`a_link_past_the_last_page_is_an_invalid_destination`; `model::pdf_raster` unit tests for the link cap and page sizes); documents and pictures have their own helper lanes, so a hung page never holds up an SVG (`tests/svg_raster.rs::a_hung_pdf_page_never_holds_up_an_svg`). The spec's font/worker release test (`document.fonts`, PDF.js workers) has no counterpart: the shell holds no fonts or workers, and a dropped page job kills its child (tested) | Ported; T+P |
| `LB:pdf-preview-narrow-controls` | `e2e/pdf-preview-narrow-controls.spec.ts` | Partial (pixel check pending: coordinator, scenes preview-pdf, preview-pdf-compact, preview-pdf-minimal, preview-pdf-bottom) | Ported (`tests/ui_pdf_preview.rs::the_toolbar_is_one_row_at_every_width`: 160–420px at 100% and 130%, one row inside the bar, page navigation and fullscreen always, zoom group from 280px; `domain::pdf_view::the_toolbar_tightens_then_drops_zoom_as_it_narrows`) | Ported; T+P |
| `LB:video-click-fullscreen` | `e2e/video-click-fullscreen.spec.ts` | Gap | No video player (not built yet) | Ported; T+P |
| `LB:video-indicators` | `e2e/video-indicators.spec.ts` | Gap | No video markers | Ported; T+P |
| `LB:video-preview` | `e2e/video-preview.spec.ts` | Gap | No video player (not built yet) | Ported; T+P |
| `LB:video-preview-resolution` | `e2e/video-preview-resolution.spec.ts` | Gap | No video player (not built yet) | Ported; T+P |
| `LN:pdf-preview` | `e2e-tauri/specs/pdf-preview.spec.ts` | Partial (pixel check pending: coordinator, scenes preview-pdf, preview-pdf-compact, preview-pdf-minimal, preview-pdf-bottom) | Ported (`tests/ui_pdf_preview.rs`: `every_corner_of_a_zoomed_page_is_reachable`, `previewing_every_page_leaves_the_file_unchanged`, `a_zoomed_page_pans_by_hand_and_the_wheel_zooms_at_the_pointer` at 150% fullscreen and docked, `a_drag_from_a_link_pans_and_a_click_opens_it`). Bytes come from the platform's bounded `read_pdf_bytes`; links go to its `open_pdf_link` (`AppState::pdf_links`, installed by `ui::run`), which re-checks the scheme and launches the handler, so the spec's handler-environment check is the platform's (SHARED-BACKEND) | Ported; T+P |
| `LN:video-companion-audio` | `e2e-tauri/specs/video-companion-audio.spec.ts` | Gap | No video player (not built yet) | Ported; T+P |
| `LN:video-preview-lifecycle` | `e2e-tauri/specs/video-preview-lifecycle.spec.ts` | Gap | No video player (not built yet) | Ported; T+P |
| `LN:video-preview` | `e2e-tauri/specs/video-preview.spec.ts` | Gap | No video player (not built yet) | Ported; T+P |
| `RM-14` | Thumbnails (README not-ported) | Open | Video frames as thumbnails. | T+P |

Scar rows (19):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1010-fullscreen-pdf-arrows` | HONOURED-TESTED | preview | #1010: fullscreen PDF arrows select rendered pages |
| `L:1058-video-click-fullscreen` | FEATURE-NOT-PORTED | preview | Video preview click toggles fullscreen |
| `L:1418-markdown-preview-navigation-lag` | HONOURED-TESTED | preview | #1418: arrowing through Markdown with the preview open lagged, worst with math |
| `L:1926-fullscreen-video-click` | FEATURE-NOT-PORTED | preview | Fullscreen video click paused nothing and exited fullscreen |
| `L:2010-fullscreen-video-double-click` | FEATURE-NOT-PORTED | preview | #2010 — Double-clicking a fullscreen video leaves fullscreen |
| `L:607-video-preview-frame` | FEATURE-NOT-PORTED | preview | Video preview frame (#607) |
| `L:664-video-preview-resolution` | FEATURE-NOT-PORTED | preview | 664 — Video preview resolution |
| `L:728-pdf-centered-zoom` | HONOURED-TESTED | preview | #728: PDF zoom coordinates belong to the measured viewport |
| `L:729-pdf-pan-and-link-ownership` | HONOURED-TESTED | preview | #729: PDF pointer capture must preserve link intent |
| `L:823-video-frame-indicator` | FEATURE-NOT-PORTED | thumbnails | #823: video frames need an explicit type indicator |
| `L:970-bounded-native-video-preview` | FEATURE-NOT-PORTED | preview | #970 — native video playback without whole-file buffering |
| `L:972-minimum-video-dock-containment` | FEATURE-NOT-PORTED | preview | Minimum video docks must retain reachable controls |
| `C:547c951a4` | FEATURE-NOT-PORTED | preview | fix: double-clicking a fullscreen video leaves fullscreen (#2010) (#2013) |
| `C:f8f41aa1b` | FEATURE-NOT-PORTED | preview | fix: clicking a fullscreen video pauses it instead of minimizing (#1926) (#1929) |
| `C:af8594065` | HONOURED-TESTED | preview | fix: provide centered PDF zoom, hand navigation and compact native preview (#728, #729, #730) |
| `C:9c699ba77` | FEATURE-NOT-PORTED | preview | fix: request preview-sized video frames (#665) |
| `C:a284dfade` | FEATURE-NOT-PORTED | thumbnails | fix(windows): ffmpeg discovery (winget glob + FFmpeg-path setting) + folder thumbnail tab visible |
| `R:comp-30` | HONOURED-TESTED | preview | Previews: - Fullscreen PDF horizontal arrows use `PdfPreview`'s page selection before zoomed pan or sibling na |
| `R:state-15` | FEATURE-NOT-PORTED | preview | Previews: Video frames in `PreviewPane.svelte` come from `getVideoThumbnailData`, not the tile component. Keep |

### Batch GG: Git graph: layout, commit panel and reference UX

Header zoom and columns, gutter resize, merge-base, long names, reference actions, branch-status badges. Items: 15 ledger, 6 polish/README/other, 7 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:git-graph` | `e2e/git-graph.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs`: `inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`, `filter_popover_branch_search_authors_and_persistence`, `lineage_tracing_lights_first_parent_chain_on_hover_and_select_and_toggles`, `f5_local_branch_sync_fast_forwards_reports_diverged_and_protects_linked_worktree`, `snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5`, `gutter_and_column_resize_drag_keyboard_zoom_and_retire`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox (scenes `git-graph`, `git-graph-uncommitted`, `git-graph-detail`, `git-graph-narrow` added in `scripts/parity/scenes.py`). PR badges and CI logs: Batch GG2 (`tests/ui_git_graph_pr.rs`) | Gaps in note Ported; T+P |
| `LB:git-graph-base-update-merges` | `e2e/git-graph-base-update-merges.spec.ts` | Partial | Logic + toggle ported (`domain::git_graph::base_update_merge_oids`, `tests/ui_git_graph.rs::base_update_merge_muting_is_independent_and_persists`); fed by the open PRs since Batch GG2 (`tests/ui_git_graph_pr.rs::base_update_merges_are_muted_from_the_open_prs`, `R:gg-04` HONOURED-TESTED); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Ported; T+P |
| `LB:git-graph-branch-line-jump` | `e2e/git-graph-branch-line-jump.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs`: `ctrl_up_and_down_follow_the_selected_line`, `branch_line_jump_skips_stashes_noops_at_ends_and_keeps_file_selection`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Gaps in note Ported; T+P |
| `LB:git-graph-branch-status` | `e2e/git-graph-branch-status.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs::branch_status_badges_are_trunk_aware_and_independent_of_merge_muting`, `domain::git_graph::branch_status_badge`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Ported; T+P |
| `LB:git-graph-cache-remount` | `e2e/git-graph-cache-remount.spec.ts` | Partial | Ported (`model::git_graph::GraphSnapshotCache` stale-while-revalidate + SCM/F5/watcher eviction, `tests/ui_git_graph.rs::snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5`, `reopening_a_hidden_graph_includes_external_and_scm_commits`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Gaps in note Ported; T+P |
| `LB:git-graph-changed-files-font` | `e2e/git-graph-changed-files-font.spec.ts` | Partial | Ported (`ui/git_graph/detail.rs`: regular app font on changed-files list, monospace on `graph-file-diff-lines`; `tests/ui_git_graph.rs::inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Gaps in note Ported; T+P |
| `LB:git-graph-changed-files-overflow` | `e2e/git-graph-changed-files-overflow.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs::changed_files_overflow_stays_bounded_and_scrolls_to_last_file`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Gaps in note Ported; T+P |
| `LB:git-graph-commit-panel` | `e2e/git-graph-commit-panel.spec.ts` | Partial | Ported (`ui/git_graph/detail.rs` inline commit box + groups, `tests/ui_git_graph.rs::inline_commit_panel_stages_and_commits_from_uncommitted_row`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Gaps in note Ported; T+P |
| `LB:git-graph-header-layout` | `e2e/git-graph-header-layout.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs`: `header_columns_align_across_zooms_parent_toggle_and_horizontal_scroll`, `chip_scoped_and_scroll_anchored_reference_menus`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Ported; T+P |
| `LB:git-graph-long-file-names` | `e2e/git-graph-long-file-names.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs`: `a_long_changed_file_path_truncates_on_one_line_keeping_its_name`, `long_file_names_stay_single_line_at_wide_and_narrow_windows`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Gaps in note Ported; T+P |
| `LB:git-graph-merge-base` | `e2e/git-graph-merge-base.spec.ts` | Partial | Ported (`model::git_graph::MergeBaseStep`, `tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`, `merge_base_jump_pages_through_700_commits_to_reveal_fork_point`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Ported; T+P |
| `LB:git-graph-reference-scroll` | `e2e/git-graph-reference-scroll.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs::chip_scoped_and_scroll_anchored_reference_menus`, `keyboard_scrolling_dismisses_scroll_anchored_reference_menu`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Ported; T+P |
| `LB:git-graph-undo` | `e2e/git-graph-undo.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs`: `undo_covers_branch_rename_stays_repo_scoped_and_keeps_file_undo_outside_graph`, `merge_then_undo_restores_the_branch`, `deleting_an_unmerged_branch_needs_force_and_can_be_undone`, `deleting_a_tag_can_be_undone`, `undo_is_refused_when_the_branch_moved_since`, `hiding_the_graph_mid_operation_keeps_its_undo`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox (pull undo belongs to Batch GG2) | Gaps in note Ported; T+P |
| `LB:git-open-issues` | `e2e/git-open-issues.spec.ts` | Ported (ui_git_issues::opens_the_repos_github_issues_page, a_non_github_remote_toasts_and_opens_nothing) | `git.openIssues` over `explorer_platform::github_remote::git_issues_url_for_root` | Ported; T+P |
| `LB:graph-gutter-resize` | `e2e/graph-gutter-resize.spec.ts` | Partial | Ported (`tests/ui_git_graph.rs::gutter_and_column_resize_drag_keyboard_zoom_and_retire`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | Ported; T+P |
| `PS-43b` | Git graph: merged badge (polish #43) | Partial | Ported (`tests/ui_git_graph.rs::branch_status_badges_are_trunk_aware_and_independent_of_merge_muting`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | T+P |
| `PS-43c` | Git graph: per-ref actions (polish #43) | Partial | Ported (`tests/ui_git_graph.rs::chip_scoped_and_scroll_anchored_reference_menus`, `keyboard_scrolling_dismisses_scroll_anchored_reference_menu`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | T+P |
| `PS-43d` | Git graph: dates (polish #43) | Partial | Ported (`domain::git_graph::format_graph_date_locale` + `model::git_graph::system_date_locale` for 18 non-English locales & macOS/Windows region fallback, unit-tested in `domain::git_graph::tests::dates_localise_month_names_outside_english`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | T+P |
| `RM-5` | Git graph (README not-ported) | Partial | Ported (`f5SyncsLocalBranches` setting + `CommandId::ToggleF5SyncsLocalBranches` + `tests/ui_git_graph.rs::f5_local_branch_sync_fast_forwards_reports_diverged_and_protects_linked_worktree`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | T+P |
| `RM-6` | Git graph (README not-ported) | Partial | Ported (`domain::git_graph::trace_branch_lineage`, cached in `model::git_graph::GraphState::sync_trace`, `tests/ui_git_graph.rs::lineage_tracing_lights_first_parent_chain_on_hover_and_select_and_toggles`, `lineage_trace_is_computed_once_per_selection_change_across_many_rows`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | T+P |
| `RM-7` | Git graph (README not-ported) | Partial | Ported (`tests/ui_git_graph.rs::filter_popover_branch_search_authors_and_persistence`); pixel check pending: `scripts/parity/run.sh --no-build --dry-run` aborted exit 3 (`SAFETY ABORT: hyprctl clients failed`) in sandbox | T+P |

Scar rows (7):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1081-trunk-aware-branch-status` | HONOURED-TESTED | git-graph | #1081 — trunk-aware branch status (`tests/ui_git_graph.rs::branch_status_badges_are_trunk_aware_and_independent_of_merge_muting`) |
| `L:1281-merge-base-jump-filter-reload-race` | HONOURED-TESTED | git-graph | 1281: a debounced path-filter reload retired the merge-base jump (`tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`) |
| `L:1590-sync-branches-linked-worktree` | HONOURED-TESTED | git-graph | Branch sync must not move a branch any worktree is using (#1590; `model::git_graph_ops::tests::sync_local_branches_fast_forwards_reports_diverged_and_protects_linked_worktree`, `tests/ui_git_graph.rs::f5_local_branch_sync_fast_forwards_reports_diverged_and_protects_linked_worktree`) |
| `C:afe5cc888` | HONOURED-TESTED | git-graph | fix: cancel pending path-filter reload when merge-base jump starts (#1281/#1286; `tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`) |
| `C:87aa3b6f4` | HONOURED-TESTED | git-graph | fix: stretched merge edges cross out of the child dot immediately (#390; `domain::git_graph::tests::stretched_merge_edges_cross_out_of_child_dot_immediately`, `tests/ui_git_graph.rs::inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`) |
| `C:ae0bf3c5b` | HONOURED-TESTED | git-graph | fix: git graph polish — zoomed menus, inline commit details + file diffs, Ctrl+Alt+G (#221; `tests/ui_git_graph.rs::inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata`, `long_file_names_stay_single_line_at_wide_and_narrow_windows`) |
| `R:gg-02` | HONOURED-TESTED | git-graph | History and lineage: fork-point lookup uses exact `refs/heads/` or `refs/remotes/` identities (`domain::git_graph::branch_ref`, `domain::git_graph::tests::author_filter_and_exact_branch_refs`, `tests/ui_git_graph.rs::merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race`, `merge_base_jump_pages_through_700_commits_to_reveal_fork_point`) |

### Batch GG2: Git graph: network, avatars and PR features

Avatars, PR actions and conversation, pull/push with Cancel, graph cache. The PR, avatar and pull/push features are in scope (maintainer decision 2026-12-09: full feature parity). Items: 9 ledger, 2 polish/README/other, 11 scar. Default proof: **T+P**.

Status (2026-12-10, branch `gpui-batch-gg2`): behaviour ported with headless tests for all 22 items; scar rows 11/11 HONOURED-TESTED. Ledger/other rows: 4 `Partial (pixel check pending: coordinator, …)` with scenes, 6 whose pixel or real-network half is a residual row below (`GG2-R1`…`GG2-R4`), 1 (`LN:git-cache-lifetime`) Ported, its listing half closed with `GG2-R5` in review round 1. GitHub and avatar lookups go through injectable ports (`AppState::github`, `AppState::avatars`); tests use scripted fakes and never reach a remote.

Review round 1 (2026-12-10): watches re-register when their root (or an ancestor) is removed or renamed, panes included (closes `GG2-R5`); a snapshot read overtaken by a change is not cached; graph operation outcomes toast in the window after the graph is hidden; avatar failures expire and are bounded, and requests not drawn in the viewer's last two frames give way; Source Control's change floor is consumed by every refresh; PR state is keyed by `directory_key` and spared while a graph shows it; the test `Gate` opens on drop. Each fix has a test that fails with it reverted.

Recheck round 2 (2026-12-10): every repository watch (pane, graph, cache lease) invalidates the snapshot cache as it hears a change, never after its debounce, so a graph read after the change stays cached (`tests/ui_git_graph.rs::a_graph_read_after_a_change_was_heard_stays_cached`, fails before the fix on every seed); invalidations are stamped on one clock and at most 256 repositories are remembered, a forgotten one counting as invalidated at the latest forgotten stamp (`model::git_graph::tests::remembered_invalidations_are_bounded_and_forgetting_one_never_admits_a_stale_read`); a view that drew none of the last 120 app-wide draws (a background tab) stops waiting for avatar lookups (`domain::git_avatar::tests::a_view_that_stops_drawing_while_others_draw_stops_waiting`).

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:git-graph-author-avatars` | `e2e/git-graph-author-avatars.spec.ts` | Partial (pixel-checked 2026-12-10, run 2026-12-10-054442: the initials fallback matches the WebView in git-graph and git-graph-column-menu; resolved-image pixels wait on GG2-R1 / #2097) | Ported (`tests/ui_git_graph_avatars.rs`: `resolved_avatars_replace_the_initials_and_failures_keep_them`, `undecodable_avatar_bytes_keep_the_fallback`, `gravatar_consent_is_separate_and_hidden_avatars_look_nothing_up`, `lookups_are_bounded_and_cancelled_with_their_view`; `domain::git_avatar::tests::*`). Resolved-image pixels: `GG2-R1` | Ported; T+P |
| `LB:git-graph-avatar-narrow-layout` | `e2e/git-graph-avatar-narrow-layout.spec.ts` | Ported (pixel-checked 2026-12-10, run 2026-12-10-054442, scene git-graph-narrow: the avatar borrows from the message cell and never widens the table; residual PX-H16 is the table's overflow model, not the avatar) | Ported (`tests/ui_git_graph_avatars.rs::resolved_avatars_do_not_widen_a_narrow_graph`; `tests/ui_git_graph.rs::author_avatars_draw_the_local_initial_and_borrow_from_the_message`) | Ported; T+P |
| `LB:git-graph-pr-actions` | `e2e/git-graph-pr-actions.spec.ts` | Partial (pixel check pending: `GG2-R2`) | Ported (`tests/ui_git_graph_pr.rs`: `create_pr_from_a_branch_chip_reports_its_url_and_badges_it`, `create_pr_is_refused_for_a_branch_with_an_open_pr_and_absent_on_remote_and_tag_chips`, `merge_needs_confirmation_sends_its_method_and_drops_the_merged_badge`, `approve_needs_confirmation_and_the_dropdown_shows_the_approval`, `cancel_sends_no_mutation_and_a_cli_error_keeps_the_dialog_retryable`, `badges_sit_in_their_branch_row_beside_the_chip`) | Ported; T+P |
| `LB:git-graph-pr-conversation` | `e2e/git-graph-pr-conversation.spec.ts` | Partial (pixel check pending: `GG2-R2`) | Ported (`tests/ui_git_graph_pr.rs`: `the_dropdown_shows_the_conversation_and_the_tokenless_fallback`, `open_on_github_opens_the_pr_page_and_no_branch_row_is_shown`, `failed_checks_list_under_a_failing_pr_and_open_their_logs`, `opening_a_commit_closes_the_pr_dropdown_and_vice_versa`) | Ported; T+P |
| `LB:git-graph-pr-mutation-repair` | `e2e/git-graph-pr-mutation-repair.spec.ts` | Partial (pixel check pending: `GG2-R2`) | Ported (`tests/ui_git_graph_pr.rs`: `a_queued_merge_remains_an_open_pr_and_never_claims_it_merged`, `a_pending_approval_survives_a_remount_and_reports_its_outcome`, `an_uncertain_approval_cannot_retry_until_github_is_checked`; `domain::git_pr::tests::*`) | Ported; T+P |
| `LB:git-network-cancellation` | `e2e/git-network-cancellation.spec.ts` | Partial (pixel check pending: `GG2-R3`) | Ported (`tests/ui_git_graph_network.rs`: `a_cancelled_f5_fetch_skips_local_sync_and_the_next_fetch_runs`, `a_second_network_operation_is_refused_while_one_runs`, `a_cancelled_pull_leaves_the_branch_and_no_undo`, `a_pull_cancelled_after_its_fast_forward_began_still_lands_with_its_undo`, `the_banner_follows_its_operation_through_cancelling_and_finishing`, `deleting_a_remote_branch_pushes_the_delete_and_its_cancel_keeps_the_chip`, `delete_plus_remote_deletes_both_and_undo_restores_the_local_branch`; `domain::git_network::tests::*`) | Ported; T+P |
| `LN:git-author-avatar` | `e2e-tauri/specs/git-author-avatar.spec.ts` | Partial (real download: `GG2-R4`) | Ported for the shell: `model::avatars::Platform` forwards to the platform's `git_avatar` (noreply resolution, validation and disk cache tested in `explorer-platform`); rows draw the 20px image in 28px rows and keep it across remounts (`tests/ui_git_graph_avatars.rs::resolved_avatars_replace_the_initials_and_failures_keep_them`); `model::avatars::tests::only_complete_images_decode` | Ported; T+P |
| `LN:git-cache-lifetime` | `e2e-tauri/specs/git-cache-lifetime.spec.ts` | Ported | Ported for the graph: hidden-graph eviction through the cache's own watch lease, paging past the retained page, staged/unstaged diffs of one file (`tests/ui_git_graph.rs`: `reopening_a_hidden_graph_includes_external_and_scm_commits`, `snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5`, `twelve_hidden_graphs_remount_from_cache_without_reloading`, `staged_and_unstaged_diffs_of_one_file_open_independently`), repository and pane-directory watches that follow a deleted and recreated or replaced root even when the inode is reused (`model::watch::tests::repo_watch_follows_a_replaced_root`, `repo_watch_follows_a_deleted_and_recreated_root`, `a_lost_root_is_followed_even_when_its_identity_is_unchanged`, `dir_watch_follows_a_recreated_or_replaced_dir_and_ignores_siblings`, `only_removing_or_renaming_the_root_or_an_ancestor_loses_it`), and a snapshot read that a change overtook is never cached (`tests/ui_git_graph.rs::a_change_during_the_first_load_keeps_its_snapshot_out_of_the_cache`, `model::git_graph::tests::a_snapshot_read_before_an_invalidation_is_not_kept`). The cache key is a struct field, not a delimited string, so the `repo-\|-delimiter` path case has no join to break | Ported; T+P |
| `LN:git-graph-pull` | `e2e-tauri/specs/git-graph-pull.spec.ts` | Partial (pixel check pending: `GG2-R3`) | Ported against real repositories and a local bare remote (`tests/ui_git_graph_network.rs`: `a_cancelled_f5_fetch_skips_local_sync_and_the_next_fetch_runs` (the next F5 shows the remote commit), `a_rapid_double_f5_converges_on_the_fetched_commit`, `checkout_offers_a_pull_whose_undo_restores_the_branch`, `not_now_dismisses_the_pull_offer_without_pulling`, `an_up_to_date_checkout_offers_no_pull`, `git_fetch_without_the_graph_runs_as_the_cancellable_operation`) | Ported; T+P |
| `PS-43a` | Git graph: avatars (polish #43) | Partial (pixel-checked 2026-12-10, run 2026-12-10-054442: fallback matches; resolved-image pixels wait on GG2-R1 / #2097) | Same work as `LB:git-graph-author-avatars`: the image fills the 20px circle (object-fit cover) in place of the initials; "Use Gravatar" row with its caption note | T+P |
| `RM-8` | Git graph (README not-ported) | Partial (pixel check pending: `GG2-R3`) | Pull (offered after a checkout that lands behind), remote branch delete and Delete + remote, each with the banner's Cancel; README updated. Same tests as `LB:git-network-cancellation` | T+P |

Scar rows (11):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1082-pr-action-verification` | HONOURED-TESTED | git-graph | #1082: confirmations name the repository and PR; uncertain outcomes block retry until checked (`tests/ui_git_graph_pr.rs::an_uncertain_approval_cannot_retry_until_github_is_checked`, `merge_needs_confirmation_sends_its_method_and_drops_the_merged_badge`) |
| `L:505-git-graph-tab-cache-capacity` | HONOURED-TESTED | git-graph | Remount with a valid cache skips the reload (`tests/ui_git_graph.rs::twelve_hidden_graphs_remount_from_cache_without_reloading`); recheck round 2: a graph read after a change was heard stays cached (`tests/ui_git_graph.rs::a_graph_read_after_a_change_was_heard_stays_cached`) |
| `L:514-git-avatar-image-validation` | HONOURED-TESTED | git-graph | Avatar bytes are fully decoded before use; truncated pixel data keeps the fallback (`model::avatars::tests::only_complete_images_decode`, `tests/ui_git_graph_avatars.rs::undecodable_avatar_bytes_keep_the_fallback`); the platform cache keeps its own full-decode tests |
| `A:203` | HONOURED-TESTED | git-graph | One shared status scan per repository change, commit-file cache (`tests/ui_git_graph.rs::one_repository_change_scans_the_status_once_for_graph_and_scm`, `reopening_a_commits_details_reads_its_files_once`, `model::status_scan::tests::*`); review round 1: a change seen while Source Control was hidden no longer weakens a later refresh's floor (`tests/ui_git_graph.rs::a_change_seen_while_scm_was_hidden_does_not_weaken_a_later_refresh`) |
| `C:f6691c7bf` | HONOURED-TESTED | git-graph | Hung fetch/pull/remote delete cancel by task id (`tests/ui_git_graph_network.rs::a_cancelled_f5_fetch_skips_local_sync_and_the_next_fetch_runs`, `a_cancelled_pull_leaves_the_branch_and_no_undo`, `deleting_a_remote_branch_pushes_the_delete_and_its_cancel_keeps_the_chip`) |
| `C:3f6b61ed4` | HONOURED-TESTED | git-graph | PR dropdown: body and comments, the GitHub link beside the title, no branch row (`tests/ui_git_graph_pr.rs::the_dropdown_shows_the_conversation_and_the_tokenless_fallback`, `open_on_github_opens_the_pr_page_and_no_branch_row_is_shown`) |
| `R:gg-04` | HONOURED-TESTED | git-graph | Base-update merge muting fed by the open PRs (`tests/ui_git_graph_pr.rs::base_update_merges_are_muted_from_the_open_prs`) |
| `R:gg-08` | HONOURED-TESTED | git-graph | One network operation at a time with fresh ids; the fast-forward phase is not cancellable and keeps its undo (`tests/ui_git_graph_network.rs::a_second_network_operation_is_refused_while_one_runs`, `a_pull_cancelled_after_its_fast_forward_began_still_lands_with_its_undo`, `the_banner_follows_its_operation_through_cancelling_and_finishing`); review round 1: a cancelled Delete + remote keeps the local delete and its undo (`tests/ui_git_graph_network.rs::a_cancelled_delete_plus_remote_keeps_the_local_delete_and_its_undo`), and outcomes toast in the window after the graph is hidden (`a_pull_outliving_its_graph_still_toasts_in_the_window`) |
| `R:gg-09` | HONOURED-TESTED | git-graph | PR mutations confirmed and repository-pinned, badges re-read before the repository stops being busy (`tests/ui_git_graph_pr.rs::create_pr_from_a_branch_chip_reports_its_url_and_badges_it`, `merge_needs_confirmation_sends_its_method_and_drops_the_merged_badge`, `approve_needs_confirmation_and_the_dropdown_shows_the_approval`); review round 1: busy holds until the badge re-read lands (`tests/ui_git_graph_pr.rs::the_outcome_waits_for_the_badge_re_read`) |
| `R:gg-10` | HONOURED-TESTED | git-graph | Pending work lives per repository (`ui::git_pr`); a failed mutation may have succeeded (`tests/ui_git_graph_pr.rs::a_pending_approval_survives_a_remount_and_reports_its_outcome`, `an_uncertain_approval_cannot_retry_until_github_is_checked`, `a_queued_merge_remains_an_open_pr_and_never_claims_it_merged`); review round 1: outcomes are keyed per folder (`directory_key`) and kept while a graph shows the repository (`ui::git_pr::tests::*`, `tests/ui_git_graph_pr.rs::a_shown_graph_keeps_its_repositorys_pr_state`) |
| `R:gg-12` | HONOURED-TESTED | git-graph | Display and Gravatar consent separate; failures fall back (`tests/ui_git_graph_avatars.rs::gravatar_consent_is_separate_and_hidden_avatars_look_nothing_up`, `resolved_avatars_replace_the_initials_and_failures_keep_them`); the disk cache's atomic publish and prune rules stay the platform's; review round 1: hidden from the start, no lookup at all (`tests/ui_git_graph_avatars.rs::hidden_avatars_from_the_start_look_nothing_up`); failures expire after 5 minutes and are bounded, scrolled-away requests give way to drawn rows (`domain::git_avatar::tests::failures_are_bounded_and_expire`, `rows_scrolled_away_give_way_to_newly_drawn_rows`) |

Residual rows (GG2):

| ID | Status | Note |
|---|---|---|
| `GG2-R1` | Deferred (no offline source of a resolved avatar in the WebView: its release binary resolves avatars only by downloading from GitHub or Gravatar, and the harness forbids network; the GPUI half is a headless bounds test) | Pixel check of a resolved avatar image in a commit row |
| `GG2-R2` | Deferred (both apps read open PRs from api.github.com or `gh`; the harness forbids network and has no GitHub stub for the WebView binary) | Pixel check of PR badges, the PR dropdown and the create/merge/approve dialog |
| `GG2-R3` | Deferred (a banner capture needs a fixture repository with a local bare remote whose upload-pack hangs; adding a remote to `explorer-demo-repo` would change every existing git-graph capture, so it needs its own fixture in `fixtures.py`) | Pixel check of the network banner with Cancel, the pull offer and the Delete + remote confirmation |
| `GG2-R4` | Deferred (a real GitHub avatar download needs network; tests may not reach a remote. The platform's download, validation and cache are tested in `explorer-platform`) | `git-author-avatar.spec.ts` against a real download |
| `GG2-R5` | Closed (review round 1, 2026-12-10) | Pane directory watches (`NotifyWatcher::watch`) share the repository watch's root following: a remove or rename of the root or an ancestor re-registers at once (as `git_watch/service.rs`'s `lost_root`), with the identity poll as a backstop (`model::watch::tests::dir_watch_follows_a_recreated_or_replaced_dir_and_ignores_siblings`) |

### Batch GG3: Git graph pixel residuals (harness, 2026-12-08)

Found by the pixel harness on the merged tree (`1c800b9de` + the uncommitted-row fix), scenes `git-graph`, `git-graph-uncommitted`, `git-graph-detail`, `git-graph-narrow`, after those scenes were changed to click rows (the WebView graph has no arrow-key row navigation, so the earlier Down-key captures compared different states). Reference: `GitGraphCommitPanel*.svelte` / `GitGraphCommitRow.svelte` / `GitGraphLanes.svelte` CSS under `src/lib/components/git-graph/`. Items: 9 other (GG3-9 found while porting GG3-7). Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `GG3-1` | inline commit panel group headers | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: group heads are caption-size (11px) tertiary uppercase at regular weight, 2px above and below, 6px gaps (`.stage-group-head`); the count follows the label (`ui_git_graph::inline_commit_panel_follows_the_webview_css`). GPUI has no letter spacing, so the 0.04em tracking is not drawn | Matches the CSS; T+P |
| `GG3-2` | inline commit panel row and group spacing | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: the whole inline detail is body text (14px) on the body line (21px); file rows 2px 4px padding pulled 4px out (`.detail-file`), so 25px rows 3px apart (28px pitch), groups 8px apart, heads 22.5px; the meta column 300px (at most 40%), 3px apart, the message 8px below in regular weight (`inline_commit_panel_follows_the_webview_css`, the single-line tests now bound a row at 25px). The uncommitted panel keeps one scroller over all groups where the WebView bounds each group list at 320px | Row/group metrics from the CSS; bounds test; T+P |
| `GG3-3` | inline commit panel message box | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`; the thin bar under the WebView's message text is WebKit's textarea scrollbar for the overflowing placeholder, not a design element) | Ported: `.commit-box-input`: two rows at the textarea line (48px; `min-height` 44px), 6px 8px padding, body text, the window background in a divider border (accent while focused), `--radius-sm`; its corner grip resizes it with the pointer and stops at 44px; the Commit row sits 6px below (`inline_commit_panel_follows_the_webview_css`). The note's "bottom bar inside it" was not found in the CSS (the actions row is a sibling below the textarea in `GitGraphCommitDetail.svelte`), so it is left to the pixel check | Matches; T+P |
| `GG3-4` | inline commit panel close button | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: a tertiary caption ✕ 8px from the panel's top and 10px from its right (`.detail-close`) closes the detail like Escape, on commits and on Uncommitted Changes (`ui_git_graph::the_inline_detail_close_button_closes_it`); the commit box's Escape now also re-measures the row | Ported with click-closes test; T+P |
| `GG3-5` | inline commit panel row buttons | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: the per-row stage/unstage buttons are the WebView's 12px plus/minus strokes in a 16px box at opacity 0, shown while their row is hovered (`.detail-file-row:hover .stage-btn`), primary on their own hover (`ui_git_graph::inline_stage_buttons_show_on_row_hover_only`; `inline_commit_panel_stages_and_commits_from_uncommitted_row` now hovers the row first). Keyboard focus-visible does not apply: the shell's rows take no Tab focus | Matches; T+P |
| `GG3-6` | inline commit panel fill, border and Commit disabled state | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: the panel is `--background-solid` in a 1px divider border, `--radius-sm`, 10px 14px padding, 12px/6px margins and the 0 4px 16px 15% shadow; Commit is half opacity and marked disabled until a message, a staged file and no conflicts (`canCommit`: conflicts were not checked before) (`inline_commit_panel_follows_the_webview_css`, `a_conflict_keeps_the_inline_commit_disabled`) | Colours from the CSS tokens; disabled-state test; T+P |
| `GG3-7` | uncommitted row connector | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: the line leaving Uncommitted Changes is split at HEAD (`splitUncommittedLine`): its pieces down to HEAD stroke `#808080` with `4 3` dashes, the rest in its lane colour, dimmed with the trace like any line; the open circle is card-filled with a 2px `#808080` ring at the SVG size (r=4 + half the stroke) (`domain::git_graph::uncommitted_connector`, `segment_style`, `vertex_marks`; tests `domain::git_graph::tests::the_uncommitted_connector_is_dirty_down_to_head_only`, `ui_git_graph::uncommitted_and_stash_marks_follow_the_lane_svg`). The dash pattern restarts at each row edge (each row paints its own halves); a dashed path cannot be read back headlessly, so the dashes themselves are for the pixel check | Matches; T+P |
| `GG3-8` | initials avatar fallback | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`) | Ported: every commit row (not Uncommitted Changes) draws `avatarFallback`'s 20px circle (FNV-1a over the lowercased trimmed name NUL email, the WebView's 12 colours) with the white 10px bold initial, 8px before Author, unmuted like the WebView's; a flex sibling of the message cell, so a narrow table keeps its width and Author its place; the header menu's Avatars toggles it (persisted `showAvatars`, default on) (`domain::git_graph::tests::avatar_fallbacks_match_the_webview` with golden values from the WebView function, `ui_git_graph::author_avatars_draw_the_local_initial_and_borrow_from_the_message`). Not drawn: the initial's 1px text shadow (GPUI text has none). No lookup, Gravatar toggle or disk cache: those stay in GG2 (`LB:git-graph-author-avatars`) | Local fallback ported, narrow-layout rule (avatar borrows from the message cell); T+P |
| `GG3-9` | stash commit mark (found in GG3-7, `GitGraphLanes.svelte`) | Partial (pixel check pending: coordinator, no scene yet: the parity fixture has no stash) | Ported: a stash is a 2px lane-coloured ring (r=4.5, unfilled) around an r=2 dot, where GPUI drew a rounded square filled with the window background (`domain::git_graph::vertex_marks`, `ui_git_graph::uncommitted_and_stash_marks_follow_the_lane_svg`) | Matches the SVG; T+P |

Note: the WebView's Date column wraps "17 Nov 2026" onto two lines at 1600x1000 with Commit shown; GPUI keeps it on one line. That is a WebView defect, not a GPUI gap: do not copy it.

### Batch SC: Source control panel

SCM panel residuals: discard, hunk staging, init, ignore actions, abort/continue, row selection, filter, diff view. Items: 6 ledger, 8 polish/README/other, 17 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:audit-frontend-batch` | `e2e/audit-frontend-batch.spec.ts` | Ported | Ported: menu hints follow a rebound / unbound key (`ui_workspace::context_menu_hints_follow_rebound_and_unbound_commands`), a failed unstage toasts and the row stays staged (`ui_scm_actions::a_failed_unstage_toasts_and_the_row_stays`), SCM hover fills on the first frame (`a_selected_row_keeps_its_buttons_and_hover_is_immediate`); pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals `PX-H10`, `PX-H15`) | Gaps in note Ported; T+P |
| `LB:scm-diff-view` | `e2e/scm-diff-view.spec.ts` | Partial | Ported: the diff view's Open File / Stage / Unstage / Discard / Close bar and per-hunk Stage / Unstage / Discard (through `git_apply_patch`), the diff following its file (`ui_scm_actions::the_diff_follows_its_file_through_stage_unstage_and_discard`, `open_file_and_close_from_the_diff`, `an_untracked_file_from_its_diff`, `one_hunk_stages_and_unstages_alone`, `one_hunk_discards_after_confirmation`), WebView gutters, sigils and line colours; pixel check pending: coordinator, no scene yet (opening a diff needs a pointer target on an SCM row, which `locate.py` does not offer) | Gaps in note Ported; T+P |
| `LB:scm-filter` | `e2e/scm-filter.spec.ts` | Partial | Ported: the tree view's filter shows matches inside collapsed folders and clearing it restores the collapse (`ui_scm_actions::a_filter_reveals_matches_in_collapsed_folders`); pixel check pending: coordinator, scene `scm-tree` | Gaps in note Ported; T+P |
| `LB:scm-merge-conflict` | `e2e/scm-merge-conflict.spec.ts` | Partial | Ported: the banner's Abort (merge, rebase, cherry-pick, revert through `git_actions`) and Continue (rebase only, disabled while conflicts remain) (`ui_scm_actions::abort_undoes_a_conflicted_merge`, `continue_finishes_a_rebase_once_resolved`); pixel check pending: coordinator, no scene yet (the parity fixture has no conflicted repository) | Gaps in note Ported; T+P |
| `LB:scm-operations` | `e2e/scm-operations.spec.ts` | Ported | Ported: Discard / Remove with the WebView's confirmation through `git_discard` (`discard_asks_first_and_enter_keeps_the_change`, `remove_deletes_an_untracked_file_after_its_own_warning`), Archive (`archive_keeps_the_path_under_an_ignored_archive`), Trash (`trash::trash_moves_an_untracked_file_to_the_trash`, Linux), Add to .gitignore (`ignore_writes_an_anchored_escaped_entry_once`, `a_tree_folder_ignores_its_directory`), Initialize Repository (`initialize_repository_makes_the_folder_a_repository`), hunk staging (`one_hunk_stages_and_unstages_alone`), all in `tests/ui_scm_actions.rs`; pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals `PX-H10`, `PX-H15`) | Gaps in note Ported; T+P |
| `LB:scm-panel` | `e2e/scm-panel.spec.ts` | Ported | Ported: row selection by click and Up/Down (clamped), Enter opens the selected diff (`ui_scm_actions::arrow_keys_move_the_row_selection_and_enter_opens_it`), buttons on the selected row (`a_selected_row_keeps_its_buttons_and_hover_is_immediate`), Initialize Repository (`initialize_repository_makes_the_folder_a_repository`), the loading skeleton (`the_panel_shows_a_skeleton_until_the_first_status`); pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals `PX-H10`, `PX-H15`) | Gaps in note Ported; T+P |
| `PS-42a` | SCM panel (polish #42) | Ported (pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals `PX-H10`, `PX-H15`)) | Ported: the message box's corner grip resizes it with the pointer, never under 52px (`ui_scm_actions::the_message_grip_resizes_the_box`). | T+P |
| `PS-42b` | SCM palette (polish #42) | Partial (pixel check pending: coordinator, scene `scm-tree`) | Ported: palette "Toggle SCM Tree View" (`view.toggleScmTreeView`) (`ui_scm_actions::the_palette_toggles_the_scm_tree_view`). | T+P |
| `PS-42c` | SCM rows (polish #42) | Partial (pixel check pending: coordinator, no scene yet: selecting a row needs a pointer target) | Ported: row selection; the selected row keeps its buttons (`ui_scm_actions::a_selected_row_keeps_its_buttons_and_hover_is_immediate`, `arrow_keys_move_the_row_selection_and_enter_opens_it`). | T+P |
| `RM-9` | SCM (README not-ported) | Partial (pixel check pending: coordinator, no scene yet: the dialog needs a pointer target) | Ported: Discard / Remove rows confirmed in the WebView's words (Cancel first), through the shared `git_discard` (`discard_asks_first_and_enter_keeps_the_change`, `remove_deletes_an_untracked_file_after_its_own_warning`, scar tests for #1604–#1616 in `tests/ui_scm_actions.rs`). The diff view's Discard asks only for an untracked file (`an_untracked_file_from_its_diff`); a tracked file's Discard runs at once, as in the WebView. A confirmation acts only in the repository it was asked in (`a_confirmation_never_lands_in_another_repository`), and diff actions only for the diff the panel still shows (`a_diff_left_behind_never_discards_in_the_next_repository`, `a_stale_hunk_never_applies_in_a_clone`). | T+P |
| `RM-10` | SCM (README not-ported) | Partial (pixel check pending: coordinator, no scene yet: opening a diff needs a pointer target) | Ported: hunk Stage / Unstage / Discard and the diff view's actions (`one_hunk_stages_and_unstages_alone`, `one_hunk_discards_after_confirmation`, `the_diff_follows_its_file_through_stage_unstage_and_discard`). | T+P |
| `RM-11` | SCM / graph (README not-ported) | Partial (pixel check pending: coordinator, no scene yet: needs a pointer target on a graph file) | Ported: with the preview pane open a committed file in the graph's detail opens its diff in the preview, read-only (commit badge, Close only) (`ui_git_graph::a_commit_file_diff_opens_in_the_preview_when_it_is_open`). Uncommitted files keep the inline diff (the WebView routes them to the SCM store when it owns the repository). | T+P |
| `RM-12` | SCM (README not-ported) | Ported (pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals `PX-H10`)) | Ported: Initialize Repository outside a repository (`ui_scm_actions::initialize_repository_makes_the_folder_a_repository`). | T+P |
| `RM-13` | SCM (README not-ported) | Ported (pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals `PX-H10`, `PX-H15`)) | Ported: Archive, Move to Trash, Add to .gitignore per file and per tree folder (`archive_keeps_the_path_under_an_ignored_archive`, `trash::trash_moves_an_untracked_file_to_the_trash`, `ignore_writes_an_anchored_escaped_entry_once`, `a_tree_folder_ignores_its_directory`). | T+P |

Residual (review D3): Stage / Unstage / Discard on a staged rename act on the new path only, as in the WebView (`scm-sidebar-actions.ts` sends `row.path`); unchanged here.

Residual (re-review R1): the diff header's Discard chooses "run at once" (tracked) or "Remove untracked file?" (untracked) from the panel's last status (`ui/scm.rs` `diff_action`). A file that became untracked outside the app before the watcher reloads the panel (`git rm --cached f && git commit`) is deleted without a dialog. The WebView never confirms a diff Discard, so this is no worse than parity; closing it means deciding tracked/untracked at act time.

Residual (re-review R2, cosmetic): when the repository is deleted while a Discard dialog is open, the refusal toast says "the panel now shows another repository" although it shows none.

Scar rows (17):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1591-gitignore-entry-escaping` | HONOURED-TESTED | scm | .gitignore entries must be escaped and anchored (#1591) |
| `L:1604-discard-typechange-symlink` | HONOURED-TESTED | scm | Discarding a file replaced by a symlink wrote through the link (#1604) |
| `L:1605-discard-worktree-rename` | HONOURED-TESTED | scm | A worktree rename row had no correct discard (#1605) |
| `L:1606-discard-deleted-file-directory` | HONOURED-TESTED | scm | Discarding a deleted file must not delete a directory now in its place (#1606) |
| `L:1615-discard-nested-repository` | HONOURED-TESTED | scm | Remove must never delete another repository or ignored files (#1615) |
| `L:1616-discard-filter-drivers` | HONOURED-TESTED | scm | Discard wrote the raw blob instead of running smudge filters (#1616) |
| `A:006` | HONOURED-TESTED | scm | 2026-07-14 fix/windows-scm-diff-preview-pane: per-pane stores need a story for pane-less surfaces |
| `A:022` | HONOURED-TESTED | scm | fix/git-scm-diff-blinking (#98): Diff view flashes "Loading diff…" on refresh |
| `A:037` | HONOURED-TESTED | scm | feat/scm-ignore-button-add-entry-to-gitignore (#77): Idempotent append in Rust |
| `A:041` | HONOURED-TESTED | scm | feat/scm-confirmation-for-remove-restore: Same backend, different copy |
| `A:184` | HONOURED-TESTED | scm | fix/git-panel-issues (#156): stage-from-diff was lost because the diff moved surfaces |
| `A:220` | HONOURED-TESTED | scm | feat/517 SCM sidebar fuzzy filter: a filter that hides rows must also disarm the things that hide rows |
| `C:be29c3284` | HONOURED-TESTED | scm | fix: run smudge filter drivers when discarding (#1616) (#1632) |
| `C:b6064b392` | HONOURED-TESTED | scm | fix: sidebar SCM diffs reach the preview pane (#386) |
| `C:472672bbe` | HONOURED-TESTED | scm | fix: git panel stability pass + comprehensive E2E coverage (#156) |
| `C:4f366b2ad` | HONOURED-TESTED | scm | fix: prevent diff view blinking on refresh (#98) |
| `R:comp-24` | HONOURED-TESTED | scm | SCM: - SCM archive actions preserve each repo-relative path under `.archive/` and add `.archive` to `.gitignor |

### Batch SC2: Git status badges, chips and repository icons

Repo badges and per-theme icon variants, status chips, activity bar. Items: 4 ledger, 0 polish/README/other, 2 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:activity-bar` | `e2e/activity-bar.spec.ts` | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`, scene `scm-setting`) | Ported: the SCM panel is independent of the sidebar, and the `showScmPanel` setting (which the WebView also sets only through settings.json, the palette and its per-pane toggle; its Settings dialog has no row either) is the default for every pane without its own choice: off by default, shown at launch beside Bookmarks, followed by new splits and live setting changes, overridden per pane by the toggle (`ui_git::the_show_scm_panel_setting_is_the_default_for_panes_without_a_choice`, `domain::settings::tests::show_scm_panel_reads_the_webview_key`) | Gaps in note Ported; T+P |
| `LB:git-repo-icon-theme` | `e2e/git-repo-icon-theme.spec.ts` | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`, scenes `git-repo-*`) | Ported: in Details, List and Tiles and under light, dark, aurora, hacker and horizon the repository folder is painted in the theme's `--icon-git-badge` (never the ordinary folder colour; each differs from dark's; horizon #b877db, not its red), with the glyph knocked out in `--icon-git-badge-glyph` (new `ThemeTokens::git_badge_glyph`, default `--background-solid`) (`ui_git::repository_folders_draw_the_git_folder_and_glyph_in_every_view_and_theme`, `domain::theme::tests::the_repository_glyph_is_the_background_unless_a_theme_overrides_it`) | Gaps in note Ported; T+P |
| `LB:git-repository-badge` | `e2e/git-repository-badge.spec.ts` | Ported (pixel-checked 2026-12-09, run `2026-12-09-203053`, scenes `git-repo-*`) | Ported: the Git-coloured folder carries the branch glyph (three node discs, `repositoryEmblem` geometry in `domain::file_icons::RepositoryGlyph`), centred on the icon within 6% of its width, left of 80% of it, clear of the Tiles peek caret, with no corner badge or plate; ordinary folders carry none; every view, with Git status off too (`ui_git::repository_folders_draw_the_git_folder_and_glyph_in_every_view_and_theme`, `domain::file_icons::tests::the_repository_glyph_is_centred_on_the_body_and_clear_of_the_corner`) | Gaps in note Ported; T+P |
| `LB:git-status-chips` | `e2e/git-status-chips.spec.ts` | Partial (pixel-checked 2026-12-09, run `2026-12-09-203053`: chip placement differs, see `PX-H1`) | Ported: chips in all three views and the setting-off case (`ui_git.rs`), light/dark tones (`domain/theme.rs`); names now tested: modified and untracked names take their theme's `--git-*` shade (light #985405 / #13773a, dark #e5b54a / #4ade80), clean names `--text-primary`, all text colour with Git status off (`ui_git::names_take_their_git_tone_and_clean_names_the_text_colour`, through `PaneView::name_tint`, the colour every view paints). Ignored entries (dimmed, no chip) are presented as the WebView does (`domain::git` `presentation_matches_the_webview_table`), but the shared `explorer-platform::git_badge_status` runs `git status` without `--ignored`, so neither shell is ever told about one; only the WebView mock (`mock-git.ts`) reports `babel.config.js` ignored. Showing them needs a shared change (report ignored entries), outside this batch | Gaps in note Ported; T+P |

Scar rows (2):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `R:comp-10` | HONOURED-TESTED | git-status | File-list views and panes: - Repository-folder Git badges read `--icon-git-badge` from each active theme; keep |
| `R:comp-11` | HONOURED-TESTED | git-status | File-list views and panes: - Repository-folder Git badges are rendered directly by `FileIcon.svelte` in every  |

### Batch PR1: Preview pane and dock

Preview docking, resize contract, available height, info rows, fullscreen docks, selection stability. Items: 12 ledger, 3 polish/README/other (residuals PR1-R1, PR1-R2, PR1-R3), 3 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:preview-available-height` | `e2e/preview-available-height.spec.ts` | Partial (pixel-checked 2026-12-10 (run `2026-12-10-025427`; residuals `PX-H11`, `PX-H12`, `PX-H13`)) | The cap already existed (`a_vertical_dock_never_starves_the_file_list`: the dock shrinks to `max(4px, 100% - 120px)` without touching the saved height, as `.preview-island.vertical` does); batch PR1 adds the spec's case: `ui_preview::a_restored_tall_vertical_dock_leaves_a_usable_file_list_at_150_percent` (600px top and bottom docks at 150% in 1280×900: the list keeps >100px, the dock and separator stay in the window, Details and Tiles scroll to the last entry and take a real click, layout invariants clean; a 1800×1500 window restores 600). List view's rows are not checked: its column flow keeps a 4-row floor and overflows a pane this short with no vertical scroller (new row `DV-PR1-1`) | Gaps in note Ported; T+P |
| `LB:preview-command` | `e2e/preview-command.spec.ts` | Ported (T: preview_commands_work_in_every_view) | In Details, List and Tiles: the palette's Toggle Preview Pane typed into its focused search input shows and hides the preview, Space types into the address bar and toggles the preview back in the list, a type-ahead keeps its spaces without toggling, Enter opens a focused folder (preview_commands_work_in_every_view, plus space_toggles_the_preview_which_follows_the_selection, space_types_into_the_address_bar_then_toggles_back_in_the_list, space_inside_a_type_ahead_extends_the_name_instead, the_palette_toggles_preview_and_preview_info). The spec's Miller-folder Enter/Space needs keyboard focus on Miller entries, which RM-17 owns (its note now names this case) | Gaps in note Ported; T+P |
| `LB:preview-containment` | `e2e/preview-containment.spec.ts` | Partial (pixel-checked 2026-12-10 (run `2026-12-10-024338`, `2026-12-10-025427`; residuals `PX-H14`)) | Every format (long code line, unbroken text, wide Markdown with frontmatter/table/code, 16-column CSV, 4000x300 and 300x4000 images, a folder with a long child, a long file name, an unsupported file) stays inside each dock at its default and minimum size at 80/100/150% in a split window: two lines of content, a readable info column, nothing out of its region, sideways scrollers inside the content (every_format_is_contained_in_each_dock_size_and_zoom, common::layout::preview_surface). Frontmatter stacks below a 202px container and keeps minmax(76px, 0.38fr) side by side (frontmatter_sits_side_by_side_by_default_and_stacks_in_the_minimum_dock, domain::frontmatter::stacks). SCM diffs (long path, staged) stay contained in every dock and size at 100% and 150%: a top or bottom dock now lays the diff out as one chrome row with a min(96px, 40%) content floor, which a 120px bottom dock had squeezed to 0px (ui_scm::scm_diffs_are_contained_in_each_dock, domain::preview::vertical_content_floor). The spec's video format has no native player (video previews are not ported) | Gaps in note Ported; T+P |
| `LB:preview-fullscreen-docks` | `e2e/preview-fullscreen-docks.spec.ts` | Ported (pixel-checked 2026-12-10 (run `2026-12-10-024338`, `2026-12-10-025427`; residuals none)) | fullscreen_covers_the_window_without_the_pane_chrome (every dock: the overlay covers the window, the slot and panes keep their geometry, leaving restores the dock); batch PR1: a window resized during fullscreen lays the panes out as if docked and leaving fullscreen moves none (`ui_preview::a_window_resize_during_fullscreen_lays_the_panes_out_as_if_docked`) | Gaps in note Ported; T+P |
| `LB:preview-image-revisit` | `e2e/preview-image-revisit.spec.ts` | Ported (T: a_revisited_image_shows_at_once_until_the_preview_hides) | Revisits draw at once with no loading frame from a bounded cache (domain::preview_image_cache unit tests; a_revisited_image_shows_at_once_until_the_preview_hides, revisits_draw_the_rendition_docked_and_the_original_fullscreen); an edited file reloads, including a same-second, same-size rewrite (versions carry the modification time's nanoseconds, lesson 2046: a_same_second_same_size_rewrite_shows_the_new_picture); the cache clears when the preview hides. Behaviour only, no visual change to pixel-check | Gaps in note Ported; T+P |
| `LB:preview-image-stable-info` | `e2e/preview-image-stable-info.spec.ts` | Partial (pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals none)) | Host part: the picture's rect depends only on its shape and the dock, whatever its info says (same_shape_images_share_one_rect_in_the_right_dock), and stays in place while the next image loads (a_slow_next_image_keeps_the_previous_one_under_a_late_spinner). The plugin Preview-info cases (a tall section, its own scroll region) are PR1-R1 | Gaps in note Ported; T+P |
| `LB:preview-info-vertical-dock` | `e2e/preview-info-vertical-dock.spec.ts` | Partial (pixel-checked 2026-12-10 (run `2026-12-10-025427`; residuals `PX-H12`, `PX-H13`)) | Host part: in Top/Bottom docks (480 and the 240 default) the info column sits beside the header in one grid row and the picture follows within 32px, inside the dock and at least 48px tall; the right dock keeps the picture above the info within its width (info_and_picture_share_each_dock). The plugin Preview-info section cases are PR1-R1; the Preview target case is PR1-R3 | Gaps in note Ported; T+P |
| `LB:preview-pane-position` | `e2e/preview-pane-position.spec.ts` | Ported (pixel-checked 2026-12-10 (run `2026-12-10-025427`; residuals `PX-H12`, `PX-H13`)) | dock_commands_move_the_pane_and_show_it (cycle and direct docks), dragging_the_edge_resizes_within_bounds_and_persists; batch PR1: Auto re-docks as the window is resized (wide right, narrow below, tall above; the mode stays auto): `ui_preview::auto_redocks_as_the_window_changes_shape` | Gaps in note Ported; T+P |
| `LB:preview-resize-contract` | `e2e/preview-resize-contract.spec.ts` | Partial (pixel-checked 2026-12-10 (run `2026-12-10-024338`, `2026-12-10-025427`; residuals `PX-H12`, `PX-H13`)) | T ported (batch PR1): the resize gesture is a pure state machine, `domain::dock_resize` (its unit tests), driven by `ui::preview` `dock_frame`. A drag follows the pointer in design pixels at 80% and 150% and is saved once on release (`ui_preview::a_dock_drag_follows_the_pointer_at_zoom_and_is_saved_once_released`); the focused separator steps 10px with its dock's arrows and jumps with Home/End (`the_separator_steps_with_its_docks_keys_and_jumps_to_the_bounds`); blur, a window resize and a zoom change end the drag where it was (`a_window_blur_ends_the_drag_where_it_was`, `a_window_resize_or_zoom_change_ends_the_drag_where_it_was`); a list scroll does not end it (`an_unrelated_list_scroll_does_not_end_a_top_dock_drag`; no scroller carries the shell's handle, so the carried-handle case cannot arise); a dock switch or an external size change discards the draft (`switching_the_dock_mid_drag_discards_the_draft`, `an_external_size_change_wins_over_the_draft`); fullscreen and hiding the preview keep the published size and ignore late input (`fullscreen_ends_the_drag_and_shows_no_separator`, `hiding_the_preview_keeps_the_published_size_and_ignores_late_input`); a double click on the separator is not the fullscreen gesture; a shrunk dock drags from its size on screen (#2005, `a_shrunk_dock_drag_starts_from_its_size_on_screen`); a move with the button no longer held ends the drag where it was (`a_move_without_the_button_ends_the_drag_where_it_was`, `use-resize-owner` `move`); a press on the separator leaves the keyboard where it was, as the WebView's prevented pointerdown does (checked in headless Chromium and WebKit), so arrows after a drag still move the selection (`pressing_the_separator_leaves_the_keyboard_where_it_was`); the separator's keys are tested after focusing it directly, as the spec's `handle.focus()` does, since the shell has no Tab stop for it yet (`NV2-PR1-1`). A double click on a Markdown link is the link's, not the fullscreen gesture (`double_clicking_a_markdown_link_is_not_the_fullscreen_gesture`, `PR1-R2`) | Gaps in note Ported; T+P |
| `LB:preview-selection-stability` | `e2e/preview-selection-stability.spec.ts` | Ported (T: a_slow_next_image_keeps_the_previous_one_under_a_late_spinner) | Host part ported: the previous image stays in place while the next loads, a spinner over it (or alone for a first image) only after 150ms (preview::SPINNER_DELAY), Pixels shows — rather than the held size, an unreadable image gives way to Cannot preview image with no Pixels row, text never keeps the image (a_slow_next_image_keeps_the_previous_one_under_a_late_spinner, a_pending_first_image_reserves_pixels_and_shows_a_late_spinner, an_unreadable_next_image_gives_way_to_the_error, model::preview::tests::images_report_header_dimensions_and_unreadable_files_error). The plugin Preview-info inset tests are PR1-R1 | Gaps in note Ported; T+P |
| `LB:tiles-preview-layout` | `e2e/tiles-preview-layout.spec.ts` | Ported (pixel-checked 2026-12-10 (run `2026-12-10-024338`; residuals none)) | Fullscreen keeps the dock slot as a spacer; batch PR1: no tile moves entering or leaving fullscreen (Escape and a click), and the tile tracks fill the surface (layout invariants) after a window resize and with the preview hidden and shown (`ui_preview::tiles_keep_their_tracks_through_fullscreen_resize_and_preview_toggles`) | Gaps in note Ported; T+P |
| `LN:preview-resize` | `e2e-tauri/specs/preview-resize.spec.ts` | Ported (pixel-checked 2026-12-10 (run `2026-12-10-025427`; residuals `PX-H11`, `PX-H12`, `PX-H13`)) | T ported (batch PR1): `ui_preview::zoomed_pointer_dock_fullscreen_and_keyboard_resizing_keep_the_preview_usable` runs the native spec's sequence headlessly against real files: at 150% a 60px drag saves 320, Dock Bottom shows 240/360px, a bottom draft interrupted by Dock Right leaves the right width and the bottom height alone, fullscreen covers the window with no separator and Escape restores the dock, Up saves 250 (+15 visual px, width unchanged), Home 120, End 600, the Markdown stays readable throughout and after a hide/show. Judged against the real backend: the shell has no mock layer here (real temp files, real settings writes) | Gaps in note Ported; T+P |
| `PR1-R1` | Plugin Preview-info section cases of `e2e/preview-selection-stability.spec.ts` ("Plugin Preview-info sections"), `e2e/preview-image-stable-info.spec.ts` (tall info, its scroll region) and `e2e/preview-info-vertical-dock.spec.ts` (vertical docks, small dock, right dock), found by batch PR1 | Partial (pixel check pending: coordinator, needs scenes with the Demo plugin on: preview-right, preview-bottom, preview-bottom at 240px; T: ui_preview::plugin_preview_info_sections_share_the_host_inset_in_every_dock, tall_plugin_info_scrolls_in_its_own_region_and_never_moves_the_picture, a_vertical_dock_fits_plugin_info_and_draws_the_picture_right_after_it, a_short_vertical_dock_scrolls_only_the_section_and_keeps_a_usable_picture) | Not a maintainer question (review): under ADR 0033 a section is data drawn natively. `domain::contributions` gains `Kind::PreviewInfo { applies: PreviewFor, section: InfoSection }` (a heading, paragraphs and labelled rows; `{name}` is the subject's name, inserted as text) and `Registry::preview_sections` (subject rule, plugin order; unit tests). The host draws them below its info at `--preview-info-inset` (16px right, 12px top/bottom; the vertical header's 16px was wrong and is now 12px), docked right in a region sized `min(40%, 24rem)` that scrolls, in a top or bottom dock on their own full-width row as tall as needed that yields before the content's `min(96px, 40%)` floor. The Demo plugin registers the WebView's demo section (files only: the shell has no Preview targets). Mutations caught: no region basis, no content floor, the old header inset, an unshrinkable vertical row, no subject rule. Residual: the floor uses the dock's preferred height, not the height a short window shrinks it to | Pixel check of the scenes; T+P |
| `PR1-R3` | Plugin Preview target case of `e2e/preview-info-vertical-dock.spec.ts` ("a plugin Preview target in the bottom dock lays out like a file", and the small-dock target case), found by batch PR1 review | Deferred (no Preview-target source in the shell: targets come from plugin file views, which ADR 0033 §3 does not offer and the ledger marks N/A (WebView) in `plugin-preview-target-fullscreen.spec.ts`, and from the entry-lineage group, which is LB:lineage-peek in batch FP) | A target is set by a file view's JavaScript (`pane.setPreviewTarget`, its actions are `run()` closures) or by the host's lineage peek. The layout it needs is the file layout PR1-R1 already draws; `Registry::preview_sections` would take a target subject then | A native Preview-target source lands (lineage peek, or SDK v4 file views), then the target case; T+P |
| `PR1-R2` | `e2e/preview-resize-contract.spec.ts` ("markdown links do not trigger the pane fullscreen gesture"), found by batch PR1 | Ported (T: ui_preview::double_clicking_a_markdown_link_is_not_the_fullscreen_gesture) | Not a kit limitation after all: the first repro pressed the centre of the link's text box, which spans the line, so it pressed beside the link. On the glyphs a click opens the link (`a_click_on_a_markdown_link_opens_it`). The real gap: the text view's second press of a double click starts a word selection, so only the first press reaches the link and the second reached the pane's fullscreen gesture; the pane now leaves a double click whose first click opened a link alone (`PreviewView::remember_link_clicks`). The review also found that a link to any scheme opened through the OS (`file:`, `javascript:`, `data:`): links now follow `markdown.ts` `safeUrl` (`domain::preview::link_target`): web and mail links open, relative ones are drawn but open nothing, other schemes are drawn as their text (`a_markdown_link_to_another_scheme_opens_nothing`, `domain::preview::tests::only_web_and_mail_links_open_and_other_schemes_are_refused`), in the Markdown and HTML previews | The repro test passes un-ignored; T |

Scar rows (3):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1361-html-zoom-reflow` | HONOURED-TESTED (batch PV-a: `domain::html_zoom`, `tests/ui_html_preview.rs` `zoom_magnifies_the_page_without_reflowing_it`) | preview | #1361 — HTML preview zoom reflowed instead of magnifying |
| `A:185` | HONOURED-TESTED (batch PR1, review and recheck rounds 1–7: one read per decode with the format sniffed from the content; the load reads a bounded header only, for the Pixels row, and no guard trusts an estimate; the decode plans for what its decoder holds (a JPEG's file copy and progressive coefficients, an animation decoder's canvases) and counts frames as they arrive; the revisit cache and an HTML document's 256 MB budget count what each decode produced; SVG source capped at 16 MiB and drawn out of process (rounds 5–7): this binary in its helper mode (`model::svg_raster`, protocol v2 naming the side to draw at; any other `--te-svg-raster*` marker exits 64 and never starts the GUI) under hard limits lowered from what it inherited, never raised (Linux `RLIMIT_DATA` 1 GiB and `RLIMIT_CPU` 20 s, no core, its parent checked after `PDEATHSIG` is armed; Windows started suspended and resumed only in a Job object with memory and CPU limits and kill-on-close; macOS CPU only) with its environment cleared, one child at a time, newest first (`model::svg_worker`), killed at 10 s or when no preview shows its picture (drawn again when next shown); a child that dies at a resource limit is tried again at 4096, 2048, then 1024 a side (a large canvas's layers), and a panic, a refusal, a deadline kill or garbage is not retried, failing that picture alone with no crash report; measured cost (2026-12-10, debug build): 13–17 ms per SVG for the process (median 14 ms, text about 1 ms more), inline `data:` icons drawn one after another; filter work still bounds an SVG to 2048/1024/512 a side or refuses it (in the child, as a first guess); a JPEG's probe seeks over its metadata to its frame header, resynchronising past stray, fill and stuffed bytes between segments as zune-jpeg does, and refuses exactly the frames zune-jpeg refuses (SOF3/5–7/9–15, 12-bit, a `DNL` height, a horizontal sampling factor not 1, 2 or 4 or a vertical one not 1–4, an arithmetic-coding `DAC` table); an in-process codec panic fails its picture without a crash report (`model::crash::contained`); evictions never fetch, so never start, a load; `model::picture::tests`, `domain::image_budget::tests`, `domain::preview_image_cache::tests`, `model::svg_raster::tests`, `model::svg_worker::tests`, `tests/svg_raster.rs` (the real helper: draws, hangs, panics, OOM, garbage, short frames and refusals failed with one child, a 4096 canvas past the memory limit drawn at 4096, lower inherited hard limits, a parent already gone, unknown markers), `tests/crash_scope.rs`, `tests/picture_peak.rs`, `ui_preview::{html_pictures_are_counted_as_drawn_not_as_their_roots_claim, the_revisit_cache_counts_pictures_as_drawn_not_as_their_roots_claim, a_hung_svg_never_holds_up_the_next_picture, a_panicking_svg_render_fails_only_its_own_picture, an_svg_render_past_its_deadline_is_killed_and_retried_on_return, a_gif_the_decoder_cannot_draw_says_so, a_document_evicted_before_its_pictures_load_leaves_none_behind, a_retired_document_starts_no_picture_load, evicting_a_picture_never_loaded_starts_no_load, a_closed_preview_is_forgotten_by_the_svg_worker}` among others, each failing with its check removed) | preview | 2026-07-05 fix/security-hardening-tier1: audit Tier 1 (#208) |
| `C:f2f5b3a0c` | HONOURED-TESTED (batch PV-a: same fix as L:1361-html-zoom-reflow) | preview | fix: magnify HTML previews instead of reflowing them on zoom (#1361) (#1363) |

### Batch PR2: Preview content and thumbnails

Image, text, code, Markdown, CSV, folder previews; thumbnail cache and loads; folder thumbnails. Items: 13 ledger, 5 polish/README/other (incl. residual PR2-PR1-1), 4 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:code-preview-font` | `e2e/code-preview-font.spec.ts` | Partial | Code previews and Markdown fences are syntax-highlighted (syntect grammars in the hljs GitHub palettes; `PreviewContent::Code` for highlight.js's registered languages under 50,000 characters) and wrap like `.preview-text` (`code_and_text_wrap_inside_the_preview_and_code_is_highlighted`); grammars syntect lacks (Kotlin, Swift, … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:csv-preview` | `e2e/csv-preview.spec.ts` | Partial | csv_shows_a_table_and_malformed_csv_stays_text; drawn as the WebView's table (no stripes, 28px rows, solid sticky header, shared column template: `csv_rows_are_plain_28px_lines_under_a_solid_header`); 200-row bound; wide-column horizontal reach unverified | Gaps in note Ported; T+P |
| `LB:folder-preview-virtualization` | `e2e/folder-preview-virtualization.spec.ts` | Partial | Folder and ZIP children use uniform_list (windowed); no 5000-entry test | Gaps in note Ported; T+P |
| `LB:folder-thumbnails` | `e2e/folder-thumbnails.spec.ts` | Partial | At Large/Extra Large a folder with images shows up to three photos from the platform's folder preview; an imageless folder keeps a plain icon of the same glyph size; Small/Medium never preview (ui_thumbnail_size folder tests); a watched folder refreshes its preview when a photo is rewritten or a first image added … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:image-preview-fullscreen` | `e2e/image-preview-fullscreen.spec.ts` | Partial | clicking_an_image_goes_fullscreen_where_arrows_step_files, a_fullscreen_image_zooms_and_pans (zoom, pan, the press never reaches the list); checkerboard-click and opaque-surface cases unverified | Gaps in note Ported; T+P |
| `LB:image-resolution` | `e2e/image-resolution.spec.ts` | Partial | Resolution reads "W × H px" from `explorer_platform::files::image_resolution`, keyed by path and content version (`resolution_shows_the_image_header_size`, headless-verified; pixel check pending); the column menu toggle persists (length_resolution_and_date_opened_follow_their_toggles); no sort by resolution | Gaps in note Ported; T+P |
| `LB:markdown-preview-colours` | `e2e/markdown-preview-colours.spec.ts` | Partial | Headings take `--accent-light` (h1 1.4167em over a divider, h2 1.25em) through TextView's block hook (`ui/markdown.rs`, `markdown_headings_and_code_blocks_draw_like_the_webview`, headless-verified; pixel check pending); link colours stay TextView's; tables (left-aligned, as `th, td { text-align: left }` makes them), blockquotes … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:markdown-preview-navigation` | `e2e/markdown-preview-navigation.spec.ts` | Partial | Ticketed loads make fast arrowing end on the final file (unit test); revisit typesetting unverified | Gaps in note Ported; T+P |
| `LB:new-features-3` | `e2e/new-features-3.spec.ts` | Partial | Filter bar, Shift+Delete and Space preview toggle covered; Markdown fences are highlighted, plain code previews are not | Gaps in note Ported; T+P |
| `LB:preview-content-regressions` | `e2e/preview-content-regressions.spec.ts` | Partial | Plain text in theme colour, Pixels describe the original; shared base size for markdown unverified | Gaps in note Ported; T+P |
| `LB:text-preview-fullscreen` | `e2e/text-preview-fullscreen.spec.ts` | Partial | double_clicking_text_goes_fullscreen_and_the_close_button_exits; Up/Down scroll in fullscreen; no wheel zoom | Gaps in note Ported; T+P |
| `LB:thumbnail-cache` | `e2e/thumbnail-cache.spec.ts` | Partial | Tiles thumbnails come from an app-global cache keyed by path and (mtime, size), so a preview toggle or a new tab redraws cached bitmaps; no flash/fade test | Gaps in note Ported; T+P |
| `LB:thumbnail-loads` | `e2e/thumbnail-loads.spec.ts` | Partial | A queued key is requested once, waiters leave with keys that fail or drop out of the queue, and on-screen bitmaps are never evicted past capacity (domain::thumbnails tests); Folder Peek panels and scroll-away are not exercised | Gaps in note Ported; T+P |
| `PS-11` | Preview header and markdown (spec s8) (polish #11) | Open | Item still reads PARTIAL; heading and code-block work is headless-verified, pixel check pending. Confirm what is left, close or list it. | T+P |
| `PS-38` | Markdown tables and task lists (polish #38) | Open | Table cells keep one line (the WebView wraps before scrolling); the task box is not the native checkbox rendering. | T+P |
| `RM-15` | Thumbnails (README not-ported) | Open | Folder previews' tilted photos and emblems (check against folder-thumbnails, which draws up to three photos). | T+P |
| `RM-16` | Thumbnails (README not-ported) | Open | Per-folder thumbnail size. | T+P |
| `PR2-PR1-1` | Markdown images (`src/lib/domain/markdown.ts` image renderer), found by the batch PR1 recheck | Open | The WebView never draws a Markdown `<img>`: a remote image becomes a link placeholder ("alt (image)") and a local one its alt text. Since the PR1 recheck the shell refuses every Markdown image (`ui::markdown::view` `image_source` → `picture::refused`: no file or network read, no decode outside the budget), but draws neither placeholder. | The placeholder link and alt text drawn as the WebView's; T+P |

Scar rows (4):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1014-preview-revisit-reload` | UNCLEAR | preview | #1014: going back to a large image showed the spinner again |
| `L:1099-preview-actions-pane-admission` | FEATURE-NOT-PORTED | preview | 1099: shared Preview actions must be admitted against the owning pane |
| `C:9e0a71f9c` | UNCLEAR | preview | fix: security audit Tier 1 — decode limits, selection contract, hardening (#208) |
| `C:479e8c2c7` | FEATURE-NOT-PORTED | preview | fix: adapt syntax highlighting colors to light/dark theme (#fix/light-theme-preview) |

### Batch FP: Folder Peek extras

Spring-open peeks during a drag, lineage peeks, List and Tiles residuals, keyboard separator, loading/filter UI tests. Items: 14 ledger, 4 polish/README/other, 12 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:folder-peek-caret-option` | `e2e/folder-peek-caret-option.spec.ts` | Partial | Caretless click toggles and selects, refused double-click notice with 60s cooldown, carets setting and palette toggle live, hover Open action, restored tabs keep peeks (`tests/ui_peek.rs` `caretless_rows_toggle_on_click_and_refuse_double_click`, `a_restored_tab_reopens_its_peeks_and_a_new_tab_has_none`); Open placement under … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:folder-peek-filter` | `e2e/folder-peek-filter.spec.ts` | Partial | Filter keeps folders with a match up to 3 levels deep (bounded walk, `domain::folder_peek::filter_keeps` unit tests); no UI test | Gaps in note Ported; T+P |
| `LB:folder-peek-interactions` | `e2e/folder-peek-interactions.spec.ts` | Partial | Ctrl+A root-only, two-step Escape, collapse pruning, operation roots, drop on nested rows (a folder dropped into itself or below is skipped, the rest proceed, as on Linux: `drops_into_an_items_own_folder_or_below_itself_follow_the_webview`), type-ahead at root, split pane independent (`tests/ui_peek.rs`); marquee takes nested … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:folder-peek-list` | `e2e/folder-peek-list.spec.ts` | Partial | Cards in the column flow with scroll, guides, +N more, grip resize (remembered), keyboard through cards (`tests/ui_peek.rs` `list_cards_scroll_under_their_folder_and_more_spills_then_less_returns`, `list_arrows_walk_into_a_card_and_stop_at_the_column_end`), fade masks on scrolled edges … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:folder-peek-loading` | `e2e/folder-peek-loading.spec.ts` | Partial | Loading only after 150ms, remembered listing while revalidating (`model::peek` unit tests); no UI test | Gaps in note Ported; T+P |
| `LB:folder-peek-setting` | `e2e/folder-peek-setting.spec.ts` | Partial | Setting on: column flow; off: classic row-major List honouring the column count and max width, live (`tests/ui_peek.rs` `folder_peek_off_lays_list_out_row_major`); no List Columns submenu or Set List View Column Count command | Gaps in note Ported; T+P |
| `LB:folder-peek-spring-load` | `e2e/folder-peek-spring-load.spec.ts` | Gap | Drops into permanent peeks work; temporary spring-open peeks during a drag are not ported | Ported; T+P |
| `LB:folder-peek-tiles` | `e2e/folder-peek-tiles.spec.ts` | Partial | Tile carets, panels below/above/stacked, kept sides, band split, sized grids, stacked label with Close, spatial arrows (`tests/ui_peek.rs` `tiles_show_an_open_folder_in_a_panel_below_its_tile`, `domain::tile_panels` unit tests); tab-and-page outline with fillets, fading accent and hover emphasis, tab tiles open toward their … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:lineage-peek` | `e2e/lineage-peek.spec.ts` | Gap | No lineage peek | Ported; T+P |
| `LB:lineage-prompt-labels` | `e2e/lineage-prompt-labels.spec.ts` | Gap | No lineage or AI prompt labels | Ported; T+P |
| `LB:list-peek-in-place` | `e2e/list-peek-in-place.spec.ts` | Partial | Card, spill with +N more, full flow and Less (`domain::list_flow` unit tests, `tests/ui_peek.rs`); marquee clips card rows to their card (`tests/ui_marquee.rs`); marquee across the spill's column break untested | Gaps in note Ported; T+P |
| `LB:list-peek-lineage` | `e2e/list-peek-lineage.spec.ts` | Gap | Folder Peek not implemented | Ported; T+P |
| `LB:peek-refinements` | `e2e/peek-refinements.spec.ts` | Partial | Caretless hover Open action in Details and List; long-title truncation unverified | Gaps in note Ported; T+P |
| `LN:folder-peek-watch` | `e2e-tauri/specs/folder-peek-watch.spec.ts` | Partial | Open peeks are watched (16 newest) and rescanned after a 150ms debounce; no native or UI test | Gaps in note Ported; T+P |
| `PS-39a` | Folder Peek: Tiles panel grip (polish #39) | Open | The grip has no keyboard separator (arrows, Home/End). | T+P |
| `PS-39b` | Folder Peek: status loads (polish #39) | Open | Each peek folder runs its own uncancellable status load. | T+P |
| `RM-19` | Folder Peek (README not-ported) | Open | Panel motion, stacked panels' ribbons and Tiles panel fade masks. | T+P |
| `RM-35` | Context menu (ledger context-menu section) | Open | Not offered: lineage options. | T+P |

Scar rows (12):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1242-folder-peek-spring-load` | FEATURE-NOT-PORTED | folder-peek | Spring-loaded peeks (#1242, folder peek phase 5) |
| `L:1260-peek-overflow-ancestor-notifications` | FEATURE-NOT-PORTED | folder-peek | 1260 — An evicted peek can receive an ancestor refresh |
| `L:1269-spring-load-gesture-identity` | FEATURE-NOT-PORTED | folder-peek | #1269: spring-load follow-ups |
| `L:1431-lineage-peek` | FEATURE-NOT-PORTED | folder-peek | Lineage peek: occurrences, mocks and perf baselines |
| `L:1443-lineage-peek-reveal-race` | FEATURE-NOT-PORTED | folder-peek | #1443 — a reveal that beat the lineage load was hidden by grouping |
| `L:1448-lineage-peek-caretless-affordance` | FEATURE-NOT-PORTED | folder-peek | #1448 — caret-less peek hid lineage edits with no pointer way in |
| `C:17b277e31` | FEATURE-NOT-PORTED | folder-peek | fix: caret-less peek gives lineage parents a toggle (#1448) (#1451) |
| `C:fe727306c` | FEATURE-NOT-PORTED | folder-peek | fix: a reveal that beats the lineage load opens it when grouping lands (#1443) (#1453) |
| `C:7a323751a` | FEATURE-NOT-PORTED | folder-peek | fix: refine folder peeks and Preview content (#1326) |
| `C:af653188c` | FEATURE-NOT-PORTED | folder-peek | fix: spring-load gesture identity, lost-Leave fallback and late-drop routing (#1269) (#1282) |
| `C:d7ff25b27` | FEATURE-NOT-PORTED | folder-peek | fix: make native peek overflow check follow ancestor notifications (#1260) (#1261) |
| `R:e2etauri-08` | FEATURE-NOT-PORTED | folder-peek | WebDriver sessions and probes: A peek without its own directory lease can still refresh through a root notific |

### Batch ST: Settings, keybindings, palette and Quick Open

Settings rows and controls, shortcut editor residuals, tooltips, modal navigation, palette and Quick Open details. Items: 17 ledger, 5 polish/README/other, 7 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:custom-chord-recording` | `e2e/custom-chord-recording.spec.ts` | Ported (`ui_settings::export_and_import_round_trip_bindings_and_report_skipped_entries`, `an_unfinished_chord_times_out_and_outside_clicks_or_blur_cancel_it`, `a_chord_on_a_window_key_says_so_and_then_runs_instead_of_it`, `ui_terminal::a_configured_toggle_chord_runs_from_a_focused_terminal`, `domain::keybindings::tests::exports_reimport_and_swaps_import_without_intermediate_conflicts`, `imports_skip_invalid_and_conflicting_entries_and_report_them`, `a_rejected_entry_that_keeps_its_binding_rejects_what_took_it`, `importing_a_window_chord_prefix_says_which_window_shortcut_it_overrides`, `malformed_import_files_fail_with_the_webviews_messages`) | Two-step chords record with the prefix shown and run after both keys (a_recorded_chord_runs_after_both_keys); explicit unbindings persist as `null`; chord labels reach the palette and cheatsheet. Export and Import (`planShortcutImport`: swaps import cleanly, invalid and conflicting entries are skipped and reported, a window chord prefix reports the window shortcut it overrides). The chord recorder times out after 1.5 s ("Chord recording timed out. Try again."), and a click outside the recording row or leaving the window cancels without saving. A configured Ctrl+J M navigates instead of opening Jobs; configured toggle chords (Ctrl+V M, Alt+M Ctrl+V, Alt+Left M) run from a focused terminal. The WebKitGTK Super-only case does not arise: GPUI reports a bare modifier as a modifier change, and the recorder skips modifier keys | Gaps in note Ported; T |
| `LB:keyboard` | `e2e/keyboard.spec.ts` | Ported (`ui_history::ctrl_z_undoes_in_every_view`, `ctrl_z_reverts_a_rename_and_ctrl_y_reapplies_it`) | Ctrl+A/C/X/V, F2, Delete, Ctrl+Alt+Left Back, F5 Refresh bound identically; Ctrl+Z undoes through the shared file history from the focused list in Details, List and Tiles (ui_history::ctrl_z_undoes_in_every_view) | Gaps in note Ported; T |
| `LB:language-models-settings` | `e2e/language-models-settings.spec.ts` | Ported (`ui_language_models::the_pickers_are_selects_that_show_their_value_and_close_on_escape`, `enabling_without_a_default_profile_is_refused`, `the_form_fits_a_narrow_window`; Tab order: `RN-7`) | Add/edit/delete profiles, protocol, API root, environment credential, default, save with revision and conflict, check and test generation, write-only key replace/clear (ui_language_models::*). The protocol, credential source, default and profile pickers are selects whose trigger shows the current option; Escape closes an open list before the settings (the_pickers_are_selects_that_show_their_value_and_close_on_escape). Local validation (validateTextConfiguration: no default when enabled, per-field limits, API root, environment names) runs before a save (enabling_without_a_default_profile_is_refused, domain::text_connections::tests::*). The form fits a 320px window (the_form_fits_a_narrow_window); its Tab order is `RN-7` | Gaps in note Ported; T |
| `LB:modal-input-ownership` | `e2e/modal-input-ownership.spec.ts` | Ported (`ui_plugins::a_plugin_dialog_blocks_file_navigation_and_app_shortcuts_until_closed`, `shortcut_help_blocks_file_navigation_and_app_shortcuts_until_closed`) | While the AI Suggest Rename dialog (a built-in plugin dialog) or shortcut help is open, ArrowUp and Ctrl+T reach neither the file list nor the window; after Escape both work again (ui_plugins::a_plugin_dialog_blocks_file_navigation_and_app_shortcuts_until_closed, shortcut_help_blocks_file_navigation_and_app_shortcuts_until_closed). Fixed: shortcut help and Settings let window commands through (Ctrl+T opened a tab behind them, Ctrl+Shift+P replaced Settings); as resolveWindowKey passes every key but Escape while a modal is open, the workspace now runs or records no command while a modal surface of `OVERLAY_IDS` is open: a dialog, Quick Open, the command palette or the theme picker (ui_settings::the_palette_command_opens_settings_and_escape_clears_the_filter_then_closes, ui_workspace::pickers_own_the_keyboard_like_dialogs, ui_report::a_command_refused_by_an_open_dialog_is_not_recorded) | Gaps in note Ported; T |
| `LB:modal-navigation` | `e2e/modal-navigation.spec.ts` | Ported (`ui_open_with::a_running_launch_keeps_the_chooser_and_its_input`, `ui_image_crop::a_running_save_holds_the_editor_and_settles_once`); managed child stack Deferred (ADR 0033: only package dialogs open one) | Settings hands off to the shortcut editor and to Plugins (as dialogStore.openPlugins does), Escape (filter first) and the backdrop close, focus returns to the list, and an open dialog keeps the palette key and every other window command until it closes. The busy built-in dialogs veto Escape, Cancel and the palette while their work runs (Open With while launching: ui_open_with::a_running_launch_keeps_the_chooser_and_its_input; the crop editor while saving: ui_image_crop::a_running_save_holds_the_editor_and_settles_once). The spec's dirty caller kept under a managed child (dialogRegistry.openManaged) and the dirty-child confirmation are Deferred (ADR 0033): only a package's presentation.openDialog / openImageEditor opens a managed child, and no built-in dialog has a dirty guard (the spec uses a test-support DirtyCloseDialog) | Gaps in note Ported; T |
| `LB:navigation-shortcut-tooltips` | `e2e/navigation-shortcut-tooltips.spec.ts` | Ported (`ui_workspace::nav_tooltips_name_the_effective_shortcut`; suffix residual `ST-R4`) | Back and Forward tooltips name the effective shortcut as the WebView shows it ("Back (Ctrl+Alt+←)"), follow a rebinding whose keys then navigate, and name none when unbound (ui_workspace::nav_tooltips_name_the_effective_shortcut; the tooltip text is `ui::workspace::nav_tooltip`, as GPUI's test platform shows no hover tooltip). The " — right-click for history" suffix waits on that menu, backlog `ST-R4` | Gaps in note Ported; T |
| `LB:new-features` | `e2e/new-features.spec.ts` | Ported (`ui_settings::the_theme_dropdown_offers_every_theme_and_applies_the_choice`, `reset_all_settings_restores_the_defaults_after_confirming`, `nav_bar_button_rows_add_and_remove_buttons`; residual `ST-R3`) | Status bar, bookmarks and nav buttons covered; nav-button and status-bar rows in Settings (nav_bar_button_rows_add_and_remove_buttons); the Theme dropdown offers every theme, hacker included, and the choice persists; Reset All Settings restores the default nav buttons. The hacker theme's monospace UI font and powerline breadcrumbs are residual `ST-R3` | Gaps in note Ported; T |
| `LB:numeric-settings` | `e2e/numeric-settings.spec.ts` | Ported (`settings_file::tests::malformed_persisted_numbers_keep_their_defaults`, `settings::tests::persisted_numbers_are_judged_by_their_rule`; column picker: `LB:folder-peek-setting`) | Number rows clamp to their bounds (recent_items_stepper_clamps_to_its_bounds). Persisted numbers are validated strictly as normalizeSettings does: a fractional column count, an out-of-range size or a non-number keeps its default, so listViewColumns 2.5 is Auto and previewPaneWidth 1 is the default width; legacy listViewColumns 4 / listColumnMaxWidth 100 stay readable (model::settings_file::tests::malformed_persisted_numbers_keep_their_defaults, domain::settings::tests::persisted_numbers_are_judged_by_their_rule). Fixed: such values were clamped (a 1px preview became 160px). Classic List honours the count (ui_peek::folder_peek_off_lays_list_out_row_major); the Set List View Column Count picker is `LB:folder-peek-setting` (Batch FP) | Gaps in note Ported; T |
| `LB:palette-page-keys` | `e2e/palette-page-keys.spec.ts` | Ported (`ui_workspace::palette_page_keys_move_ten_rows_and_clamp`, `quick_open_in_a_huge_folder_is_bounded_and_pages_by_ten`) | PageUp/PageDown move the highlight ten rows and stop at the ends in the palette and Quick Open (they moved eight and wrapped; fixed); the arrows still wrap | Gaps in note Ported; T |
| `LB:plugins-settings-menu` | `e2e/plugins-settings-menu.spec.ts` | Ported (`ui_plugins_dialog::the_ai_plugins_gemini_keys_save_to_their_plugin_storage`, `settings_opens_plugins_and_escape_closes_it`, `the_dialog_keeps_its_rows_inside_it_at_any_width`, `ui_settings::plugin_switches_are_stored_in_settings_json`, `a_plugin_switched_in_settings_json_applies`, `legacy_plugin_switches_move_to_settings_json_once`, `platform_plugin_keys::gemini_keys_land_in_their_plugin_storage_files`, `image_jobs::tests::ai_organize_seeds_its_key_from_ai_renames_only_when_it_has_none`, `ui_plugins_dialog::ai_organize_takes_ai_renames_key_when_it_activates`) | Settings → Open Plugins, the palette's Plugins, Escape, the filter, rows inside the dialog at 480-1600px (ui_plugins_dialog::settings_opens_plugins_and_escape_closes_it, the_dialog_keeps_its_rows_inside_it_at_any_width). The "AI / Rename Suggestions" and "AI / Destination Suggestions" Gemini API Key rows write `apiKey` in `plugin.ai-rename.json` / `plugin.ai-organize.json`, the storage the WebView reads, through a masked write-only field (`model::image_jobs::KeyedPlugin`, `PluginKeys`); Plugins is its own Settings section found by its plugins' names, descriptions and settings rows, so "Gemini API Key" finds Open Plugins and not Open Keyboard Shortcuts (the_ai_plugins_gemini_keys_save_to_their_plugin_storage). The shell's own AI Rename / Organize use the text service, so only the WebView reads these two keys; the field shows Stored / Not set rather than the key. The built-in plugin switches live where the WebView keeps them, `pluginsEnabled` in `settings.json` (off recorded as well as on), read at start and applied live when the file changes; choices kept in `gpui-state.json` by earlier builds move there once, a value already in the file winning (ui_settings::plugin_switches_are_stored_in_settings_json, a_plugin_switched_in_settings_json_applies, legacy_plugin_switches_move_to_settings_json_once). Against the real plugin storage in a private config root, each key lands in its own `plugin.ai-rename.json` / `plugin.ai-organize.json` under `apiKey` beside the plugin's other storage, and Clear stores `""` (platform_plugin_keys::gemini_keys_land_in_their_plugin_storage_files). AI Organize, when it activates with no `apiKey` property of its own, takes AI Rename's non-empty key, as the WebView's `seedApiKeyFromAiRename` does; a key cleared on purpose stays cleared (image_jobs::tests::ai_organize_seeds_its_key_from_ai_renames_only_when_it_has_none, ui_plugins_dialog::ai_organize_takes_ai_renames_key_when_it_activates) | Gaps in note Ported; T |
| `LB:quick-open-large-directory` | `e2e/quick-open-large-directory.spec.ts` | Ported (`ui_workspace::quick_open_in_a_huge_folder_is_bounded_and_pages_by_ten`) | A broad query in a folder of 5,000 files lists 20 matching rows within a second of the debounce (explorer-platform streaming search, capped at 20) | Gaps in note Ported; T |
| `LB:recent-count-menu` | `e2e/recent-count-menu.spec.ts` | Ported (`ui_workspace::the_recent_header_menu_changes_how_many_recents_are_listed`, `the_recent_header_menu_opens_at_the_pointer_at_any_zoom`) | The Recent header menu lists 3/5/10/15/20 plus the current count, checks the current one, and changes and saves recentItemsCount (ui_workspace::the_recent_header_menu_changes_how_many_recents_are_listed); the Bookmarks header menu's Restore exists; at 120% and 80% zoom the menu opens at the pointer or clamped inside the window (the_recent_header_menu_opens_at_the_pointer_at_any_zoom) | Gaps in note Ported; T |
| `LB:recent-location-downvote` | `e2e/recent-location-downvote.spec.ts` | Ported (`ui_workspace::a_dismissed_recent_folder_stays_hidden_while_browsed_and_returns_after_a_preview`, `store::a_downvote_lowers_the_score_now_and_recovers_with_use`) | Dismissing a Recent row downvotes it with dismissal, persisted (store::a_downvote_lowers_the_score_now_and_recovers_with_use); in Details, List and Tiles browsing into it neither restores it nor changes a score, and previewing a file there brings it back with a higher score, the other folder untouched. Previewing a file now records its folder (`loadPreview`'s recordFileAction; the shell did not), written off the UI thread | Gaps in note Ported; T |
| `LB:separate-shortcut-settings` | `e2e/separate-shortcut-settings.spec.ts` | Ported (`ui_settings::export_and_import_round_trip_bindings_and_report_skipped_entries`, `the_editor_and_settings_fit_a_small_zoomed_window`, `settings_links_to_the_editor_and_editor_rows_align`; Tab order: `RN-7`) | Settings and the shortcut editor are separate dialogs with their own palette commands, linked from Settings and the cheatsheet (settings_links_to_the_editor_and_editor_rows_align); bindings live in gpui-state.json, so Settings edits cannot clobber them. Export, Import and Reset keep the binding contract. At 640x480 and 150% zoom both dialogs fit the window with their close buttons showing (the editor header now wraps; before, its close button and Reset All overflowed the card). Tab moving from the search to Export is the shell-wide tab-order contract, `RN-7` | Gaps in note Ported; T |
| `LB:settings-toggle-styling` | `e2e/settings-toggle-styling.spec.ts` | Ported (`ui_settings::the_premium_theme_switch_is_a_complete_switch_that_slides_on`, `settings_rows_span_the_dialog_and_controls_align`) | The Premium Theme Effects row's switch is a complete 44x24 track with an 18px knob 2px inside its border that slides 20px right and changes colour when on (the spec's geometry); rows span the dialog with aligned controls | Gaps in note Ported; T |
| `LB:window-keyboard` | `e2e/window-keyboard.spec.ts` | Ported (`ui_terminal::a_user_binding_on_ctrl_p_does_not_take_it_from_a_focused_terminal`, `a_user_binding_on_the_toggle_chord_does_not_take_it_from_a_focused_terminal`, `leaving_the_window_cancels_a_started_chord`, `leaving_the_window_cancels_a_toggle_chord_started_in_the_terminal`, `a_dialog_or_filter_opened_while_the_shell_starts_keeps_the_keyboard`, `a_stored_binding_for_an_unknown_command_does_not_take_the_terminal_chord`) | Bindings are user-rebindable; a focused terminal owns its keys (ui_terminal). A user binding on Ctrl+P or Alt+M T does not take Quick Open or the toggle chord from a focused terminal. Leaving the window ends a started chord: GPUI kept pending input across deactivation (a chord whose first step has no binding never times out), so Alt+M, another window, then T opened the terminal; the workspace now ends it on deactivation, and a focused terminal's own chord resets on the focus-out GPUI sends. Quick Open or the filter opened while the shell starts keeps the keyboard. A stored binding for the WebView's retired `view.focusFilesSidebar` is ignored (the shell has no such command, so its one-time migration has nothing to migrate) | Gaps in note Ported; T |
| `LN:smoke` | `e2e-tauri/specs/smoke.spec.ts` | Ported (`ui_workspace::a_fresh_window_shows_its_title_bar_and_ctrl_shift_p_opens_the_palette`) | A fresh window shows its title bar at the top and Ctrl+Shift+P opens the command palette (ui_workspace::a_fresh_window_shows_its_title_bar_and_ctrl_shift_p_opens_the_palette) | Gaps in note Ported; T |
| `RM-22` | Settings (README not-ported) | Ported (`domain::commands::tests::every_settings_switch_has_a_palette_toggle`, `ui_settings::palette_toggles_flip_every_generated_setting`) | Ported: "Toggle Use OS Recent Files for Date Opened" (`setting.toggle.osRecentSources`), with a palette toggle for every other Settings switch (A:032). | T |
| `RM-25` | Settings (README not-ported) | Ported (`ui_settings::the_webview_only_rows_appear_and_store_their_settings`, `the_new_pane_layout_row_places_new_panes`, `domain::settings::tests::the_webview_only_rows_round_trip_their_shared_keys`, `wallpaper_blur_needs_a_wallpaper`, `settings_file::tests::webview_valid_zoom_opacity_and_blur_load_as_written`, `ui_settings::fractional_zoom_opacity_and_blur_show_as_stored`, `settings_file::tests::fractional_settings_write_without_float_noise`, `a_slider_step_writes_the_file_off_the_ui_thread`, `background_settings_writes_never_land_over_newer_ones`, `settings_file::tests::a_stale_shared_save_never_lands_over_a_reload`, `domain::settings::tests::rows_follow_the_webview_dialog_order`, `descriptions_are_the_webview_dialogs`, `translucency_opacity_is_a_slider_and_search_uses_the_webview_terms`, `ui_settings::row_descriptions_name_the_users_bindings`, `webview_settings_drift` (fails when the shell's copies of `DEFAULT_SETTINGS`, the migration version or `SETTINGS_ROWS` drift from the TypeScript); residuals `ST-R1`, `ST-R2`) | Ported: every WebView Settings row has a row here, in the WebView's order and wording, reading and writing its settings.json key with its default: Icon Theme, Auto-enter Single Subfolder, Auto-Update, New Pane Layout (which the shell honours: new panes split right, down or dwindle), Show Manually Hidden, Quick Open Debug, Warm Window, Background Opacity and Wallpaper Blur sliders, Background Image and ffmpeg path text fields (Enter or leaving the field saves; Wallpaper Blur shows only with a wallpaper) and the external Terminal App dropdown (Auto-detect, then the probed terminals). Rows for features the shell does not draw (icon packs, wallpaper, warm window, auto-update, ffmpeg) only store the setting. Zoom, Background Opacity and Wallpaper Blur take every value `NUMERIC_SETTINGS` accepts (any finite number in range, fractions included) and show it unrounded, as the WebView does; zoom steps by 10 from where it stands (125.5 to 135.5) whole numbers are written as integers and fractions in double precision, as the WebView's numbers are (125.3 steps to 135.3). Rows follow `SettingsDialog.svelte`'s order (Translucency and Translucency Opacity after Window Controls, Pre-warm New Windows after New Pane Layout; this shell's Zoom, Default View and Preview Pane Position close their sections) and show its descriptions word for word, Translucency Opacity as a 20-100 slider with its value, and a command's shortcut as the user's binding (nothing when unbound, `shortcutSuffix`); search matches `SETTINGS_ROWS`' terms, which for a few rows (Auto-Update, Terminal Application, FFmpeg Path, the Experimental rows) differ from the shown text. A slider drag changes the setting at once and writes `settings.json` off the UI thread, one write at a time with the newest value (`writeConfigQueued`); a background write never lands over a newer save, reset or reload (each change of the settings takes a generation), and quitting writes a step still waiting. Residuals: the GitHub report-token row (`ST-R1`) and the terminal line-editing shortcut rows (`ST-R2`). | T |
| `RM-26` | Settings (README not-ported) | Ported (`ui_settings::the_theme_dropdown_offers_every_theme_and_applies_the_choice`) | Ported: the Theme row is a dropdown of every catalog theme (built-in and user) plus System, and a choice restyles the window and persists. | T |
| `RM-27` | Settings (README not-ported) | Ported (`ui_settings::reset_all_settings_restores_the_defaults_after_confirming`, `reset_all_leaves_the_file_as_the_webview_reset_does`, `settings_file::tests::reset_all_writes_what_the_webview_reset_writes`) | Ported: a Reset All Settings button under the rows asks first (Cancel is the default), then writes every default; keyboard shortcuts are kept, as in the WebView (they live in their own store). The file ends as the WebView's `reset()` leaves it: every `DEFAULT_SETTINGS` key written (unmodelled and rejected values included), `sidebarWidth` / `millerWidth` / unknown keys kept. Every file the shell writes carries `settingsVersion` 3 with the migrated values, so the WebView never migrates away a choice made here (`written_files_carry_the_settings_version`). | T |
| `RM-28` | Settings (README not-ported) | Ported (`ui_settings::the_theme_dropdown_offers_every_theme_and_applies_the_choice`, `a_dropdown_closes_on_escape_or_an_outside_click_without_choosing`, `preview_font_size_is_a_slider`, `ui_thumbnail_size::the_settings_row_offers_four_sizes_and_small_is_the_default`) | Ported: choice rows are dropdowns (the WebView's `<select>`): the list opens under the trigger, snaps inside the window, checks the current value, and closes on a choice, Escape or an outside click. Preview font size is an 8-24 slider with its value in the description. | T |

Scar rows (7):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `A:032` | HONOURED-TESTED (batch ST: `domain::commands::tests::every_settings_switch_has_a_palette_toggle` (every switch row has a palette toggle except the WebView's own exemptions), `ui_settings::palette_toggles_flip_every_generated_setting`) | palette-commands | fix/command-palette-toggle-settings (#87): All toggleable settings in command palette |
| `C:3d7a9db1c` | HONOURED-TESTED (batch ST: `ui_workspace::about_shows_the_running_version_and_environment_and_dismisses` (the palette's About shows the running build's version)) | palette-commands | fix: add About command showing the running app version (#999) |
| `C:7c747ee83` | HONOURED-TESTED (batch ST: `ui_workspace::the_downvote_button_leaves_the_keyboard_in_quick_open` (after a click on the downvote button the arrows, typing, Ctrl+Delete and Escape still work), `quick_open_downvotes_drop_a_result_from_the_recent_list`) | quick-open | fix: quickopen downvote focus-trap and keyboard regressions, modal focusable query (#438) |
| `C:3b5f07426` | HONOURED-TESTED (batch ST: `ui_settings::the_quick_open_debug_row_shows_the_score_breakdown` (the Quick Open Debug setting shows each result's nonzero score components), `ui_workspace::quick_open_alt_d_shows_the_score_breakdown`) | quick-open | fix: QuickOpen debug mode with score breakdown (#fix/quickopen-debug-settings) |
| `R:files-03` | HONOURED-TESTED (batch ST: Quick Open uses the platform's `SearchCacheWatch` through `model::quick_open::Coverage`: `coverage::an_external_change_invalidates_the_cached_listing`, `a_root_whose_watch_failed_is_not_covered`, `searching_another_root_releases_the_previous_one`, `a_watch_installed_for_a_replaced_root_is_released`) | quick-open | Quick Open search cache and recursive watches (#600, #651, #1007; ADR 0013, ADR 0014): Completed walks are cac |
| `R:files-04` | HONOURED-TESTED (batch ST: `coverage::a_cancelled_search_leaves_a_slow_registration_and_keeps_no_coverage` (cancellation reaches watch admission: the waiter leaves a blocked registration and the late watch is not kept), `dropping_the_stream_cancels_the_walk`) | quick-open | Quick Open search cache and recursive watches (#600, #651, #1007; ADR 0013, ADR 0014): Quick Open cancellation |
| `R:files-05` | SHARED-BACKEND (batch ST: per-root demand checks during multi-root recovery live in the platform's `search_observation` (#2046), which the shell uses through `SearchCacheWatch`; the shell's `Coverage` holds one root at a time, so it has no multi-root recovery of its own) | quick-open | Quick Open search cache and recursive watches (#600, #651, #1007; ADR 0013, ADR 0014): Recursive recovery must |

Residuals found by batch ST (2026-12-09), not yet ported:

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `ST-R1` | GitHub report-token row (`GitHubReportTokenSetting.svelte`, #1455) | Deferred (belongs with `RM-32`, batch RD: the row saves the token to the OS credential store and shows only whether one is stored; the shell has no GitHub-token report route to use it, and the store is the shared report backend's) | Settings has no "Issue Reports" token row | RM-32 ports the token route; the row stores, replaces and clears the token through it; T |
| `ST-R2` | Terminal line-editing shortcut rows (`TerminalShortcutSettings.svelte`) | Deferred (belongs with `RM-2`, batch TM: the rows configure the terminal's line-editing shortcuts, which the shell's terminal does not implement, so there is nothing for them to drive) | Settings has no terminal shortcut rows | RM-2 ports the shortcuts and these rows with them; T+R |
| `ST-R3` | Hacker theme font and breadcrumbs (`new-features.spec.ts` "hacker theme defines monospace font", "shows powerline breadcrumbs") | Deferred (a themes change: the shell draws and measures all UI text in one family, `UI_FONT`, set on the workspace root, menus, tab search and the Tiles label measurement; a theme's `--font-family` needs the tokens to carry a family and each of those to read it, with the layout sweep rerun, and the breadcrumb needs a powerline separator variant) | The hacker theme's colours apply; its monospace UI font and powerline separators do not | Theme tokens carry `--font-family`; hacker draws in its monospace family with powerline separators; T+P |
| `ST-R4` | Back/Forward history menu (`NavigationHistoryMenu.svelte`; the nav tooltips' " — right-click for history") | Deferred (a navigation feature outside this batch: the shell has no right-click history list on Back or Forward, so its tooltips leave out the suffix that advertises one; the nav bar and history belong to batch NV) | Right-clicking Back or Forward does nothing; tooltips omit the suffix | Right-click lists the pane's back/forward history and picks an entry; the tooltips gain the suffix; T |

### Batch DD: Drag and drop, clipboard and conflicts

Breadcrumb drop, drag carrier, Bin restore drags, cross-pane selection, conflict details, clipboard residuals. Items: 7 ledger, 0 polish/README/other, 21 scar. Default proof: **T+R**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:breadcrumb-drop` | `e2e/breadcrumb-drop.spec.ts` | Gap | No breadcrumb drop targets | Ported; T+R |
| `LB:clipboard-paste` | `e2e/clipboard-paste.spec.ts` | Partial | A copied image pastes as a file when the clipboard holds no files (tests/ui_clipboard.rs a_copied_image_pastes_as_a_file); no paste-text-as-file | Gaps in note Ported; T+R |
| `LB:conflict-dialog-details` | `e2e/conflict-dialog-details.spec.ts` | Partial | cut_paste_moves_and_conflicts_prompt; conflict dialog lacks file detail comparison | Gaps in note Ported; T+R |
| `LB:cross-pane-selection` | `e2e/cross-pane-selection.spec.ts` | Gap | Selection is per pane; no cross-pane combined selection | Ported; T+R |
| `LB:file-drag-carrier` | `e2e/file-drag-carrier.spec.ts` | Partial | Drag-out carries paths; carrier mechanics are WebView-specific | Gaps in note Ported; T+R |
| `LB:trash-drag-restore` | `e2e/trash-drag-restore.spec.ts` | Partial | Bin rows dropped on a folder in another pane restore there by ID, an occupied name is refused (ui_trash::dragging_bin_rows_onto_a_folder_restores_them_there); bookmarks take no drops yet | Gaps in note Ported; T+R |
| `LN:file-drag` | `e2e-tauri/specs/file-drag.spec.ts` | Partial | Drag to folders/panes and Miller entries/columns; no peek drop targets in the spec sense, no cancel-retry coverage | Gaps in note Ported; T+R |

Scar rows (21):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1100-wayland-drag-intent` | FEATURE-NOT-PORTED | dnd | GNOME Wayland drag intent needs a fresh source snapshot |
| `L:1704-native-drop-position-scale` | FEATURE-NOT-PORTED | dnd | #1704: native drag targets resolved at cursor ÷ scale on HiDPI displays |
| `L:1806-gtk-delayed-selection-ack` | UNCLEAR | dnd | Acknowledge GTK file data without another pointer motion |
| `L:29-drop-policy-differential` | UNCLEAR | dnd | #29: differential drop policy and gesture identity |
| `L:675-bookmark-file-drop-destination` | FEATURE-NOT-PORTED | dnd | Bookmark file-drop destinations |
| `L:722-clipboard-image-progress` | HONOURED-TESTED (batch IE) | clipboard | Clipboard-image paste must own its progress lifetime (#722) |
| `A:067` | FEATURE-NOT-PORTED | dnd | feat/drag-recent-bookmarks: Reuse existing Quick-Access drop target |
| `A:115` | FEATURE-NOT-PORTED | dnd | fix/breadcrumb-drop-move: Breadcrumb Drop Always Moves |
| `C:d9bb4389d` | FEATURE-NOT-PORTED | dnd | fix: native drop positions are CSS viewport pixels on every platform (#1704) (#1707) |
| `C:70f5c0b81` | HONOURED-TESTED (batch IE) | clipboard | fix: show immediate progress while pasting clipboard images (#722) (#961) |
| `C:703ec8222` | FEATURE-NOT-PORTED | dnd | fix: percent-encode GTK drag URIs (multi-folder DnD 'path not found') (#161) |
| `C:3036c54bb` | FEATURE-NOT-PORTED | dnd | fix: show not-allowed cursor when dragging Recent items outside Bookmarks |
| `C:c45ffa6ec` | FEATURE-NOT-PORTED | dnd | fix: restore drag-and-drop from Miller columns and Recent into Bookmarks on macOS |
| `C:503ba7e55` | FEATURE-NOT-PORTED | dnd | fix: drag-and-drop into bookmarks from Miller columns, Recent items, and file views on all platforms |
| `C:a191fe490` | FEATURE-NOT-PORTED | dnd | fix: drag and drop into bookmarks from all sources on all platforms |
| `C:f1576f961` | FEATURE-NOT-PORTED | dnd | fix: drag folders to bookmarks works again (#fix/drag-to-bookmarks) |
| `C:33343e527` | FEATURE-NOT-PORTED | dnd | fix: breadcrumb drop should move not copy (#fix/breadcrumb-drop-move) |
| `R:comp-25` | FEATURE-NOT-PORTED | dnd | Drag and drop: - Bookmarks have two drop surfaces: a specific `.bookmark-drop-target[data-path]` preserves boo |
| `R:domain-07` | FEATURE-NOT-PORTED | dnd | Bookmark drop feedback (#675): Bookmark feedback must state the action for the source kind: directory drags al |
| `R:nfd-01` | FEATURE-NOT-PORTED | dnd | Native file drag rules: GNOME Wayland native drags consume keyboard events in Mutter. In-app copy intent comes |
| `R:nfd-02` | FEATURE-NOT-PORTED | dnd | Native file drag rules: On Linux Tauri, JS never writes `file://` into `text/uri-list` (WebKitGTK 2.54.4+ omit |

### Batch DV: Details, List and Tiles view residuals

Columns, resolution, ghosting, list flow, tiles rename, layout stability. Items: 20 ledger, 3 polish/README/other, 7 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:details-column-separators` | `e2e/details-column-separators.spec.ts` | Partial | A 1px `--divider` hairline inset 20% at each column edge (it had zero height before: a percentage padding resolved against the column width; `header_separators_draw_a_hairline_at_each_column_edge`, headless-verified; pixel check pending); hover tint on the resize strip | Gaps in note Ported; T+P |
| `LB:details-opened-column` | `e2e/details-opened-column.spec.ts` | Partial | Hidden by default and toggled from the menu; opening fills the cell and saves the shared `open-history.json` (ui_details_metadata::opening_a_file_fills_its_date_opened_and_saves_the_history, a_failed_launch_records_no_open), sorting both ways (sorting_by_date_opened_keeps_never_opened_files_last); "survives reload" only through … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:details-resize-contract` | `e2e/details-resize-contract.spec.ts` | Partial | Column resize exists; blur/queued-sample drag contract unverified | Gaps in note Ported; T+P |
| `LB:details-resolution-focus` | `e2e/details-resolution-focus.spec.ts` | Partial | focusing_a_wide_grid_keeps_the_name_and_ring_in_view; cell text now comes from `explorer_platform::files::image_resolution` (`resolution_shows_the_image_header_size`) | Gaps in note Ported; T+P |
| `LB:details-resolution-scroll` | `e2e/details-resolution-scroll.spec.ts` | Partial | keyboard_moves_keep_the_grid_scrolled_sideways (horizontal offset kept across moves; a sideways wheel no longer scrolls rows vertically); resolution text blocked on #2023 | Gaps in note Ported; T+P |
| `LB:details-resolution-virtual-scroll` | `e2e/details-resolution-virtual-scroll.spec.ts` | Partial | keyboard_moves_keep_the_grid_scrolled_sideways (Ctrl+End/Ctrl+Home across a 300-row virtual list keep the offset); resolution text blocked on #2023 | Gaps in note Ported; T+P |
| `LB:details-sort-by-length` | `e2e/details-sort-by-length.spec.ts` | Partial | Header click and reverse, palette "Sort by Length", sort with the column hidden (ui_details_metadata::clicking_length_orders_rows_by_duration_and_again_reverses, sort_by_length_works_with_the_column_hidden); the per-folder sort does not persist across reloads (no sort does); the plugin case is N/A | Gaps in note Ported; T+P |
| `LB:empty-folder-markers` | `e2e/empty-folder-markers.spec.ts` | Partial | Empty folders are probed lazily as rows draw (listings carry no emptiness) and ghosted with hidden and cut entries in Details, List, Tiles and Miller (`hidden_empty_and_cut_entries_are_ghosted_in_every_view`, headless-verified; pixel check pending); Hide/Unhide work for the pane's own listing, and Toggle Manually Hidden Files … (full note in ledger) | Gaps in note Ported; T+P |
| `LB:empty-folder-move` | `e2e/empty-folder-move.spec.ts` | Partial | Dimming exists; marker clearing after move in all views unverified | Gaps in note Ported; T+P |
| `LB:filelist` | `e2e/filelist.spec.ts` | Partial | click_modifiers_toggle_and_extend_selection; no view-switch clipboard styling checks | Gaps in note Ported; T+P |
| `LB:inline-mutation-lifetime` | `e2e/inline-mutation-lifetime.spec.ts` | Partial | new_folder_and_new_file_shortcuts_create_on_enter; navigation-lifetime edge cases unverified | Gaps in note Ported; T+P |
| `LB:linked-folder-tile-size` | `e2e/linked-folder-tile-size.spec.ts` | Partial | Symlink indicator exists; tile-size icon parity unverified | Gaps in note Ported; T+P |
| `LB:list-column-flow` | `e2e/list-column-flow.spec.ts` | Partial | List is column-major with horizontal scroll; no windowing or wheel mapping | Gaps in note Ported; T+P |
| `LB:list-layout-stable` | `e2e/list-layout-stable.spec.ts` | Partial | List renders; rename layout-shift behaviour unverified | Gaps in note Ported; T+P |
| `LB:listing-revisions` | `e2e/listing-revisions.spec.ts` | Partial | watched_folder_refreshes_after_a_debounced_change; no revision metadata | Gaps in note Ported; T+P |
| `LB:palette-icon-view` | `e2e/palette-icon-view.spec.ts` | Partial | Tiles view via palette; no tile-size commands | Gaps in note Ported; T+P |
| `LB:rename-per-pane` | `e2e/rename-per-pane.spec.ts` | Partial | f2_renames_selecting_only_the_stem; same-folder-two-pane ownership unverified; the focused box is an exclusive field: Ctrl+T / Ctrl+W stay with it and the typed name commits (ui_workspace::window_shortcuts_in_the_rename_box_stay_with_it; a command it keeps is not recorded in the recent-actions trail either, a_command_kept_by_the_rename_box_is_not_recorded, batch ST review) | Gaps in note Ported; T+P |
| `LB:tiles-rename-no-shift` | `e2e/tiles-rename-no-shift.spec.ts` | Partial | Tiles view and rename exist; layout-shift check unverified | Gaps in note Ported; T+P |
| `LN:empty-folder-move` | `e2e-tauri/specs/empty-folder-move.spec.ts` | Partial | Empty-folder dimming exists; move cue refresh unverified | Gaps in note Ported; T+P |
| `LN:scaled-marquee` | `e2e-tauri/specs/scaled-marquee.spec.ts` | Partial | Hit testing uses painted window-pixel bounds, so app zoom needs no conversion (headless tests at 150%); no run under real compositor scaling | Gaps in note Ported; T+P |
| `PS-35c` | Details list (polish #35 notes) | Open | The horizontal scrollbar overlaps the last half row. | T+P |
| `RM-34` | Context menu (ledger context-menu section) | Open | Not offered: file views in the View section, List Columns and Tiles Icon Size submenus. | T+P |
| `DV-PR1-1` | List view in a short pane (found by batch PR1, `ui_preview::a_restored_tall_vertical_dock_leaves_a_usable_file_list_at_150_percent`) | Open | List's column flow keeps a 4-row floor (`domain::list_flow::rows_for_height`), so a pane shorter than four rows (a 600px vertical dock at 150% in a 900px window) overflows: rows sit below the pane with no vertical scroller and cannot be reached or clicked. The WebView flows at the measured height (its 4-row floor applies only before the first ResizeObserver delivery, #1388). The PR1 test checks Details and Tiles only. | List rows stay reachable in a pane of any height; add List to that test; T+P |

Scar rows (7):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:678-empty-folder-marker-invalidation` | FEATURE-NOT-PORTED | file-list-views | Empty-folder marker invalidation |
| `L:994-details-image-resolution` | FEATURE-NOT-PORTED | file-list-views | Details image resolution |
| `L:trace-31-cross-pane-selection` | UNCLEAR | selection | TraceExplorer #31: cross-pane selection without focus transfer |
| `L:trace-virtual-viewport` | UNCLEAR | file-list-views | Trace inspector and virtual viewport geometry |
| `A:181` | UNCLEAR | file-list-views | 2026-06-23 UI batch (rename box, auto-enter, SVG preview, frecency, history menu) |
| `C:b9b1da095` | FEATURE-NOT-PORTED | file-list-views | fix: clear stale empty-folder markers after moves (#678) |
| `R:comp-13` | FEATURE-NOT-PORTED | file-list-views | Details image metadata (#994): Resolution uses `files::image_resolution::get_image_resolution`, a header-only  |

### Batch DV2: Icons, sorting and Miller columns

Per-type and special-folder icons, sort commands, Miller mutations and menus. Items: 7 ledger, 3 polish/README/other, 0 scar. Default proof: **T+P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:default-file-icons` | `e2e/default-file-icons.spec.ts` | Gap | No icon picker or per-type file icons | Ported; T+P |
| `LB:html-document-icons` | `e2e/html-document-icons.spec.ts` | Gap | No per-type document icons | Ported; T+P |
| `LB:miller-columns-mutations` | `e2e/miller-columns-mutations.spec.ts` | Partial | A moved sibling leaves its source column at once (tests/ui_miller.rs drops_move_into_entries_and_column_folders, via drag). Column entries have no context menu, so Delete/Cut from one is not ported | Gaps in note Ported; T+P |
| `LB:sorting` | `e2e/sorting.spec.ts` | Partial | Name/Size/Modified header sort; no Type sort or palette sort commands | Gaps in note Ported; T+P |
| `LB:special-folder-badges` | `e2e/special-folder-badges.spec.ts` | Partial | Special folders carry their kind badge bottom-left in every view through the shared icon renderer (domain::special_folders badge geometry tests); clearance from the caret and the Git chip, and per-pack variants, unverified headlessly | Gaps in note Ported; T+P |
| `LB:special-folder-icons` | `e2e/special-folder-icons.spec.ts` | Partial | System-folder colours exist; no per-pack special-folder icons | Gaps in note Ported; T+P |
| `LB:special-folder-icons-everywhere` | `e2e/special-folder-icons-everywhere.spec.ts` | Partial | Home and system folders coloured; no pack-native special icons | Gaps in note Ported; T+P |
| `RM-17` | Miller (README not-ported) | Open | Context menu and keyboard focus on Miller column entries; with focus, Enter/Space on a Miller folder navigates without previewing (`preview-command.spec.ts`, moved here from LB:preview-command). | T+P |
| `RM-21` | Sorting (README not-ported) | Open | Every sort is session-only; the WebView persists per-folder sort. | T+P |
| `RM-24` | Icons (README not-ported) | Open | Icon packs. | T+P |

### Batch NV: Navigation, tabs, panes, address bar and zoom

Address bar, breadcrumbs, tabs, split panes, startup and launch. Items: 14 ledger, 5 polish/README/other, 8 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:address-bar` | `e2e/address-bar.spec.ts` | Partial | address_bar_navigates_to_a_typed_path; completion present; hiding the bar in Settings retires Ctrl+L (hiding_the_address_bar_retires_ctrl_l); no error state | Gaps in note Ported; T |
| `LB:address-bar-shortcuts` | `e2e/address-bar-shortcuts.spec.ts` | Partial | Ctrl+L and Ctrl+A editing work; address_bar_navigates_to_a_typed_path; Ctrl+T from field unverified | Gaps in note Ported; T |
| `LB:context-menu-zoom-placement` | `e2e/context-menu-zoom-placement.spec.ts` | Partial | Context menu and zoom exist; pointer-placement clamping at zoom unverified | Gaps in note Ported; T |
| `LB:navigation-hover-feedback` | `e2e/navigation-hover-feedback.spec.ts` | Partial | Breadcrumbs navigate; CSS hover settling not applicable | Gaps in note Ported; T |
| `LB:new-tab-preview` | `e2e/new-tab-preview.spec.ts` | Partial | #1729 hold while a listing is pending (unit test); Ctrl+T seeded-selection frames unverified | Gaps in note Ported; T |
| `LB:new-tab-selection` | `e2e/new-tab-selection.spec.ts` | Partial | tabs_open_close_and_reopen; per-frame selection retention unverified | Gaps in note Ported; T |
| `LB:pane-resize-lifetime` | `e2e/pane-resize-lifetime.spec.ts` | Partial | Resizable splits exist; ratio persistence unverified | Gaps in note Ported; T |
| `LB:pane-tabs` | `e2e/pane-tabs.spec.ts` | Partial | Tabs, panes, Ctrl+W order covered; no tab renaming | Gaps in note Ported; T |
| `LB:split-tab-title` | `e2e/split-tab-title.spec.ts` | Partial | Disambiguated titles; focus-following pane highlight unverified | Gaps in note Ported; T |
| `LB:tab-overflow` | `e2e/tab-overflow.spec.ts` | Partial | tests/ui_tabs.rs crowded_tabs_shrink_to_icons_and_keep_the_controls_reachable, tab_search_appears_only_once_tabs_crowd, an_overflowing_strip_reveals_the_active_tab_through_every_change, arrows_and_the_wheel_browse_tabs_without_activating_them, tab_search_filters_by_path_and_activates_an_offscreen_tab, … (full note in ledger) | Gaps in note Ported; T |
| `LB:tab-switch-retained` | `e2e/tab-switch-retained.spec.ts` | Partial | Tabs switch; scroll offset and row reuse retention unverified | Gaps in note Ported; T |
| `LB:tab-title-git-root-legacy-settings` | `e2e/tab-title-git-root-legacy-settings.spec.ts` | Gap | No git repo tab icon or settings migration | Ported; T |
| `LB:windows-fixes` | `e2e/windows-fixes.spec.ts` | Partial | Back/Forward exist; no history popup menu; List sort rule unverified | Gaps in note Ported; T |
| `LB:zoom-positioning` | `e2e/zoom-positioning.spec.ts` | Partial | Zoom exists; overlay positioning under zoom unverified | Gaps in note Ported; T |
| `PS-12b` | Tab menu (polish #12) | Open | The tab menu still uses gpui-component PopupMenu, not `FileMenu`; its geometry and type differ. | T |
| `PS-32` | Selection and focus (polish #32) | Open | Navigating to the folder already shown keeps its selection; the WebView reselects the first entry. | T |
| `PS-35a` | Split panes: navigation bar (polish #35 notes) | Open | Split panes share one navigation bar; the WebView has one per pane and hides its buttons per pane. | T |
| `PS-35b` | Split panes: active pane treatment (polish #35 notes) | Open | Active split pane glow, inactive pane 0.7 opacity and hover border are not drawn. | T |
| `PS-47` | Focus ring (polish #47) | Open | Behaviour for Tab into the list and a keyboard pane switch was not captured from the WebView. (The per-window modality half is done: 87b4462b5.) | T |

Scar rows (8):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1173-tab-switch-remount` | UNCLEAR | tabs-panes | Tab switches rebuilt the whole pane tree (#1173) |
| `L:1703-pane-continuity` | UNCLEAR | tabs-panes | 1703: pane continuity requires stable DOM ancestry |
| `A:077` | UNCLEAR | tabs-panes | fix/tab-flash-content: Tab Content Flash on New Tab |
| `C:c2802e606` | FEATURE-NOT-PORTED | tabs-panes | fix: enable git-root tab decoration by default — git icon on repo tabs (#471) |
| `C:ecf6c33c2` | FEATURE-NOT-PORTED | navigation-history | fix(explorer): up-one-level shouldn't auto-enter single subfolder |
| `C:3527762c7` | FEATURE-NOT-PORTED | navigation-history | fix(explorer): reword drive-removed message; skip auto-enter from breadcrumbs |
| `C:4ae846196` | FEATURE-NOT-PORTED | breadcrumbs-address | fix: breadcrumb drop always moves, never copies |
| `C:698b1f82b` | UNCLEAR | breadcrumbs-address | fix: hide nav icons when address bar space is limited (#fix/addressbar-responsive-icons) |

### Batch NV2: Sidebar, resize contracts and keyboard focus

Sidebar and panel resize, keyboard focus model, pane lifetime. Items: 4 ledger, 2 polish/README/other (incl. residual NV2-PR1-1), 9 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:panel-resize-contract` | `e2e/panel-resize-contract.spec.ts` | Partial | The sidebar's edge drags in design pixels at 100% and 150% and saves `sidebarWidth` on release, clamps to 180..400, and takes Left/Right/Home/End once focused without moving the file selection (`tests/ui_chrome.rs` `dragging_the_sidebar_edge_resizes_it_and_saves_the_width`, `the_sidebar_handle_resizes_from_the_keyboard`, … (full note in ledger) | Gaps in note Ported; T |
| `LB:resize-handle` | `e2e/resize-handle.spec.ts` | Partial | The sidebar's handle follows the contract: a 10px strip reaching 3px over the list (a press there resizes, not a marquee), a 1px divider at rest, a 3px accent bar after 250ms of hover or while dragged (`ui/sidebar/resize.rs`, `tests/ui_chrome.rs`). The preview, terminal and Miller handles still use gpui-kit's band | Gaps in note Ported; T |
| `LN:file-list-focus` | `e2e-tauri/specs/file-list-focus.spec.ts` | Partial | Keyboard navigation and F2 exist; DOM Tab focus model not applicable | Gaps in note Ported; T |
| `LN:pane-lifetime` | `e2e-tauri/specs/pane-lifetime.spec.ts` | Partial | Panes close/restore; SCM store and watch reclaim not applicable | Gaps in note Ported; T |
| `PS-31` | Sidebar resize handle (polish #31) | Open | The handle has no keyboard ring and no Tab stop (and no 250ms delay under keyboard focus). | T |
| `NV2-PR1-1` | Keyboard reach of resize separators (found by batch PR1 review) | Open | A press no longer focuses the preview dock's separator (WebView parity: `startResize` prevents the pointerdown's default, and headless Chromium and WebKit both leave focus where it was), so its arrow, Home and End steps are reachable only once the separator has a Tab stop, which the shell lacks (see PS-31). The sidebar handle still takes the keyboard on a press (`ui/sidebar/resize.rs`), so after a drag its arrows resize the sidebar instead of moving the selection. | Separators are Tab stops; a press focuses none of them; T |

Scar rows (9):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:797-keyboard-traversal` | UNCLEAR | keyboard-focus | 797 — Keyboard traversal: measure the ring the user sees |
| `C:9ca896d5f` | FEATURE-NOT-PORTED | sidebar-bookmarks | fix: discover and mount Linux removable volumes before opening Thunar (#726) |
| `C:ea256aafe` | FEATURE-NOT-PORTED | sidebar-bookmarks | fix: move files onto bookmarked folders (#676) |
| `C:bbff4cd1d` | FEATURE-NOT-PORTED | sidebar-bookmarks | fix: reload bookmark and folder-view config changes (#613) |
| `C:14c3e2162` | FEATURE-NOT-PORTED | other | fix: restore macOS support for set as desktop background |
| `C:93db9546b` | FEATURE-NOT-PORTED | other | fix: add macOS support for set as desktop background |
| `C:1ae317f46` | FEATURE-NOT-PORTED | other | fix: pass terminalApp setting from command palette, use open -a on macOS |
| `C:441c1658d` | FEATURE-NOT-PORTED | sidebar-bookmarks | fix: add native drop handler for drag-to-quick-access bookmarking |
| `R:comp-23` | FEATURE-NOT-PORTED | other | About command (#755): The About surface uses the existing `AppInfo` contract and `getAppInfo()` bridge (`get_a |

### Batch FO: File operations, jobs, trash and undo

Delete/restore, undo and redo, jobs panel, trash view, hostile names, cancellation. Items: 12 ledger, 2 polish/README/other, 15 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:compress-refresh` | `e2e/compress-refresh.spec.ts` | Partial | Compress and extract refresh the listing through the published affected folders (ui_workspace::compress_and_extract_run_over_the_platform_archive_engine); no cross-window refresh check | Gaps in note Ported; T |
| `LB:context-menu-actions` | `e2e/context-menu-actions.spec.ts` | Partial | Compress to ZIP, Extract Here (refuses to overwrite), Extract to Folder, Cancel from the jobs panel, Create Symlink, Set as Desktop Background and Hide/Unhide (ui_workspace: compress_and_extract_run_over_the_platform_archive_engine, a_cancelled_compression_leaves_nothing_and_says_so, create_symlink_links_the_entry_beside_it, … (full note in ledger) | Gaps in note Ported; T |
| `LB:delete-dialog-retained-tab` | `e2e/delete-dialog-retained-tab.spec.ts` | Partial | Delete dialog exists; hidden-tab ownership not covered | Gaps in note Ported; T |
| `LB:delete-restore` | `e2e/delete-restore.spec.ts` | Partial | Trash delete with confirm; no undo or restore UI | Gaps in note Ported; T |
| `LB:file-operations` | `e2e/file-operations.spec.ts` | Partial | Rename/copy/cut/delete covered by ui_workspace tests; no clipboard banner or undo | Gaps in note Ported; T |
| `LB:jobs-panel` | `e2e/jobs-panel.spec.ts` | Partial | "File Operations" after the 1.5 s gate with progress, Complete and Cancel (ui_history::a_long_copy_shows_in_the_jobs_panel_and_completes, cancelling_a_job_stops_the_copy); image jobs join it as "Background Operations" and package job costs show on completed rows (ui_image_jobs); Show image (reveal) not ported; layout invariants … (full note in ledger) | Gaps in note Ported; T |
| `LB:trash-view` | `e2e/trash-view.spec.ts` | Partial | In-pane Recycle Bin with origins, restore, refusal and confirmed purge (tests/ui_trash.rs); Details only (no List/Tiles), no Enter explanation for trashed folders | Gaps in note Ported; T |
| `LN:cross-device-move-history` | `e2e-tauri/specs/cross-device-move-history.spec.ts` | Partial | ui_history::a_move_across_filesystems_is_undone (a file to /dev/shm and back); the folder case is untested | Gaps in note Ported; T |
| `LN:file-batch-outcome` | `e2e-tauri/specs/file-batch-outcome.spec.ts` | Partial | Delete undo/redo through the platform (ui_history::undo_restores_a_trashed_file_and_redo_trashes_it_again); partial-failure batches and restores through missing parents are platform behaviour without a shell test | Gaps in note Ported; T |
| `LN:file-forward-history` | `e2e-tauri/specs/file-forward-history.spec.ts` | Partial | Forward operations reserve history and settle on the platform runtime even if their window closes (`model/mutations.rs`); ui_history::a_new_operation_discards_redo. Renderer-publication cases are N/A | Gaps in note Ported; T |
| `LN:hostile-filenames` | `e2e-tauri/specs/hostile-filenames.spec.ts` | Partial | Non-UTF-8 identity covered; quoted/emoji/URL-hostile names untested | Gaps in note Ported; T |
| `LN:session-cancellation` | `e2e-tauri/specs/session-cancellation.spec.ts` | Gap | No operation cancellation or jobs | Ported; T |
| `PS-49` | Menu actions (polish #49) | Open | The jobs panel has no Retry for archive jobs. | T |
| `RM-20` | Selection and history (README not-ported) | Open | Undo for archive operations. | T |

Scar rows (15):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1208-recycle-bin-hidden-extensions` | FEATURE-NOT-PORTED | trash | 1208: Recycle Bin display names are not restore filenames |
| `L:1746-rename-word-punctuation` | UNCLEAR | file-ops | #1746 Rename word movement stopped only at a few separators |
| `L:686-archive-admission-coverage` | FEATURE-NOT-PORTED | file-ops | 686 — Extending admission is mostly an inventory problem |
| `C:8aefcc39b` | UNCLEAR | file-ops | fix: rename word movement stops at every punctuation character (#1746) (#1761) |
| `C:ebd351f3f` | FEATURE-NOT-PORTED | trash | fix: restore Linux drag/drop and add Trash actions (#1218) |
| `C:3c1a121ad` | FEATURE-NOT-PORTED | trash | fix: open Linux recycle bin without trash URI (#673) |
| `C:cbfeb3b48` | FEATURE-NOT-PORTED | trash | fix: fall back when Linux Recycle Bin URI is unavailable (#662) |
| `C:f40004d61` | FEATURE-NOT-PORTED | file-ops | fix: pre-release security hardening residuals (#303) |
| `C:ba0bcff2b` | FEATURE-NOT-PORTED | file-ops | fix(security): harden ZIP extraction against symlink zip-slip and zip bombs |
| `C:8b8cb3cd5` | UNCLEAR | file-ops | fix: details view name overflow + custom word-nav in rename input |
| `R:state-09` | FEATURE-NOT-PORTED | trash | Watchers and listings: - The sidebar Recycle Bin opens the in-app `trash://` location (#863), served by the bu |
| `R:files-07` | FEATURE-NOT-PORTED | trash | Trash and Recycle Bin (ADR 0019): In-app `trash://` listing and restore: `src/lib/state/CLAUDE.md`. |
| `R:files-08` | FEATURE-NOT-PORTED | trash | Trash and Recycle Bin (ADR 0019): - The external Recycle Bin launch (Trash view → "Open in System File Manager |
| `R:files-09` | FEATURE-NOT-PORTED | trash | Trash and Recycle Bin (ADR 0019): - Do not use generic `gio open trash:///` or `xdg-open` on `Trash/files` as  |
| `R:files-10` | FEATURE-NOT-PORTED | trash | Trash and Recycle Bin (ADR 0019): Windows Recycle Bin inventory must read `System.FileName` (`PKEY_FileName`)  |

### Batch FO2: Recovery, listing and watcher lifetimes

File recovery, durable moves, listing errors, watch recovery and coalescing. Items: 14 ledger, 0 polish/README/other, 3 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:file-recovery` | `e2e/file-recovery.spec.ts` | Partial | Notice, dialog, Inspect and Restore over the platform runtime (ui_recovery::an_interrupted_replacement_is_listed_inspected_and_restored, the_palette_command_opens_file_recovery); no Retry button for a failed subscription (Refresh and the error show instead), no focus restoration after an action, widths unverified | Gaps in note Ported; T |
| `LB:file-recovery-edited-move` | `e2e/file-recovery-edited-move.spec.ts` | Gap | No file recovery | Ported; T |
| `LN:directory-identity` | `e2e-tauri/specs/directory-identity.spec.ts` | Partial | Wire-path identity covered; shared pane identity/watch registration not | Gaps in note Ported; T |
| `LN:directory-listing-errors` | `e2e-tauri/specs/directory-listing-errors.spec.ts` | Partial | "Unable to access folder" state with Go back; untested in GPUI suite | Gaps in note Ported; T |
| `LN:directory-listing-handoff` | `e2e-tauri/specs/directory-listing-handoff.spec.ts` | Partial | watched_folder_refreshes_after_a_debounced_change; first-scan handoff not covered | Gaps in note Ported; T |
| `LN:directory-watch-lifetime` | `e2e-tauri/specs/directory-watch-lifetime.spec.ts` | Partial | Directory watcher exists; lease reclamation across windows not applicable | Gaps in note Ported; T |
| `LN:directory-watch-recovery` | `e2e-tauri/specs/directory-watch-recovery.spec.ts` | Partial | Watcher refresh exists; recreated-directory reattach unverified | Gaps in note Ported; T |
| `LN:file-move-recovery` | `e2e-tauri/specs/file-move-recovery.spec.ts` | Partial | A multi-item move is one undo (ui_history::one_undo_reverts_a_multi_item_drop); durable move records need the opt-in `durable-recovery` feature, as in the app | Gaps in note Ported; T |
| `LN:file-recovery` | `e2e-tauri/specs/file-recovery.spec.ts` | Partial | Restore through the dialog (ui_recovery), conflict Cancel keeps the copied prefix undoable (ui_history::cancelling_at_a_conflict_keeps_the_prefix_undoable); renderer-channel cases are N/A; overwrite journaling needs `durable-recovery` | Gaps in note Ported; T |
| `LN:listener-races` | `e2e-tauri/specs/listener-races.spec.ts` | Partial | Large listing and Quick Open stream exist; IPC listener race n/a | Gaps in note Ported; T |
| `LN:local-mutation-lifetime` | `e2e-tauri/specs/local-mutation-lifetime.spec.ts` | Partial | Create/watch exist; navigation-lifetime of mutation unverified | Gaps in note Ported; T |
| `LN:move-retirement` | `e2e-tauri/specs/move-retirement.spec.ts` | Gap | Discard and Reclaim space exist in File recovery, but cross-volume durable move records need the opt-in `durable-recovery` feature; untested | Ported; T |
| `LN:search-watch-isolation` | `e2e-tauri/specs/search-watch-isolation.spec.ts` | Partial | Quick Open now covers its last searched root with `explorer_platform::files::search_watch::SearchCacheWatch` and releases it when another root is searched (`model::quick_open` coverage tests: an external change invalidates the cached listing; a retarget releases the old root); isolation from the directory watches under load is … (full note in ledger) | Gaps in note Ported; T |
| `LN:watcher-refresh-coalescing` | `e2e-tauri/specs/watcher-refresh-coalescing.spec.ts` | Partial | 150 ms debounce exists; slow-listing backoff untested | Gaps in note Ported; T |

Scar rows (3):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1416-large-folder-memory` | UNCLEAR | listing-backend | #1416 — large-folder memory: what the 2.37 GB was, and what held it |
| `L:1417-large-folder-pipeline` | UNCLEAR | listing-backend | #1417 — large-folder pipeline: where a 100k-500k open spent its time |
| `C:62370dd2b` | FEATURE-NOT-PORTED | undo-redo | fix: enable undo for cross-window drag-and-drop operations |

### Batch TM: Terminal

Terminal residuals: selection and copy, line editing, external terminal, drops, resize. Items: 2 ledger, 4 polish/README/other, 19 scar. Default proof: **T+R**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:terminal-resize-contract` | `e2e/terminal-resize-contract.spec.ts` | Partial | The top edge follows the pointer, commits terminalPanelHeight on release and the grid and PTY follow (ui_terminal::the_grid_fits_the_panel_and_the_shell_sees_the_size); turning the flag off ends the shell; keyboard resizing of the separator and zoom variants not ported | Gaps in note Ported; T+R |
| `LN:terminal-resize` | `e2e-tauri/specs/terminal-resize.spec.ts` | Partial | A drag resizes the grid and the PTY (stty size matches) with the shell usable afterwards; zoomed drags and keyboard resizing unverified | Gaps in note Ported; T+R |
| `RM-1` | Terminal (README not-ported) | Open | Text selection and copy in the terminal. | T+R |
| `RM-2` | Terminal (README not-ported) | Open | Line-editing shortcut settings. | T+R |
| `RM-3` | Terminal (README not-ported) | Open | External terminal app (Terminal Here with the panel off). | T+R |
| `RM-4` | Terminal (README not-ported) | Open | Dropping files onto the terminal. | T+R |

Scar rows (19):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `A:197` | FEATURE-NOT-PORTED | terminal | 2026-07-10 fix/terminal-shortcut-precedence (#249): app shortcuts died while terminal focused |
| `C:c9248d576` | FEATURE-NOT-PORTED | terminal | fix: quote PowerShell terminal paths verbatim (#1597) (#1912) |
| `C:a75672a26` | FEATURE-NOT-PORTED | terminal | fix: prune stale zsh shims and isolate PTY tests (#883) (#904) |
| `C:5cef5c6a4` | FEATURE-NOT-PORTED | terminal | fix: replace zsh shim files atomically instead of rebuilding the directory (#779) (#780) |
| `C:7a734c62e` | FEATURE-NOT-PORTED | terminal | fix: keep Alt+M T available from terminal focus (#618) |
| `C:6e9c930e1` | FEATURE-NOT-PORTED | terminal | fix: let terminal apps own non-core keybindings (#583) |
| `C:1a526c2e2` | FEATURE-NOT-PORTED | terminal | fix: terminal keeps primary-modifier clipboard combos on mac (#403) |
| `C:6ee2fdb60` | FEATURE-NOT-PORTED | terminal | fix: terminal cd sync speaks the spawned shell's dialect (#409, #418) |
| `C:8ab1d9886` | FEATURE-NOT-PORTED | terminal | fix: spawn wsl.exe for terminals opened in WSL folders on Windows (#378) |
| `C:261efaed0` | FEATURE-NOT-PORTED | terminal | fix: terminal-focused Ctrl+C copies selection, Ctrl+V pastes into shell (#374) |
| `C:72eb4bab6` | FEATURE-NOT-PORTED | terminal | fix: count injected terminal cds so stale echoes can't drag tabs (#364) |
| `C:305772604` | FEATURE-NOT-PORTED | terminal | fix: terminal cwd sync no longer races fast tab switches (#266) |
| `C:c2c582d3d` | FEATURE-NOT-PORTED | terminal | fix: app-bound Ctrl shortcuts win over the shell in the terminal (#260) |
| `C:cdc1655ac` | FEATURE-NOT-PORTED | terminal | fix: app shortcuts take precedence over the shell while terminal focused (#249) |
| `C:d61d9c11b` | FEATURE-NOT-PORTED | terminal | fix: Alt+M T toggles the integrated terminal instead of only opening it (#250) |
| `C:b7e53d755` | FEATURE-NOT-PORTED | terminal | fix: terminal opened blank when the prompt raced listener registration (#201) |
| `C:044673a8f` | FEATURE-NOT-PORTED | terminal | fix: terminal/plugin hardening batch (#154) |
| `C:304b53b65` | FEATURE-NOT-PORTED | terminal | fix: Windows cd sync sent a corrupting Ctrl+U prefix (#150) |
| `C:175b99bcb` | FEATURE-NOT-PORTED | terminal | fix: fix alt+m t terminal shortcut printing garbage (#fix/terminal-shortcut-garbage) |

### Batch PL: Plugins, AI and extensions

Plugin icons and Details columns, AI-generated columns, plugin system residuals, AI presentation. Items: 5 ledger, 0 polish/README/other, 13 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:ai-context-menu` | `e2e/ai-context-menu.spec.ts` | Partial | The `AI ›` row opens a submenu (hover, click, Right; Left/Escape close it) holding Suggest rename…, Suggest destination…, Edit with Nano Banana (one raster image) and Upscale Image (one JPG/PNG/WebP), none at the top level, closed on reopen (ui_plugins::ai_actions_share_one_submenu_and_none_sit_at_the_top_level, … (full note in ledger) | Gaps in note Ported; T |
| `LB:ai-generated-column` | `e2e/ai-generated-column.spec.ts` | Gap | No AI columns: the folder-agent service (`ai_agent_run`) is not wired and the Details view has no plugin column provider | Ported; T |
| `LB:native-ai-presentation` | `e2e/native-ai-presentation.spec.ts` | Partial | Durable package jobs from the shared bridge (snapshot, `plugin-jobs:changed`) merge under the host's revision rules: a recovering job shows "Recovering original operation" without a bar, Cancel waits for the bridge and reads "· cancellation requested", a forged owner or a stale update changes nothing, Complete lands, a refused … (full note in ledger) | Gaps in note Ported; T |
| `LB:plugin-file-icons-columns` | `e2e/plugin-file-icons-columns.spec.ts` | Gap | The contribution registry has no icon or Details-column kinds yet; the demo's `demo://` provider is not ported | Ported; T |
| `LB:plugin-system` | `e2e/plugin-system.spec.ts` | Partial | Enabling the demo offers Demo: Hello and Demo: Greet Selection, disabling removes them (ui_plugins::enabling_the_demo_offers_its_command_and_menu_item_and_disabling_removes_them); Install Plugin… opens the picker (ui_plugins_dialog::install_plugin_picks_a_package_file_and_lists_it), but a picker failure shows in the dialog, not … (full note in ledger) | Gaps in note Ported; T |

Scar rows (13):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1172-process-custody-inference` | FEATURE-NOT-PORTED | plugins | Process custody must be explicit, never inferred from unreleased admissions |
| `L:881-plugin-move-ordered-session` | FEATURE-NOT-PORTED | plugins | #881: Plugin moves must preserve admission and worker cancellation |
| `L:ai-ops-auto-settle-review` | FEATURE-NOT-PORTED | ai | Automatic AI settlement must reconcile custody before releasing claims |
| `L:ai-ops-bound-spool-sweep` | FEATURE-NOT-PORTED | ai | Acquisition release cancels a pending bound host spool |
| `L:ai-ops-custody-tenth-review` | FEATURE-NOT-PORTED | ai | AI custody must follow OS completion and artifact authority |
| `L:ai-ops-durable-completion-ordering` | FEATURE-NOT-PORTED | ai | AI success commits through the sealed completion sidecar |
| `L:ai-ops-released-preparation-settlement` | FEATURE-NOT-PORTED | ai | Released preparation custody does not settle presentation |
| `L:trace-32-image-estimates` | FEATURE-NOT-PORTED | plugins | TraceExplorer #32: image timing cohorts |
| `L:view-eligibility-barrier-lifetimes` | FEATURE-NOT-PORTED | plugins | File-view eligibility barrier lifetimes |
| `C:3a9d03de7` | FEATURE-NOT-PORTED | plugins | fix: host.process.run never infers operation custody (#1172) (#1177) |
| `C:6958d3d3d` | FEATURE-NOT-PORTED | ai | fix: move Create Theme from Image into AI submenu (#1041) |
| `C:6732c4e8f` | FEATURE-NOT-PORTED | plugins | fix: fullscreen for plugin Preview target images (#1033) (#1034) |
| `R:comp-19` | FEATURE-NOT-PORTED | ai | Overlays, menus and dialogs: - The Theme from Image context-menu action also belongs in that shared AI submenu |

### Batch RD: Reports, diagnostics, crash and updater

Report Issue residuals, slow-load diagnostics, crash notice, and the auto-updater. Items: 10 ledger, 5 polish/README/other, 15 scar. Default proof: **T**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:auto-update` | `e2e/auto-update.spec.ts` | Gap | No updater | Ported; T |
| `LB:bug-report` | `e2e/bug-report.spec.ts` | Partial | Report Issue (Alt+I, palette) over the platform `user_report` with this shell's version, through a recording sender in tests (tests/ui_report.rs): bug/feature, title-only reports, optimistic close with the "Submitting report…" progress toast that other toasts never replace and that retires before the outcome … (full note in ledger) | Gaps in note Ported; T |
| `LB:crash-notice` | `e2e/crash-notice.spec.ts` | Partial | The shell records panics into its own crash folder (`model/crash.rs`, `explorer_platform::crash_report`) and offers the newest unseen report once in the CrashNotice banner (`a_crash_report_is_offered_once_in_the_notice_banner`, headless-verified; pixel check pending); Report… opens Report Issue with the crash attached and the … (full note in ledger) | Gaps in note Ported; T |
| `LB:report-fallback-opacity` | `e2e/report-fallback-opacity.spec.ts` | Partial | Toasts are painted on the solid window background (`ui/workspace/notices.rs`), so the fallback toast is opaque by construction; pixel check pending | Gaps in note Ported; T |
| `LB:report-trails` | `e2e/report-trails.spec.ts` | Partial | Recent errors are previewed, off on every open, sent only when ticked as exactly the previewed text, and not offered for a feature (ui_report::recent_errors_are_opt_in_and_sent_as_previewed); the app installs the platform's `RingLog`, so lines are redacted (home as ~). Recent actions: commands (by WebView id) and navigations … (full note in ledger) | Gaps in note Ported; T |
| `LB:slow-load-diagnostics` | `e2e/slow-load-diagnostics.spec.ts` | Gap | Report Issue exists, but the shell has no slow-load watchdog or report formatter (`domain/load-diagnostics.ts`), so no slow-load section | Ported; T |
| `LB:update-notice` | `e2e/update-notice.spec.ts` | Gap | No updater | Ported; T |
| `LB:update-notice-theme` | `e2e/update-notice-theme.spec.ts` | Gap | No updater | Ported; T |
| `LB:user-report-draft-persistence` | `e2e/user-report-draft-persistence.spec.ts` | Partial | A pending report is sent once and a newer draft survives it, on disk (ui_report::a_pending_report_is_sent_once_and_a_newer_draft_survives_it), text survives a restart until sent (the_text_survives_a_restart_until_it_is_sent), failures keep text and attachments (a_video_survives_a_failed_report_and_is_sent_on_retry); the draft … (full note in ledger) | Gaps in note Ported; T |
| `LB:user-report-video` | `e2e/user-report-video.spec.ts` | Partial | A picked video survives close and a failed report and is sent on retry (ui_report::a_video_survives_a_failed_report_and_is_sent_on_retry); size limits explained locally (domain::user_report tests). A copied video attaches through the platform's clipboard routing (ui_report::a_copied_video_attaches_from_the_clipboard_and_is_sent) | Gaps in note Ported; T |
| `PS-14b` | Toasts: links (polish #14) | Open | Toast links (clickable issue link in the report success toast). | T |
| `PS-14c` | Update notice (polish #14) | Open | The update notice toast; this shell has no release channel. | T |
| `PS-50` | Report attachments (polish #50) | Open | The dialog does not re-probe the clipboard while it stays open (the WebView probes on open too). | T |
| `RM-32` | Reports (README not-ported) | Open | GitHub-token route and Open Logs Folder. | T |
| `RM-33` | Reports (README not-ported) | Open | Image thumbnails in the attachment list. | T |
| `RD-R1` | App log file (`tauri_plugin_log`, `<app log dir>/tauri-explorer.log`) | Open | Found in batch W2 (2026-12-09): the GPUI shell has no persistent log. Its only logger is the in-memory Report Issue ring, installed inside `ui::run`, so early messages (the single-instance stuck-owner error) reach stderr only, and nothing survives for Report Issue, crash notices or slow-load diagnostics after exit. Port the WebView's log file: same directory, rotation and levels as the app's `tauri_plugin_log` setup, installed before anything logs; the ring keeps chaining. | Log file written from process start; T |

Scar rows (15):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1059-report-video-attachments` | FEATURE-NOT-PORTED | reports-diagnostics | 1059-report-video-attachments.md |
| `L:497-preview-navigation-diagnostics` | FEATURE-NOT-PORTED | reports-diagnostics | Preview and navigation diagnostics |
| `L:595-remove-recent-logs-from-user-reports` | FEATURE-NOT-PORTED | reports-diagnostics | #595 — "Recent logs" made every in-app report worse |
| `L:596-in-flight-report-toast` | FEATURE-NOT-PORTED | reports-diagnostics | #596 — an optimistic close needs an in-flight signal |
| `L:661-user-report-draft-persistence` | FEATURE-NOT-PORTED | reports-diagnostics | Keep unsent report text outside the dialog |
| `L:851-pending-report-draft-ownership` | FEATURE-NOT-PORTED | reports-diagnostics | Report submission outlives the dialog |
| `C:1becff3b2` | FEATURE-NOT-PORTED | reports-diagnostics | fix: allow videos in issue report attachments (#1074) |
| `C:7167ded7a` | FEATURE-NOT-PORTED | reports-diagnostics | fix: preserve report submission and draft ownership (#852) |
| `C:a96550529` | FEATURE-NOT-PORTED | reports-diagnostics | fix: persist unsent report text (#663) |
| `C:d4520600a` | FEATURE-NOT-PORTED | reports-diagnostics | fix: keep the in-flight report toast from being displaced or overlapped (#596) |
| `C:e33d92462` | FEATURE-NOT-PORTED | reports-diagnostics | fix: announce an in-flight issue report with a toast (#596) |
| `C:2442dadd9` | FEATURE-NOT-PORTED | reports-diagnostics | fix: drop the "Recent logs" section from in-app issue reports (#595) |
| `C:3823962ef` | FEATURE-NOT-PORTED | reports-diagnostics | fix: upload report images through gh-image (#587) |
| `C:ade07b3ca` | FEATURE-NOT-PORTED | reports-diagnostics | fix(security): host-pin open_external_url and randomize AI job temp dirs |
| `R:tauri-04` | FEATURE-NOT-PORTED | reports-diagnostics | Unclean-exit marker (`session_marker.rs`, #1686): Every orderly exit path must run `release_process_resources` |

### Batch OS: OS integration: volumes, Google Drive, Open with, macOS

Removable volumes, Google Drive, Recycle Bin launch, Open with, platform specifics. Items: 9 ledger, 0 polish/README/other, 16 scar. Default proof: **T+R**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:file-picker` | `e2e/file-picker.spec.ts` | Gap | No file picker mode | Ported; T+R |
| `LB:gdrive-folder-icon` | `e2e/gdrive-folder-icon.spec.ts` | Gap | No Google Drive support | Ported; T+R |
| `LB:google-drive-sidebar` | `e2e/google-drive-sidebar.spec.ts` | Partial | Cloud & Remote lists the GVfs/rclone Google Drive on every platform with the Google mark (`cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark`, #2056); the spec's refresh/reload cases are unverified here | Gaps in note Ported; T+R |
| `LB:linux-removable-volumes` | `e2e/linux-removable-volumes.spec.ts` | Partial | Removable Drives listed; no mount/unmount or polkit flow | Gaps in note Ported; T+R |
| `LB:linux-volume-review-evidence` | `e2e/linux-volume-review-evidence.spec.ts` | Partial | Removable Drives listed; no mount flow or UDisks handling | Gaps in note Ported; T+R |
| `LB:open-with` | `e2e/open-with.spec.ts` | Partial | The WebView's chooser over the platform's catalogue: lists, keyboard, Cancel, list/launch failures, empty catalogue, disabled with a reason for folders and multiple files, input kept during a launch, a late catalogue reopens nothing (tests/ui_open_with.rs); zoom/theme/narrow geometry pending visual check | Gaps in note Ported; T+R |
| `LB:recycle-bin-feedback` | `e2e/recycle-bin-feedback.spec.ts` | Partial | Recycle Bin opens trash dir; no distinct icon or launcher-failure toast | Gaps in note Ported; T+R |
| `LN:linux-trash-opener` | `e2e-tauri/specs/linux-trash-opener.spec.ts` | Partial | Recycle Bin opens trash dir; opener fallbacks not covered | Gaps in note Ported; T+R |
| `LN:open-with` | `e2e-tauri/specs/open-with.spec.ts` | Partial | Cancel launches nothing and a deleted file reports its error (tests/ui_open_with.rs); the real launch receipt and association checks need a real launch, which headless tests never do | Gaps in note Ported; T+R |

Scar rows (16):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1441-macos-wallpaper-all-spaces` | FEATURE-NOT-PORTED | macos | #1441 — macOS "Set as Wallpaper" on every display and Space |
| `L:1660-udisks-auth-message` | FEATURE-NOT-PORTED | linux-desktop-integration | #1660 — "can't mount external hdd": UDisks `NotAuthorizedCanObtain` |
| `L:1731-macos-wallpaper-all-spaces` | FEATURE-NOT-PORTED | macos | #1731 — Set as Wallpaper on macOS 26 (Tahoe) displays and Spaces |
| `L:1733-macos-vibrancy-material` | FEATURE-NOT-PORTED | macos | macOS vibrancy: material, every window, and a theme tint (#1733) |
| `L:1995-portal-login-deadlock` | FEATURE-NOT-PORTED | linux-desktop-integration | Portal backend must own its name before GTK starts |
| `L:677-linux-unmounted-volumes` | FEATURE-NOT-PORTED | linux-desktop-integration | Linux removable volumes before mounting (#677) |
| `L:888-linux-volume-dbus-subscription` | FEATURE-NOT-PORTED | linux-desktop-integration | Subscribe to UDisks2 once; do not reconnect per poll (#888) |
| `A:093` | FEATURE-NOT-PORTED | linux-desktop-integration | fix/hyprpaper-fill-mode: Hyprpaper Wallpaper Fit Mode |
| `C:03c98b5ed` | FEATURE-NOT-PORTED | linux-desktop-integration | fix: portal-login-deadlock — own the FileChooser bus name before GTK starts (#1995) (#1997) |
| `C:9274a0284` | FEATURE-NOT-PORTED | linux-desktop-integration | fix: explain UDisks polkit refusals when mounting a drive (#1660) (#1822) |
| `C:3abf67bda` | FEATURE-NOT-PORTED | macos | fix: re-land Set as Wallpaper on macOS 26 displays and Spaces (#1731) (#1782) |
| `C:2b6288874` | FEATURE-NOT-PORTED | macos | fix: Set as Wallpaper reaches macOS 26 displays and Spaces (#1731) (#1745) |
| `C:bc54a2cf3` | FEATURE-NOT-PORTED | macos | fix: macOS Set as Wallpaper reaches every display and Space (#1441) (#1442) |
| `C:5be3712e8` | FEATURE-NOT-PORTED | linux-desktop-integration | fix: use fill fit_mode for hyprpaper wallpaper (#fix/hyprpaper-fill-mode) |
| `C:bbe1ee481` | FEATURE-NOT-PORTED | linux-desktop-integration | fix: suppress hyprpaper stdout/stderr when restarting |
| `C:da3141f5f` | FEATURE-NOT-PORTED | linux-desktop-integration | fix: restart hyprpaper instead of IPC for reliable wallpaper changes |

### Batch WP: Windows, WSL and path portability

Scar rows for Windows, WSL and non-UTF-8 paths (the shell is unverified on Windows). Items: 0 ledger, 0 polish/README/other, 27 scar. Default proof: **T+R**.

Scar rows (27):

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:480-slow-mount-git-repo-probes` | FEATURE-NOT-PORTED | wsl-windows-paths | Issue 480: Keep optional Git folder decoration off slow listings |
| `L:793-windows-directory-reopen-fat32` | FEATURE-NOT-PORTED | wsl-windows-paths | #793: reopening a Windows directory must not depend on file IDs |
| `L:799-windows-native-identity` | FEATURE-NOT-PORTED | wsl-windows-paths | 799 — Directory spellings converge before listing and watch ownership |
| `A:001` | FEATURE-NOT-PORTED | wsl-windows-paths | 2026-07-18 fix/touro-usb-hdd-removable: external USB hard drives report DriveType 3 (fixed), not 2 (#430) |
| `A:002` | FEATURE-NOT-PORTED | wsl-windows-paths | 2026-07-18 fix/wsl-git-badge-delegation: delegate ALL git over `\\wsl.localhost` to native git; never open lib |
| `A:005` | FEATURE-NOT-PORTED | wsl-windows-paths | 2026-07-17 fix/quickfind-wsl-deep-folders: `wsl.exe -- cmd` runs through the distro user's login shell |
| `A:009` | FEATURE-NOT-PORTED | wsl-windows-paths | 2026-07-13 fix/windows-git-panel-no-changes: never raw-compare pane paths against git2 paths |
| `A:070` | FEATURE-NOT-PORTED | wsl-windows-paths | fix/normalize-bare-drive-letter: Drive root must carry a separator |
| `C:00a02b13f` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: classify USB hard drives as removable, not fixed (#430) |
| `C:c98441bad` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: quickfind WSL deep folders - use wsl.exe --exec for find delegation (#423) |
| `C:f79c12042` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: Quick Open delegates WSL UNC walks to the distro's find (#414) |
| `C:6d8ead01f` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): allow deleting files on WSL/UNC paths |
| `C:aebf309f7` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): standardize path separators to fix Ctrl+P duplicates |
| `C:ed335689d` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): batch of explorer UX fixes |
| `C:ba7810715` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): suppress console windows from drive enumeration |
| `C:8f9e017a0` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): address feedback — terminal cwd, fullscreen zoom, folder-in-icon, audio thumbs, miller hidden, G |
| `C:7e8f89040` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): hide system folders by default + preview on removable/Google Drive/WSL |
| `C:b76e26494` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): suppress console-window flash from spawned CLI processes |
| `C:11ce212e4` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): manual hide failed due to mixed path separators |
| `C:51b75c1af` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows dnd): separator-agnostic path equality for no-op drops |
| `C:03cea04e8` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): resolve deferred Windows issues + marquee zoom offset |
| `C:de435b529` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): UNC paths now drag through the plugin |
| `C:00579f8f7` | FEATURE-NOT-PORTED | wsl-windows-paths | fix(windows): engage native OLE drag and avoid UNC-path panics |
| `C:834237fa4` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: handle UNC paths in breadcrumb/parent-path navigation |
| `C:51d4a6e47` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: normalize bare drive letters in address bar (#33) |
| `C:84ae52ca6` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: show home icon and resolve "Root" button on Windows paths |
| `C:8e8b3d6e7` | FEATURE-NOT-PORTED | wsl-windows-paths | fix: handle Windows drive-letter paths in breadcrumb navigation |

### Batch PX: Polish residuals and the pixel-check pass

Typography tracking, backdrop blur, scrollbars everywhere, every "pixel check pending" claim, and polish-spec residuals with no feature home. Items: 1 ledger, 10 polish/README/other, 0 scar. Default proof: **P**.

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `LB:themed-scrollbars` | `e2e/themed-scrollbars.spec.ts` | Partial | The thin pill scrollbar (`ui/scrollbar.rs`, spec § 12) sits on the file lists, palette, Quick Open, Search in Files, Settings, keybinding editor and cheatsheet (`every_scroller_carries_the_thin_scrollbar`, headless-verified; pixel check pending); peek cards and panels, Miller columns, the sidebar and the preview have none; no … (full note in ledger) | Gaps in note Ported; P |
| `PS-2` | Typeface and header tracking (spec s12) (polish #2, #4) | Open | GPUI has no letter-spacing: the -0.01em body and 0.04em header tracking is absent. Needs gpui text-style support or an upstream patch. | P |
| `PS-12a` | Context menu (spec s10) (polish #12) | Open | The reveal wipe is not drawn. | P |
| `PS-15` | Dialog chrome (spec s11) (polish #15) | Open | Item PARTIAL: no backdrop blur (GPUI has no element backdrop filter). Decide: native blur path, or accept as N/A with a stated reason. | P |
| `PS-23` | Scrollbars (spec s12) (polish #23) | Open | Thin pill scrollbar missing on peek cards and panels, Miller columns, the sidebar and the preview; the "scroller hovered" thumb state. | P |
| `PS-35d` | Measurement callbacks (polish #35 notes) | Open | Pane viewport and Details header measurement callbacks still call `window.refresh()` mid-frame, which GPUI ignores; the navigation bar and breadcrumbs schedule the redraw after the frame, the others do not. | P |
| `PX-1` | `e2e/single-tab-window-controls.spec.ts` (ledger Ported, pixel pending) | Ported, pixel check pending | Window controls beside a single tab; headless-verified only. | P |
| `PX-2` | `e2e/user-report-small-window.spec.ts` (ledger Ported, pixel pending) | Ported, pixel check pending | Report dialog header and footer inside 480x360 at 125%; headless-verified only. | P |
| `PX-3` | Tab fillets, hover pill, title fade (polish batch D) | Ported, pixel check pending | Batch D tab strip (fillets, inset hover pill, 16px title fade) is headless-verified; pixel check pending. | P |
| `PX-4` | Context menu icons and column chooser (polish batch D / #12) | Ported, pixel check pending | 16px stroke icons on every item and the `.column-menu` style; pixel check pending. | P |
| `PX-5` | Window controls under server decorations (polish batch D / #1) | Ported, pixel check pending | `window_controls_draw_under_server_decorations`; pixel check pending on Hyprland. | P |

Pixel-harness residuals found 2026-12-09 (run `2026-12-09-203053`, theme rapture, after batches SC, GG3 and SC2):

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `PX-H1` | Git status chip placement (Details, SCM-scene file list) | Partial (pixel-checked 2026-12-09, run `2026-12-09-211548`: Details, SCM file list and Tiles match; List does not, see `PX-H7`) | WebView right-aligns the U/M chip at the end of the name cell (just before Resolution); GPUI draws it straight after the name. Check List and Tiles too (`FileItem`/`FileRow` CSS) **Port:** Details: the name takes the cell's spare width (`.name-text {flex:1}`) and the chip ends the cell with its 8px margin (`.git-indicator {margin-right:8px}`), unless a peek button follows the name; List keeps the chip right after the name (`ListView.svelte`, already so); Tiles: chip at top 5 / right 7 from the border box (CSS 4px / 6px from the padding box, inside the 1px border; was 4 / 4). Test `ui_git::the_git_chip_sits_where_each_view_puts_it`. Not done: List's name-to-chip gap is the cell's 10px where `.list-item` uses 8px (not measured in the harness run). | Matches in all three views; T+P |
| `PX-H2` | Tiles label line breaking | Partial (pixel-checked 2026-12-09, run `2026-12-09-211548`: `narrow-tiles` and `images-tiles` break as the WebView does; `main-tiles` still differs: GPUI "Photograph\|y Archive…", "Empty\|folder", "word_count\|s.rs", "An even\|longer…", "landscape\|pg" where the WebView has "Photography\|Archive…", "Empty folder", "word_counts\|.rs", "An even\|longer fold…", "landscape.j\|g". GPUI's usable line is a few px narrower than Chrome's at that track width, or its shaped width is wider; the WebView label is `.name-tiles {width:100%; word-break: break-word; overflow-wrap: break-word; padding-top:1px}` in `EntryNameLabel.svelte`. Measure both widths before changing the rule) | GPUI breaks inside words ("Photograph\|y Archive…", "word_count\|s.rs"); the WebView keeps "Photography" whole and breaks "word_counts\|.rs" at the dot. Label width or break rule differs (`.tile-name` CSS: `overflow-wrap`/`word-break`, line clamp) **Port:** `domain::tile_label` lays the two lines out as the WebView does (break after space/hyphen, a word moves whole unless wider than a line, then breaks at the overflowing character; the clamp keeps the natural second line and the ellipsis trims it: "planning…", "longer fold…"), measured by shaping the name in Inter 13px at the tile's label width (tile track less 2x inset). Tests: `tile_label` unit tests (9), `ui_workspace::tile_labels_break_where_the_webview_breaks_them`, `tile_labels_wrap_to_two_lines_inside_their_tile`. Risk: "Photography" fits the Small label by under 1px in the WebView; the shaped width here must agree with Chrome's to keep it whole (pixel check decides). | Same breaks for the fixture names; T+P |
| `PX-H3` | SCM Commit button disabled look | Ported (pixel-checked 2026-12-09, run `2026-12-09-211548`) | With an empty message both apps disable Commit (`canCommitScm`), but the WebView's disabled button stays bright (`ScmCommitPanel.svelte` `.commit-btn:disabled`) while GPUI's is much dimmer **Port:** CSS `opacity: .4` fades the button as one group: the fill is accent 40% over the pane and the label is text-on-accent 40% over the pane (dark navy on rapture, readable). GPUI's `opacity` faded the label over the already faded fill. `ThemeTokens::disabled_commit_button` gives both colours, drawn opaque; tests `theme::a_disabled_commit_button_keeps_its_labels_contrast_with_its_fill`, `ui_scm::the_disabled_commit_button_fades_fill_and_label_as_one_group`. The pane colour behind is `card` over `background` (as the tab strip uses). | Disabled colours from the CSS; T+P |
| `PX-H4` | SCM message box height | Ported (pixel-checked 2026-12-09, run `2026-12-09-211548`; the WebView textarea's WebKit scrollbar is GG3-3's note) | The sidebar SCM message box is about one line taller in GPUI than in the WebView at the same zoom **Port:** The message box itself was already 52px (both apps, ~72px at 140%); the harness crop shows the gap came from above: the Tree/List toggle took the body's 1.5 line height (22.5px) where a `<button>` has `line-height: normal` (19px), pushing the box and everything below ~2px down. The textarea's text was also 14px (its default size) not 13px and sat 8px right / ~8px low (its built-in padding stacked on the box's). Fixed: toggle line height 13px, textarea sized 13px with the box padding reduced to 2px / 4px. Test `ui_scm::the_commit_panel_header_and_message_box_match_the_css_heights` (100% and 140%). The Filter files input has the same oversize text/padding (not in this batch). | Height from the CSS; bounds test; T+P |
| `PX-H5` | Filter files input text and padding | Open | Reported by the PX-H agent: the sidebar Filter files input has the same oversize text and stacked padding PX-H4 fixed in the SCM message box (default 14px text, built-in padding on top of the box's). Port as PX-H4: 13px text, box padding from the CSS | Height and text box from the CSS; T+P |
| `PX-H6` | Tiles vertical offset | Open | Reported by the PX-H agent: GPUI tiles sit about 3px higher than the WebView's in the tiles scenes. Measure the grid's top padding and the tile border box against `TilesView`/`FileItem` CSS | Same tile origin; T+P |
| `PX-H7` | List git chip placement | Open | Pixel check (run `2026-12-09-211548`, `git-status-list`): the WebView List puts the U/M chip at the end of the column cell (right-aligned), GPUI draws it straight after the name. PX-H1's note that List keeps the chip after the name (`ListView.svelte`) was wrong. Read `ListView.svelte`/`FileItem` list CSS for the chip's alignment and the name-to-chip gap (8px vs GPUI's 10px) | Chip where the WebView puts it; T+P |
| `PX-H8` | List row content x offset | Open | Pixel check (run `2026-12-09-211548`, `git-status-list`): GPUI's List icon and name start about 8px (design) further right than the WebView's, selected row included | Same x for icon and name; T+P |
| `PX-H9` | Sidebar drive name truncation | Open | Pixel check (run `2026-12-09-222847`, `islands-narrow`): with a "Not mounted" label, the WebView truncates a long drive name ("PROMETHE…") to leave the label its room; GPUI draws the full name. Read the Removable Drives row CSS (name `min-width:0`/ellipsis, label `flex-shrink:0`) | Same truncation; T+P |
| `PX-H10` | Details rows vertical offset (islands) | Open | Pixel check (run `2026-12-09-222847`, `islands-narrow`): GPUI's first Details row sits about 3px lower than the WebView's (header height or list top padding). Also seen in the SCM file list (run `2026-12-10-024338`, scenes `scm`, `scm-not-repo`) and the file-list rows of the docked preview scenes (run `2026-12-10-025427`). Check with `PX-H6` (tiles about 3px off): one shared cause is likely | Same row y; T+P |
| `PX-H11` | Sidebar row drift at 150% zoom | Open | Pixel check (run `2026-12-10-025427`, `preview-bottom-zoom150`): GPUI's sidebar rows drift about +1px each against the WebView at 150% zoom, so by Recycle Bin the sidebar is about 22px lower; at 100% they match. Look for a rounded row height or gap (design vs physical pixels) | Same row y at 150%; T+P |
| `PX-H12` | Preview info labels column (Top/Bottom docks) | Open | Pixel check (run `2026-12-10-025427`, `preview-bottom-zoom150`, also `preview-bottom`, `preview-top`): in a bottom or top dock the WebView sets the info block's labels (Size, Modified) in their own column, well left of the right-aligned values; GPUI sets each label tight against its value. Read the vertical-dock info grid CSS | Same label and value columns; T+P |
| `PX-H13` | Markdown task-list checkbox | Open | Pixel check (run `2026-12-10-025427`, `preview-bottom`, `preview-bottom-zoom150`): the WebView draws a checked box as a muted grey box with a check; GPUI draws a filled accent (cyan) box. Read the Markdown task-list input CSS | Same checked-box colours; T+P |
| `PX-H14` | Type badge wrapping at the minimum right dock | Open | Pixel check (run `2026-12-10-024338`, `preview-right-minimum-zoom150`): at the 160px minimum right dock the WebView wraps the type badge ("MARKDOWN DOCUMENT") onto two lines inside the pane; GPUI keeps one line. Let the badge wrap within the pane | Same badge lines; T+P |
| `PX-H15` | SCM Filter files input | Open | Pixel check (run `2026-12-10-024338`, `scm`): GPUI's placeholder font is larger and the field taller and brighter than the WebView's. Same family as `PX-H5` (size, padding, border and fill from the CSS) | Same height, text and fill; T+P |
| `PX-H16` | Git graph in a narrow window: column overflow model | Open | Pixel check (run 2026-12-10-054442, `git-graph-narrow`, 0.722): the WebView keeps the table's column widths and scrolls it sideways (horizontal scrollbar, Date clipped at the edge); GPUI shrinks the Message column so Author and Date fit. Port the WebView's minimum table width and horizontal scroll | Same |
| `PX-H17` | Git graph column menu: anchor and initial focus | Open | Pixel check (run 2026-12-10-054442, `git-graph-column-menu`): the WebView opens the header menu anchored left of the pointer (its left edge about 130px further left at the same click) with its first item (Author) focused; GPUI opens it at the pointer with no item focused. Match the anchor rule and the initial keyboard focus | Same |

### Batch RN2: Reopened N/A rows (maintainer decision 2026-12-09)

The SUSPICIOUS rows of the section 6 audit, reopened for full feature parity. Each ports the user-visible behaviour its WebView spec protects (focus order, focus traps, modal ownership, motion, outlines, perf budgets), not the DOM mechanism. Items: 14. Default proof: **T** (+P where visible).

| ID | Spec / ref | Status | Current note | Done when |
|---|---|---|---|---|
| `RN-3` | `e2e/file-list-backward-focus.spec.ts` (ledger N/A audit) | Open | Shift+Tab out of the list is real behaviour; see PS-47. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-4` | `e2e/file-list-focus.spec.ts` (ledger N/A audit) | Open | the native keyboard contract is covered, but Tab into/out of the list is not captured (see PS-47). | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-5` | `e2e/git-graph-detail-layout.spec.ts` (ledger N/A audit) | Open | the native detail panel is a different layout (bottom panel vs inline details); a user-visible divergence that needs an accepted reason. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-6` | `e2e/icon-shadow-filter.spec.ts` (ledger N/A audit) | Open | icon drop shadow is visible; check the native icons draw it. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-7` | `e2e/keyboard-traversal.spec.ts` (ledger N/A audit) | Open | Tab order across regions is real behaviour (accessibility); the native shell needs its own tab-order contract. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-8` | `e2e/modal-focus-trap.spec.ts` (ledger N/A audit) | Open | a native modal must also trap focus; needs a test of its own. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-9` | `e2e/modal-hidden-tab-ownership.spec.ts` (ledger N/A audit) | Open | which tab owns a modal is user-visible (delete dialog row `delete-dialog-retained-tab` is Partial for the same reason). | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-10` | `e2e/modal-opening.spec.ts` (ledger N/A audit) | Open | entrance animation is visible motion; accept or build. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-11` | `e2e/pane-creation-motion.spec.ts` (ledger N/A audit) | Open | animated pane reveal is visible motion; accept or build. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-12` | `e2e/pane-dialogs.spec.ts` (ledger N/A audit) | Open | dialog lifetime per pane is user-visible (closing a pane must close its dialog). | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-13` | `e2e/performance.spec.ts` (ledger N/A audit) | Open | startup and render budgets still matter; track as a native perf budget (ADR 0032 gates), not as N/A. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-14` | `e2e/tab-outline-matrix-compact.spec.ts` (ledger N/A audit) | Open | the same matrix for Compact; reopen with Batch L if the native tab outline varies per layout. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-15` | `e2e/tab-outline-matrix-default.spec.ts` (ledger N/A audit) | Open | the default outline is native (tab fillets exist); keep N/A only if the fillet tests cover the matrix cases. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |
| `RN-16` | `e2e/tab-outline-matrix-ledger.spec.ts` (ledger N/A audit) | Open | the same matrix for Hairline Ledger; reopen with Batch L. | Native behaviour matching the spec's user-visible outcome; T (+P for visible motion/outline) |

## 4. Test-hardening batches (HONOURED-UNTESTED scar rows)

The code honours each rule, but no test would catch a regression. Done means a named test that fails if the rule is broken, then the scar ledger row moves to HONOURED-TESTED in the same commit. A rule found broken while writing the test is a defect: fix it and say so.

### Batch T1 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `C:beeb9d157` | HONOURED-UNTESTED | clipboard | fix(clipboard): await native copy before closing menu |
| `L:927-wayland-cut-per-write-identity` | HONOURED-UNTESTED | clipboard | #927 — Wayland Cut needs per-write identity, not matching bytes |
| `A:061` | HONOURED-UNTESTED | dnd | fix/reenable-native-drag-drop: External drops need Tauri's native handler |
| `A:123` | HONOURED-UNTESTED | dnd | fix/multi-file-drag-drop: Multi-File Drag and Drop |
| `A:148` | HONOURED-UNTESTED | dnd | tauri-gkwz: Can't Drag Folders in Tiles View |
| `A:196` | HONOURED-UNTESTED | dnd | 2026-07-10 fix/drag-hover-folder-blink (#242): drop-target highlight blinked during hover |
| `A:200` | HONOURED-UNTESTED | dnd | 2026-07-10 fix/multi-file-dnd (#253): multi-file drag arrived as one concatenated path |
| `C:781670d86` | HONOURED-UNTESTED | dnd | fix: suppress drop-target highlight when dragging to same folder |
| `C:a2d7f5d3a` | HONOURED-UNTESTED | dnd | fix: fix multi-file drag and drop (#fix/multi-file-drag-drop) |
| `C:bd4ada48b` | HONOURED-UNTESTED | dnd | fix(views): double-drop, rename guards, progressive rendering, view parity |
| `A:146` | HONOURED-UNTESTED | file-list-views | tauri-8ytw / tauri-j9aa: Context Menu Not Appearing on Second Click / Missing for Files |
| `A:210` | HONOURED-UNTESTED | file-list-views | chore/file-list-scroll-jank-investigation (#469): residual scroll jank = Details view rendered EVERY row (virt |
| `C:0feffaecc` | HONOURED-UNTESTED | file-list-views | fix: Details view scroll jank — flex min-height:auto defeated virtualization, all rows rendered (#469) |
| `C:57b78535b` | HONOURED-UNTESTED | file-list-views | fix: label every media-thumbnail extension as media (#1597) (#1908) |
| `C:6949f9ac6` | HONOURED-UNTESTED | file-list-views | fix: correct context menu position with CSS zoom and viewport clamping |
| `C:9ce5e90bc` | HONOURED-UNTESTED | file-list-views | fix bugs |
| `L:1597-media-extension-tables` | HONOURED-UNTESTED | file-list-views | Media extension tables disagreed (#1597) |
| `L:821-html-web-document-icon` | HONOURED-UNTESTED | file-list-views | HTML web-document icons |
| `R:comp-03` | HONOURED-UNTESTED | file-list-views | File-list views and panes: - Keep high-frequency hover feedback on file entries, sidebar navigation, and tabs  |
| `C:4422cd756` | HONOURED-UNTESTED | marquee | fix: remove 32px marquee boundary in list/tiles views |
| `L:1387-marquee-drag-end-initial-time` | HONOURED-UNTESTED | marquee | #1387 — first clicks after page load read as a marquee drag release |
| `R:comp-09` | HONOURED-UNTESTED | marquee | File-list views and panes: - The marquee band is five container-sized layers that only ever change `transform` |
| `A:086` | HONOURED-UNTESTED | miller-columns | feat/miller-arrow-nav: Miller View Arrow Key Navigation |

### Batch T2 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `C:6e7012013` | HONOURED-UNTESTED | miller-columns | fix: arrow select-first works with miller view (#fix/arrow-select-first-v2) |
| `C:04b784b31` | HONOURED-UNTESTED | selection | fix: remove slow-click-to-rename behavior (#fix/disable-slow-click-rename) |
| `C:218f24210` | HONOURED-UNTESTED | selection | fix: use tick + rAF for type-ahead scroll timing |
| `R:comp-06` | HONOURED-UNTESTED | selection | File-list views and panes: - ExplorerPane owns window-level file-list shortcuts, but FileList owns each virtua |
| `A:007` | HONOURED-UNTESTED | file-ops | 2026-07-14 fix/copy-paste-snappier: never gate an operation's start on its progress-bar prerequisites |
| `A:044` | HONOURED-UNTESTED | file-ops | fix/delete-confirm-reads-cleared-dialog-state (#80): Fire-and-forget needs captured args |
| `A:045` | HONOURED-UNTESTED | file-ops | fix/delete-modal-lingers-move-progress-to-toast: Confirm closes the modal, work runs in background |
| `A:079` | HONOURED-UNTESTED | file-ops | fix/disable-slow-click-rename: Remove Slow-Click-to-Rename |
| `A:088` | HONOURED-UNTESTED | file-ops | fix/new-folder-empty-dir: New Folder in Empty Directory |
| `A:136` | HONOURED-UNTESTED | file-ops | tauri-qz5t: Copy/Paste Folder with Files Not Working |
| `A:151` | HONOURED-UNTESTED | file-ops | Mock `create_directory` Missing Duplicate Check |
| `A:175` | HONOURED-UNTESTED | file-ops | fix/context-menu-close-on-cut-copy: Context menu not closing after Cut/Copy |
| `C:1d503adc1` | HONOURED-UNTESTED | file-ops | fix: directory-into-itself guard fails closed when canonicalization fails |
| `C:44d53520e` | HONOURED-UNTESTED | file-ops | fix: bind permanent deletion to the selected object (#739) (#762) |
| `C:48a999321` | HONOURED-UNTESTED | file-ops | fix: pass entries to confirmDelete after dialog closes |
| `C:48ea0feac` | HONOURED-UNTESTED | file-ops | fix: inline new-folder editor renders inside the virtual list (#257) |
| `C:4d9895cc3` | HONOURED-UNTESTED | file-ops | fix: allow new folder creation in empty directories (#fix/new-folder-empty-dir) |
| `C:644c8390e` | HONOURED-UNTESTED | file-ops | fix: convert blocking Rust commands to async to prevent UI freezes (#fix/blocking-rust-commands) |
| `C:7fb49e5f0` | HONOURED-UNTESTED | file-ops | fix: add inline rename to list and tiles views |
| `C:9294fd112` | HONOURED-UNTESTED | file-ops | fix: inline rename is pane-owned, so other panes never cancel it (#1960) (#1962) |
| `C:a7a5bdc13` | HONOURED-UNTESTED | file-ops | fix: delete confirmation is pane-owned, so it never opens in a hidden tab (#1956) (#1958) |
| `C:b9765cd60` | HONOURED-UNTESTED | file-ops | fix: Use content_only mode for recursive directory copy/move |
| `C:f47f110a1` | HONOURED-UNTESTED | file-ops | fix: dismiss delete modal immediately, move progress to toast |

### Batch T3 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1594-symlink-into-own-target` | HONOURED-UNTESTED | file-ops | Moving a symlink into its own target is not "into itself" (#1594) |
| `L:1956-delete-dialog-per-pane` | HONOURED-UNTESTED | file-ops | #1956 — Delete confirmation opened in a hidden tab and soft-locked all shortcuts |
| `L:1960-rename-per-pane` | HONOURED-UNTESTED | file-ops | #1960 — Inline rename was window-global and matched by path in every pane |
| `L:739-permanent-delete-identity` | HONOURED-UNTESTED | file-ops | #739 — permanent deletion must bind to the selected object |
| `C:23cb322ef` | HONOURED-UNTESTED | listing-backend | fix: windows-directory-reopen-by-id fails on FAT32 volumes (#1181) |
| `C:c52d99173` | HONOURED-UNTESTED | trash | fix: call the trash "Recycle Bin" on Windows (#1919) (#1928) |
| `L:1919-recycle-bin-label` | HONOURED-UNTESTED | trash | #1919 — "Trash" shown on Windows instead of "Recycle Bin" |
| `L:660-linux-recycle-bin-launcher-fallback` | HONOURED-UNTESTED | trash | Linux Recycle Bin launcher fallback |
| `L:757-linux-trash-directory-terminal-handler` | HONOURED-UNTESTED | trash | Linux Trash can open a terminal through the directory MIME default (#757) |
| `C:6f8b86fde` | HONOURED-UNTESTED | undo-redo | fix: share entry admission with native rename inverses (#751) |
| `C:db0bf7ac5` | HONOURED-UNTESTED | undo-redo | fix: admit exact native Trash Undo and Redo effects (#750) |
| `L:740-inverse-trash-admission` | HONOURED-UNTESTED | undo-redo | #740: Native history ownership does not exclude filesystem mutations |
| `L:749-inverse-rename-admission` | HONOURED-UNTESTED | undo-redo | #749: Rename history needs filesystem admission too |
| `A:046` | HONOURED-UNTESTED | watcher-refresh | fix/cut-indicator-persists-after-cross-tab-paste: Refresh broadcasts must reach inactive tabs |
| `A:149` | HONOURED-UNTESTED | watcher-refresh | tauri-nweq: Cross-Window Drag Doesn't Refresh Source Window |
| `C:1b8c576d0` | HONOURED-UNTESTED | watcher-refresh | fix: avoid UI flash on refresh when nothing changed |
| `C:882263e1c` | HONOURED-UNTESTED | watcher-refresh | fix: isolate recursive search watches from navigation; release v1.11.6 (#1028) |
| `C:b8a536be2` | HONOURED-UNTESTED | watcher-refresh | fix: quick-open-watch-navigation-stall — directories can remain Loading for ~30 seconds (#1157) |
| `L:1028-recursive-watch-navigation-isolation` | HONOURED-UNTESTED | watcher-refresh | Recursive search watching must not own the navigation lock (#1028) |
| `L:1593-watcher-debounce-starvation` | HONOURED-UNTESTED | watcher-refresh | Watcher debounce needs a maximum wait (#1593) |
| `R:state-07` | HONOURED-UNTESTED | watcher-refresh | Watchers and listings: - Watcher callbacks are delayed work: capture the explorer path when queuing a refresh  |
| `C:1a1503a20` | HONOURED-UNTESTED | folder-peek | fix: seamless selected tab and grid-sized tiles in Tiles peek panels (#1294) (#1296) |
| `C:5ea389e46` | HONOURED-UNTESTED | folder-peek | fix: add hover navigation to caretless folder peeks (#1316) (#1321) |

### Batch T4 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `L:1240-folder-peek-list` | HONOURED-UNTESTED | folder-peek | List cards (#1240, folder peek phase 3) |
| `L:1294-tiles-peek-tab-and-tile-size` | HONOURED-UNTESTED | folder-peek | #1294 Tiles Folder Peek: seamless selected tab, grid-sized panel tiles |
| `L:1316-caretless-folder-open` | HONOURED-UNTESTED | folder-peek | #1316 — Mouse navigation with peek carets hidden |
| `L:1323-permanent-peek-drop` | HONOURED-UNTESTED | folder-peek | Permanent peek drop destinations |
| `L:1330-list-peek-lineage` | HONOURED-UNTESTED | folder-peek | List peek lineage |
| `A:202` | HONOURED-UNTESTED | git-graph | fix/git-graph-refresh-and-remotes (#432): Graph refresh race, F5 ownership, remote checkout |
| `A:219` | HONOURED-UNTESTED | git-graph | fix/500 long changed-file names: `word-break: break-all` is not a truncation strategy, and `flex-shrink` weigh |
| `C:9e95a6f6a` | HONOURED-UNTESTED | themes-zoom | fix: theme Git repository badge colour (#646) |
| `A:062` | HONOURED-UNTESTED | breadcrumbs-address | fix/address-bar-hides-nav-buttons: Hide the whole navigation bar, not just the address portion |
| `C:178784539` | HONOURED-UNTESTED | breadcrumbs-address | fix: address bar autocomplete shows only folders (#fix/addressbar-folder-only) |
| `C:280173c3b` | HONOURED-UNTESTED | breadcrumbs-address | fix: auto-select first suggestion in address bar autocomplete |
| `C:652c88d0b` | HONOURED-UNTESTED | breadcrumbs-address | fix: hide nav buttons when address bar is hidden (#37 follow-up) |
| `L:711-address-bar-enter-prefers-typed-path` | HONOURED-UNTESTED | breadcrumbs-address | 711: Enter must confirm the typed address-bar path |
| `A:091` | HONOURED-UNTESTED | keyboard-focus | fix/chord-key-leak: Chord Suffix Keys Leaking to Type-Ahead |
| `A:137` | HONOURED-UNTESTED | keyboard-focus | tauri-6yzm / tauri-o5ny: Paste Duplicates 3 Times |
| `A:152` | HONOURED-UNTESTED | keyboard-focus | Enter Key Leaking Through Modal Dialogs to Global Command Handler |
| `C:0fb88710d` | HONOURED-UNTESTED | keyboard-focus | fix: a window Modal in a hidden tab never owns input (#1959) (#1961) |
| `C:29091632a` | HONOURED-UNTESTED | keyboard-focus | fix: ignore keyboard events from inputs in ExplorerPane handler |
| `C:31fa14a9f` | HONOURED-UNTESTED | keyboard-focus | fix: window shortcuts from text fields and Option+punctuation on macOS (#1741) |
| `C:76ceaea96` | HONOURED-UNTESTED | keyboard-focus | fix: PageUp/Down skips file nav when any modifier held, add Ctrl+PgUp/Down bindings |
| `C:909e1528c` | HONOURED-UNTESTED | keyboard-focus | fix: close context menu after Cut/Copy actions |
| `C:a3d087e8d` | HONOURED-UNTESTED | keyboard-focus | fix: prevent type-ahead from hijacking keystrokes during inline rename |
| `C:e925fe206` | HONOURED-UNTESTED | keyboard-focus | fix: prevent chord suffix keys from triggering type-ahead navigation (#fix/chord-key-leak) |

### Batch T5 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `C:ed8b42f8e` | HONOURED-UNTESTED | keyboard-focus | fix: focus selected item after navigation for arrow key support |
| `C:ffbe23a46` | HONOURED-UNTESTED | keyboard-focus | fix: ArrowLeft goes up even in empty folders in miller+details (#fix/arrow-select-first-v2) |
| `L:1730-field-shortcuts` | HONOURED-UNTESTED | keyboard-focus | #1730 — Window shortcuts from text fields; Option+punctuation on macOS |
| `L:1959-modal-hidden-tab-ownership` | HONOURED-UNTESTED | keyboard-focus | #1959 — A window Modal inside a hidden tab owned input and locked every shortcut |
| `L:29-pane-dialog-lifetimes` | HONOURED-UNTESTED | keyboard-focus | TraceExplorer #29: pane dialog lifetime and input ownership |
| `L:624-file-list-boundary-shortcuts` | HONOURED-UNTESTED | keyboard-focus | #624: Boundary shortcuts must own selection and virtualization together |
| `C:f08a28e79` | HONOURED-UNTESTED | navigation-history | fix: change empty folder button from "Go up" to "Go back" |
| `C:57613bf34` | HONOURED-UNTESTED | other | fix: no panics on poisoned mutexes (#110) |
| `A:017` | HONOURED-UNTESTED | sidebar-bookmarks | fix/sidebar-ux-polish (#101): Sidebar toggle, activity bar removal, X button styling |
| `A:052` | HONOURED-UNTESTED | sidebar-bookmarks | fix/sidebar-removable-drives-update-on-eject: Watch the mount-base, not just poll |
| `C:7f11b38d6` | HONOURED-UNTESTED | sidebar-bookmarks | fix: include recycle bin in sidebar (#616) |
| `C:a44bdfc30` | HONOURED-UNTESTED | sidebar-bookmarks | fix: refresh drives sidebar on mount-base fs events |
| `C:c0ea4a86a` | HONOURED-UNTESTED | sidebar-bookmarks | fix: enumerate Linux removable drives from mount table (#630) |
| `L:546-linux-mount-table-drive-enumeration` | HONOURED-UNTESTED | sidebar-bookmarks | Linux mount-table drive enumeration (#546) |
| `R:files-11` | HONOURED-UNTESTED | sidebar-bookmarks | Linux volumes (#677, #888; ADR 0025): Linux removable-volume discovery combines a single mount-table snapshot  |
| `C:3c3860740` | HONOURED-UNTESTED | tabs-panes | fix: refresh inactive-tab explorers on directory-changed |
| `C:4c7370e92` | HONOURED-UNTESTED | tabs-panes | fix: split panes shrink to fit; the workspace never scrolls (#2005) (#2006) |
| `C:e3b736a5e` | HONOURED-UNTESTED | tabs-panes | fix: clicking a pane no longer scrolls an overflowing workspace (#1983) (#1984) |
| `L:1729-new-tab-selection-flash` | HONOURED-UNTESTED | tabs-panes | #1729 — Ctrl+T dropped the selection highlight and preview for a frame |
| `L:1983-pane-click-reveal-scroll` | HONOURED-UNTESTED | tabs-panes | #1983 — clicking a pane scrolled an overflowing workspace |
| `L:2005-split-panes-shrink-to-fit` | HONOURED-UNTESTED | tabs-panes | #2005 — Split panes shrink to fit; the workspace never scrolls |
| `A:071` | HONOURED-UNTESTED | linux-desktop-integration | feat/sidebar-removable-drives: Platform-specific volume enumeration |
| `C:e2ed5bb44` | HONOURED-UNTESTED | linux-desktop-integration | fix: resolve correct xdg handler for files by extension, not content |

### Batch T6 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `C:377cdd833` | HONOURED-UNTESTED | ai | fix: security audit Tier 2 — nano-banana injection surface, asset denies, plugin docs (#209) |
| `C:7ae5a921f` | HONOURED-UNTESTED | plugins | fix: apply pending plugin queue when profile ownership is acquired late (#1528) (#1540) |
| `C:e1d4b8ad3` | HONOURED-UNTESTED | plugins | fix(plugins): release profile ownership with inherited descriptors (#1037) (#1038) |
| `C:f57df1adb` | HONOURED-UNTESTED | plugins | fix: plugin enable/disable race leaving a disabled plugin active (#151) |
| `L:1037-plugin-profile-lock-release` | HONOURED-UNTESTED | plugins | Plugin profile ownership must release the lock explicitly |
| `L:1433-plugin-profile-owner` | HONOURED-UNTESTED | plugins | Naming the plugin profile owner |
| `L:1528-pending-plugin-queue-late-ownership` | HONOURED-UNTESTED | plugins | Queued plugin installs wait for ownership, not for startup |
| `A:048` | HONOURED-UNTESTED | preview | fix/cached-previews-update-when-file-changes: Bust mtime through both layers |
| `C:3ebfba579` | HONOURED-UNTESTED | preview | fix: virtualize the Preview pane folder list for huge folders (#1040) (#1043) |
| `L:1040-preview-large-folder-lag` | HONOURED-UNTESTED | preview | #1040 — Previewing a huge folder lagged the UI |
| `L:1332-html-preview` | HONOURED-TESTED | preview | HTML preview needs a document boundary |
| `R:comp-32` | HONOURED-UNTESTED | preview | Previews: HTML previews use a sandboxed `srcdoc` iframe in `HtmlPreview.svelte`, with no script or same-origin |
| `R:state-14` | HONOURED-UNTESTED | preview | Previews: Preview file-kind precedence lives only in `domain/preview-kind.ts`. File loaders, image holds/cache |
| `A:025` | HONOURED-UNTESTED | thumbnails | fix/thumbnails-reload-on-folder-change (#90): Watcher-triggered thumbnail reload |
| `A:135` | HONOURED-UNTESTED | thumbnails | tauri-1rzt: Laggy Image Previews |
| `C:2390084e4` | HONOURED-UNTESTED | thumbnails | fix: set mutation cooldown before async backend calls to prevent thumbnail reload on Linux |
| `C:91d49e193` | HONOURED-UNTESTED | thumbnails | fix: suppress watcher refresh after local mutations to prevent thumbnail reload (#90) |
| `C:d66fce459` | HONOURED-UNTESTED | thumbnails | fix: loaded thumbnails survive layout shifts; remounts hydrate from cache (#247, #248) |
| `C:1bc42db42` | HONOURED-UNTESTED | git-status | fix: git status loading flag stays set until all pane fetches settle |
| `C:35c642de2` | HONOURED-UNTESTED | git-status | fix: delegate all WSL git to native git, dedup fetches, hold loading state (#425, #426) |
| `L:426-git-status-cancellation` | HONOURED-UNTESTED | git-status | Issue 426: cancelling abandoned Git status scans |
| `A:019` | HONOURED-UNTESTED | scm | feat/git-scm-tree-depth-lines (#97): SCM tree view depth guides and folder actions |
| `A:030` | HONOURED-UNTESTED | scm | fix/disable-git-source-control-option (#92): Fully disable git SCM |

### Batch T7 (23 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `A:038` | HONOURED-UNTESTED | scm | feat/scm-commit-button-enabled-with-empty-message (#79): Affordance follow-up |
| `C:1d76df8bd` | HONOURED-UNTESTED | scm | fix: prevent stale watcher refresh from overwriting SCM state on navigation |
| `C:399f18757` | HONOURED-UNTESTED | scm | fix: audit-frontend-batch frontend leads (#1823) (#1828) |
| `C:97e3383cc` | HONOURED-UNTESTED | scm | fix(git-graph): un-defeatable in-flight commit guard + stale count on partial stage (#466) |
| `C:a51964d28` | HONOURED-UNTESTED | scm | fix: add stopPropagation to SCM commit Enter handler |
| `L:1823-audit-frontend-batch` | HONOURED-UNTESTED | scm | #1823 audit-frontend-batch |
| `C:5ed3e1224` | HONOURED-UNTESTED | content-search | fix: Eliminate content search lag with virtual scrolling and time-based batching |
| `C:75a4b74d7` | HONOURED-UNTESTED | content-search | fix: suppress autocomplete pill on content search inputs |
| `A:035` | HONOURED-UNTESTED | keybindings | refactor/scm-as-its-own-activity-bar-panel-under-alt-m-g (#74): Two new chorded view-focus commands |
| `C:08e3d437d` | HONOURED-UNTESTED | keybindings | fix: Capture keyboard events during shortcut recording |
| `C:1ac6b0172` | HONOURED-UNTESTED | keybindings | fix: change Ctrl+M chords back to Alt+M (#fix/revert-chord-prefix) |
| `C:57d91c031` | HONOURED-UNTESTED | keybindings | fix: directional pane split defaults move to Cmd/Super+Alt+P/L/;/' (#239) |
| `C:5ce57099c` | HONOURED-UNTESTED | keybindings | fix: migrate obsolete sidebar chord without losing rebindings (#1309, #1310) (#1313) |
| `C:d2e47c3bf` | HONOURED-UNTESTED | keybindings | fix: show effective navigation shortcuts in tooltips (#997) |
| `C:fdf7d29b2` | HONOURED-UNTESTED | keybindings | fix: Super+Alt pane-split hotkeys work on Linux/WebKitGTK (#244) |
| `L:1174-keydown-availability-cost` | HONOURED-UNTESTED | keybindings | Keydown routing must match keys before evaluating availability (#1174) |
| `L:1309-legacy-sidebar-binding` | HONOURED-UNTESTED | keybindings | #1309 — Old Files Sidebar binding conflicts with Terminal |
| `L:848-navigation-shortcut-tooltips` | HONOURED-UNTESTED | keybindings | Navigation shortcut tooltips must use effective bindings |
| `R:comp-20` | HONOURED-UNTESTED | keybindings | Overlays, menus and dialogs: - Shortcut hints in command-owned UI must come from `getCommandShortcut(commandId |
| `A:050` | HONOURED-UNTESTED | palette-commands | feat/command-palette-sort-modifiers: piggyback existing toggle semantics |
| `A:191` | HONOURED-UNTESTED | palette-commands | 2026-07-10 fix/command-palette-lag (#234): palette felt ~150ms slow to open |
| `C:5892db517` | HONOURED-UNTESTED | palette-commands | fix: separate file and background context menus |
| `C:9482140ed` | HONOURED-UNTESTED | palette-commands | fix: prevent spurious selection jump in QuickOpen/CommandPalette on open |

### Batch T8 (24 rows)

| Scar row | Status | Feature | Rule or fix |
|---|---|---|---|
| `A:004` | HONOURED-UNTESTED | quick-open | 2026-07-18 fix/quickfind-deferred-exact-match: penalties must not apply to exact matches |
| `A:072` | HONOURED-UNTESTED | quick-open | fix/quickopen-hover-selection: Don't let initial hover override keyboard selection |
| `C:3da123d53` | HONOURED-UNTESTED | quick-open | fix: add safety cap for non-streaming search, keep streaming uncapped |
| `C:411486345` | HONOURED-UNTESTED | quick-open | fix: exempt exact name matches from the quickfind deferred penalty (#427) |
| `C:55913e428` | HONOURED-UNTESTED | quick-open | fix: QuickOpen/CommandPalette mouseMoved guard fails on macOS |
| `C:68973e310` | HONOURED-UNTESTED | quick-open | fix: remove arbitrary walk entry limit from search |
| `C:6a9033b32` | HONOURED-UNTESTED | quick-open | fix: speed up Quick Open in large directories (#653) |
| `C:b3d087495` | HONOURED-UNTESTED | quick-open | fix(quick-open): stop selection jumping to the cursor on results re-render |
| `C:b59c7c76c` | HONOURED-UNTESTED | quick-open | fix: debounce recursive Quick Open searches (#615) |
| `C:c44d33e22` | HONOURED-UNTESTED | quick-open | fix: keep dev builds in foreground and search from CWD in QuickOpen |
| `C:fa156dcc4` | HONOURED-UNTESTED | quick-open | fix: improve Ctrl+P search to find items in large directory trees |
| `A:066` | HONOURED-UNTESTED | settings | feat/allow-hiding-address-bar: New setting + command |
| `A:216` | HONOURED-UNTESTED | settings | fix/506-git-repo-folder-icon (#506): flipping a default is a no-op for every existing install |
| `C:02b181f3f` | HONOURED-UNTESTED | settings | fix(backend): harden aux modules; enable CSP and trim capabilities |
| `L:605-config-autoreload-writer-ownership` | HONOURED-UNTESTED | settings | #605: config autoreload needs end-to-end ownership and watcher coverage |
| `A:014` | HONOURED-UNTESTED | terminal | 2026-07-05 fix/terminal-output-race: reserve event ids before spawning emitters |
| `C:efe4dbeff` | HONOURED-UNTESTED | terminal | fix: use correct terminal-specific args for open in terminal |
| `A:215` | HONOURED-UNTESTED | startup-session | fix/481 debounce-tab-state-persistence: `localStorage.setItem` is a UI-thread fsync under WebKitGTK, and the f |
| `C:1bcd5dd4c` | HONOURED-UNTESTED | startup-session | fix: navigate to launch cwd even when restoring saved state |
| `C:7a8649c1b` | HONOURED-UNTESTED | startup-session | fix: skip cwd override when launched from desktop (cwd=/ or $HOME) |
| `C:b0908b763` | HONOURED-UNTESTED | startup-session | fix: capture cwd in main() before Tauri changes it, support CLI arg |
| `C:f46ac7c66` | HONOURED-UNTESTED | startup-session | fix: ignore launcher-artifact cwd on startup (#408) |
| `C:25dbea7d0` | HONOURED-UNTESTED | window-chrome | fix: stack toast notifications instead of overlapping |
| `R:state-11` | HONOURED-UNTESTED | window-chrome | Windows: titles, launch and startup: - Native window titles have two phases: every creation path (Rust main, f |

## 5. Shared-crate prerequisites

Items below need code to move into `explorer-core` or `explorer-platform` (a dev PR, merged and synced into this branch through a `dev-sync-*` branch) before the GPUI side can be built. The batch agent opens that PR first. "Verify" means the ledger or README names the dependency but a later commit may already have moved it; check the code before opening a PR.

| # | Needed by | What must move or exist | Evidence | State |
|---|---|---|---|---|
| 1 | L (`LB:theme-from-image`, `LB:theme-from-image-selection`, `RM-36`) | Palette extraction (median cut) from `src-tauri/src/palette.rs` into `explorer-platform` | `explorer_platform::palette::extract_palette` (#2068) | Verified 2026-12-08 (batch L2): already in `explorer-platform`; Theme from Image ported |
| 2 | L (layouts) | Layout definitions (Default, Soft Cards, Floating Islands, Hairline Ledger, Compact, user layouts) are CSS in `src/lib/themes`; a native layout model (`domain::layout`) with the geometry tokens, and the user-layout file listing, ideally shared in `explorer-core` | ledger `layout-themes`, `floating-islands`; `docs/layout-themes.md` | Open: design first |
| 3 | PV (`LB:pdf-*`, `LN:pdf-preview`) | A PDF renderer. `explorer-platform` has the byte transport only; pick a renderer (pdfium, mupdf) and put page rasterisation behind a platform service | README "Content views" | Resolved 2026-12-10 (batch PV-a): no shared change needed. The platform's bounded `read_pdf_bytes` and `open_pdf_link` are the transport; pages are drawn by `hayro` (Apache-2.0/MIT, pure Rust) in the shell's out-of-process helper (`model::pdf_raster`), never in the shell process. pdfium was not needed (hayro draws the repo fixture's three pages exactly) and MuPDF is AGPL |
| 4 | PV (`LB:video-*`, `LN:video-*`, `RM-14`) | A video decoder and audio path; `explorer-platform` has codec sniffing and `media_duration` only. Frame extraction for thumbnails also needs it | README "Content views" | Open: library decision first |
| 5 | PV (`LB:markdown-math`) | KaTeX-class math layout (no GPUI crate does this); either a Rust LaTeX layout crate or rasterise through a platform service | ledger `markdown-math` | Resolved 2026-12-10 (batch PV-a): no shared change needed. `katex-native` (KaTeX's layout and fonts, MIT; fonts OFL-1.1, already shipped by the WebView) typesets in the shell's out-of-process helper (`model::math_raster`); mitex+typst and ReX were rejected for not producing KaTeX's output |
| 6 | PL (`LB:ai-generated-column`) | The folder-agent service (`ai_agent_run`) behind a platform seam, and a Details column provider contract | ledger `ai-generated-column` | Open: dev PR first |
| 7 | PL (`LB:plugin-file-icons-columns`) | Icon and Details-column contribution kinds in the plugin contribution registry; the demo `demo://` provider | ledger `plugin-file-icons-columns` | Open: registry first |
| 8 | FO2 (`LN:move-retirement`, `LN:file-move-recovery`, `LN:file-recovery`) | Enabling the platform `durable-recovery` feature for the GPUI build (it is opt-in in the app too); decision plus a test pass | ledger native rows | Open: decision |
| 9 | RD (`LB:slow-load-diagnostics`) | `src/lib/domain/load-diagnostics.ts` (watchdog and report formatter) ported to Rust in `explorer-core`/`explorer-platform`, shared with the app's eventual use | ledger `slow-load-diagnostics` | Open: dev PR first |
| 10 | RD (`LB:auto-update`, `LB:update-notice*`) | An updater service independent of `tauri-plugin-updater` (channel, signature check, install), in `explorer-platform` | ledger `auto-update` | Open: design first |
| 11 | GG2 (`LB:git-network-cancellation`, `LN:git-graph-pull`, `RM-8`) | Pull/push/remote-branch-delete operations with a cancellable job handle, from the graph Rust commands in `src-tauri` into `explorer-platform` | ledger `git-network-cancellation`, README | Done (#2091, synced 2026-12-10): pull, fetch and remote delete were already cancellable through `git_actions::cancel_git_network_operation`; a dropped future now keeps its child cancellable and releases its id. Ids must never be reused (documented). |
| 12 | GG2 (`LB:git-graph-pr-*`, avatars) | GitHub PR reads and mutations and the avatar cache, from `src-tauri` into `explorer-platform` | ledger "out of scope for the port" | Done (#2091, synced 2026-12-10): `explorer_platform::github` (PR reads, mutations, `PrContext`, checks and logs through `gh`) and `explorer_platform::git_avatar` |
| 13 | GG (`LB:git-graph-merge-base`, `RM-6`, `LB:git-open-issues`) | Merge-base / fork-point and lineage queries already live in `explorer-platform` (`git_history::{merge_base, branch_authors, commit_file_diff_at}`, `git_branch_status::classify_branches`, `git_actions::git_sync_local_branches`); `LB:git-open-issues` still needs `git_issues_url_for_root`, `selected_remote`, and `parse_github_remote` extracted from `src-tauri/src/github.rs` into `explorer-platform` | ledger `git-graph-merge-base`, `git-open-issues` | Done: `github_remote` landed in #2080 (dev `9ef31a46b`); the rest already in `explorer-platform` |
| 14 | DV2 (`RM-24`) | Icon-pack data and selection (`default-file-icons`) in `explorer-core` | ledger `default-file-icons` | Open |
| 15 | DV2 (`RM-21`) | Per-folder sort persistence and the shared sort setting document | README "Selection and history" | Open |
| 16 | SC (`RM-9`..`RM-13`) | Archive/Trash/ignore and Initialize Repository operations; `git_discard` already exists in `explorer-platform` | README "SCM" | Verify |
| 17 | IE (`LB:image-editor`, `LB:image-crop`) | Image edit operations (crop, rotate, save-as-version) as a platform service, as the app's editor commands | ledger `image-editor` | Verified 2026-12-07 (batch IE): capture, encoding, source verification, staging and verified replace are platform code (`explorer_platform::image_crop`, `files::image_crop`, `replacement::replace_verified`); the core editor only crops (rotate and versions are package tools, ADR 0033). Open: the save orchestration (`SavePlan` in `src-tauri/src/files/image_crop.rs`) is app code, ported into the shell's `model/image_crop.rs` with a `Retire-when`; move it into `explorer-platform` in a dev PR so both shells share it The crop `SavePlan` moved too in #2080 (`explorer_platform::files::image_crop`): the shell's `model/image_crop.rs` copy is retired: it now builds the platform `SavePlan` (done, ui_image_crop and platform_image_crop unchanged). |
| 18 | OS (`LB:file-picker`) | The WebView's file-picker mode is a launch/IPC contract (`docs/1003-picker-source-navigation`); decide the native contract (portal or in-app) | ledger `file-picker` | Open: design |
| 19 | FP (`LB:lineage-peek`, `LB:list-peek-lineage`, `LB:lineage-prompt-labels`) | Entry lineage contract (`docs/plugin-entry-lineage.md`) and its provider seam in the shared host | ledger `lineage-peek` | Open: design (partly ADR 0033) |
| 20 | ST (`settings.json` and `plugin.*.json` writes, review follow-ups 5 and E) | The shell merges per key: `SettingsFile::save` re-reads `settings.json` and writes only the keys it changed. The WebView does not: `saveSettings` → `writeConfigQueued` writes its whole in-memory object (`persistedSettings`) without re-reading, and adopts outside changes only through its config watcher (200 ms trailing debounce, then IPC). With both apps open, a change the shell makes inside that window is overwritten by the WebView's next save of any key. `plugin.*.json` has the same whole-document pattern (`createPluginStorage().set`). The fix is on `dev`, not shell-only: the WebView and the platform writer merge per key or re-read before writing, with compare-and-retry or an advisory lock both shells take around these writes; the platform should also expose its atomic writer for an explicit path (`write_atomic_at`), which `model::settings_file::write_atomic` copies today. Side effect found in review: when `settings.json` is unreadable, a plugin switch stays in memory and the Settings dialog shows the save error until the file is usable again | `model/settings_file.rs` `write_atomic`, `SettingsFile::save`; `src/lib/state/settings.svelte.ts` `saveSettings`; `src/lib/plugins/api.ts` `createPluginStorage` | Open: dev PR first (#2093) |

Already moved (no prerequisite left): image providers and AI prompt seams (#2076), report clipboard routing and the recent-actions trail (`9ec74deda`), collation (#2073), `image_resolution`, `media_duration`, `open_history` (#2023).

## 6. N/A (WebView) audit list

The ledger marks 48 rows N/A (WebView): 42 Browser and 6 Native. The 8 rows that cite ADR 0033 are in section 7, not here. The maintainer audits the rest: **Verdict** is the agent's suggestion, not a decision. On 2026-12-09 the maintainer reopened every SUSPICIOUS row (full feature parity); they are batch RN2 in section 3.

| Row | Ledger reason | Verdict |
|---|---|---|
| `e2e/context-menu-island-position.spec.ts` | Island layout/material CSS stacking | REOPENED (RN-1): the menu inside the island layout is user-visible. |
| `e2e/details-virtualization.spec.ts` | DOM row windowing contract | Accept: pure DOM/CSS/JS artefact. |
| `e2e/file-list-backward-focus.spec.ts` | DOM Shift+Tab focus traversal engine | REOPENED (RN-3, maintainer 2026-12-09): Shift+Tab out of the list is real behaviour; see PS-47. |
| `e2e/file-list-focus.spec.ts` | DOM composite focus and tabindex model | REOPENED (RN-4, maintainer 2026-12-09): the native keyboard contract is covered, but Tab into/out of the list is not captured (see PS-47). |
| `e2e/folder-peek-renderer.spec.ts` | Lazy renderer focus ownership; the native views are not loaded lazily | Accept: pure DOM/CSS/JS artefact. |
| `e2e/git-graph-detail-layout.spec.ts` | DOM observer feedback between inline details and rows; GPUI details are a separate bottom panel | REOPENED (RN-5, maintainer 2026-12-09): the native detail panel is a different layout (bottom panel vs inline details); a user-visible divergence that needs an accepted reason. |
| `e2e/hover-responsiveness.spec.ts` | CSS animated hover settling | Low: hover settling is visible; the native hover is immediate. Accept with that reason. |
| `e2e/icon-shadow-filter.spec.ts` | CSS filter on icons | REOPENED (RN-6, maintainer 2026-12-09): icon drop shadow is visible; check the native icons draw it. |
| `e2e/image-preview-pan-performance.spec.ts` | Compositor-backed CSS transform pan | Low: pan smoothness matters natively too; needs a perf measurement, not a CSS test. |
| `e2e/keyboard-traversal.spec.ts` | DOM Tab order across regions | REOPENED (RN-7, maintainer 2026-12-09): Tab order across regions is real behaviour (accessibility); the native shell needs its own tab-order contract. |
| `e2e/lazy-dialog-failure.spec.ts` | Lazy JS chunk load failure | Accept: pure DOM/CSS/JS artefact. |
| `e2e/lazy-dialog-lifetime.spec.ts` | Lazy JS chunk dialog teardown | Accept: pure DOM/CSS/JS artefact. |
| `e2e/lazy-git-graph.spec.ts` | Lazy JS chunk loading of graph | Accept: pure DOM/CSS/JS artefact. |
| `e2e/marquee-compositor-only-scrollbar.spec.ts` | Band layers sized to a classic-scrollbar client box (Chromium flag); GPUI draws the band as one quad clamped to the list | Accept: pure DOM/CSS/JS artefact. |
| `e2e/modal-focus-trap.spec.ts` | DOM focus trap primitive | REOPENED (RN-8, maintainer 2026-12-09): a native modal must also trap focus; needs a test of its own. |
| `e2e/modal-hidden-tab-ownership.spec.ts` | WebView modal-ownership across hidden tabs | REOPENED (RN-9, maintainer 2026-12-09): which tab owns a modal is user-visible (delete dialog row `delete-dialog-retained-tab` is Partial for the same reason). |
| `e2e/modal-opening.spec.ts` | Composited CSS entrance animations | REOPENED (RN-10, maintainer 2026-12-09): entrance animation is visible motion; accept or build. |
| `e2e/overlay-stacking.spec.ts` | DOM layering over title bar | Low: layering over the title bar is visible; cover with a layout test. |
| `e2e/pane-creation-motion.spec.ts` | Animated reveal coordination in the DOM | REOPENED (RN-11, maintainer 2026-12-09): animated pane reveal is visible motion; accept or build. |
| `e2e/pane-creation-perf.spec.ts` | DOM layout settling during animated pane creation | Accept: pure DOM/CSS/JS artefact. |
| `e2e/pane-dialogs.spec.ts` | Window child dialog lifetime per pane | REOPENED (RN-12, maintainer 2026-12-09): dialog lifetime per pane is user-visible (closing a pane must close its dialog). |
| `e2e/pane-materialization.spec.ts` | DOM initial-paint bounding of 64 panes | Accept: pure DOM/CSS/JS artefact. |
| `e2e/pane-viewport.spec.ts` | CSS fractional-zoom scrollbar fit | Low: fractional-zoom scrollbar fit; check at 125/150% zoom. |
| `e2e/performance.spec.ts` | WebView startup and render timing budgets | REOPENED (RN-13, maintainer 2026-12-09): startup and render budgets still matter; track as a native perf budget (ADR 0032 gates), not as N/A. |
| `e2e/startup-phase-ready.spec.ts` | JS startup phase markers | Accept (JS phase markers) but the native startup measurements need an equivalent. |
| `e2e/startup-ready.spec.ts` | JS startup readiness reporting | Accept (JS readiness reporting). |
| `e2e/tab-outline-matrix-compact.spec.ts` | CSS tab outline rendering matrix | REOPENED (RN-14, maintainer 2026-12-09): the same matrix for Compact; reopen with Batch L if the native tab outline varies per layout. |
| `e2e/tab-outline-matrix-default.spec.ts` | CSS tab outline rendering matrix | REOPENED (RN-15, maintainer 2026-12-09): the default outline is native (tab fillets exist); keep N/A only if the fillet tests cover the matrix cases. |
| `e2e/tab-outline-matrix-islands.spec.ts` | CSS tab outline rendering matrix | REOPENED (RN-2): tab outline in island mode is user-visible. |
| `e2e/tab-outline-matrix-ledger.spec.ts` | CSS tab outline rendering matrix | REOPENED (RN-16, maintainer 2026-12-09): the same matrix for Hairline Ledger; reopen with Batch L. |
| `e2e/tab-state-write-coalescing.spec.ts` | localStorage write coalescing | Accept: pure DOM/CSS/JS artefact. |
| `e2e/theme-no-flash.spec.ts` | Pre-paint theme application in WebView | Low: the native window must open on the theme background; check on a real compositor. |
| `e2e/tiles-fullscreen-exit-frames.spec.ts` | Fullscreen preview exit frame sequencing | Low: exit flicker is visible; check natively. |
| `e2e/tiles-perf-logging.spec.ts` | DOM onscroll handler wiring | Accept. |
| `e2e/tiles-scroll-perf.spec.ts` | WebView scroll jank measure | Low: scroll jank applies natively; needs a measurement. |
| `e2e/virtualization-windowing.spec.ts` | DOM virtualization contract | Accept: pure DOM/CSS/JS artefact. |
| `e2e-tauri/specs/gated-describe.ts` | Shared WebDriver helper, no tests | Accept: pure DOM/CSS/JS artefact. |
| `e2e-tauri/specs/git-watch-renderer-crash.spec.ts` | Renderer crash lease reclaim; no renderer process | Accept: pure DOM/CSS/JS artefact. |
| `e2e-tauri/specs/helpers.ts` | Shared WebDriver helper, no tests | Accept: pure DOM/CSS/JS artefact. |
| `e2e-tauri/specs/panel-layout.spec.ts` | Inline WebView panels and separator keys | Low: "separator keys" are ported for the sidebar (panel_resize.rs); confirm for the other panels. |

### Scope-out claims (rejected by the maintainer 2026-12-09)

These Gap rows' ledger notes said the feature was "out of scope for the port". On 2026-12-09 the maintainer put all of them in scope ("yes all in scope, remember feature parity"): they are ordinary open work in the batches named below. Ask again only if a feature is genuinely infeasible in GPUI.

| Items | Claim | Where |
|---|---|---|
| `LB:pdf-preview`, `LB:pdf-preview-narrow-controls`, `LB:pdf-fullscreen-arrows`, `LN:pdf-preview` | "No PDF viewer (not built yet)" | Batch PV |
| `LB:video-preview`, `LB:video-click-fullscreen`, `LB:video-preview-resolution`, `LN:video-preview`, `LN:video-preview-lifecycle`, `LN:video-companion-audio` | "No video player (not built yet)" | Batch PV |
| `LB:git-graph-author-avatars`, `LB:git-graph-avatar-narrow-layout`, `LB:git-graph-pr-actions`, `LB:git-graph-pr-conversation`, `LB:git-graph-pr-mutation-repair`, `LN:git-author-avatar` | "network avatars and GitHub PR features are out of scope for the port" | Batch GG2 |
| `LN:git-graph-pull`, `LN:git-cache-lifetime` | "out of scope" | Batch GG2 |
| `LB:auto-update`, `LB:update-notice`, `LB:update-notice-theme` | "No updater" / "this shell has no release channel" | Batch RD |

## 7. Deferred by decision (#2078 toolbox)

ADR 0033 (accepted) makes web-content plugin surfaces N/A: the shell hosts the plugin backend and data contributions, not a package's Svelte UI. These rows are not open work; they move to the #2078 toolbox. Each stays listed so the decision can be revisited.

| Row | Ledger note |
|---|---|
| `e2e/plugin-file-drop.spec.ts` | ADR 0033: plugin web UI is not hosted natively (file drop targets are package Svelte components) |
| `e2e/plugin-file-tile.spec.ts` | ADR 0033: plugin web UI is not hosted natively (an SDK Svelte component) |
| `e2e/plugin-file-tiles.spec.ts` | ADR 0033: plugin web UI is not hosted natively (an SDK Svelte component) |
| `e2e/plugin-file-view-eligibility.spec.ts` | ADR 0033: plugin web UI is not hosted natively (plugin file views); a saved package view shows the listing |
| `e2e/plugin-file-views.spec.ts` | ADR 0033: plugin web UI is not hosted natively (file views and Preview targets are package UI; Preview-info sections are drawn natively from contribution data, PR1-R1) |
| `e2e/plugin-preview-target-fullscreen.spec.ts` | ADR 0033: plugin web UI is not hosted natively (Preview targets are package UI) |
| `e2e-tauri/specs/installed-plugin-file-view.spec.ts` | ADR 0033: plugin web UI is not hosted natively (Trace Explorer's view is package UI; its backend and jobs would run) |
| `e2e-tauri/specs/shared-ai-services.spec.ts` | ADR 0033: plugin web UI is not hosted natively (the spec drives Trace Explorer's and Image Generation's web UI); the text service itself is exercised by tests/platform_ai_plugins.rs |

Partial and Gap rows that mention ADR 0033 only for their web-UI half (`LB:plugin-system`, `LB:ai-context-menu`, `LB:plugin-file-icons-columns`, `LB:native-ai-presentation`) stay in Batch PL for their native half.

## 8. Closed residuals (stale text in the specs)

The polish spec and README still say "not done" for these, but later commits closed them. They have a status here so nothing is dropped: the first batch that edits those docs refreshes the text.

| Residual | Where it still reads open | Closed by | Status |
|---|---|---|---|
| Folder Peek carets on folders | polish #5 | Folder Peek port (`tests/ui_peek.rs`) | Ported |
| Quick Open Downvote and Debug hints | polish #8 | `da216a43b` | Ported |
| Settings AI section and language models | polish #46, README | `1dddae714` | Ported |
| AI submenu row stays disabled | polish #49 | `3c27ff78d`, `ui_plugins` | Ported |
| Open in Terminal disabled | polish #49 | `c6e05a611` | Ported |
| Manually hidden names kept out of peek levels and Miller columns | polish #49 | `053b88158` | Ported |
| Focus ring modality per window | polish #47 | `87b4462b5` | Ported |
| Cloud & Remote sidebar section | polish #35 notes | `606669382` | Ported |
| Attach from clipboard and the Recent actions section | README "Reports" | `42f192263`, `9ec74deda` | Ported (README stale) |
| Nano Banana and Upscale providers in the Tauri crate | README "Extensions" | `3a74fc648` (#2076), `ebfe1a12e` | Ported (README stale) |
| Resolution and Length text "blocked on #2023" | ledger `details-resolution-scroll`, `details-resolution-virtual-scroll` | `image_resolution` now from `explorer-platform` (`resolution_shows_the_image_header_size`) | Ported (note stale; rows stay open for their other gaps) |
| Image-job progress, AI operations panel, package jobs in the jobs panel | README "Extensions" | `ebfe1a12e` | Ported (README stale) |

## 9. Pixel-check pending, cross-reference

These ledger rows are in other batches but carry "headless-verified; pixel check pending". The batch that owns the row must close the pixel check as part of its **P** proof; this list lets `PX` verify that none was missed.

`LB:crash-notice`, `LB:details-column-separators`, `LB:empty-folder-markers`, `LB:image-resolution`, `LB:markdown-preview-colours`, `LB:report-fallback-opacity`, `LB:themed-scrollbars` (and `PX-1`..`PX-5` above). Polish items #1, #11, #12 and the batch D toast, tab and menu claims are the same check.

## 10. How to use

1. **Coordinator:** take the next batch in section 2 whose status is `Open`. Check the shared-crate prerequisites (section 5) for it first; if one applies, the batch starts with that dev PR, merged through a `dev-sync-*` branch (never merge dev into the feature branch directly).
2. **Batch agent:** work only the batch's items. For each item write the test (T), the capture (P) or the real run (R) that its "Done when" names, then port. Repro-first: for a Gap, the test fails before.
3. **Same commit:** update the item's status in this file (`Ported (<sha or test name>)`) **and** the source row in the ledger, polish spec or scar ledger (and `gpui-lessons-index.tsv` for scar rows), plus the README "Not ported yet" list. A commit that ports something without the status updates is incomplete.
4. **Deferring:** if an item cannot be finished, set `Deferred (<reason>)` and leave it in the batch; add anything the batch discovers as a new row with a source. Never delete a row, never mark N/A without the maintainer's accepted reason and name.
5. **New work:** items found later (a review finding, a new WebView feature) are appended to the best-fitting batch with their source.
6. **Counting:** Check: the totals in section 1 must equal the sum of rows by status. Before ending a batch, grep this file for `Open` in the batch's tables; the batch is finished when none remain except explicitly `Deferred`.
7. **Pixel and real-compositor checks** follow `src-tauri/crates/explorer-gpui/README.md` and `CLAUDE.md` (hidden output; no windows on the user's screen; stop only your own PIDs).

## 11. Verification of counts

- Ledger open rows: Browser 52 Gap + 141 Partial = 193; Native 15 Gap + 30 Partial = 45; total 238. Rows listed in section 3 with an `LB:`/`LN:` id: 238.
- Scar open rows: 455 = 270 in feature batches + 185 in T batches.
- Every item id is unique within section 3 (checked when this file was generated; sections 5-9 only cross-reference ids).

## Added after batch K (2026-12-07)

Batch PL takes these. They come from batch K's leftovers and are not covered above.

| Id | Item | Done when |
|---|---|---|
| K-1 | Migrate the legacy `geminiApiKey` setting into the shared plugin key storage, as the WebView does | T |
| K-2 | Validate native jobs like the WebView's `validNativeJob`: reject `ownershipEpoch: null`, and validate `runId` and `sourceRevision` | T |
| K-3 | Add a shared cancel entry point for `start_nano_banana_job`/`start_upscale_job` (a job-id registry over `JobControl`) and wire Cancel in the jobs panel. Shared part landed in #2080 (`plugin_job::cancel_image_job`). Ported (ui_image_jobs::cancel_stops_a_running_image_job_and_reports_it_cancelled, cancelling_a_finished_job_does_nothing, a_cancel_the_platform_refuses_gives_the_button_back): the jobs panel's Cancel on a running built-in row, settling it as Cancelled without a failure toast | T |
| K-4 | Redact the gemini CLI stderr in Nano Banana error text. Landed in #2080 (`nano_banana` redacts and keeps the tail of the CLI output); nothing left in the shell | T |
