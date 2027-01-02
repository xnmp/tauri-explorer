# Code Map — Folder Axis

Exhaustive per-file index. Read this first, then jump. One line per source file: `file — what it owns / when to open`. No line numbers (they go stale).

Layout: frontend `src/lib/` (components / state / api / composables / domain / plugins / background-animations / themes) + entry `src/routes/`; backend `src-tauri/src/`. Features usually cut component → store → api → Rust command.

---

## Root installers — platform-specific source install entry points.

- `arch_install.sh`, `PKGBUILD` — Arch source installation: early sudo authentication, checkout installation lock, isolated makepkg staging, release compilation through `scripts/build-app.sh`; after installing, per-user copies that shadow `/usr` are moved aside so the package is the only install. `--build-only` / `--install-only` split the build (recorded with its source identity in `.arch-build/package-source`) from the sudo install.
- `scripts/check-file-size.mjs`, `scripts/file-size-allowlist.json` — frontend file-size ratchet run by `bun run lint:arch` (#1372): `src/` `.ts`/`.js`/`.mjs`/`.svelte` files stay at or below 800 lines; pre-existing larger files are allowlisted at their line count, may shrink but never grow, and an entry fails once its file is at or below the limit or gone.
- `scripts/build-app.sh` — builds the released executable (the GPUI shell) and stages it as `src-tauri/target/[<triple>/]release/tauri-explorer[.exe]` for every packager.
- `scripts/linux-packages.sh`, `scripts/nfpm-config.mjs`, `packaging/tauri-explorer.desktop` — pack the staged executable as `.deb`, `.rpm` (nfpm) and AppImage (linuxdeploy), with updater signatures when the key is set. Contracts in `tests/nfpm-config.test.ts`.
- `scripts/demo-serve.ts` — `bun run demo:serve`: serves the website-rehaul mocks at `/` and `build-demo/` (`bun run build:demo`) at `/app/` on port 1455.
- `scripts/build-demo.mjs` — `bun run build:demo`: builds the site demo into `build-demo.next/` (`SITE_DEMO_OUT`, read by `svelte.config.js`), carries the previous build's `_app/immutable/` files over for 7 days so pages already open keep loading their lazy chunks, then swaps it into `build-demo/` (#1789). Contracts in `tests/build-demo.test.ts`.
- `scripts/build-site.ts` — `bun scripts/build-site.ts <out-dir>`: assembles the deployable marketing site (the Workshop as `/`, `build-demo/` as `/app/`, the report relay as `/api/`) under `<out-dir>/website` for a Vercel deploy from `<out-dir>` (#1789). Mirrors the URL layout of `demo-serve.ts`.
- `tests/arch-install-script.test.ts` — the installer's release and source routes, and what `PKGBUILD` builds, without package installation.
- `windows_install.ps1` — Windows PowerShell source installer: validates Git/Rust/Bun and the VC toolchain, uses an existing checkout or temporary HTTPS clone, builds the MSI, invokes elevated `msiexec`, reports reboot-required success, and cleans temporary clones. Governed by `docs/adr/0003-windows-installer-trust-boundary.md`.
- `tests/windows-install-script.test.ts` — README and Windows-only invocation seam for `windows_install.ps1`; mocks prerequisite, source-build, clone, and MSI outcomes (including reboot-required `3010`) without installing software.

## src/routes/ — SPA entry

- `+page.svelte` — app root. Global keyboard shortcuts, store init, layout composition (TitleBar > toolbar > Sidebar + PaneContainer > StatusBar), overlay dialogs. Open for global shortcut wiring / top-level layout.
- `+layout.ts` — SvelteKit adapter-static SPA config (prerender/ssr flags). Rarely touched.
- `src/hooks.client.ts` — SPA client entry; installs global crash/error handlers before the app mounts (catches early init errors).
  In the site-demo build (`VITE_SITE_DEMO=1`, `bun run build:demo`) its awaited `init` runs `state/site-demo-boot.ts` before any route loads; the constant gate drops all demo code from the release bundle.
- `src/app.d.ts` — ambient type augmentation: adds `autocorrect` to `svelte/elements` `HTMLTextareaAttributes` (Svelte types it only for `<input>`); guarded by `tests/text-input-autocorrect.test.ts` (#1726).

## src/lib/components/ — Svelte 5 UI. Views, dialogs, panels, item chrome.

- `src/lib/components/FileRecoveryDialog.svelte`, `src/lib/components/FileRecoveryNotice.svelte` — page-owned recovery inspection/choices, stable async-action focus and persistent attention notice; deferred mounting uses WindowDialogs and the status-bar snippet or standalone attention row.

- `WindowDialogs.svelte` — typed lazy dialog host, crash boundaries, demand-loaded plugin mounting/shortcut help and window-level feedback, including portal mode.
- `src/lib/components/PluginDialogMount.svelte` — retained contributed dialog host; private presentation context and pane-slot DOM portal with hidden/inert parking.
- `AboutDialog.svelte` — lazy About modal showing the running application's version through the existing app-info IPC bridge; shared modal dismissal and focus ownership.
- `OpenWithDialog.svelte` — accessible installed-application choice with captured filename, loading/empty/error feedback and unchanged-default messaging.

- `FileList.svelte` — dispatches to Details/List/Tiles by view mode; hosts marquee (band drawn by transform-only layers from `domain/marquee-rect.ts`, #1051), drop, empty-state. Central view entry.
- `PluginInspector.svelte` — selection-aware right-side host for plugin inspector contributions; hidden when none apply.
- `src/lib/components/PluginContributionRoot.svelte` — establishes host-issued DOM ownership before mounting a contributed component; transparent wrapper for dialogs, file views, inspectors, Preview sections and editor tools.
- `PluginFileView.svelte` — hosts a plugin file view (SDK 2) in place of a pane's listing, with a pane-scoped handle; error boundary offers retry or return to files, and Preview targets it owned are cleared on unmount.
- `PluginPreviewTarget.svelte` — Preview of a plugin target (a non-file subject): image, details and explicit actions only, no file actions, opening, sibling stepping or dragging. Its chrome is placed in a vertical dock by `PreviewPane.svelte`'s grid rules. Its image fullscreens like a file image through the pane's controller: a 1024px thumbnail in the pane, the full-resolution image (loaded like a file image) once fullscreen (#1033).
- `PreviewImageSurface.svelte` — the Preview pane's image surface (container, image, zoom indicator, fullscreen styles) shared by file images and plugin targets; event handling comes from `use-preview-fullscreen` (#1033).
- `ImageResolutionCell.svelte` — lazy intrinsic image metadata for mounted Details rows.
- `PluginDetailCells.svelte`, `plugin-detail-cells.svelte.ts` — a Details row's plugin-column cells (#1523), loaded lazily through the startup seam the first time a row shows one.
- `DetailsView.svelte` — virtual-scrolled table view (columns, resize, sort headers).
- `ListColumnsView.svelte` — Folder Peek List: column-major tree (`role=tree`, per-level `aria-posinset`/`setsize` from `peekTreePositionLookup`, arithmetic while nothing is expanded; a listbox without peek) with horizontal windowing and shared reveal/navigation snapshot; an open top-level folder keeps its header row and renders a `ListCard`, and its inert `.list-motion-layer` holds `use-list-motion` ghosts (#1240).
- `LineageGroupRow.svelte` — Details lineage group row ("with B"): caret, co-parent icon, label and count; toggles and previews the parents it combines; never a file (lineage peek #1431).
- `PendingLineageOutput.svelte` — renders a plugin’s unsaved generation and actions in Folder Peek without mapping it to a file row.
- `ListLineageGroup.svelte` — the List counterpart of `LineageGroupRow`, inside cards and in full flow.
- `ListPeekState.svelte` — shared loading/empty/error treeitem for compact List cards and full-flow columns; preserves parent identity for drops.
- `ListCard.svelte` — one List card's descendant scroll area (`role=group`, virtualized rows, nested guides, treeitem pseudo-rows) ; the header owns the clickable “+N more” action; its surface is a `.peek-drop-target` for the folder.
- `ListCardGrip.svelte` — a List card's bottom-edge grip control (separator with arrow/Home/End keys), rendered inside the folder's header treeitem because a tree owns only groups and treeitems; its drag session lives in `use-list-columns`.
- `ListView.svelte` — classic row-major List (Folder Peek off); `listViewColumns`/`listColumnMaxWidth` apply here only.
- `TilesView.svelte` — row-virtualized tile view with thumbnails; renders through `TileSurface.svelte`/`TileVisual.svelte`; runs `scroll-jank-monitor.ts` during scroll and logs `tiles-scroll-jank` events only when jank occurred (#593).
- `TilePanelsView.svelte` — Tiles with Folder Peek on (#1241): row groups (a grid row plus its bands) as variable-height VirtualList items; Tiles carets, open panels (`TilePanel`), closing ghosts (`TilePanelGhost`) and each group's `TilePanelOutlines`; exposes reveal/contains and the spatial `TileNavigationSnapshot`. Classic `TilesView` still renders Tiles with Folder Peek off.
- `TilePanel.svelte` — one open folder's Tiles panel: a grid of grid-sized tiles (`role=rowgroup`, windowed rows, nested `TileSurface` with the grid's layout) with List-card fades and "+N more", the stacked label (× and scroll-to-parent) and the grip; the whole panel is the folder's `.peek-drop-target` and context-menu surface.
- `TilePanelGrip.svelte` — a Tiles panel's far-edge resize separator (row > gridcell > separator): pointer preview of the whole band, arrow/Home/End keys, clamped by `tile-panels.ts`.
- `TilePanelGhost.svelte` — a closing Tiles panel's inert, aria-hidden copy (captured entries, no identity classes/data/ARIA) that collapses with the motion frame.
- `TilePanelOutlines.svelte` — one row group's SVG tab-and-page outlines, accent gradients and stacked ribbons from `tile-panel-outline.ts`; only the ribbon's hit stroke takes the pointer (hover emphasis), plus a temporary panel's spring bridges (band gap; a stacked panel's ribbon and its 32px channel, #1242).
- `view-loaders.svelte.ts` — memoised, retryable dynamic imports for every built-in view renderer (Details, List columns, classic List, Tiles); FileList starts the chunk in parallel with the listing, and settled renderers are published reactively so later mounts render them in the same flush.
- `TileSurface.svelte` — tile-grid root: publishes `domain/tile-layout.ts` as tile CSS variables and owns all `.tile-item` chrome (hover, selected underline, ghosted/cut/drop states, icon scaling) for TilesView and FileTiles.
- `TileVisual.svelte` — one tile's icon block (image/video thumbnail, folder preview, FileIcon, video marker) and name; the name defaults to `EntryNameLabel`, TilesView passes `EntryName`.
- `src/lib/components/FileTile.svelte` — SDK module `ui/file-tile` (capability `fileTile`): one standalone gridcell, shared TileSurface/TileVisual, pane rename and clipboard/hidden/empty-folder appearance; the plugin owns rows, grid and keyboard navigation.
- `src/lib/components/EntrySymlinkBadge.svelte` — shared symlink indicator (files and folders, #2128) for EntryCell and FileTile, hidden during rename.
- `FileTiles.svelte` — the SDK module `ui/file-tiles`: non-virtualized Tiles-view tiles for plugin sections, callbacks for select/open/menu, own-width columns, roving focus; size from the `size` prop, else the enclosing plugin view's context, else the global setting.
- `VirtualList.svelte` — variable-height windowed scroller with persistent extent canvas; publishes scroll/layout settlement for marquee hit testing and cursor reveal. Perf-critical.
- `MillerColumns.svelte` — column/Miller-columns browsing mode; owner identity and pane-content modality follow both inline and hoisted rendering.
- `PeekGuides.svelte` — virtual-row segments of continuous unboxed folder-peek guide lines.
- `PeekOpenButton.svelte` — hover/focus Open action for caretless folder rows in Details and List; enters the folder without toggling its peek (#1316).
- `PeekToggleButton.svelte` — always-visible trailing expand/collapse toggle for caretless lineage parents (files with grouped edits) in Details and List; row click stays selection (#1448).
- `FileItem.svelte` — single entry row/tile (icon, name, badges, selection state).
- `EntryCell.svelte` — shared List option / Tiles gridcell with roving focus, selection semantics and drag-drop interactions.
- `EntryName.svelte` — shared inline rename input/display across all views.
- `EntryNameLabel.svelte` — explorer-free displayed name per view variant (and the tile rename placeholder); EntryName and FileTiles render names through it; carries the `entry-name` layout hook (#1879).
- `FileIcon.svelte` — shared Material/Classic/Minimal/Catppuccin dispatch; optional pack override supplies stable picker previews across every file view.
- `MaterialFileIcon.svelte`, `CatppuccinFileIcon.svelte` — pack-specific SVG artwork using the shared file identity/category descriptor and existing tint tokens; Catppuccin uses vendored CSS-variable SVGs and light/dark palettes.
- `FolderIcon.svelte`, `FolderDecoration.svelte` — shared folder silhouettes and link/repository decoration, including outlined packs and photo-folder previews; repository folders are Git-tinted with a pack-styled branch glyph on the folder body (`repositoryFolderStyle` / `repositoryEmblem`), never in the bottom-right peek-caret corner (#1477, #1490).
- `icons/large-file-art.svelte.ts`, `icons/LargeFileArt.svelte` — large (Tiles) built-in file artwork (#1532): the startup seam lazily loads the renderer (Tiles view loaders await it), which draws each glyph twice — a static offset black copy as its shadow — instead of a per-frame CSS `filter: drop-shadow`.
- `icons/special-folder-icons.svelte.ts`, `icons/SpecialFolderArt.svelte` — special folder icons (#1491): the startup seam lazily loads the renderer, which draws each pack's kind badge (from `domain/special-folders.ts`) in the bottom-left corner of the unchanged FolderIcon/CatppuccinFileIcon folder (#1527); original glyph art lives in `icons/folder-glyphs/` (sprite `icons/folder-glyphs-sprite.svg`), Catppuccin's in `icons/catppuccin/folder-*.svg`.
- `NamedFolderIcon.svelte` — folder icon for surfaces that know a folder only by name (tab bar, sidebar bookmark/recent rows): a special name (`specialFolderIconEntry`, via the lazy seam) draws through FileIcon in the active pack, otherwise the host's own art (#1499).
- `icons/icon-sprites.ts` — the one importer of every sprite URL (`ICON_SPRITES`; lazy renderers get URLs by prop, #1491) and `warmIconSprites`, which view-loaders settle with each renderer: a hidden `<use>` per sprite loads it as an SVG resource document, so WebKit resolves the first rows' `<use>`s in their first painted frame (#2148).
- `icons/classic-artwork.ts` — typed view of Classic's language data (`icons/classic/languages.json`: extension → id and colour, brand-glyph ids, TS/JS badge lettering). Every pack's artwork is an SVG file per glyph (`icons/material/`, `icons/catppuccin/`, `icons/classic/`, `icons/minimal/`, `icons/folder-glyphs/`) compiled by `scripts/build-icon-sprites.mjs` into an external `icons/<pack>-sprite.svg`, keeping artwork out of startup JavaScript; the native GPUI shell reads the same files. Catppuccin originals remain unchanged with their license and pinned source.
- `KeybindingsDialog.svelte` — dedicated lazy-loaded Keyboard Shortcuts configuration surface; reuses KeybindingsSettings and shared modal ownership, with viewport/zoom bounded card sizing (#758).
- `ThumbnailImage.svelte` — lazy image/video thumbnail tile: hydrates from the cache, watches `state/thumbnail-loads.ts` while on screen. `decoding="async"` on both `<img>`s; no loading spinner (a continuous CSS animation on many concurrently-loading tiles cost a doubled long-frame rate on WebKitGTK, #593 — static SVG placeholder instead). Hot.
- `RowThumbnail.svelte` — the 48px icon box of Details/List rows while the `rowThumbnails` setting is on (#1465): image/video thumbnails through ThumbnailImage (Tiles small preset's cache key), large icon scaled in for other entries.
- `RowIcon.svelte` — the one icon choice for Details/List rows and the inline new-entry editor: RowThumbnail while `rowThumbnails` is on, small FileIcon otherwise (#2054).
- `VideoIndicator.svelte` — passive, contrast-backed video type badge shared by Tiles and Preview Pane; remains present during loading and frame extraction failure (#823).
- `FolderThumbnail.svelte` — Windows-style folder preview tile (up to 3 nested images, #146).
- `GitStatusBadge.svelte` — per-entry Git status chip (tinted letter, #1852); the name tint is EntryNameLabel's `git` prop.
- `ExplorerPane.svelte` — one pane: navigation bar + FileList + preview; owns pane-scoped context.
- `ResizeHandle.svelte` — the one focusable panel resize separator (Sidebar/SCM/Miller/Preview/Terminal/Inspector, #1925): pointer capture wiring, keyboard range semantics, edge-placed hit area and `--resize-*` line tokens.
- `PaneContainer.svelte` — owns the scrollable active workspace (CSS-filled canvas with a script minimum, #1061) and one divider input lifetime; keeps recently active tabs mounted as hidden, inert `.pane-tree.retained` layers (#1173).
- `PaneLayoutView.svelte` — flat pane hosts keyed independently of split ancestry, bounded restoration placeholders, and focusable split dividers; anchored creation reveals (#1703).
- `NavigationBar.svelte` — per-pane back/fwd/up + breadcrumb strip + address bar.
- `NavigationHistoryMenu.svelte` — full back/forward history dropdown.
- `BreadcrumbAutocomplete.svelte` — editable address bar with directory autocomplete.
- `CaretPicker.svelte` — subdirectory dropdown from a breadcrumb separator caret.
- `Sidebar.svelte` — activity-bar + hosts registered sidebar views.
- `FilesSidebarView.svelte` — Files sidebar: bookmarks, recent, drives tree.
- `DriveDetail.svelte` — a sidebar drive row's trailing note, or its "Mounting…" spinner while `state/drive-opening.ts` mounts it (#2232).
- `RecentCountMenu.svelte` — Recent header context menu choosing the sidebar recent-item count (#1661; choices from `domain/settings-numbers.ts`).
- `SidebarSectionMenu.svelte` — lazily loaded, shared backdrop/popup shell for sidebar section-header context menus (Bookmarks, Recent).
- `RecycleBinMenu.svelte` — the sidebar Recycle Bin item's context menu: Empty Recycle Bin… (#2234, `state/trash-location.ts` `emptyTrash`).
- `ScmSidebarView.svelte` — Source Control sidebar panel (#54).
- `scm/ScmSection.svelte` — one SCM section (Merge/Staged/Changes/Untracked): collapsible header + flat list or folder tree rows with hover actions (history, stage/unstage, discard/remove, archive, Trash, .gitignore).
- `scm/ScmCommitPanel.svelte` — branch line + flat/tree toggle, commit message (Enter commits, Ctrl/Cmd+Enter amends), Amend toggle, Commit button.
- `ScmPanel.svelte` — standalone SCM panel (stage/unstage/commit lists).
- `GitGraphView.svelte` — commit-graph pane content (#51/#58); the uncommitted-changes node opens an inline stage/unstage/commit panel (#466, logic in `domain/commit-panel.ts`), detail selection transitions live in `git-graph-selection.ts`, failed GitHub Actions checks can expose their failed `gh` log inline from an open-PR badge (#521), branch/tag delete, branch rename, merge, and pull record session undo snapshots with a confirmed Ctrl+Z inverse (#513), and `GitAuthorAvatar.svelte` renders opt-out round author images with deterministic local fallbacks (#514).
- `git-graph/GitGraphBanners.svelte` — PR action status strip (only while there is status to show), standing detached-HEAD banner (#524) and cancellable network-operation banner (#528).
- `git-graph/GitGraphHeader.svelte` — graph column header: graph/author/date resize separators (#341) and the branch-filter slot.
- `git-graph/GitGraphBranchFilter.svelte` — branch-filter button + popover: fork-point jump (#1083), file-path filter (#529), local-only/remote-only toggles, author and branch checkboxes (semantics in `domain/git-graph-branch-filter.ts`).
- `git-graph/GitGraphColumnMenu.svelte` — header right-click menu over `state/git-graph-view-prefs.svelte.ts` (columns, avatars/Gravatar, detail metadata, merge muting, branch tracing).
- `git-graph/GitGraphLanes.svelte` — windowed lane SVG: branch lines, traced lineage overlay and vertices.
- `git-graph/GitGraphCommitRow.svelte` — one windowed commit row: ref chips, PR and branch-status badges, avatar and metadata columns.
- `git-graph/GitGraphCommitDetail.svelte` — inline commit details contents: message/metadata, changed files + inline diffs, uncommitted commit box (#466).
- `git-graph/GitGraphPrDetail.svelte` — inline PR dropdown contents: actions, description/comments, failed CI checks + logs, review threads (#459, #521).
- `git-graph/GitGraphCommitMenu.svelte` — commit context menu (incl. a local branch pill's "Create pull request…", entry state from `domain/git-graph-create-pr.ts`, #1847) and references disclosure (anchor in `composables/use-git-graph-menu.svelte.ts`).
- `git-graph/GitGraphDialogs.svelte` — rename/name prompts, pull offer, reset/delete suboption modals, PR action and undo confirmations.
- `icons/FilesIcon.svelte` — activity-bar SVG icon.
- `CommandPalette.svelte` — Ctrl+Shift+P command palette UI.
- `QuickOpen.svelte` — Ctrl+P fuzzy file finder: rendering, keyboard handling and store wiring over `state/quick-open-session` (#1577).
- `PickerQuickOpen.svelte` — Quick Open for the portal file-picker window (#190).
- `PickerPane.svelte` — single-pane Explorer surface for the portal file picker (reuses `NavigationBar`, 1-layer `MillerColumns`, and `FileList`; #2087).
- `ContentSearchDialog.svelte` — Ctrl+Shift+F grep-across-files dialog + streamed results.
- `OptionPicker.svelte` — generic secondary list picker.
- `ContextMenu.svelte` — right-click menu renderer (items from context-menu stores).
- `ContextMenuHint.svelte` — command-owned shortcut hint for a context-menu item (`getCommandShortcut`).
- `Modal.svelte` + `modal.css` — base modal shell + shared modal styling.
- `UserReportDialog.svelte` — in-app issue form; closes optimistically, submits through Rust, toasts background failures, and restores saved failed drafts when reopened.
- `SettingsDialog.svelte` — general settings dialog: shows one section at a time, or every matching section while searching (#2271).
- `settings/SettingsSidebar.svelte` — the dialog's search field and section list; its Plugins and Keyboard Shortcuts entries open those dialogs (#2271).
- `settings/SettingsGroup.svelte` — a titled card of Settings rows, hidden while the search excludes all of them (#2271).
- `settings/SettingRow.svelte` — one Settings row (label, description, optional `info` snippet, control slot); `hidden` while the search filter excludes it.
- `settings/SettingToggle.svelte` — the Settings switch (restyled checkbox; extra input attributes forwarded).
- `settings/TranslucencyOpacitySetting.svelte` — "Translucency Opacity" slider row under the Translucency toggle (#1735, #1757).
- `settings/TerminalShortcutSettings.svelte` — terminal line-editing shortcut list and key recorder (#375/#404); recording ends on dialog close or window blur.
- `settings/GitHubReportTokenSetting.svelte` — Settings → Issue Reports: write-only GitHub token entry (save/replace/remove) showing only whether one is saved (#1455).
- `settings/ExperimentalSettings.svelte` — Settings → Experimental feature-flag rows (integrated terminal, git graph).
- `settings/LayoutThemeSetting.svelte` — Settings → Appearance → Layout: selector, Open folder (layouts), Reset to Default, fallback reason (#1306).
- `settings/ThumbnailSettings.svelte` — Settings → Appearance thumbnail rows: Tiles Thumbnail Size and the Details/List row-thumbnails toggle (#1465).
- `settings/settings-select.css` — shared Settings dropdown styling (`.settings-select`).
- `settings/settings-form.css` — multi-field Settings chrome (`.settings-form`, `.settings-field`, `.settings-input`, the label-beside-control `.settings-fields`, visible-checkbox `.settings-switch`, `.settings-button.primary`) used by the Language models editor (#1658).
- `settings/settings-button.css` — shared Settings/Plugins row button chrome (`.settings-button`, destructive `.settings-button.danger`); immediate hover (#1529).
- `PluginsDialog.svelte`, `PluginSettings.svelte` — lazy Plugins configuration surface; installed packages, contribution toggles and descriptor-driven settings, using shared modal ownership and viewport/zoom bounds.
- `KeybindingsSettings.svelte` — keybinding customization UI in settings.
- `ShortcutCheatsheet.svelte` — keyboard shortcut cheatsheet overlay.
- `ThemePicker.svelte` — color/icon theme picker with live preview, commit and rollback; icon options show stable per-pack file samples.
- `RenameDialog`? see `dialogs.svelte.ts`; dialogs present: `DeleteDialog.svelte`, `ConflictDialog.svelte` (paste conflict overwrite/skip), `WorkspaceDialog.svelte` (save/restore workspaces), `ProgressDialog.svelte` (copy/move/extract progress), `InlineNewFolder.svelte` (inline new-entry input — folder or file, per `explorer.newEntryKind`), `FilePicker.svelte` (portal file-picker window).
- `PreviewFolderList.svelte` — folder/ZIP children list in the Preview pane, with the collapsed single-folder indicator; rows go through the shared VirtualList so huge folders render only a windowed slice (#1040).
- `PreviewPane.svelte` — file preview (image/text/markdown/syntax/CSV table); CSV rows use the shared VirtualList with one shared column template and an outer horizontal scroll surface (#666). Image to image, the previous image stays (spinner over it when slow) until the next is decoded, so a selection change never blanks or re-lays out the pane (`e2e/preview-selection-stability.spec.ts`).
- `PreviewDiffView.svelte` — the preview's SCM diff region: working-tree diff with Open File/Stage/Unstage/Discard, or a graph-routed commit file diff (#366); loads through `state/preview-diff.svelte.ts`, renders lines with `PreviewDiffLines`.
- `PreviewDiffLines.svelte` — rendered diff lines: gutters, sigils, highlighted content and per-hunk stage/unstage/discard actions.
- `PreviewCsvTable.svelte` — CSV table preview: sticky header + VirtualList rows sharing `domain/csv-preview.ts` column template (#666).
- `PreviewTextDocument.svelte` — markdown / highlighted code / plain text preview bodies with their typography (frontmatter properties panel, #1039 fullscreen text zoom targets).
- `HtmlPreview.svelte` — sandboxed no-script `srcdoc` HTML preview with browser-style page zoom: Fit (default) / stops / 100% controls and fullscreen toggle (#1332, #1352).
- `PdfPreview.svelte` — lazy canvas PDF surface with centered fit/zoom, pointer-captured pan, annotation links, compact page controls and fullscreen keyboard ownership (#728–#730).
- `TerminalPanel.svelte` — embedded xterm.js terminal panel (#139).
- `StatusBar.svelte` — bottom status bar (selection count, size, path); a “?” at the far left says tile names are hidden and offers to show them (#2262).
- `TitleBar.svelte` — window title bar + tab strip host + window controls.
- `WindowTabBar.svelte` — compressed window tab strip, active-tab reveal and edge scrolling; executes the domain tab-drag reducer effects.
- `TabIcon.svelte` — a window tab's leading icon: git branch, split-tab layout miniature with the focused pane filled (#1935), or (special) folder.
- `WindowTabPicker.svelte` — searchable all-tabs combobox with full pane paths, keyboard selection and anchored positioning.
- `WindowTabMenu.svelte` — lazy-loaded tab right-click menu (Close, Close Others, Close to the Right, Duplicate, Reopen Closed Tab); items supplied by `WindowTabBar` (#1749).
- `window-tab-bar.css` — tab strip chrome scoped to `.tab-area`, including compression and persistent controls.
- `JobsPanel.svelte` — background jobs viewer (Ctrl+J); Retry on failed jobs that carry `retry`.
- `ToastOverlay.svelte` — stacked toast notifications.
- `CrashNotice.svelte` — crash-report banner (#184); Report… lazily loads `state/crash-reporting.ts` to open Report Issue with the crash attached (#1684).
- `UpdateCheck.svelte` — startup host for the update check (#185, #1679): after a 5 s delay, when the once-a-day throttle allows, lazy-loads `UpdateNotice` (keeps the update IPC out of the startup bundle).
- `UpdateNotice.svelte` — update banner: checks on mount; a self-update the backend already downloaded offers "Restart now" (flushes tab state, then `installUpdate`), otherwise "View release". Follows the `autoUpdate` setting.
- `AnimatedBackground.svelte` — canvas background animation host.
- `sidebar-view-registry.ts` — maps sidebar-view ids (owned by `state/sidebar-views.svelte.ts`) to their icon + Svelte component.

## src/lib/state/ — Svelte 5 runes stores + pure pane logic. Business state lives here.

- `src/lib/state/job-reveal.ts` — lazy Show image entry point; cancellation also invalidates pending imports.
- `src/lib/state/job-reveal-effects.ts` — deferred window-owned status refresh and workspace effects for Show image.
- `src/lib/state/file-view-panes.ts` — mounted plugin-view pane handles shared with host reveal routing.
- `src/lib/state/file-view-presentation.svelte.ts` — Explorer-owned, requested-directory/preference-scoped first-paint deadline surviving pane remounts; pending eligibility holds a neutral surface for at most 400ms.

- `clipboard-image-progress.svelte.ts` — independent accepted image-paste lifetimes, retained until clipboard/write/listing settlement; shared by normal and explicit Paste Image.

- `src/lib/state/file-recovery.svelte.ts` — page-created revision-ordered recovery state, explicit inspection/action capabilities and independently retired subscription lifetimes; no module-global active store.
- `src/lib/state/file-recovery-session.svelte.ts` — lazy page-owned recovery loading/reconnection and awaitable idempotent retirement; late imports cannot attach to a disposed page. Contracts in `tests/state/file-recovery-session.test.ts`; browser behavior in `e2e/file-recovery.spec.ts`.

- `file-list-focus-context.ts` — typed borrowed focus-return seam from inline editors to the FileList owner.

- `window-keyboard.ts` — owns window input listeners, exact terminal command dispatch, main-list command versus native-button activation, accepted local input and modifier/chord release on blur or teardown.
- `deferred-focus.ts` — one-shot focus requests cancelled by newer interaction, with a consumer availability check before delayed surface mounting.

- `lazy-dialog.svelte.ts` — per-host pending import ownership, retained constructors and demand-aware failure publication.

- `git-graph-query.svelte.ts` — mounted history/pagination owner, including merge-base target paging; shared reloader, captured query/walk, partial log paint, page-zero cache and invocation-scoped cleanup.
- `src/lib/state/git-graph-detail.svelte.ts` — Selected commit files, mutation refresh and inline diff ownership; files and the diff are request slots (domain/request-slot.ts, #1642).
- `git-pr-mutations.svelte.ts` — repository-scoped pending PR mutation ownership and retained outcomes across graph mounts; uncertain retries require acknowledgement.
- `git-pr-session.svelte.ts` — mounted GitHub badge, PR detail and CI log requests; immutable snapshots, request-slot tokens (domain/request-slot.ts) and disposal.
- `git-branch-status.svelte.ts` — newest-reload-only owner of the graph's trunk-aware branch-status badges (#1081); disposal and superseded reloads cannot publish.
- `git-graph-branches.svelte.ts` — lazy branch/author metadata and cancellable merge-base jump owner; known-coverage fallback and query/popover request coordination.
- `miller-columns.svelte.ts` — Miller columns' ancestor listings (#1642), lazy with the first MillerColumns mount: per-column request slots (a slow read never overwrites a newer one), bounded hidden-listing cache, one directory watch per shown column, listener/watch admission before fresh snapshots, revalidation after unwatched gaps, watcher changes scheduled through refresh-manager, immediate re-reads after local mutations (#598), revision-guarded hide-empty flags.
- `slot-cell.svelte.ts` — reactive home for a `domain/request-slot` slot: untracked `get`/`set` for commands, tracked `view` for `$derived` getters, so commands never subscribe their caller and getters notify only on their own value (#1569).
- `git-graph-actions.svelte.ts` — git-graph mutations (checkout, cherry-pick, merge, reset, branch/tag create/rename/delete, remote delete, pull offer, confirmed undo, F5 fetch) and the prompt/modal state they drive; every mutation ends in `refreshAfterGitMutation`.
- `git-graph-expansion.svelte.ts` — the graph's single inline expansion (commit details XOR PR dropdown) with its measured heights.
- `git-graph-history-filter.svelte.ts` — per-repo branch subset / local-only / remote-only filters (persisted) and the ephemeral file-path filter.
- `git-graph-view-prefs.svelte.ts` — global persisted git-graph layout preferences (columns, avatars, detail metadata, merge muting, branch tracing).
- `git-graph-pr-dialog.svelte.ts` — PR mutation confirmation dialog state, including the explicit retry acknowledgement after an uncertain failure (ADR 0006).
- `git-graph-working-tree.ts` — uncommitted-node stage/unstage/commit orchestration and per-file diff routing (inline or preview pane, #366, #466).
- `git-graph-repo-refresh.ts` — mounted graph's repository watch + debounced external-change reload (#365, #432).
- `git-graph-debounced-reload.ts` — trailing debounce for the path-filter reload; cancelled when a merge-base jump starts (#1281).

- `window-startup.ts` — window-owned settings/theme/plugin startup; disposal prevents late settings from activating plugins.
- `window-session.ts` — composes page subscriptions, startup, one-shot launch address-bar focus, command readiness and post-readiness warm priming with rollback/teardown.
- `window-launch.ts` — destination-keyed seed lifetime and native created/error ownership; labelled failure-phase diagnostics; tear-offs require adoption ACK before source retirement.
- `window-handoff.ts` — correlated native request/acknowledgement transport for tab adoption and warm activation; owns timeout and listener retirement.
- `window-trace.ts` — launch/hand-off/tab-seed tracing: failures and timeouts to the native log in every build, progress phases only in hook builds (#884).
- `load-watchdog.ts` — slow directory-load watchdog (#1022): in-flight trace registry, one threshold timer per load, records a stuck load while pending and replaces it with the outcome; drive-kind resolver registered by `drives.svelte.ts`. Contracts in `tests/state/load-watchdog.test.ts`.
- `plugin-jobs.ts` — window-owned accepted jobs, terminal event reconciliation and cleanup independent of plugin contributions; `windowJobSink` is the store/toast side tests can pair with fake events; registrations may carry `retry` (wrapped so a failed retry toasts like a failed job); `scopePluginJobs` gives each plugin context its own `jobs` (owner recorded, Retry dropped on retire).

- `git-repo-watch.ts` — shared graph/SCM adapter over ordered watch ownership; retains unique native leases until acknowledged release, including retries.
- `git-graph-coverage.ts` — repository observation leases shared by pending graph reads and retained snapshots; listener/watch acknowledgement precedes reads, final release drains acquisition, and UNC polling roots stay uncached.
- `directory-watch.ts` — generic ordered path-lease ownership plus the directory adapter; retains exact release authority across failed teardown and drains late acquisition; reused by Git, thumbnails, Miller columns and drives.
- `src/lib/state/preview-content.ts` — file-kind loaders produce one PreviewContent union; owns per-pane image cache/lifetime, held-image replacement, progressive Markdown reveal + rendered-Markdown LRU (#1418), lazy PDF/video viewers, text fallbacks and rendition upgrades.
- `preview-lifetime.ts` — full-revision preview request and object-URL ownership; stale results cannot publish or revoke a replacement.
- `preview-image.ts` — Preview image load for files and plugin targets: optional display-sized rendition first (`get_preview_image`, any failure falls back to the original, #1054), then asset protocol + off-screen decode, then the backend `read_image_data_url` fallback (paths outside the asset scope, cloud placeholders; the only path in browser mode); blob ownership through the caller's lifetime (#1033).
- `preview-image-cache.ts` — pane-scoped memory of shown Preview images per file version (path + mtime/size/local revision; original or rendition-at-edge): a revisit is a synchronous hit with no request; bounded by count and decoded pixels, never evicts the on-screen entry, owns and revokes its blobs, cleared on unmount (#1014).
- `preview-resolution.ts` — full resolution on demand: loads the shown rendition's original once, off-screen, and hands it back only while that rendition is still shown (#1054).
- `terminal-key-handler.ts` — xterm key adapter: eligible command ownership precedes clipboard/readline effects, with modifier tracking and chord retirement.
- `pdf-preview.svelte.ts` — latest-document/page intent and detached-canvas render lifetimes; releases departed pages and cancels owned PDF workers (#728–#730).
- `terminal-cwd-sync.ts` — terminal-follows-explorer cwd sync controller: one idle|queued state, injected status/write/scheduler deps, epoch guard so late status results never touch a dead/replaced shell (#1566); owns the follow dedupe and reconciles every newly spawned shell with the explorer's current path via `startFollowingShell` (#1580).
- `terminal-session.ts` — frontend terminal reservation/listener/spawn lifetime; drains late resources and serializes restart/stop. Owns the session's only input path (`domain/terminal-input-queue.ts`): opened at start/restart so typeahead is kept, attached at reservation, closed on stop/exit; `insert` builds text (path insertions) in the spawned shell's dialect and holds it across an exited shell for the next start (#709, #882).
- `repo-root-cache.svelte.ts` — bounded reactive repository discovery with positive/negative TTL, shared probes and invalidation-safe publication.
- `owned-registry.ts` — framework-free contribution registration identity; old disposers cannot remove replacements even when values are reused.
- `reactive-registry.svelte.ts` — owned registry whose `values()` is reactive (revision `$state`, written without reading it); backs the command registry so an open palette sees late plugin commands (#1270).
- `ordered-registry.ts` — owned contributions sorted by plugin list position, then registration; shared by context-menu items and plugin settings sections.
- `modal-ownership.svelte.ts` — shared input ownership for mounted and contributed modals; live surface admission precedes DOM suspension; closing releases only the corresponding registration.
- `src/lib/state/modal-focus.ts` — pane dialog focus restoration tracks actual focus ownership across DOM detachment and releases listeners on cleanup; shared modal focus eligibility.
- `src/lib/state/pane-dialogs.svelte.ts` — host-private pane capture handles, transient scope retirement, identity-bound overlay slots, retained portal mounts and shared inert registration for pane-owned content.
- `src/lib/state/preview-diff-actions.ts` — Preview diff-header/hunk stage, unstage, discard admitted against the owning pane (`isPaneBlocked`); a covered owner makes them no-ops (#1099).
- `src/lib/state/preview-diff.svelte.ts` — preview diff loading (working-tree + commit): one request generation, in-flight dedupe for polled UNC repos (#396), no-blank re-check, commit diffs never claimed by the working-tree cache.
- `src/lib/state/dialog-presentation-context.ts` — private scope/visibility/focus context inherited by the shared SDK Modal.
- `src/lib/state/tab-visibility-context.ts` — whether the component's window tab is the shown one; set by `PaneLayoutView`, read by `Modal` so a dialog in a retained hidden tab never owns input (#1959).
- `run-after-close.ts` — runs a command chosen from a modal launcher (the command palette) only after the launcher has released the top modal surface, so the dialog it opens is not closed as the caller.
- `open-with.svelte.ts` — captured application-choice sessions, late-result rejection and single launch lifecycle; on Windows it opens the system dialog instead (#2199).

- `recycle-bin.ts` — turns the native Recycle Bin IPC result into a user-visible failure toast; called by the Trash view's "Open in System File Manager" action (`trash-location.ts`).
- `trash-provider.ts` — eager half of the in-app Trash (#863): registers the built-in `trash://` fs provider (installed by `+page.svelte`) and lazily loads `trash-location.ts`, passing it the startup-graph context-menu registry. `dropTrashEntries` is the drop seam for Trash drags (#1554), forwarding to the lazy route.
- `trash-location.ts` — lazy half of the in-app Trash: lists through `list_trash`, reports unreadable sources once, registers the `scope: "trash"` Restore / Open in System File Manager menu actions, restores selected entries (or, for drops, `completeTrashDrop` → `restoreDroppedTrash` into a chosen folder via `restore_trash_items_to`, #1554) and refreshes open Trash views through the local file-change subscription. Contracts in `tests/state/trash-location.test.ts`.
- `git-graph-component.ts` — resolved lazy graph component cache with an injected importer; coalesces first loads and preserves synchronous cached remounts.
- `git-commit-files-cache.ts` — importable 50-entry LRU for immutable commit file lists; shared across graph remounts and behavior-tested through an injected loader.

- `explorer.svelte.ts` — CENTRAL per-pane store: listing, selection, navigation, view mode; delegates to pane-* modules. First stop for most features.
- `explorer-clipboard.svelte.ts` — per-pane copy/cut/paste (internal, OS file and image clipboard), split from `explorer.svelte.ts`; owns the paste result.
- `explorer-history.ts` — per-pane undo/redo wrapper over the global undo stack, split from `explorer.svelte.ts`.
- `explorer-lineage.svelte.ts` — per-pane lineage peek state (#1431): hidden contributions, lazy `pane-lineage` loader, grouping/holding, and the lineage group Preview target; split from `explorer.svelte.ts`.
- `types.ts` — shared explorer state types (ViewMode, pane shapes).
- `pane-context.ts` — Svelte context for resolving the current pane inside components.
- `pane-mutations.ts` — accepted file mutations: durable filesystem effects, per-path delete receipts/undo parents, navigation-owned pane publication and exact dialog-session completion.
- `pane-refresh.ts` — flicker-free re-list of current dir (streamed chunk accumulation).
- `pane-sessions.ts` — manager-owned pane identities and deferred explorer resources; activation opens restored directories on demand, cleanup drains loads and pane stores (ADR 0002).
- `pane-activation.ts` — cancellable post-paint scheduling of reserved panes; focused panes open immediately and large layouts materialize in bounded batches.
- `pane-viewport.svelte.ts` — window-owned viewport measurements and derived pane geometry; never persists rendered ratios.
- `resize-activity.svelte.ts` — window-wide, token-owned resize activity; automatic workspace reveal pauses until all gestures retire.
- `panel-resize.ts` — fixed/live automatic width preference adapter over the scalar gesture owner.
- `scalar-resize.ts` — captured scalar drafts, frame identity, durable retirement and external-source supersession.
- `pane-resize.ts` — owns captured divider geometry, one coalesced pointer frame, and cancellation on release, blur or component retirement.
- `pane-creation-motion.ts` — per-tab cancellable anchored reveal; captures live bounds/clips, holds frame dimensions stable until settlement (publishing the held width as `--pane-content-hold-x`), carries ancestor clipping into interrupted nested splits, and pauses/finishes entry reflows with the reveal (#1703, #1709, #1718).
- `entry-reflow-motion.ts` — DOM adapter for file-entry FLIP: measure painted entry positions by path, run a synchronous mutation, glide visible moved entries with `entry-reflow` animations tracked in a live registry; reads a pane's content hold, honours a view's `data-entry-reflow-off` (open Folder Peek panels) (#1718).
- `pane-watch.ts` — per-pane observed navigation tickets, lease commit/rollback, pending-change replay and refresh admission.
- `directory-events.ts` — shared native directory event subscription with explicit readiness, retry and late-listener retirement.
- `pane-lineage.svelte.ts` — lazy per-pane entry lineage (#1431): the applicable contribution, debounced `changed` reloads, the 400ms first-paint hold, 300ms held arrivals and the `projectLineage` grouping; counts cycle fallbacks.
- `folder-peek.svelte.ts` — per-pane facade that loads peek policies and resources on first use.
- `folder-peek-session.svelte.ts` — lazy expansion membership, bounded List spill/full-flow/column stage choices (forgotten when a folder closes, #1365), and independently retired child-listing resources.
- `pane-peek-watch.ts` — lazy pane-watch extension for capped child-directory and repository observation.
- `peek-filter.svelte.ts` — lazy per-pane Folder Peek filter (#1510), owned by the peek session: runs the scan while the pane filters and publishes the folders a descendant match keeps (live peek listings win over scanned ones).
- `peek-filter-scan.ts` — bounded breadth-first listing walk beneath a pane for that filter (depth/directory/entry caps, 4 in flight, superseded or cancelled replies dropped, cache reused per root).
- `peek-listing-cache.ts` — lazy, bounded window-wide LRU of the last complete listing each peek published (#1509): a re-opened peek paints it while its first read revalidates; shared directory events and local mutation broadcasts evict.
- `directory-listing.ts` — complete directory snapshots, queued-request supersession, teardown and observation transfer.
- `navigation.ts` — pure back/forward history utilities.
- `src/lib/state/pane-pointer-focus.ts` — pointer gesture focus ownership without cancelling native drag acquisition.
- `src/lib/state/row-focus-ring.ts` — window-global record of whether the last focused file row showed its `:focus-visible` ring; restore-type row focus (a pane's first load, view layout change) requests that state instead of WebKit's key-press heuristic (#1729).
- `src/lib/state/preview-file-hold.ts` — the preview's previous file across active-pane changes, fed to `previewFileFor` from PreviewPane's derived selection (#1729).
- `selection.ts` — pure selection math (range/toggle/anchor).
- `sort-prefs.ts` — per-directory sort preference persistence.
- `refresh-manager.ts` — dedupe/debounce/rate-limit directory refresh requests.
- `pane-refresh.ts` / `pane-watch.ts` (above); `refresh-manager.ts` owns policy layering.
- `git-refresh.ts` — single `git-status-changed` listener; fans out to badge + SCM subscribers.
- `git-graph-refresh.ts` — F5 refresh bus plus importable graph refresh machinery: `createReloader` serializes fetches with generation/dirty guards, `shouldReloadGraphForChange` filters local-action echoes, and `countGraphWalkCommits` excludes woven stash rows from numeric paging (#432, #444). It also owns the process-wide cancellable Git-operation state and applies its per-command IPC phase callback so pull stops offering Cancel during protected local fast-forward (#528). GitGraphView registers its fetch+reload per pane id; the `gitGraph.refresh` command dispatches to the active pane.
- `git-graph-nav.ts` — branch-line jump bus: GitGraphView registers its selection stepper per pane id; the `gitGraph.selectOlderOnLine`/`selectNewerOnLine` commands (Ctrl+Down/Up) dispatch to the active pane (#530). Same shape as `git-graph-refresh.ts`, same reason.
- `git-palette.ts` — pane-scoped Git Graph branch, commit, and stash targets registered in the window-global command palette; commands are available only for the active graph pane (#520).
- `git-graph-undo.ts` — bounded session ledger + active-pane request bus for confirmed graph-operation undo (#513); entries are repository-scoped and contain backend-produced expected-state snapshots.
- `git-graph-file-history.ts` — per-pane SCM-to-graph handoff: buffers a repository-relative file path through a keyed graph remount, delivers directly to an already matching graph, and drops closed-pane requests (#518).
- `git-graph-cache.ts` — bounded per-repo git-graph snapshot cache + `warmGraphSnapshot`/`fetchPage0Snapshot`; extracted from GitGraphView so `git-warm.ts` no longer imports a component; retains the supported 12-tab fan-out. GitGraphView skips its redundant initial reload for a valid cache hit, while local and external changes revoke pending writers and evict a repo's snapshots before remount (#433, #505, arch Finding 7).
- `git-avatar-cache.ts` — bounded process-owned author-avatar result and in-flight cache; visible rows for the same identity share one best-effort native lookup (#514).
- `src/lib/domain/git-avatar.ts` — deterministic author identity normalization, initial selection, and fallback-disc colour (#514).
- `git-status.svelte.ts` — per-entry git status cache store.
- `git-summary-cache.ts` — shared per-repo `git_status` (working-tree summary) fetch: in-flight dedup + short TTL, used by SCM store + git-graph so one change is one scan, not several (#431); Git-change events revoke cached/joinable reads, publication uses current-flight identity, and successful summaries use a bounded 64-entry LRU.
- `scm.svelte.ts` — Source Control state (staged/unstaged/commit, #54).
- `scm-sidebar-actions.ts` — SCM sidebar actions + toasts: init, commit, discard/remove, .gitignore, archive, Trash, abort/continue operation.
- `commit-panel.svelte.ts` — per-pane rune store holding the git-graph uncommitted-node commit editor's live state (#466); wraps `domain/commit-panel` transitions so the in-flight commit guard survives close+reopen (`begin()`/`resetIfIdle()`). Disposed with the pane (like `disposeScmStore`).
- `image-resolution.ts` — bounded cancellable metadata queue and event-owned observation.
- `image-resolution-service.ts` — metadata API admission and shared directory-change subscription.
- `file-events.ts` — cross-window file-change broadcast (affected dirs → all windows).
- `src/lib/state/copy-operations.ts` — the copy session over that shared presentation.
- `src/lib/state/session-operations.ts` — the one presentation shared by both ordered sessions: operation panel, conflict prompts, incremental entries, refresh broadcast and completion reporting.
- `src/lib/state/move-operations.ts` — the move session over it: deduplicated sources, vacated source directories refreshed, no renderer-owned inverse; also the plugin `PluginWorkspace.moveFile` path (#881).
- `paste-operations.ts` — clipboard-mode dispatch to the copy or move session and cut-clipboard release.
- `src/lib/state/html5-file-drag.svelte.ts` — listing/Miller filesystem source MIME and native handoff; Recent private link MIME without OS filesystem export; source lifetime protocol.
- `src/lib/state/sidebar-navigation.ts` — sidebar mouse/keyboard navigation through the active pane's modal ownership gate.
- `src/lib/state/quick-open-session.svelte.ts` — Quick Open query/rows and recursive-search stream lifecycle as one discriminated state: synchronous local matches, trailing debounce, listener-before-start with search-id adoption, synchronous detach before cancellation IPC, superseded-run rejection and browser fallback (#1577).
- `src/lib/state/quick-open-navigation.ts` — Quick Open directory/path navigation: closes Quick Open, then admits the destination pane via `admitsCommandDestination` (#1096).
- `src/lib/state/plugin-dom-ownership.ts` — host-issued component/root identities and nearest-root plugin ownership, shared by mounted contributions and file-drop API admission.
- `src/lib/state/file-drop-targets.svelte.ts` — plugin element registrations, terminal disabled/modal resolution and idempotent teardown; reactive position-feedback identity shared with row/panel class bindings.
- `src/lib/state/dispatch-file-drop.ts` — shared native/DOM/pointer completion admission, immutable plugin delivery and gesture-scoped async cleanup.
- `drop-operations.ts` — drop source-path extraction and dispatch to the copy or move session.
- `conflict-resolver.svelte.ts` — paste conflict resolution state (overwrite/skip/cancel).
- `clipboard.svelte.ts` — cross-pane/window revisioned file clipboard state and Cut ownership reconciliation.
- `src/lib/state/drag-clock.ts` — native process clock calibration with renderer performance.now, IPC uncertainty bounds and runtime identity.
- `drop-hover.ts` — live drag hover owner; re-hit-tests a stationary drag after List virtualization/layout.
- `drag.svelte.ts` — shared drag state, cross-window gesture sequence, HTML5 observation history, bounded shared completion receipts and native provenance expiry (dataTransfer is unreliable in Tauri).
- `undo.svelte.ts` — revisioned native-history projection; queued writes retain their receipts so Undo targets the entry captured at intent.
- `undo-helpers.ts` — pure completion labels for renderer and native-only history actions.
- `tests/state/undo-helpers.test.ts` — completion labels for native replacement history and recursive batch presentation; executable renderer input remains the separate UndoAction contract.
- `operations.svelte.ts` — progress tracking for copy/move/delete/compress/extract.
- `delete-request.svelte.ts` — a pane's own pending delete confirmation, owned by its explorer and read by that pane's `DeleteDialog` (#1956).
- `rename-request.svelte.ts` — a pane's own inline rename (draft, error, submission, owning editor), owned by its explorer and read by that pane's rows (#1960).
- `dialogs.svelte.ts` — global dialog open/close state (overlays/pickers/etc; delete confirmation and inline rename are pane-owned); boolean overlays live in one reactive set keyed by the overlay registry (see below).
- `src/lib/domain/overlays.ts` — boolean overlay registry (#1565): id tuple + pure open/close/toggle/closeAll/any over an immutable set. Add a payload-free dialog by adding one id.
- `report-token.svelte.ts` — saved-GitHub-report-token state (configured/absent/unavailable) with save/clear through the write-only native commands (#1455).
- `crash-report.svelte.ts` — session holder for the launch's crash file: offered by the notice, then attached to Report Issue until a report is submitted (#1684).
- `crash-reporting.ts` — on-demand crash → report draft + dialog orchestration, kept out of the startup bundle (#1684).
- `user-report-draft.svelte.ts` — debounced localStorage text drafts, window-lifetime image selections, and exclusive Report Issue submission ownership; accepted reports clear only the unchanged draft they submitted.
- `context-menu.svelte.ts` — context menu open state + position.
- `context-menu-items.svelte.ts` — registry for plugin-provided context-menu items.
- `command-definitions.ts` — command palette command definitions (assembles command modules).
- `commands.svelte.ts` — command registry + palette store (frecency history in the shared history store, #2178); required destination scope and optional affected-pane resolver govern execution and keyboard admission.
- `commands/shared.ts` — shared helpers for command modules.
- `commands/file-commands.ts` — file ops commands (new/rename/delete/copy...).
- `commands/navigation-commands.ts` — navigation commands (back/fwd/up/goto).
- `commands/active-pane.ts` — shared active-git-graph predicate that makes duplicate shortcuts such as F5 and Ctrl+Z mutually exclusive between file and graph commands.
- `commands/pane-commands.ts` — split/close/focus pane commands.
- `commands/view-commands.ts` — view-mode/sort/show-hidden toggle commands. Hot.
- `commands/general-commands.ts` — misc app commands (settings, palette, etc).
- `commands/system-actions.ts` — system actions not touching pane state (open terminal, reveal).
- `keybindings.svelte.ts` — customizable keybinding store (chords, conflicts); persists to keybindings.json per command through `config-merge-sync`, seeding a missing file once from the retired localStorage keys (#2176).
- `command-shortcut-label.ts` — `shortcutSuffix(commandId)`: " (Ctrl+H)" prose hint from the effective binding, empty when unbound.
- `shortcut-recorder.ts` — owned shortcut recording timer, cancellation and completion callbacks.
- `window-tabs.svelte.ts` — tab management (open/close/reorder/active). Central for tabs.
- `window-tab-actions.ts` — tab context-menu actions on the manager: Close Others / Close to the Right (anchor activated first, each close restorable), Duplicate, and the menu's item list (#1749).
- `pane-inheritance.ts` — `inheritPanePresentation`: what a new tab or split pane takes from its source pane (file view, hidden lineage groups, Miller columns choice; #1964).
- `window-tabs-pane-prefs.ts` — per-pane commit graph (#272) and SCM panel override (#434) accessors for the tab strip, split from `window-tabs.svelte.ts`.
- `window-tabs-persistence.ts` — persist/migrate window tab tree (PersistedNode).
- `tab-transfer.ts` — window-local pointer marker identity and acknowledged native tab transfer.
- `closed-tabs.ts` — closed-tab LIFO stack for Ctrl+Shift+T.
- `focused-window.ts` — last-focused window path/viewMode for Ctrl+N inheritance.
- `warm-activation.ts` — owns parked-window observation, reveal/navigation admission, acknowledged activation and retirement.
- `warm-window.ts` — native warm-pool adapters and acknowledged reuse; integrates the activation owner.
- `page-foreground.ts` — `warmMode()` and the page's one foreground gate: a parked or measuring warm window defers drive pushes/poll and file-operation recovery until its activation commits (#931).
- `window-appearance.ts` — shared window creation options for fresh and warm windows: the Translucency material's transparency + effects (`domain/translucency.ts`, #1733, #1757), and exact feature-injected WebView2 environment arguments in Windows E2E.
- `window-title.svelte.ts` — resolves launch-home context and keeps the native OS title synchronized with the active pane directory.
- `window-close.ts` — owns synchronous close admission, native close requests, terminal destruction and failure recovery.
- `window-chrome.ts` — owns native maximize-state observation, resize query coalescing, and late listener/read retirement.
- `opaque-background.ts` — caches the page's opaque theme colour for windows that have yet to boot, and returns it for a window turning opaque (#1923).
- `window-translucency.svelte.ts` — the platform's window material (published by `src-tauri/src/translucency.rs`) and this window's own: an open Windows window follows the setting, native side first (`followMaterialSetting`, #1923), and a macOS one keeps what it was built with (`followTranslucencySetting` keeps the site demo's frame following the setting instead); drives `data-native-backdrop`/`data-material` and the Settings rows (#1757).
- `acrylic-compensation.ts` — resolves the window body and island fills through a probe and sets the compensated `--acrylic-*-fill` colours on an acrylic window (#1966); driven by the material effect in `routes/+page.svelte`.
- `workspaces.svelte.ts` — save/restore named workspaces.
- `bookmarks.svelte.ts` — sidebar bookmarks store.
- `config-document.ts` — `createConfigDocument`: shared init/migrate/reload/write-through lifecycle for bookmarks.json (#1568); shape gates and the migration value are per-file options.
- `keyed-config-document.ts` — `createKeyedConfigDocument`: a JSON object config file written per key through `config-merge-sync`, unseeded (the file is the truth: deleting it is a reset), reads adopted with dirty keys kept; folder-views.json and manual-hidden.json, keyed by folder (#2130).
- `recent-files.svelte.ts` — recent files store.
- `shared-history.ts` — native history IPC FIFO, accepted-write flush, epoch-guarded refresh and store registration; browser fallback keeps local history.
- `picker-search.ts` (state) — revision-owned delayed picker search; new input/close revoke stale results before the debounce.
- `file-picker-prefs.ts` — persists the portal file picker's sidebar and Miller column expand/collapse state independently from main Explorer settings (#2103).
- `frecency.svelte.ts` — zoxide-style frecency path ranking.
- `drives.svelte.ts` — discovered volumes and mounted-root reactive store; refreshes on `drives-changed` pushes, polling slowly while the backend pushes and quickly otherwise; feeds start only through the page foreground gate (#931).
- `drive-opening.ts` — coalesces mount requests; navigates only after mounting succeeds and reports failures.
- `home.svelte.ts` — cached home directory (sync `.value`).
- `sidebar-views.svelte.ts` — activity-bar sidebar view registry (#52).
- `folder-views.svelte.ts` — per-folder view overrides (e.g. thumbnail size, #8762); per-folder merge writes (#2130).
- `folder-tile-size.ts` — a folder's effective tile size (valid override, else global `thumbnailSize`) for TilesView, the context menu, "Tile View: Set Size" and `FileViewPane.tileSize`.
- `tile-names.ts` — hidden Tiles names (#2226): `admitInlineRename()`, the gate `explorer.startRename` asks; with `tileNames` off in a Tiles pane it refuses and shows a toast whose "Show names" action turns names back on.
- `tile-size-context.ts` — Svelte context carrying the pane's tile size from PluginFileView to `ui/file-tiles` without `size`.
- `empty-folders.svelte.ts` — lazy empty-folder resolver (avoids per-subdir read_dir, #129).
- `media-durations.svelte.ts` — lazy, batched, revision-cached (size+mtime) video-duration resolver for the Details Length column; rendered rows request, listings never carry durations (#995).
- `batched-entry-resolver.svelte.ts` — generic lazy per-row metadata resolver (same-tick batching, bounded concurrency, size+mtime revision cache, abortable `dispose`, owner-tagged `requestAll`/`cancel` for folder-wide requests with per-batch abort); backs Length and plugin Details columns (#995, #1523, #1531).
- `length-sort.svelte.ts` — Sort by Length (#1531), startup side: reactive `entryLengthSeconds`/`lengthRevision` and `trackLengthSort` (Explorer's folder-wide request effect), lazily importing `length-sort-requests.svelte.ts` on the first Length sort.
- `length-sort-requests.svelte.ts` — Sort by Length resolver side (#1531): reads video durations else plugin `lengthSeconds`, and `createLengthSortRequests` requests every eligible listing entry per Explorer owner, withdrawing on leaving the sort or folder.
- `manual-hidden.svelte.ts` — per-folder manually-hidden entry registry; per-folder merge writes (#2130).
- `open-history-access.svelte.ts` — startup-light seam for the open history (#1525): registers the `api/open.ts` `onFileLaunched` listener, lazy-loads the store on first launch/mutation/read, reactive `lastOpenedAt` for FileItem and the "opened" sort.
- `open-history.svelte.ts` — shared file open history for Details "Date opened" (#1525, loaded lazily): records successful launches, lazy tolerant load, BroadcastChannel publication, coalesced saves that replay unsaved changes over the stored document.
- `open-history-combined.svelte.ts` — what Details "Date opened" reads (#1526, lazy): app history merged newest-wins with a batched, TTL-cached resolver for OS recent-file times (`api/os-opened.ts`); off when `osRecentSources` is disabled.
- `settings.svelte.ts` — global settings store (toggles, defaults). Very hot for feature flags. `reloadFromDisk()` adopts external settings.json edits (#599).
- `settings-input.ts` — Pure persisted-settings input contract: normalization against defaults, enum/numeric validation, unknown-key carry-through, size bound (split from settings.svelte.ts, #1679); `parseSettingsBlob` (parse, migrate, migration diff) and `keepLocal` (a re-read file with this window's dirty keys and preview pane kept, #2093).
- `settings-types.ts` — the `Settings` shape (`NavBarButtons`, `ColumnVisibility`, `PaneLayoutMode`), re-exported by `settings.svelte.ts` (split for the file-size budget, #2093).
- `config-merge-sync.ts` — `createConfigMergeSync`: one config file's per-key merge writes, dirty keys tracked by revision until a write confirms them, the writer's document as `seed`, failed writes retried with backoff, one-off writes (#2093), reads as empty merges in the same queue and `seed` opt-in (#2130); settings.json's writer, and folder-views.json's and manual-hidden.json's through `keyed-config-document.ts` (#2130), and keybindings.json's (#2176).
- `settings-toggles.ts` — `TOGGLE_SETTINGS` metadata and `generateToggleCommands` for the command palette (split from settings.svelte.ts, #1523).
- `update-request.svelte.ts` — manual "Check for Updates" request counter (#1901); `UpdateCheck` loads `UpdateNotice` past the throttle when it moves and the notice reports the outcome.
- `icon-theme.svelte.ts` — transient icon-pack preview and reactive resolution against saved settings and applied color-theme CSS revisions; previews never persist.
- `window-size.svelte.ts` — reactive `window.innerWidth`/`innerHeight` tracker (`windowSizeStore`); `+page.svelte` syncs on mount/resize. Feeds preview-pane auto-dock (#467).
- `theme.svelte.ts` — active theme state + CSS var application.
- `user-theme-sheet.ts` — the user colour themes `<link>` (#1996): generation-guarded loads that swap in a new sheet only once it loaded; a failed load keeps the previous sheet and is logged. `app.html` adds generation 0 before the bundle.
- `layout.svelte.ts` — eager layout-theme half (#1306): `layoutStore` paints `data-layout`/`data-layout-base`/`data-density` and injected layout sheets from a localStorage cache before mount, exposes the island arrangement, pane divider size, Details/List row heights and the applied `compact` density (#1878); `start()` follows `settings.layoutTheme` and `settings.compact` through the lazy controller.
- `layout-controller.svelte.ts` — lazy layout-theme half (#1306): lists `layouts/`, resolves/falls back with one notice, loads the lazy built-in sheets (Hairline Ledger) and, when `compact` is on, the compact density sheet after them (#1878), detects rule-less user CSS, generation-guards concurrent applications; used by the settings UI and layout picker.
- `config-watch.ts` — applies `config-file-changed` to the settings/theme stores; `handleConfigFileChanged` is the routing seam (#599).
- `terminal.svelte.ts` — embedded terminal panel state (#139).
- `site-demo-boot.ts` — site-demo build only: separate in-memory local/session storage, `hello`/`init` handshake with a same-origin parent (timeout → built-in fixtures), seeds the `domain/demo-boot.ts` plan, installs the fixture world (failing closed to the built-in fixtures) and demo shell, starts the bridge with the boot report.
- `site-demo-bridge.svelte.ts` — site-demo host bridge: same-origin postMessage requests (settings, keybindings, commands, navigation, panels, custom theme, readFile, focusApp) and store-derived events (`ready`, `appearance`, `settings`, `panels`, `navigate`, `select`, `fs-change`, `overlay`, `open-external`, `window-control`, `window-drag`). Protocol doc: `screenshots/design/website-rehaul/overhaul/bridge/README.md`.
- `site-demo-bridge-seams.ts` — the bridge's pure decisions: focusApp's target order, change-only `appearance` emission, `window-control` forwarding, the `overlay` event's `kind`.
- `site-demo-window-drag.ts` — site demo: pointer drags on the title bar's drag region (`titlebar.startsWindowDrag`) become `window-drag` bridge events for the host's window; installed only by the bridge.
- `site-demo-tap-open.ts` — site demo: the host's touch layout (`setTouchLayout`): a single tap opens a row through its double-click path, text fields ≥16px, no keyboard-cursor ring on rows; installed only by the bridge.
- `site-demo-catalog.ts` — site-demo catalog (themes with probed colours, layouts, icon themes, commands with keybindings) and the panel ↔ setting/command map.
- `site-demo-terminal.ts` — site-demo shell behind the mock PTY: `ShellFs` over the mock filesystem, mutations through mock commands, panes refreshed via `directoryChanged`.
- `jobs.svelte.ts` — background jobs store (Ctrl+J); `retryJob` runs a failed job's `retry` once, then drops the entry or keeps it with the new error; a retrying entry is active (`isJobActive`: not dismissable or cleared); `dropRetries(owner)` for retired plugins.
- `toast.svelte.ts` — toast notification store.
- `rename-suggestion.svelte.ts` — inline-rename autocomplete providers (#215).
- `thumbnail-cache.ts` — client-side thumbnail cache + in-flight dedupe; keys carry `thumbnailVersion` (modified time to the nanosecond via `modified_nanos`, and size: #1937, #2046). Hot for preview perf.
- `thumbnail-loads.ts` — thumbnail loads shared by cache key: micro/full pools, queued work only for an on-screen watcher (#136), responses that outlive their tile still reach the cache, and a remount joins the load in flight. Hot.
- `persisted.ts` — localStorage-backed persistent-state utility (SSR/test guards); serialized config-file writer plus `isConfigWritePending`/`lastWrittenConfig`, the echo-suppression facts config autoreload reads (#599); `mergeConfigQueued`, the per-key merge queue settings and plugin storage write through (#2093).
- `startup-timing.ts` — boot/list/settings/commands/readiness milestones; main-window report also records app-run-to-ready on the Rust monotonic clock. The main window also mirrors each mark (and a bounded heartbeat) to the native log as `Startup(webview-progress)` while startup is pending (#936).
- `tab-display.svelte.ts` — computes tab titles/icons: git-root decoration, VS Code-style disambiguation, multi-pane title joining.
- `git-warm.ts` — wires the pure git-warm scheduler to the repo-root probe + git-graph/SCM cache warmers.
- `pane-delta-sync.ts` — per-pane sub-8 KiB `PaneDelta` patch applicator and `Invalidate` fallback controller (#2007).
- `pane-range-source.ts` — Phase 2 pull-based raw `TEL1` range cache with bounded LRU eviction and explicit `queryPanePaths` materialization (#2007).
- `tab-transfer.ts` (above).

## src/lib/api/ — invoke() bridge to Rust. Thin IPC wrappers; grep here for Tauri command names.

- `src/lib/api/native-file-drag.ts` — host native drag start channel and enriched receiver event contract.
- `image-resolution.ts` — lazy source pixel metadata IPC; virtual paths are unavailable.
- `open-history.ts` — read/write the app-data open history document (#1525).
- `os-opened.ts` — `os_opened_times` IPC: OS last-opened epoch ms per path; any failure is `{}` (#1526).

- `pdf-preview.ts` — bounded native PDF bytes, lazy PDF.js worker/readiness, cancellable page rendering and validated native annotation-link dispatch (#728–#730).

- `src/lib/api/file-recovery.ts` — recovery IPC facade with exact renderer/subscription identities and failed-ack cleanup; list/inspect/restore and renderer-bound subscription commands are registered; page-owned UI activation is deferred until foreground readiness or explicit demand.

- `environment.ts` — home/launch environment and startup telemetry IPC.
- `drives.ts` — drive enumeration, mount, unmount and eject IPC.
- `clipboard-image.ts` — clipboard bitmap detection and save IPC.
- `plugin-jobs.ts` — accepted plugin job result types and image/provider job IPC.

- `common.ts` — mock-aware `invoke`, error extraction, Result types. Base of every api call.
- `native-resource-session.ts` — one acknowledged renderer generation shared by directory/Git IPC and the ordered history-summary channel; only failed acknowledgement retries.
- `file-history.ts` — typed native history push/clear/execute IPC and revisioned summary subscription.
- `src/lib/api/copy-session.ts` — the ordered-session transport: one acknowledged request with request-local events, single-use conflict replies, cancellation handshake and native history settlement; copy and move share its registry.
- `src/lib/api/move-session.ts` — the ordered move request over that transport.
- `file-mutations.ts` — acknowledged forward mutation IPC; applies the settled native history summary before returning a receipt or warning.
- `directory-wire.ts` — decodes the binary native listing format, validating every column (including the optional sub-second `modified_nanos` column, #2046), and reconstructs exact immutable domain entries.
- `directory-wire-encode.ts` — byte-identical TypeScript encoder of that format for the mock backend and tests, kept out of the startup bundle.
- `pane-session.ts` — typed IPC wrappers for Rust-authoritative `PaneModel` sessions, sub-8 KiB `Channel` deltas, raw `TEL1` range reads (`pane_read_range`) and wire-path queries (`pane_query_paths`) (#2007).
- `mock-pane-sessions.ts` — browser/E2E mock handlers for `pane_open_session`, `pane_close_session`, `pane_update_view`, `pane_read_range`, `pane_query_paths` (#2007).
- `tab-transfer.ts` — typed IPC wrappers for the atomic Rust cross-window tab transfer registry (`tab_transfer_begin`/`claim`/`cancel`) (#2007).
- `files.ts` — all file-op IPC (list, create, rename, copy, move, delete, estimate), including typed per-path trash/restore outcomes. Hot.
- `media.ts` — `get_media_durations` IPC wrapper (Details Length column, #995).
- `frontend-log.ts` — forwards diagnosable webview failures to the native rotating log.
- `user-themes.ts` — URL of the user colour themes stylesheet (#1996): the `usertheme:` scheme in the app, the mock's blob sheet in the browser.
- `action-trail.ts` — `recordAction(kind)` fire-and-forget IPC for the recent-actions trail (#1688); called from `executeCommand` and the load watchdog (navigation kind).
- `load-diagnostics.ts` — `record_slow_load` / `recent_slow_loads` IPC for slow directory-load records (#1022).
- `e2e-hooks.ts` — the single frontend E2E hook gate: `E2E_HOOKS_ENABLED` (literal `VITE_E2E_HOOKS === "1"`, not DEV) and `loadE2EHooks()`, the only importer of `src/test-support/`; documents the orphan-chunk rule (#457, #884).
- `mock-invoke.ts` — mock backend core for browser/E2E (no Tauri): merges the command-family tables and applies the copy/move session and history receipts. Lazily imported by `common.ts` outside Tauri. Open when E2E data wrong, then follow the command's family module.
- `mock-dispatch.ts` — raw mock dispatch: the installed command table, invocation counting, injected failures and latency; family modules re-enter through `invokeMockCommand` here (keeps the graph acyclic).
- `mock-files.ts` — mock filesystem family: listings (incl. synthetic `/perf` dirs), create/rename/delete, Trash, archives, file history, ordered copy/move session.
- `mock-file-texts.ts` — mock text written through the mock (`mockWrittenFiles`) and the move of a file's text into/out of the Trash with its entry.
- `mock-file-recovery.ts` — mock File Recovery family: retained-destination records, budget and subscription snapshots.
- `mock-preview.ts` — mock preview/media family: thumbnails, image/PDF/video previews, image crop, folder previews, media metadata.
- `mock-git-state.ts` — shared mock Git repository state: working tree, hunks, commit graph, refs, synthetic load-test repos.
- `mock-git.ts` — mock Git working-tree family: status, stage/discard, commit, diffs, aborts, watching, cancellable fetch/pull.
- `mock-git-history.ts` — mock Git history family: log, refs, branches/tags, checkout/merge/rebase/reset, undo, PR/CI.
- `mock-clipboard.ts` — mock OS clipboard family: published file list, cut leases, report attachments.
- `mock-search.ts` — mock search family: Quick Open, streaming name search, content search; like the native walkers, skips dot-named entries below the root.
- `mock-ai.ts` — mock AI and plugin-job family: operations, connections, presentation, generation jobs.
- `mock-system.ts` — mock app/system family: drives, startup/crash diagnostics, updates, warm windows, terminals, config, plugins, themes.
- `mock-control.ts` — single typed control surface (`MockControl`, `getMockControl()`) e2e specs/tests use to set fixture overrides, failure/latency injection, and call mock-invoke's test hooks, replacing ad hoc `globalThis.__mockXxx` globals; also `MOCK_LOCAL_KEYS`, the named localStorage flag keys mock-invoke reads/writes (#869).
- `mock-fixtures.ts` — static fixture data for mock-invoke.ts: the seeded fake filesystem tree (`mockFiles`), fake file contents, the fake drives list, and the fake commit graph shape/refs (#869).
- `mock-file-history.ts` — browser-only fixture history for UI tests; native policy lives in Rust.
- `mock-file-history-execution.ts` — browser-only fixture inverse execution against mock filesystem commands.
- `history.ts` (api) — shared history IPC adapter and canonical directory-key migration.
- `search.ts` — fuzzy file search + content search IPC + streaming. Hot.
- `git.ts` — git status decoration + SCM (stage/commit/diff) IPC.
- `git-log.ts` — git history / commit-graph IPC (#57), including mutation snapshots and authoritative graph undo (#513).
- `thumbnails.ts` — image/video thumbnail, folder preview, palette-extract IPC.
- `archive.ts` — zip compress/extract/preview IPC.
- `config.ts` — JSON config persistence + user theme CSS file IPC.
- `layouts.ts` — `list_user_layouts` / `ensure_layouts_dir` IPC for user layout themes (#1306).
- `os-clipboard.ts` — native file clipboard publish/snapshot/CAS IPC plus text and image helpers.
- `terminal.ts` — embedded terminal spawn/write/resize IPC (#139).
  Terminal output/exit/cwd events go through `listenTerminal`: Tauri events natively, `mock-terminal.ts` in the browser.
- `mock-terminal.ts` — mock PTY: terminal commands with seq-ordered input admission and an in-memory output/exit/cwd event channel; an installed backend (the site demo's shell) answers, otherwise the terminal stays silent.
- `mock-git-fixture.ts` — fixture repositories for the mock backend: wraps the command table so git commands under an installed fixture repo answer from its commits/diffs plus a live HEAD/index over the mock filesystem (status, diff, stage/unstage, hunk patches, discard, commit, ignore, trash untracked; fs changes inside a repo emit watcher git changes); other mutations refused; everything else falls through to the built-in repo.
- `mock-world.ts` — installs a converted fixture world into the mock backend (listings, text, trash, home, drives, repos; clears File Recovery records) and per-file media hooks that follow renames/moves/copies; `uninstall()` restores everything it replaced.
- `mock-fs-changes.ts` — the mock filesystem's change feed: every mock mutation (commands, copy/move sessions, undo/redo) publishes `{op, path, from?}` once; observers run isolated and never change an outcome.
- `mock-world-media.ts` — fetch-once media loader for fixture assets: downscaled JPEG thumbnails, data URLs and bytes; failures are not cached.
- `activate.ts` — resolve what double-click/Enter activation targets.
- `ai-organize.ts` — AI "where does this file belong" IPC (#158).
- `ai-rename.ts` — AI rename suggestion IPC (#145).
- `crash.ts` — crash-report capture bridge (#184).
- `user-report.ts` — typed `submit_user_report` IPC wrapper (`useGitHubToken` route flag) and the write-only report-token commands (#1455).
- `update.ts` — `prepareUpdate(autoInstall)` / `installUpdate` (#185, #1679).
- `update-throttle.ts` — once-a-day update-check throttle (localStorage), split out so the startup bundle omits the update IPC.
- `warm-pool.ts` — warm-window pool IPC wrappers.
- `open.ts` — open files in the default/chosen app, image viewer (with siblings), or a terminal.
- `trash.ts` — `list_trash` / `restore_trash_items` IPC for the in-app Trash; restore is a native mutation reply keyed by opaque entry IDs.
- `system.ts` — OS/window-shell plumbing: picker response, native window theme, ffmpeg path. Not filesystem.
- `window-controls.ts` — title-bar button routing (`windowControlRoute`): the site demo hands every button to its host (`MockControl.windowControl`); elsewhere close runs `requestWindowClose`, minimize/maximize act on the native window.

## src/lib/composables/ — reusable behavior modules (`.svelte.ts` = runes-aware).

- `use-lazy-dialog.svelte.ts` — binds one dialog open predicate to its loader and retires it with the host effect.
- `use-preview-fullscreen.svelte.ts` — Preview fullscreen controller shared by file images and plugin targets: toggle/exit, zoom/pan state, wheel/pointer/click handlers and keys (`createPreviewFullscreen`, effect-free and unit-tested), plus the window key listener and `data-preview-fullscreen` attribute (`usePreviewFullscreen`) (#1033).
- `window-overlay.ts` — `windowOverlay` action for full-window overlays mounted in the window body (dialogs, menus' dismissing backdrops): while any is mounted the root carries `data-window-overlay-open` and `+page.svelte` raises `.main-content` above the title bar and status bar (#1859).
- `use-light-theme.svelte.ts` — reactive light/dark color-scheme flag (MutationObserver on `data-theme`) for picking the hljs palette.

- `src/lib/composables/use-entry-git-status.svelte.ts` — one derived Git status presentation per entry (explicit directory or pane path, `showGitStatus` gate), shared by GitStatusBadge and EntryName/FileTile name tint (#1852).
- `src/lib/composables/use-entry-appearance.svelte.ts` — reactive clipboard, manually-hidden/dotfile and empty-folder appearance shared by EntryCell and FileTile.
- `use-item-interactions.svelte.ts` — shared click/select/activate logic across views.
- `use-inline-rename.svelte.ts` — inline rename edit lifecycle.
- `use-job-retry.ts` — Retry for a failed job entry; moves focus to the replacement entry (or the panel) after success.
- `use-marquee-selection.svelte.ts` — rubber-band marquee: candidate set + hit-testing.
- `use-type-ahead.svelte.ts` — type-to-select matching in file lists.
- `use-column-resize.svelte.ts` — One keyed resize owner with session-local Details widths, visibility projection and ordered retirement.
- `use-drop-target.svelte.ts` — directory-entry drop-target behavior; `retireDropFeedback` ends every folder's feedback at once (drop, dragend, leave).
- `use-native-drop-target.svelte.ts` — position-based drop target detection, shared pane/window owner resolution and live modality admission for deferred destinations.
- `use-native-drop-handler.ts` — handle native (external) OS file drops.
- `src/lib/composables/observe-active-directory.svelte.ts` — lifecycle-owned plugin observation of the active workspace directory without polling or cloning its listing.
- `use-external-drop.svelte.ts` — external file drops into the app.
- `use-external-drag.svelte.ts` — native OS drag out to other apps (VSCode/Finder).
- `use-pointer-drag.svelte.ts` — pointer-event drag for macOS (in-app DnD). [modified on branch]
- `use-pointer-intent.svelte.ts` — pointer-vs-keyboard intent for pickers.
- `use-sidebar-drag.svelte.ts` — lightweight sidebar-item pointer drag (macOS).
- `src/lib/composables/tab-seam-marks.ts` — lazily loaded Floating Islands tab marks: measures the active tab and title bar, updates the inline SVG strip shade (with the tab's hole and the surface's corner pockets), key shadow and the one outline (tab plus the surface's top edge, #1785) in place.
- `src/lib/composables/use-tab-seam.svelte.ts` — loads and attaches `tab-seam-marks` while the islands layout is active; repaints on tab changes.
- `src/lib/composables/tab-reorder.svelte.ts` — live tab drag-reorder state: captures resting slots, shows the insertion index and per-tab displacement, and ends with the move plus the FLIP glide (#1749).
- `src/lib/composables/tab-strip-dom.ts` — window tab strip DOM helpers: slide transition (restoring a reversed leaving tab's selected state), reveal glide, title-fade fit check, and the strip's room measured on the title bar's room box so its own writes never loop a ResizeObserver (#1734); the icon-carrying drag ghost and the drop/cancel FLIP glide (#1749).
- `src/lib/composables/tab-strip-motion.svelte.ts` — window tab strip motion state: the tabs the strip lays out (a frame late while a tab slides), width/start eases and the reveal glide flag, on an injectable frame scheduler (#1734).
- `src/lib/composables/tab-strip-start.ts` — Floating Islands tab strip start (#1785): measures the strip area against the title bar and reports the padding that puts the first tab's foot past the surface's rounded top-left corner.
- `src/lib/composables/use-sidebar-drag-end.ts` — source-bound document dragend capture, bookmark fallback and gesture retirement.
- `src/lib/composables/use-sidebar-file-drop.ts` — MIME-scoped Quick Access pinning and bookmark reorder, independent of retained file consumers.
- `src/lib/composables/use-dom-directory-drop.ts` — shared importable folder/breadcrumb/tab/listing/Miller DOM transfer destinations and copy policies.
- `use-content-search.svelte.ts` — content-search stream lifecycle for the dialog: one run per search owns its listener (detached synchronously before an unawaited cancel, #1579) and attributes events only by its start IPC's id (#1581).
- `use-file-watchers.ts` — subscribe file-change/event listeners.
- `use-window-lifecycle.ts` — window lifecycle (focus/close/resize) handlers.
- `use-pane-dividers.svelte.ts` — single captured divider gesture per workspace; pointer/keyboard adapter with geometry and lifetime validation.
- `use-pane-canvas-size.svelte.ts` — synchronous before-paint presentation sizing of the CSS-filled canvas; absolute pane frames cannot feed back into its ResizeObserver (#1703).
- `use-file-view-width.svelte.ts` — FileList's layout width from a hold-excluding probe inside ResizeObserver delivery; commits width and paint-only inset together, wrapping a held reveal's reflow in the entry FLIP (#1061, #1718).
- `use-pane-creation-motion.svelte.ts` — Svelte pre/post-update animation binding; pointer-gesture pause/release, keyboard settlement, reduced-motion, resize, scroll, divider input and teardown cancellation (#1703, #1709).
- `use-inline-panel-width.svelte.ts` — mount-owned contribution of visible inline accessories to the pane viewport.
- `use-panel-resize.svelte.ts` — localStorage width preference adapter for Sidebar, SCM, Miller and Git columns.
- `use-git-graph-menu.svelte.ts` — git-graph commit menu / references disclosure anchor: cursor or trigger positioning under zoom, viewport clamp, captured scroller position and focus (#1082).
- `use-resize-owner.svelte.ts` — shared axis-aware pointer capture, geometry, keyboard and activity lifetime.
- `use-controlled-size.svelte.ts` — external-source size adapter; transient drafts, final commits and value-based source supersession.
- `use-list-columns.svelte.ts` — List column virtualizer over `buildListModel`; synchronous content-box sizing, wheel ownership (a scrollable card first), editor pinning, card scroll offsets, the grip drag session (window-level release, clamped to the card's column) and preview, entry/card reveal and settled callbacks.
- `spring-load.ts` — eager spring-loaded peek facade (#1242): every drag backend reports the element under the drag (`springHover`), drop/end (`springEnd`) and pending-replay holds (`springHold`); free while Folder Peek is off, lazy-loads the driver with its eager dependencies injected.
- `spring-load-driver.ts` — lazy spring-load driver: `observeSpringHit` (pane, identity anchors, folder eligibility from the element under the drag) and `createSpringLoadDriver` (controller, per-pane apply one macrotask later, holds).
- `surface-drop-feedback.ts` — drop feedback for a List card's own surface: target resolution (nested pseudo-row or the card's folder, never a row) and retiring feedback when the pointer reaches a row inside it.
- `use-list-motion.svelte.ts` — applies `domain/list-motion.ts` plans to the List canvas for user peek toggles only (FLIP, conveyor clip, card growth, sanitized ghosts in an inert layer, finish-on-interrupt).
- `use-row-grid-view.svelte.ts` — shared virtualization wiring (rows, DnD, new-folder sentinel, scrollToIndex) for Tiles view.
- `use-tile-panels.svelte.ts` — Tiles panels (#1241): builds `buildTilePanelModel` from the peek rows and the measured scrollport (RO + flushSync), keeps sides, owns panel scroll offsets/windows, grip preview, hover, reveal/contains, the navigation snapshot and the open/close motion (frames from `tile-panel-motion.ts`, ghosts, row anchoring).
- `use-tile-view-support.svelte.ts` — shared by both Tiles renderers: unavailable video thumbnails (reset per directory) and the `tiles-scroll-jank` diagnostics (#593).

## src/lib/domain/ — pure logic, no framework deps. Test + reuse here.

- `pointer-drag.ts` — shared five-pixel press-to-drag threshold for tabs, files, sidebar items and click suppression.
- `tab-strip.ts` — pure Chrome-style tab sizing, full-path tab filtering and drag edge-scroll speed; `TAB_BLEED` and the bleed-aware active-tab reveal.
- `device-grid.ts` — device-pixel grid per engine (#1734): snaps CSS edges and border widths to where layout paints them, for the Floating Islands tab outline.
- `tab-seam.ts` — Floating Islands active-tab geometry (#1734, #1785): contour, strip-shade hole, the surface's top corners and their shade pockets, the one outline (tab plus surface top edge), strip start padding and key shadow paths.
- `tab-slide.ts` — tab insert/remove slide timing and per-frame flex-basis CSS (fillets and content scale with `--tab-slide`).
- `tab-strip-motion.ts` — pure tab strip transition decisions: which eases a tab-count change uses, whether it slides, and each tab's width (laid out vs entering).
- `tab-drag.ts` — pure tab-drag lifecycle and effects, including session-qualified asynchronous detach settlement (#1642).
- `tab-reorder.ts` — live drag-reorder geometry: insertion index from the pointer over the tabs' resting slots, and each tab's displacement while the dragged tab is shown there (#1749).
- `src/lib/domain/job-presentation.ts` — validates optional job cost/reveal metadata and formats exact decimal money.
- `src/lib/domain/job-reveal.ts` — pure pane choice, present-file selection, reveal routing and latest-click cancellation policy.

- `src/lib/domain/operation-progress.ts` — file-operation progress detail: finished/total item count and an average-rate time-left estimate shown by `ProgressDialog.svelte` (#2256).
- `src/lib/domain/image-job-progress.ts` — elapsed image-job timing and explicitly estimated progress; median of the latest 20 successful completions with ≥3 samples, keyed cohort → source → 120s, plus overdue estimate wording.
- `src/lib/domain/folder-peek.ts` — pure preorder expansion, pruning/caps and Details tree row/index geometry.
- `src/lib/domain/folder-peek-memory.ts` — bounded expansion membership and List stage choices, subtree collapse and deleted-branch pruning shared with the pending restore facade.
- `src/lib/domain/folder-peek-flat.ts` — flat Details rows and command admission before first peek activation; caret-less click ownership (`rowClickOwnsPeek`: click toggles, double-click refused with a notice, #1298).
- `src/lib/domain/entry-lineage.ts` — lineage peek grouping (#1431): validates a provider's parent relation against the listing (foreign/self edges dropped, cycles fall back to flat) and groups children under each parent (`projectLineage`: direct children, "with B" groups, roots, descendants).
- `src/lib/domain/lineage-labels.ts` — lineage prompt labels (#1449): validates `EntryLineage.labels` (one-line, bounded, malformed ignored; null when absent), Prompt column text (prompt → title), row labels (title → prompt) gated to lineage children (`isLineageChildRow`), and the prompt name-filter match. Loaded with `pane-lineage`.
- `src/lib/domain/lineage-co-parent.ts` — file-shaped stand-in for a lineage co-parent's icon, kept off the grouping module.
- `src/lib/domain/peek-filter.ts` — Folder Peek filter subtree matching (#1510): `PEEK_FILTER_MAX_DEPTH` (3 levels below a top-level folder, nested folders get the remaining budget), scan caps, `peekFilterKeeps` (folders kept for a matching descendant) and `scanReaches`.
- `src/lib/domain/folder-peek-pane.ts` — explorer-applied peek decisions: selection/cursor pruning after a projection hides peeked children, reopening a lineage reveal that grouping regrouped late (`lateRevealChain`, #1443), and spring-peek drop folders (#1242).
- `src/lib/domain/explorer-entries.ts` — explorer entry-list helpers: multi-entry clipboard labels and merging a selected context-menu entry the listing lacks.
- `src/lib/domain/symlink.ts` — symlink presentation (#2127, #2128): `symlinkName` names a new link `name - Link.ext`, keeping a file's extension; `iconEntry` gives a file link its target's icon and icon colour (used by `FileIcon` and `getFileIconColor`).
- `src/lib/domain/file-operation-selection.ts` — Explorer recursive batch reduction, symlink-overlap admission, drag-primary remapping, and archive roots (same-basename refusal).
- `src/lib/domain/file-drop.ts` — validated internal payloads, full path-set verification and explicit DOM/native transport authority.
- `src/lib/domain/native-drop-paths.ts` — filesystem-only path admission for native drops; excludes blob URLs, relative paths and traversal before any transfer, bookmark or terminal action.
- `src/lib/domain/file-view-id.ts` — bounded, plugin-scoped file view id format, validated wherever ids are persisted with pane layouts.
- `src/lib/domain/file-view-resolution.ts` — pure preferred-provider eligibility rule (boolean or pending) and bounded paint resolution.

- `src/lib/domain/file-recovery.ts` — recovery snapshot, choice and native-port contracts with bounded lossless decimal-counter validation/ordering; inspection returns an ordered snapshot. Also formats retained sizes and summarizes storage against both retention budgets (`tests/domain/file-recovery-retention.test.ts`), and owns the confirmation copy for irreversible choices, including Forget for a stranded move discard (`tests/file-recovery-confirmation.test.ts`).

- `src/lib/domain/workspace-selection.ts` — pure cross-pane click focus policy and focused-first, path-deduplicated active-tab selection.
- `file-list-navigation.ts` — independent path cursor and pure keyboard movement/selection intents for all file-list views.

- `window-keys.ts` — pure ordered window-key routing policy for native button activation, terminal, modal, editable and filter contexts; `isWindowShortcutInField` decides which Ctrl/Cmd chords a non-modal text field yields (none for the exclusive rename field, #1960).
- `window-launch-plan.ts` — pure initial-directory/view and restoration policy across main and child windows.
- `window-input.ts` — launch, warm-window and directory-seed validation; shared parse/producer budgets and canonical explorer seed shape.

- `directory-reconciliation.ts` — complete-listing three-way merge and selection identity reconciliation after concurrent mutations.
- `file.ts` — file entry types (incl. `is_git_repo`) + pure ops (sort, filter, format). Hot.
- `history.ts` (domain) — bounded validation of optional history and shared mutation/snapshot contracts.
- `search.ts` (domain) — framework-free fuzzy-search result contract, re-exported through api/search.
- `picker-search.ts` — ranks picker recents/frequent folders and backend matches with extension filtering and a 20-row cap.
- `file-picker.ts` — case-insensitive extension matching for picker listings and quick search, preserving folder navigation.
- `file-types.ts` — extension→type/category detection + display; `isGitRepoFolder` (git-repo folder icon selection, #463).
- `open-with.ts` — single-file selection eligibility and where Open With is available (Linux chooser, Windows system dialog, #2199).
- `relative-time.ts` — shared compact elapsed-time labels for file metadata, today's git commits, and PR comments.
- `path.ts` — path normalization/join/parent/relative helpers, including native parent/equality helpers that retain POSIX backslashes.
- `paste-source.ts` — pure file-list Paste source selection: the app's own Copy/Cut while the system clipboard mirrors it (or, for Copy only, when it cannot be read), otherwise an external file list (#865).
- `platform.ts` — isMac/isWindows/isLinux detection.
- `wire-name.ts` — pure wire-name helpers (#1592, ADR 0031): `displayName` (escaped non-UTF-8 bytes → lossy display text), `toWireText` (escape typed U+EF80–U+EFFF), `renameRequest` (no-op when display text is unchanged). Contracts in `tests/domain/wire-name.test.ts` over `tests/fixtures/wire-path.json`.
- (`file.ts` `sortEntries` Name order is the oracle for explorer-core's `collation.rs`: `tests/domain/name-collation.test.ts` checks `tests/fixtures/name-collation.json`, generated by `scripts/name-collation-fixture.mjs`, against `Intl.Collator` and `sortEntries`, #2073.)
- `wsl.ts` — WSL path recognition.
- `virtual-path.ts` — virtual (plugin-provided) path parsing, plus the eager `TRASH_PATH` / `isTrashPath` for the built-in Trash, and `trashBreadcrumbAnchor` (the address bar collapses `trash://` into a trash icon, #2018).
- `trash.ts` — pure in-app Trash mapping (#863): `trash://` paths, trash wire entries → `FileEntry` with `trash` origin metadata, original-folder column text, source-issue and restore-outcome messages. Contracts in `tests/domain/trash.test.ts`.
- `trash-drop.ts` — pure routing for dragging out of the Trash (#1554): Trash entry IDs from a drag source, and the drop target → restore-into-folder (or refusal) decision for pointer, DOM folder/listing and Bookmarks drops; lazy (imported only by `state/trash-location.ts`). Contracts in `tests/domain/trash-drop.test.ts`.
- `trash-label.ts` — platform word for the system trash (#1919): `trashName()` / `trashText()` give "Recycle Bin" on Windows, "Trash" elsewhere.
- `drives.ts` — pure removable-drive tracking (isUnderRoot).
- `load-diagnostics.ts` — pure slow directory-load traces (#1022): phase spans, 5 s threshold, frontend record, culprit diagnosis, bounded report text and chronological trace IDs. Contracts in `tests/domain/load-diagnostics.test.ts`.
- `bookmark-drop-feedback.ts` — bookmark drop action feedback and effective local/cross-window drag-kind resolution (#675).
- `recent-locations.ts` — which frecency entries the sidebar Recent section lists: never the Recycle Bin (`trash://`, recorded for Quick Open), home, roots, bookmarked/Quick Access folders, or paths on ejected drives (#1893).
- `quick-access.ts` — default sidebar system-folder rows under the resolved home directory; an unknown home yields none, so no row can navigate to a fabricated path while `get_home_directory` is in flight (#702).
- `fuzzy-score.ts` — fuzzy match scorer for QuickOpen.
- `command-keywords.ts` — hidden palette search synonyms per command ID (#1247).
- `command-score.ts` — pure command-palette scorer (`scoreCommand`, frecency points); split from `fuzzy-score.ts` so it stays out of the startup graph (#1247).
- `palette-selection.ts` — command-palette highlight by command id over a live result list (#1236).  Also the clamped PgUp/PgDn step shared with Quick Open (#1419).
- `quick-open-search.ts` — Quick Open result limit and debounce constants, plus the trailing scheduler the file picker uses for its recursive search (#600).
- `stream-correlation.ts` — holds broadcast search-stream events (Quick Open, content search) per stream id until the run's own start IPC names its stream, so no window adopts another search's events (#1581).
- `quick-open-ranking.ts` — pure Quick Open ranking: recents/frecency and active-pane local matches, frecency/filename re-ranking of backend hits, deduplicating 20-row merge, Recent view, display path and debug score breakdown (#385, #651, #1577).
- `lazy-dialog.ts` — failure-safe loading for code-split dialogs: rejected import (#584) or mount crash via svelte:boundary (#585) rolls back the dialog open-flag + notifies, preventing the hasModalOpen hotkey soft-lock.
- `theme-list.ts` — dedupe discovered themes by id, last wins (user CSS overrides built-ins; duplicate ids crashed ThemePicker's keyed each, #585).
- `word-boundary.ts` — word-boundary helpers (fuzzy/rename).
- `autocomplete.ts` — address-bar path autocomplete logic.
- `breadcrumb-truncation.ts` — breadcrumb width/truncation math.
- `content-search-flatten.ts` — flatten/paginate grep results.
- `keyboard.ts` — keyboard shortcut normalization utils.
- `keybinding-migration.ts` — versioned ledger of changed default shortcuts; pins previous defaults for existing installs (#2104).
- `keybindings-file.ts` — keybindings.json format shared with the native shell and Export/Import (`$version` stamp + command overrides) and the startup load plan: ledger migration, one-time localStorage seed, fresh-install stamp (#2176).
- `keybinding-parser.ts` — parse/format/capture keybinding chords with shared key identity.
- `shortcut-conflicts.ts` — overlapping complete bindings and single-prefix ambiguity.
- `shortcut-import.ts` — validate the prospective imported map, permitting swaps and rejecting final-state ambiguity.
- `shortcut-recording.ts` — pure two-step recording transitions and shared chord deadline.
- `git.ts` — git status letter/indicator conversion.
- `git-status-presentation.ts` — Git status → tone, `--git-*` colour variable, chip letter, dimmed/emphasis (#1852).
- `git-graph.ts` — commit-graph lane layout (#58/#179).
- `git-graph-create-pr.ts` — state of a local branch pill menu's "Create pull request…" entry: offered only for a local branch, disabled with a reason while a PR action runs or the branch has an open PR (#1847).
- `git-graph-view.ts` — git-graph table geometry: row offsets with an inline expansion, render window, lane windowing, table minimum width, menu clamp, synthetic uncommitted row and date cells.
- `git-graph-branch-filter.ts` — branch-filter popover semantics (all/none/subset toggles, author batch toggles, remote-only exclusion).
- `git-branch-status.ts` — branch-status badge presenter (merged / squashed / stale; `unknown` shows none) and status index (#1081).
- `git-graph-selection.ts` — pure commit-detail selection transitions (select, reselect-to-close, close) and stale-request generation checks.
- `git-graph-undo.ts` — immutable undo snapshot union, pure bounded per-repository ledger, confirmation labels, and structural action comparison (#513).
- `git-network-operation.ts` — shared IPC channel payload for crossing a Git network operation from cancellable network work into a protected local mutation (#528).
- `commit-panel.ts` — pure state machine + derivations for the git-graph uncommitted-node inline commit panel: stage-status grouping, commit-button enablement/label, ephemeral message-editor transitions (#466).
- `scm-tree.ts` — fold flat repo file list into a tree.
- `scm-filter.ts` — fuzzy filter for the SCM sidebar's pending files (#517); `filterScmEntries`/`filterScmSummary` over `fuzzyScorePath`.
- `scm-sidebar.ts` — SCM sidebar rules: status letter/class, row path split, visual row order for Up/Down (`visibleScmRowPaths`, `nextScmSelection`), commit admission (`canCommitScm`), Discard offers that skip intent-to-add rows (`canDiscardScmRow`, `discardableScmPaths`, #1619).
- `diff.ts` — unified-diff parser (#55); `visibleDiffLines` / `diffSubtitle` for the preview diff view.
- `css-tokens.ts` — parse a stylesheet's `--token` table and resolve `var()` the way the browser would, so a unit test can catch a `var(--undefined, fallback)` silently degrading (#499).
- `file-batch-outcome.ts` — typed successful/failed path receipt and aggregate error formatting for best-effort file mutations.
- `src/lib/domain/copy-session.ts` — ordered native session event, conflict-decision and positional result contracts, plus the copy and move incomplete-session presentations.
- `file-history.ts` — shared action, summary, receipt and HistoryPort types for the native history authority.
- `list-column-flow.ts` (eager, via keyboard navigation) — the live `LIST_SLOT_HEIGHT` binding (set per ListColumnsView mount via `setListSlotHeight`; 62px with row thumbnails, #1465), the `SlotSpec`/`ListFlowModel` types, card-aware List keyboard movement (`resolveListMove`), wheel mapping (`listWheelStep`: sub-pixel carry, native passthrough) and viewport math.
- `list-cards.ts` — the slot-aware column flow (`columnFlow`, incremental `columnFlowCursor` with span lookup; kept here, off the startup graph, #1365); List cards (#1240): `buildListModel` over peek rows, height clamp, grip snapping/keys, "+N more", scroll-edge fades, card reveal/window/wheel policies and bounded session heights; every open header keeps its place (`SPRING_CARD_FIT`); spill stage (#1365): `listSpillCap`/`listSpillCut`, cut while flowing in `sizeListModel` with a trailing `more` item; spring-loaded cards (#1242): `springCardFits` (a temporary card that starts the next column ends it) and `springWrapBridges`.
- `spring-load.ts` — spring-loaded peek controller (#1242): `SPRING_LOAD_DELAY_MS`, pure `stepSpringLoad` (pending folder, nested open list, leave cascade, per-pane reset, end) and the timer-injected `createSpringLoadController`.
- `spring-rows.ts` — `springRowOf`: the one row resolver shared by the spring hover observation and the spring drop redirect (rows, Details row wrappers, peek-state rows, `[data-spring-bridge]` bridges) (#1242).
- `list-motion.ts` — pure List open/close motion plan (FLIP, conveyor distance with empty slots, card growth, visible-column gating) and easing/clip helpers.
- `drop-feedback.ts` — pure decision for whether a DOM dragend may retire drop-hover feedback (stale echo vs cancelled drag).
- `virtual-layout.ts` — variable-height virtual list layout math (VirtualList), including the scroll offset a shrunk list can still hold (`reachableScrollTop`, #2005).
- `row-thumbnails.ts` — Details/List row thumbnails (#1465): 48px thumbnail size, setting-dependent `detailsRowHeight`/`listRowHeight` (compact density's 26px List slot, #1878; published by `state/layout.svelte.ts`) and `rowThumbnailKind` (image, video/cover art, or icon).
- `tile-layout.ts` — tile sizes (`THUMBNAIL_SIZE_CONFIG`, re-exported by settings), spacing/row-height `tileLayout()` (three quarters of the spacing at compact density, #1878; icon-only rows and narrower columns with names hidden, #2226; `showsTileNames()` hides names only in a folder with an image or video, #2262), `canRenameInline()` and grid arrow-key `gridFocusStep()` shared by every tile grid; the SDK's `PaneTileSize`/`TileSizePreset` and `paneTileSize()`; `tileGridMetrics()` exposes minimum width, allocated cell height, gap and grid padding through `ui/file-tile`.
- `tile-panels.ts` — Tiles panels (#1241, spec §9): band feasibility/splits, below→above→stacked placement with kept sides, panel tile tracks (grid cell + gap) and height clamps, row/tab/segment x geometry, ribbon channels, `buildTilePanelModel` (groups, boxes, entry locations), fades and "+N more".
- `tile-panel-outline.ts` — Tiles tab-and-page outline paths (flush snap, fillets), ribbon routing geometry and accent gradients per row group.
- `tile-panel-navigation.ts` — Tiles spatial arrow navigation over grid tiles and visible panel items (enter/leave panels, in-panel grid steps, reading-order wrap) and panel reveal offsets.
- `tile-panel-motion.ts` — Tiles panel motion: geometry mixing (opening grows from its row, closing collapses), animate/changed predicates, 150ms ease-out.
- `image-resolution.ts` — source pixel shape, supported raster extensions and display formatting.
- `detail-columns.ts` — Details column defaults, finite bounds, malformed-width normalization and visible grid projection.
- `open-history.ts` — bounded (10k, oldest evicted) path → last-opened map: open/move/forget ops, max-wins merge, tolerant (de)serialization (#1525).
- `media-duration.ts` — Length-cell formatting (m:ss / h:mm:ss via `mediaTime`, empty when unknown) and the size+mtime cache revision (#995).
- `resize-edge.ts` — resize-handle panel edge and its ARIA orientation (#1925).
- `resize-size.ts` — bounded scalar normalization, visual/model delta conversion and axis-aware keyboard sizing.
- `scroll-moves-handle.ts` — which scrolls end a panel drag: the document's, an ancestor's or a synced scroller's, never an unrelated list's.
- `inline-panels.ts` — Miller/SCM width preferences and the order in which a narrow pane's width gives way between them and the main view (#2005); ExplorerPane renders it as CSS minimums.
- `pane-viewport.ts` — pure soft descendant minima (`paneMinima`), shrink-to-fit pane placement whose effective split minima size the CSS split children (#2005), and keyboard divider policy.
- `pane-layout.ts` — pane split-tree pure logic (#228); `focusAfterClosing`/`reinsertLeaf` for closing and restoring panes (#229).
- `pane-presentation.ts` — flat constrained placement with readiness pruning and pure single-leaf-creation policy, independent of renderer ancestry (#1703).
- `pane-motion.ts` — pure stable-size reveal plan and clipped visible rectangles, reveal timing and the held extent the file view treats as paint-only room; preserves interruption geometry (#1709, #1718).
- `entry-reflow.ts` — pure FLIP plan for entries keyed by path across one reflow: glide offsets for painted entries, none for newly mounted or departed ones (#1718).
- `window-tab-order.ts` — tab-strip index arithmetic: insertion after the active tab, Ctrl+Tab wrapping, drag reordering, right-neighbour activation on close and Close Others/Right sets (#1749).
- `closed-panes.ts` — bounded closed-pane stack, pane-vs-tab restore precedence, repeated last-tab close detection (#229).
- `tab-title.ts` — VS Code-style tab title disambiguation.
- `retained-tabs.ts` — which recently active tabs keep their pane tree mounted while hidden: stable render order plus LRU eviction (#1173).
- `titlebar.ts` — title bar / tab strip visibility rules.
- `config-reload.ts` — pure decision for whether an observed config-file change is an external edit or our own write echoing back (#599).
- `config-changes.ts` — per-key config changes (`set`/`remove`/`fill`/`seed`) for settings and plugin storage merge writes: diff, combine, apply, canonical (key-sorted) JSON comparison, `mergeConfigText` (the platform merge contract for the mock and fakes), `migrationConfigChanges` (#2093), `parseConfigObject`.
- `settings-migration.ts` — versioned one-shot migrations for the persisted settings blob; `migrateSettings` + the append-only ledger (#506).
- `layout-theme.ts` — layout-theme catalog (#1306): built-ins, leading-comment metadata, user-file validation, resolution/fallback reasons, row-height parsing.
- `layout-theme-ids.ts` — eager built-in layout ids, `tabOwnsWindow` (which bases draw the tab seam: Floating Islands, Default, Hairline Ledger), the legacy Floating Islands → `layoutTheme` mapping used by settings migration, and `foldLegacyCompactLayout` (the retired Compact layout → Default + `compact: true`, applied on every settings load, #1878).
- `vibrancy-opacity.ts` — Translucency Opacity slider (20-100%, default 55) to the six `--island-*coverage*` values and the `--material-window-coverage*` tint; default reproduces the fixed theme defaults exactly (#1735); `opacityForIslandAlpha` maps a pre-#1757 Windows Backdrop Opacity.
- `material-compensation.ts` — Windows acrylic grey compensation (#1966): measured `MATERIAL_RESPONSE` model (`B = SetLum(W, L0 + k·Lum(W))`), `compensate` (bottom-up layers, shared neutral offset clamped to keep hue), `parseCssColor`, `compensateAcrylicSurfaces` (dark themes only; light acrylic stays uncompensated).
- `translucency.ts` — one cross-platform Translucency setting (#1757): material names (vibrancy / acrylic / mica), the published-or-platform material, window effects per material, and the legacy-settings rule; kept in step with `src-tauri/src/translucency.rs` by `tests/domain/translucency.test.ts`.
- `miller-placement.ts` — `millerHoistedToIsland`: whether Miller columns hoist to the left island (island layout, no sidebar, single-pane tab only); shared by `+page.svelte` and `ExplorerPane.svelte` (#434, #1699).
- `settings-numbers.ts` — Numeric preference consumer contracts shared by persisted validation and interactive setters.
- `folder-preview.ts` — folder preview image selection (#146).
- `src/lib/domain/preview-kind.ts` — single file-preview precedence classifier and hold-image policy, shared by dispatch and viewer presentation.
- `preview-size.ts` — pure dock-to-setting resize policy; source-zero defaults and bounded width/height options.
- `image-viewer-zoom.ts` — pure fullscreen image zoom/pan math: clamped zoom, cursor-anchored zoom, pan, transform and the fullscreen key map (#219, #236, #1033).
- `image-crop.ts` — full-resolution crop bounds and measured pointer mapping; fixed ICNS canvas projection with transparent padding (#681, crop UI/save implementation pending).
- `preview-pane-position.ts` — validate/cycle preview dock edge right/bottom/top, plus "auto" mode/heuristic (`resolveAutoDockPosition`, #460, #467).
- `special-folders.ts` — special folder names (src, tests, node_modules, …) → kind, and per-icon-pack corner badge (sprite symbol, badge hue/paint, bottom-left badge geometry clear of the Tiles caret, Git status and symlink badges; #1527); loaded lazily (#1491). `specialFolderIconEntry` gives by-name surfaces a synthetic directory entry (#1499). Google Drive folders (#1551: `gdrive`/`Google Drive`/`My Drive` names and GVfs `google-drive:host=` mount roots) get a tri-colour badge via the variant's `palette`, which `SpecialFolderArt` feeds to the glyph's `--special-folder-glyph-{a,b,c}` slots.
- `file-icon-identity.ts` — pure file-icon identity and paint-category resolution, including filename precedence, aliases and folder identity.
- `icon-themes.ts` — icon pack types and explicit-choice versus color-theme-suggestion policy.
- `syntax-highlight.ts` — highlight.js wrapper for preview.
- `csv-preview.ts` — quoted CSV parser for PreviewPane table data, bounded to the preview's data-row limit (#666); `csvRowHeight` / `csvColumnTemplate` table layout.
- `html-preview-zoom.ts` — pure HTML preview page-zoom model: unmeasurable sandboxed frame scales a fixed ≥1280px desktop layout like an image (#1361), Fit, zoom stops and labels (#1352).
- `pdf-preview.ts` — pure PDF fit, zoom-anchor, measured pointer coordinates, pan bounds and safe-link policy (#728–#730), and the one-row toolbar density for a measured CSS-px width (#1583).
- `markdown.ts` — safe markdown render for preview; `renderMarkdownBlocks` yields lazily typeset top-level blocks (#1418).
- `progressive-reveal.ts` — reveals a lazily rendered document one bounded slice per frame, starting the frame after the request and stopping once it is stale (#1418).
- `versioned-lru.ts` — bounded LRU holding one version per key; storing a version drops the older one (Markdown preview cache, #1418).
- `markdown-math.ts` — Marked extension for TeX math (`$…$`, `\(…\)`, `$$…$$`, `\[…\]`); typesetter injected (#1393).
- `katex-typesetter.ts` — lazy KaTeX typesetter + bundled woff2 fonts, loaded only for math documents (#1393).
- `marquee-rect.ts` — marquee band geometry as compositor-only `transform`s for five container-sized layers (fill + four 1px edges sized to the client box, scaled down so fractional zoom rasterises exactly); a resized band element repainted its layer over every image tile per frame on WebKitGTK (#1051).
- `zoom.ts` — CSS zoom level utils.
- `anchored-popup.ts` — rect-space placement of a fixed pop-up above an anchor, with the CSS offset solved from a measured offset response (zoom/engine independent); used by the video volume pop-up (#1425).
- `raf-coalesce.ts` — coalesce high-freq value streams via rAF.
- `scroll-jank-monitor.ts` — pure rAF-gap sampler (rAF/cancel injected) reporting long-frame counts for scroll-jank diagnostics; wired into `TilesView.svelte` (#593).
- `theme-from-palette.ts` — build theme from extracted image palette (#203); text tokens solved in OKLCH for WCAG AA on every composited surface (#791).
- `icon-theme-options.ts` — icon pack choices with labels and descriptions (`ICON_THEMES`), imported lazily by the settings/picker dialogs and the site-demo catalog.
- `demo-boot.ts` — site demo: the total boot plan from a host `init` (world, storage seed incl. bookmarks and hidden system folders, launch path, `{fixture, error, warnings}` report); never throws, falls back to the built-in fixtures.
- `demo-fixture.ts` — site demo: converts a `TX_FS` fixture into the mock world (listings, text, media, trash, users, drives, bookmarks, repos); never throws, bounded, warns on malformed input.
- `demo-fixture-values.ts` — fixture value parsing: sizes, dates (absolute, year-less, relative), durations, pixel sizes, asset URLs.
- `demo-fixture-git.ts` — fixture repositories: commit/ref/diff conversion with stable OIDs, paged log queries with branch/file filters, comparisons, merge base.
- `demo-repo-worktree.ts` — fixture repositories' three trees (HEAD, index, working tree): status, stage/unstage, discard, commit/amend, git-format unified diffs, hunk patch apply, `.gitignore` subset.
- `demo-protocol.ts` — site demo bridge protocol v1: message parsing, custom theme CSS, open-external kinds, `fs-change` derivation.
- `demo-window-drag.ts` — site demo: pure title-bar drag gesture (press, 4px threshold, start/move/end in screen coordinates, one pointer, malformed points dropped) behind `window-drag`.
- `demo-tap-open.ts` — site demo: pure tap recogniser (touch/pen primary press, <10px travel, ≤500ms, second finger or cancel aborts) behind the touch layout's tap-to-open.
- `demo-shell.ts` — site demo in-memory shell session: line parsing, editing, history, Tab completion, typeahead while busy.
- `demo-shell-commands.ts` — the demo shell's commands (ls, cd, cat, grep, find, tree, mkdir, mv, cp, rm, git log/status, …) over a narrow `ShellFs` port.
- `ai-rename.ts` — pure AI-rename suggestion logic (#145).
- `ai-column.ts` — AI-generated Details columns (#1886): column key/label/validation, the one-job-per-folder agent prompt (names as a JSON array, ≤400, within 48 KiB; read-only, read only needed files), tolerant name-keyed reply parsing, bounded per-column value cache keyed by path + size + mtime (folder drop for refresh).
- `terminal-command.ts` — shell command construction/quoting for terminal.
- `terminal-cwd-sync.ts` — "terminal follows explorer" cwd decision (#149).
- `terminal-keys.ts` — terminal vs app key-ownership rules (#249/#260).
- `preview-rendition.ts` — Preview rendition policy: surface CSS size × devicePixelRatio × app zoom → 1024/2048/3072 edge buckets; which paths may have one (mirrors the backend's extensions, never virtual paths); fullscreen/zoom need the original (#1054).
- `latest-only.ts` — one task in flight, only the newest waiting task runs next; skipped Preview selections never queue rendition decodes (#1054).
- `request-slot.ts` — latest-request-wins slot (idle/loading/ready/failed): token-gated `settleSlot` returns the same object when stale; `clearSlot`/`cancelSlot` revoke; optional previous data across reload and failure (#1569).
- `ordered-writer.ts` — one-in-flight, coalescing ordered stream over an IPC transport that does not preserve call order; PTY input (#709).
- `terminal-input-queue.ts` — the terminal's one input queue: strings and promises (paste reads, insertions) in call order, held until the terminal has an id, sent through an ordered writer with gap-free `terminal_write` sequence numbers; unsent input never crosses to a successor stream (#882).
- `terminal-paste.ts` — per-platform paste source order with injected browser/native readers, and xterm-equivalent paste bytes (CR line endings, bracketed paste) (#732, #882).
- `terminal-shell.ts` — shell dialect profile + WSL↔Windows path translation (#409/#418).
- `terminal-theme.ts` — map CSS theme vars → xterm.js theme (pane-surface background, ANSI palette from status colours or `--terminal-*` overrides).
- `content-search.ts` — `ContentMatch`/`ContentSearchResult` types for ripgrep results; re-exported by `api/search.ts`.
- `crash-report.ts` — pure crash-dedupe + benign-browser-notice (ResizeObserver) helpers behind `api/crash.ts` (#1725).
- `crash-report-draft.ts` — pure crash → report title/draft update (#1684), loaded only when reporting.
- `report-diagnostics.ts` — Report Issue diagnostic sections (kinds mirror `user_report.rs` `DiagnosticKind`), shared relay budget and head-keeping text fitting (#1022, #1684).
- `report-sections.ts` — opt-in diagnostics section model (recent errors #1685, recent actions #1688): `planOptInSections` fits ticked sections into the shared budget; `includedDiagnostics` yields only ticked ones.
- `user-report.ts` — report contracts and pure prefilled-GitHub fallback URL builder.
- `user-report-route.ts` — pure report route (saved GitHub token for text-only reports, relay otherwise), route notice and token validation (#1455).
- `git-warm.ts` — pure scheduler: when (and whether) to warm git-graph/SCM caches after a pane settles.
- `available-filename.ts` — collision-free output filename (`photo_upscaled_2.png`) for plugin dialogs writing beside the original.
- `pane-delta.ts` — pure reference-identity-preserving `applyPaneDelta` and revision/path staleness guard (`shouldAcceptPaneDelta`) (#2007).

## src/lib/plugins/ — plugin system + built-in plugins.

- `api.ts` — plugin API surface exposed to plugins; the context reports a command or menu action failure under the plugin's name and logs it (#782).
- `plugin-storage.ts` — `createPluginStorage`/`PluginStorage` (`ctx.storage`): `plugin.<id>.json` as per-key merges against the merged-file baseline, seeded with the plugin's document (#2093); type re-exported from `api.ts`.
- `src/lib/plugins/plugin-jobs-api.ts` — type-only `ctx.jobs` contract (`PluginJobs`, `JobCost`, `JobReveal`), re-exported from `api.ts`.
- `registry.svelte.ts` — built-in plugin lifecycle; published activation/shutdown drains, terminal admission and context-first reentrant teardown. Startup activations run together so one hung plugin blocks no other; contributions are placed by list position, not completion order (#782).
- `dialog-registry.svelte.ts` — registry for plugin modal dialogs; PluginContext wiring injects the window-owned pane host.
- `settings-registry.svelte.ts` — registry for plugin settings sections.
- `inspector-registry.svelte.ts` — ordered, owner-disposed registry for selection-aware inspector contributions.
- `entry-lineage-registry.svelte.ts` — `registerEntryLineage` contributions (capability `entryLineage`, #1431): owner-disposed, ordered, `available()` errors normalized to false; `showLineageLabel`.
- `file-icon-registry.svelte.ts` — plugin file icons by extension (capability `fileIcons`, #1523): first registration in plugin order owns an extension; `forEntry` (files only) feeds `FileIcon` and the Details Type column.
- `detail-column-registry.svelte.ts` — startup read side of plugin Details columns (capability `detailColumns`, #1523): `columnsFor` offered columns, per-row `request`, cell `text`, Length `lengthSeconds`; removal disposes the provider's resolver.
- `detail-column-menu-registry.svelte.ts` — plugin items in the Details column-header menu (capability `detailColumnMenu`, #1884): ordered, disposer-returning; rendered by `DetailsView.svelte` after the column toggles.
- `plugin-agent.ts` — `ctx.agent` (capability `folderAgent`, #1884): plugin- and incarnation-scoped request IDs, abort → `ai_agent_cancel`, `cancelAll` on deactivation; refuses folders no pane of the window shows (`folder_not_open`); native errors reject unchanged.
- `register-contributions.ts` — lazily loaded with a plugin's first icon/column registration: validates (`domain/plugin-contribution-validation.ts`) and builds providers (failure-isolated `applies`/`load`, one report).
- `file-view-registry.svelte.ts` — SDK 2 file view contributions (ordered, owner-disposed) and the pane handle type a view receives.
- `preview-registry.svelte.ts` — SDK 2 Preview extension points: plugin preview targets (non-file subjects) and Preview-info sections.
- `src/lib/plugins/image-editor-registry.svelte.ts` — ordered, owner-disposed image editing tool contributions with immutable captured source revisions and opaque service ports.
- `src/lib/domain/plugin-image-editor.ts` — rules for `ctx.presentation.openImageEditor`: a plugin opens the editor directly only in a tool it registered, for one absolute file path.
- `src/lib/domain/plugin-file-icon.ts`, `src/lib/domain/plugin-detail-columns.ts` — contracts for plugin file icons and Details columns (#1523), plus `pluginColumnShown`/`togglePluginColumn` for persisted visibility.
- `src/lib/domain/plugin-contribution-validation.ts` — pure validation: SVG/extension/type-name checks into an `<img>` data URI, column specs into qualified ids/widths, loaded row values bounded to declared keys.
- `fs-providers.ts` — virtual-filesystem provider registry + dispatch.
- `demo/index.ts` — demo plugin exercising every contribution seam; view components load only on activation.
- `src/lib/plugins/demo/DemoFileDropTarget.svelte` — contributed drop acceptance surface with enabled gating and visible ordered path/source receipts.
- `demo/DemoFileView.svelte` + `demo/DemoPreviewInfo.svelte` — demo file view and Preview-info section exercising the SDK 2 seams.
- `ai-organize/index.ts` + `AiOrganizeDialog.svelte` — AI organize plugin (#158).
- `ai-rename/index.ts` + `AiRenameDialog.svelte` — AI rename plugin (#145).
- `ai-columns/index.ts` — AI Columns plugin shell (#1886); `activate.ts` (lazily loaded with activation) registers header-menu Add/Refresh/Remove items, palette commands (remove ones disposed with their column), the `AiColumnDialog.svelte` describe dialog and one Details-column provider per column (`suppliesLength: false`); `column-loader.ts` (cache-first, one shared `ctx.agent` job at a time per folder, rendered rows first, follow-up jobs for paths no job asked, rewritten files wait for refresh, abort/dispose cancel, once-per-column reports) and `column-store.ts` (definitions + bounded value cache in plugin storage, debounced writes, folder drop, fresh id when another window stored the same id).
- `nano-banana/index.ts` + `NanoBananaDialog.svelte` — Nano Banana image-edit plugin.
- `theme-from-image/index.ts` — generate theme from an image (#203).
- `upscale/index.ts` + `UpscaleDialog.svelte` — image upscale plugin (fal.ai SeedVR2): settings, context-menu item, command, dialog.
- `plugin-dialog.css` — shared `.plugin-dialog` chrome (header/body/inputs/buttons) reused by the nano-banana / ai-rename / upscale dialogs.

## src/lib/background-animations/ — canvas backgrounds (registry-driven).

- `registry.ts` — name→render-fn map + AnimationColors.
- `index.ts` — public re-exports (register/get/theme animation).
- `particles.ts` — floating dots + connection lines.
- `starfield.ts` — twinkling stars + constellation lines.

## src/lib/themes/ — CSS theme files. Edit for theming/colors.

- `index.css` (aggregator), `syntax.css` (code highlight), `git-status.css` (`--git-*` light/dark defaults for file-list Git tints, #1852), `selection.css` (fill, inks and focus edge of selected entries, #2261), and per-theme: `dark.css`, `light.css`, `aurora.css`, `catppuccin.css`, `classic.css` (grey and navy, #2388), `desert.css`, `gruvbox.css`, `hacker.css`, `horizon.css`, `nord.css`, `ocean-blue.css`, `solarized-light.css`, `tahoe.css`.

## src/lib/layouts/ — built-in layout themes (#1306; contract in docs/layout-themes.md).

- `floating-islands.css` — Floating Islands, bundled in startup CSS and scoped to `[data-layout-base="floating-islands"]`.
- `default.css` — Default (#1856), bundled in startup CSS and scoped to its base: one surface for tab, sidebar, toolbar and list; colours the shared tab seam layers (strip shade with the tab's hole, one outline, square corners, no shadow); rules the sidebar off from the pane (#1879).
- `window-surfaces.css` — every layout's window surfaces as custom properties (`--*-fill` / `--*-surface`, `--pane-frame-surface`, `--split-divider-surface`) and how a window material collapses stacked chrome into one surface, plus the flat Default layout's opaque-composited fills under a material (#1789); bundled in startup CSS. The `.explorer` body rule it pairs with stays scoped in `routes/+page.svelte`.
- `hairline-ledger.css` — Hairline Ledger, lazy `?inline` sheet injected like a user layout; colours the shared tab seam square, on its paper (#1871); chrome in its monospace, names in the theme face (#1879).
- `terminal.css` — Terminal (#2362), native app only (`explorer-gpui`'s `domain::layout`): titled 1px frames, monospace throughout, accent bars for the selection.
- `bevel.css` — Bevel (#2388), native app only (`explorer-gpui`'s `domain::layout`): the 90s layout's edge, title-bar and well colours as `--layout-bevel-*`.
- `frame.css` — Frame (#2628), native app only (`explorer-gpui`'s `domain::layout`): one solid window frame with rounded glass openings and notches for the address bar, titles, status bar and single-tab window controls, driven by `--layout-place-*` and `--layout-cutout-*`.
- `compact-density.css` — compact density (#1878, formerly the Compact layout #1548): `:root[data-density="compact"]` rules injected after every layout sheet; shorter title bar, tabs, toolbar, status bar, header, sidebar entries, 22px Details rows and tighter List entries, tunable per layout with `--layout-compact-*`; lazy `?inline` sheet.

## src/lib/types/

- `pretext.d.ts` — ambient TS type declarations.

## Native build resources

- `src-tauri/build.rs` — embeds app resources; MSVC linker manifest also covers library test executables.
- `src-tauri/windows-app-manifest.xml` — shared Common Controls v6 and Per-Monitor V2 DPI declarations.

## src-tauri/src/ — Rust backend. Tauri commands; all commands are `async fn`.

- `files/image_resolution.rs` — `get_image_resolution` Tauri command over `src-tauri/crates/explorer-platform/src/files/image_resolution.rs` (#2040).

- `main.rs` — binary entry (console-window guard).
- `launch_args.rs` — `tauri-explorer [--new-tab] [PATH]` parsing shared by `main.rs` and the Linux single-instance handoff; flags in any position, unknown `--flags` ignored, `--` terminator (#1478).
- `lib.rs` — app entry: builder, command registration, plugin setup. Grep here to find where a command is wired.
- `config.rs` — Tauri commands for config files, user themes and layouts; persistence in `src-tauri/crates/explorer-platform/src/config.rs` (#2044).
- `user_theme_protocol.rs` — `usertheme:` URI scheme (#1996): `/` is every `<config>/themes/*.css` in one sheet (not `@import`s: WebKit loads those without CORS, so discovery cannot read them), skipping files that leave a block/bracket/string/comment open; CORS-readable, `no-store`. Registered in `lib.rs`; named in the CSP `style-src`.
- `config_watch.rs` — starts the platform config watcher (`src-tauri/crates/explorer-platform/src/config_watch.rs`) and emits `config-file-changed` (plus `ai:text-configuration-changed` for `ai-connections.json`) to every window (#599, #2044).
- `search.rs` — Quick Open Tauri commands (`fuzzy_search`, `start_streaming_search`, `cancel_search`) over `src-tauri/crates/explorer-platform/src/search.rs`: `WatchedSearchRoots` passes `files::fs_watcher` coverage in as `SearchCacheCoverage`, `SearchResultsEvents` emits `search-results`; hosts the watcher-backed #651/#1404 integration tests (`test_support/issue_651_*`, `test_support/issue_1404_walk_pool_test.rs`) (#2027).
- `content_search.rs` — content-search Tauri commands emitting `content-search-results`; the engine is `src-tauri/crates/explorer-platform/src/content_search.rs` (#2027).
- `thumbnails.rs` — thumbnail Tauri commands over `src-tauri/crates/explorer-platform/src/thumbnails.rs`, re-exporting the decode helpers other app modules use (#2027).
- `thumbnails/preview_rendition.rs` — `get_preview_image` command and the asset-protocol scope for the rendition cache directory (`allow_rendition_directory`); renditions are made by `src-tauri/crates/explorer-platform/src/thumbnails/preview_rendition.rs`; scope tests in `src-tauri/test_support/preview_rendition_scope.rs` (#1054, #2027).
- `media_duration.rs` — `get_media_durations` Tauri command over `src-tauri/crates/explorer-platform/src/media_duration.rs` (#995, #2040).
- `palette.rs` — `extract_palette` Tauri command over `src-tauri/crates/explorer-platform/src/palette.rs` (#203, #2068).
- `wallpaper.rs` — `set_as_wallpaper` Tauri command over `src-tauri/crates/explorer-platform/src/wallpaper/mod.rs` (#2027).
- `archive.rs` — zip compress/extract/cancel and listing Tauri commands over `src-tauri/crates/explorer-platform/src/archive.rs` (#2068): acquires the renderer owner and the window's recovery runtime, runs the platform job under `file_history::run_forward` (one forward history position) with `progress::AppEvents` as its progress sink. Its run-path tests (`src-tauri/test_support/archive_admission.rs`) need the app's history service.
- `clipboard/` — clipboard Tauri commands over `src-tauri/crates/explorer-platform/src/clipboard/`; see the `src-tauri/src/clipboard/` section below.
- `progress.rs` — the Tauri event bus as the platform progress tracker's `ProgressSink` (`AppEvents`).
- `terminal.rs` — the six `terminal_*` Tauri commands (#139): thin wrappers over `src-tauri/crates/explorer-platform/src/terminal.rs` that pass the window label as owner and emit `terminal-output/exit/cwd-{id}` to that window; re-exports `on_window_destroyed` for the run loop and renderer recovery (#2040).
- `system.rs` — native launch context, the Recycle Bin command (forwards to the platform's `files/recycle_bin.rs`, #2112), window theme and log-path commands.
- `translucency.rs` — Tauri side of the Translucency setting (#1757): re-exports the material policy from `explorer_platform::translucency` (#2046) and maps a material onto `WindowEffect`s (`MACOS_VIBRANCY_MATERIAL`, the main window's effects), the `__TRANSLUCENCY_MATERIAL__`/`__WINDOW_MATERIAL__` init scripts every page reads, and `url_material` (a JS-created window's `material=` URL parameter), and the `set_window_translucent` command (#1923).
- `translucency/inactive_backdrop.rs` — Windows only (#1903): subclasses a translucent window so `WM_NCACTIVATE` deactivation still reaches tao but the frame is re-activated for DWM, keeping Acrylic/Mica drawn while the window is unfocused.
- `translucency/live.rs` — Windows only (#1923): redoes on an open window what `transparent` does at creation (DWM blur-behind region, zero-alpha WebView2 background, zero-filled client area) with the material, or undoes it.
- `user_report.rs` — `submit_user_report` command: supplies the report window's scale factor and the app version to `src-tauri/crates/explorer-platform/src/user_report.rs` (#2044).
- `user_report_github.rs` — the report-token commands over `src-tauri/crates/explorer-platform/src/user_report_github.rs` (#1455, #2044).
- `portal/parent.rs` — attaches GTK picker surfaces to the native Wayland/X11 parents the platform's `portal/parent_identifier.rs` parses, before mapping.
- `shared_history/mod.rs` — async IPC over the platform's shared-history store; chooses the database path.
- `open_history.rs` — `read_open_history` / `write_open_history` Tauri commands over `src-tauri/crates/explorer-platform/src/open_history.rs` (#1525, #2040).
- `os_recent/mod.rs` — `os_opened_times` Tauri command over `explorer-platform/src/os_recent/mod.rs` (#2024).
- `portal.rs` — the FileChooser portal's `PickerHost` (Linux): opens the picker window, resolves `picker_respond` tokens, drops the window hold on destroy and exits the app; the service is `src-tauri/crates/explorer-platform/src/portal.rs` (#2155).
- `crash_report.rs` — crash commands, the `<app log dir>/crashes` folder and the panic hook; crash files and bodies in `src-tauri/crates/explorer-platform/src/crash_report.rs` (#184, #2044).
- `session_marker.rs` — re-exports `src-tauri/crates/explorer-platform/src/session_marker.rs` (#2044); its real SIGKILL/SIGTERM helper-process test stays here (`src-tauri/test_support/session_marker_test.rs`) because it installs the app's signal wiring.
- `recent_errors.rs` — `recent_errors` command and the `tauri_plugin_log` dispatch-chain test over `src-tauri/crates/explorer-platform/src/recent_errors.rs` (#1685, #2044).
- `recent_actions.rs` — `record_action`/`recent_actions` commands over the trail in `src-tauri/crates/explorer-platform/src/recent_actions.rs` (#1688, #2070); re-exports `render_for_crash` for the panic hook and frontend crash files.
- `load_diagnostics/mod.rs` — slow-load commands, the `<app log dir>/slow-loads` folder and `begin_listing` over `src-tauri/crates/explorer-platform/src/load_diagnostics/mod.rs` (#1022, #2044).
- `load_diagnostics/reply.rs` — `encoded_reply`: encodes a listing reply inside the command under its trace, timing the encoding as the `serialize` phase, and settles the trace.
- `update_check.rs` — `prepare_update` / `install_update` (#185, #1679): signed self-update when `autoUpdate` is on and the install is eligible, falling back to the notify-only notice from `src-tauri/crates/explorer-platform/src/update_check.rs` (#2040); keeps the `tauri.conf.json` endpoint-pin test. Runbook: `docs/auto-update.md`.
- `update_check/self_update.rs` — one process-wide `SelfUpdateJob` (managed state): check + download + verify via `tauri-plugin-updater` (read timeout; Windows `on_before_exit` runs `release_process_resources`), hold the bytes until restart, install off the async runtime, then `request_restart`; gathers the install facts (Tauri bundle type mapped to the platform `Bundle`, own writable AppImage, `.app` location).
- `warm_pool.rs` — native warm registry with label-scoped spawn reservations, bounded claims and committed activation.
- `tab_transfer.rs` — atomic single-mutex cross-window tab transfer registry (`Pending -> Adopted` vs `Pending -> Cancelled`, TTL pruning) eliminating the timeout duplicate-tab race (#2007).
- `files/pane_sessions.rs` — Tauri IPC adapter for per-pane `explorer_core::PaneModel` sessions, sub-8 KiB `Channel` delta pushes, raw `TEL1` range pulls, and anti-race open/rescan sequencing (#2007).
- `ai_organize.rs` — `ai_suggest_destination` Tauri command over `src-tauri/crates/explorer-platform/src/ai_organize.rs` (#158, #2036).
- `ai_rename.rs` — `ai_suggest_filenames` Tauri command over `src-tauri/crates/explorer-platform/src/ai_rename.rs` (#145, #2036).
- `nano_banana.rs` — `start_nano_banana_job` Tauri command over `src-tauri/crates/explorer-platform/src/nano_banana.rs` (#2076).
- `upscale.rs` — `start_upscale_job` Tauri command over `src-tauri/crates/explorer-platform/src/upscale.rs` (#276, #2076).
- `plugin_job.rs` — the Tauri `PluginJobEvents` sink (`TauriJobEvents`) and `cancel_image_job` command over `src-tauri/crates/explorer-platform/src/plugin_job.rs` (#278, #2044, #2076, #2079).
- `git.rs` — SCM panel git Tauri commands (#53): thin forwards to the same-named functions in `explorer-platform/src/git.rs` (#2042), which hold status/stage/commit/diff and the WSL delegation.
- `git_log.rs` — git history / commit-graph Tauri commands (#57): thin forwards to `explorer-platform/src/git_log.rs` (#2042); the log/refs/branch-author/commit-file logic lives in `explorer-platform/src/git_history.rs` and is re-exported here.
- `git_branch_status.rs` — `git_branch_statuses` Tauri command (#1081), forwarding to `explorer-platform/src/git_branch_status.rs` (#2042).
- `git_avatar.rs` — the `git_author_avatar` Tauri command, forwarding to `src-tauri/crates/explorer-platform/src/git_avatar.rs` (#514, #2089).
- `src/lib/api/git-branch-status.ts` — lazy graph-only IPC wrapper for `git_branch_statuses` (#1081); kept out of the startup `git-log.ts` chunk.
- `src/lib/api/git-avatar.ts` — mock-aware IPC wrapper for best-effort author-avatar data (#514).
- `git_watch.rs` — lazy Git observation adapter using shared renderer ownership; native factory and process shutdown.
- `file_history/mod.rs` — application-owned history service, renderer channels and supervised native inverse execution.
- `file_history/forward.rs` — native forward admission and supervised settlement independent of the invoking renderer.
- `file_mutation.rs` — typed create/rename/new-text/symlink, move, ordered copy and whole-selection deletion commands settle native history and affected parents before returning outcomes; the receipt projection is `src-tauri/crates/explorer-platform/src/file_mutation.rs`.
- `webkit_renderer.rs` — Linux-only pure WebKitGTK renderer policy applied before GTK starts: NVIDIA proprietary → shared-memory DMABuf (composited) on WebKitGTK ≥2.44 or legacy disable vars below; other GPUs keep WebKit defaults; never overrides user `WEBKIT_*` vars; `TAURI_EXPLORER_WEBKIT_RENDERER` escape hatch; logs `Renderer(webkit)` (#1057).
- `jsc_workaround.rs` — Linux-only pure JavaScriptCore policy applied before GTK starts: on the WebKitGTK 2.52 series sets `JSC_useDFGJIT=0` (WebContent GC aborts in `MarkedBlock::aboutToMarkSlow`, #1026) unless the user set it; logs `Renderer(jsc)`.
- `renderer_owner.rs` — concrete-window resource identity and acknowledged sessions shared by directory/Git leases; nonblocking lifecycle retirement; `on_renderer_terminated`, the one renderer-loss path (log `Renderer(web-content-terminated)`, retire, recover) for the macOS hook and the Linux all-webview `termination_recovery` plugin (WebKitGTK reason; `terminated-by-api` is never reloaded).
- `renderer_owner/termination.rs` — lazy acknowledged native renderer termination listeners; weak ownership, cancellation-safe installation and main-renderer-only WebView2 filtering.
- `renderer_owner/scope.rs` — pure renderer generation and terminal native-window retirement; obsolete session IDs cannot resolve an owner.
- `renderer_owner/reload.rs` — macOS + Linux web-process-loss recovery (#942, #1138): pure per-window reload budget (3 per 60 s, API teardown exempt) and recovery document URL (`warm` removed, `rendererRecovery=1` added); `WindowRecovery::on_terminated` decides, logs `Renderer(recovery)` and applies through `RecoveryEffects`, whose native adapter reloads the last committed document or retires parked warm windows.
- `git_watch/service.rs` — dedicated worker owns window-scoped leases, shared observers, cancellation/reclamation, coalesced event flags, debounce/recovery deadlines and invalidation delivery retries.
- `git_watch/target.rs` — repository/private/shared-metadata discovery, non-overlapping watch roots, non-recursive parent coverage and metadata-only temporary-file filtering.
- `git_actions.rs` — mutating git action Tauri commands for the commit-graph tab: thin forwards to the same-named functions in `explorer-platform/src/git_actions.rs` (#2042); `git_pull` adapts its IPC phase `Channel` to the platform's phase sink (`phase_sink`, tested here).
- `github.rs` — the GitHub Tauri commands (`git_open_prs`, `git_issues_url`, `git_failed_ci_checks`, `git_failed_ci_check_log`, `git_pr_action`, `git_pr_context`), thin forwards to the same-named functions in `src-tauri/crates/explorer-platform/src/github.rs` (#2089).

## website/ — static Vercel site and serverless functions.

- `package.json` — website-project runtime dependencies, including Vercel Blob hosting for report images.
- `api/report.js` — POST-only user-report relay, public Blob storage adapter, and GitHub Issues client.
- `api/_report-core.js` — pure validation, attachment delivery/cleanup, issue shaping, honeypot, and atomic burst/hour/day limit logic; underscore excludes this helper from Vercel function discovery.
- `vercel.json` — response cache policy; API routes are explicitly `no-store`.

### src-tauri/src/clipboard/ — clipboard Tauri commands (#2027).

- `src-tauri/src/clipboard/mod.rs` — the clipboard Tauri commands and `run_owner_mode`, forwarding to `src-tauri/crates/explorer-platform/src/clipboard/mod.rs` (report attachments to `clipboard/report.rs` there, #2070); `clipboard_publish` emits `app://clipboard-sync` with the published revision, and the `e2e-hooks` paste-image delay stays here.

### src-tauri/src/files/ — file operations module.

- `pdf_preview.rs` — `read_pdf_bytes` (raw `ipc::Response`) and `open_pdf_link` Tauri commands over `explorer_platform::files::pdf_preview` (#728–#730, #2046).
- `video_info.rs` — `probe_video_codec` and `save_file_copy` Tauri commands over `explorer_platform::files::video_info` (#2046).

- `src-tauri/crates/explorer-platform/src/files/recovery/private_storage.rs` — shared retained-handle recovery privacy policy; Unix effective-owner, permission, kind and single-link validation.
- `src-tauri/crates/explorer-platform/src/files/recovery/private_storage/windows.rs` — Windows protected ACL, kind/reparse, hardlink and delete-pending evidence checks through retained handles.
- `src-tauri/crates/explorer-platform/test_support/recovery_private_storage.rs` — real filesystem policy outcomes for retained files, hardlinks, retirement and widened permissions.
- `src-tauri/test_support/preview_rendition_scope.rs` — the asset scope serving the dot-directory rendition cache (#1054).
- `src-tauri/test_support/warm_pool_state_test.rs` — `PoolState` lifecycle contracts plus a seeded differential test against the previous five-collection model kept as an executable reference (#1575).
- `src-tauri/crates/explorer-platform/test_support/case_only_rename.rs` — runtime case-sensitivity contracts for rename, move, ordered-session conflicts and physical identity, shared by native-directory and recovery admission tests.

- `mod.rs` — files module root + re-exports; `FileEntry` incl. `is_git_repo` and `metadata_to_entry`'s one-stat-per-directory git-repo-root detection (#463).
- `dir_listing.rs` — cached directory reads and fresh complete snapshots with owned observation, sorted in core's Name order (`sort_entries`, #2073); `is_directory_empty` forwards to `src-tauri/crates/explorer-platform/src/files/emptiness.rs`. Hot.
- `directory_wire.rs` — binary listing encoding (TEL1 header + columns, an optional sub-second modified-time column flagged `nanos`, #2046) with exact path-prefix factoring; native caches retain ordinary entries. Reports each encoded listing to the platform's `memory_release.rs` (glibc only).
- `listing_reaper.rs` — frees large unshared listings on a background thread so the IPC reply is not held behind their drop (#1417).
- `directory_cache.rs` — bounded shared directory snapshots; request-owned publication permits reject invalidated, evicted and superseded reads.
- `src-tauri/crates/explorer-platform/src/files/move_session.rs` — the move effect for that engine: physical inspection, same-directory no-op, subtree rejection, un-prompted-overwrite refusal, and an incomplete source removal reported as uncertain rather than success.
- `src-tauri/crates/explorer-platform/src/files/copy_session/worker.rs` — the copy effect: physical path/version inspection and observed native child execution without UI waits or size prewalks.
- `src-tauri/crates/explorer-platform/test_support/session_cancellation.rs` — cross-platform deterministic copy/move cancellation at every shared session boundary, asserting exact filesystem residue and projected history.
- `src-tauri/crates/explorer-platform/test_support/transfer_conflicts.rs` — copy/move conflict contracts: trash-backed Replace and Undo, folder Merge and emptied-folder cleanup, Keep Both, kind-scoped standing answers and permanent-delete fallback (#2485).
- `file_ops.rs` — read-only file commands (home directory, text/image reads, size estimate; `check_paths_exist` forwards to the platform); re-exports the platform's CRUD/copy/move engine.
- `copy_session.rs` — re-exports the platform's ordered-session engine and its native copy `Work` (#2043).
- `src-tauri/crates/explorer-platform/src/files/move_execution.rs` — forward/inverse move reservation, retained worker context and warning-preserving ownership settlement.
- `src-tauri/src/files/admission.rs` — resolves a window's recovery `Runtime` (`runtime`) and re-exports the platform's admit → bind → execute → retire seam from `src-tauri/crates/explorer-platform/src/files/admission.rs` (#2043).
- `src-tauri/crates/explorer-platform/src/files/entry_execution.rs` — entry outcome settlement through the admission seam, bound worker execution and completion/retirement for forward commands and rename inverses.
- `trash.rs` — re-exports the platform's trash/restore orchestration (`delete`, `restore`, Linux `trash_publication`), which the app runs with its recovery runtime as the `Admit` (#2028); dispatch, batch, restore planning and the orchestration live in `src-tauri/crates/explorer-platform/src/files/trash.rs`.
- `trash_inventory.rs` — the `list_trash` command; listing, the registry, restore planning and the restore/restore-to/delete of listed items live in `src-tauri/crates/explorer-platform/src/files/trash_inventory.rs`, run with the app's recovery runtime as the `Admit` (#2024, #2028).
- `fs_watcher.rs` — blocking native directory watch adapter, coalesced retirement cleanup and per-lease admission of recursive search-cache coverage (the observation, worker and cache invalidation are the platform's `files::{watch_observation, search_observation, search_watch}`, #2046); directory-changed events preserve mutation priority and observation time. Tests: `src-tauri/test_support/fs_watcher_changes.rs`.
- `directory_watches.rs` — renderer-owned directory lease identities, shared registrations, cancellation, failed-release retry and retired-observer reconstruction.
- `git_status.rs` — per-entry git status indicators.
- `drives.rs` — Tauri command/event wrapper over `src-tauri/crates/explorer-platform/src/files/drives.rs` (#2024).
- `linux_volumes.rs` — Tauri command/event wrapper over `src-tauri/crates/explorer-platform/src/files/linux_volumes.rs` (#2024).
- `external_apps.rs` — Tauri command/event wrapper over `src-tauri/crates/explorer-platform/src/files/external_apps.rs` (#2024).
- `open_with.rs` — Tauri command/event wrapper over `src-tauri/crates/explorer-platform/src/files/open_with.rs` (#2024).
- `shortcuts.rs` — Windows `.lnk` shortcut resolution.

## src/test-support/ — opt-in native hook fixtures and browser acceptance components; omitted from production bundles.

- `src/test-support/LayoutInspector.svelte` — optional inspector used by core viewport and fullscreen browser acceptance, registered explicitly without a provider package.

- `e2e-hooks.ts` — entry point: installs every probe for one page session (navigate/reset/file-op hooks, readiness, child-ready receipts and read-only actual native Drop observation); abort retires them all.
- `dom-rpc.ts` — `createDomRpc`: the shared tokened DOM request/response protocol across WebDriver's isolated world; every request settles, including rejections.
- `window-operations.ts` — one handler per `e2e-window-operation` op: rejected/unready targets, in-flight closure, duplicate-label creation and warm fixtures, with late-import retirement.
- `directory-listing-probe.ts` — times real backend listings of one armed path through the `files.ts` listing interceptor seam.
- `src/test-support/external-job-probe.ts` — page-session native E2E bridge that starts Nano through the production plugin-jobs controller.
- `file-history-probe.ts` — opt-in passive native history summaries and tokened calls through the production IPC authority.
- `src/test-support/file-recovery-probe.ts` — opt-in tokened native recovery inventory/transfer requests and deliberately unmanaged channels for renderer-retirement acceptance; native move cleanup outcomes in `e2e-tauri/specs/move-retirement.spec.ts`.
- `e2e-tauri/specs/session-cancellation.spec.ts` — ungated Linux/Windows smoke outcomes for copy/move cancellation IPC, released admission, rendered listing refresh and native Undo/Redo.
- `file-mutation-probe.ts` — one-shot E2E hold after successful native create/rename IPC via the `files.ts` mutation interceptor; tokened, re-arm, pagehide and session release.
- `watcher-listing-probe.ts` — holds a native E2E listing until three real writes receive timestamped watcher acknowledgements; bounded cancellation and cleanup.
- `lazy-dialog-lifetime.svelte.ts` — exercises the real Svelte effect adapter with a disposable parent and deferred imports.

## src-tauri/test_support/ — opt-in native recovery acceptance

- `src-tauri/test_support/renderer_reload.rs` — renderer-loss reload budget, parked-window retirement decision and recovery URL contracts (#942); recorded-effect tests of the shared recovery path: reload after a crash, none after API teardown, logged exhaustion, WebKitGTK reason classification (#1138).
- `src-tauri/test_support/renderer_recovery.rs` — Linux controller retaining one GTK WebView across real renderer crashes; never reloads it, but waits for the product's logged reload of the committed document, then requires an API teardown to stay unreloaded; bounded ownership/recovery/navigation assertions and native snapshot.
- `src-tauri/test_support/file_history_gate.rs` — opt-in bounded barrier after real native forward or inverse admission; an external runner releases work independently of its invoking renderer.
- `src-tauri/test_support/git_observation_probe.rs` — feature-only backend observation timestamps and paths attached to actual Git events for causal recovery acceptance.
- `src-tauri/test_support/file_recovery_native.rs` — feature-only native registration IDs correlating actual IPC Channel send/drop receipts across renderer lifetimes; seeds through the platform's `src-tauri/crates/explorer-platform/test_support/file_recovery_native_seed.rs`.
- `src-tauri/test_support/recovery_directory_changes.rs` — a copy through an alias refreshes the physical listing through the app runtime's directory-change port.
- `src-tauri/test_support/file_recovery_crash.rs` — native receipt checks before retained-WebView reload after actual renderer death, followed by stale-session rejection and fresh durable-generation delivery.

## src-tauri/src/files/recovery/ — durable recovery: the app's commands and ports; the coordinator, runtime and their tests below live in the platform crate (#2043)

- `src-tauri/src/files/recovery/mod.rs` — re-exports the platform recovery runtime and builds the app's (`runtime`): budgets from `settings.json`, listing refresh through `files::fs_watcher` (`WatcherChanges`). Its port wiring is tested in `src-tauri/test_support/recovery_directory_changes.rs`.
- `src-tauri/crates/explorer-platform/src/files/directory_identity.rs` — one native directory spelling shared by listing and watch admission; Unix folds lexical separators while keeping case distinct, and Windows delegates stored-component spelling.
- `src-tauri/crates/explorer-platform/src/files/directory_identity/windows.rs` — Windows drive/UNC parsing and stored-case component lookup, with literal device namespaces and case-sensitive WSL shares left unrewritten. Contracts live in `src-tauri/crates/explorer-platform/test_support/directory_identity.rs`; native listing/watch acceptance is in `e2e-tauri/specs/directory-identity.spec.ts`.
- `src-tauri/crates/explorer-platform/test_support/directory_identity.rs` — pure directory-spelling contracts for Unix case sensitivity and Windows drive, UNC, WSL and literal namespace parsing.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_artifact.rs` — retained parent/root handles bound to the complete durable intent; exclusive root creation and exact framed local manifests. Native substitution and evidence-preservation contracts in `src-tauri/crates/explorer-platform/test_support/recovery_replacement_artifact.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/rename_outcome.rs` — pure exact-version endpoint classification for ambiguous native rename results; missing/exact/conflicting endpoint contracts in `src-tauri/crates/explorer-platform/test_support/recovery_rename_outcome.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/history.rs` — native Undo/Redo resolves an operation/content-revision token under exact recovery ownership, restores or reapplies retained versions, and returns the newly confirmed opposite revision; native history model/executor contracts in `src-tauri/test_support/file_history_replacement.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_reapplication.rs` — pure retained-copy reapplication policy; exact endpoint combinations reject missing or changed copies before displacement. Contracts in `src-tauri/crates/explorer-platform/test_support/recovery_replacement_reapplication.rs`; real repeated execution, semantic history claims and process-death boundaries in `src-tauri/crates/explorer-platform/test_support/recovery_reapplication_execution.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_restoration.rs` — pure exact original/private-copy/target observations choose copy parking, original restoration, completion or conflict; exhaustive endpoint and malformed-version contracts in `src-tauri/crates/explorer-platform/test_support/recovery_replacement_restoration.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_restore.rs` — retained-handle restoration, restrictive copy-directory preparation and no-replace parking/restoration; native preservation, collision, source-independence and interrupted-effect contracts in `src-tauri/crates/explorer-platform/test_support/recovery_replacement_restore.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_transfer.rs` — handle-relative no-replace copy displacement/publication and retained-directory mode finalization, including pinned Linux unreadable-directory retries; native collision, lost-result, source-alias and authority-change regressions in `src-tauri/crates/explorer-platform/test_support/recovery_replacement_transfer.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_execution.rs` — owned preparation, private copy staging, original displacement, publication and restoration with durable intent before effects; persisted ordering, retry and process-kill outcomes in `src-tauri/crates/explorer-platform/test_support/recovery_replacement_execution.rs`. Reopening verifies the persisted root identity and exact manifest after claiming ownership. The explicit recovery service uses reopening and restoration; retirement is owned by `retirement.rs` per ADR 0023.
- `src-tauri/src/files/recovery/commands.rs` — asynchronous list/inspect/restore/discard, retire-eligible and subscribe/unsubscribe IPC bound to native operation IDs and renderer sessions; generations are canonical decimal strings, and platform enablement remains Linux-only.
- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator/inventory.rs` — bounded catalog/index association without user-volume probes or action authority; missing-checkpoint and malformed-record contracts in `src-tauri/crates/explorer-platform/test_support/recovery_inventory.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/service.rs` — generic current-generation inspection, restoration, discard and Forget through exclusive native claims, plus the retention accounting published with every snapshot; each kind's executor reconciliation lives in `move_recovery.rs` / `replacement_recovery.rs`. Initial unindexed presentation and native/runtime/large-counter contracts in `src-tauri/crates/explorer-platform/test_support/recovery_service.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/move_recovery.rs` — move handler for the recovery service: capability-preflight inspection and cleanup, interrupted-move reconciliation and restoration.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_recovery.rs` — copy-replacement handler for the recovery service: restoration verification, restore and the ready/retained views.
- `src-tauri/crates/explorer-platform/src/files/recovery/move_capability.rs` — journaled real exclusive-rename qualification before move effects; exact interrupted-probe inspection and explicit cleanup.
- `src-tauri/crates/explorer-platform/test_support/recovery_move_capability.rs` — real rename/error preservation, legacy byte compatibility, cross-volume process-kill and namespace-substitution contracts.
- `src-tauri/crates/explorer-platform/test_support/recovery_move_retirement/` — native filesystem contracts for move retirement, split by concern (#887) and sharing `fixtures.rs`'s `Fixture` helper: `mod.rs` (included from `retirement.rs` as `move_tests`) re-exports the generic retirement for every submodule; `fixtures.rs` builds/claims/retires a completed move; `lifecycle.rs` covers completion, restoration, subprocess-kill crash/resume replay and foreign-descendant preservation; `readonly_umask.rs` covers read-only payload discard refusal, restrictive-umask cleanup (also subprocess-based) and rootless-move forgetting; `planning_budget.rs` covers unplannable trees, decision withdrawal, journal headroom and stranded/forgotten discards; `mount_boundary.rs` covers unmounted endpoints, bind mounts on one device, payloads/mount points crossed by a move and mounts inside retained payloads (all ignored, namespace-only); `undo.rs` covers Undo refusal for a destination grown past its retirement plan and why it names a refused destination; `edited_destination.rs` covers a destination edited, deleted or grown after the move: Undo refused before any effect, the Discard that keeps the edit, Forget for stranded restorations and claim release (#795); `enforcement_observability.rs` covers enforcement retries for unresumable interruptions and root/parent identity that cannot be opened.
- `src-tauri/crates/explorer-platform/src/files/recovery/move_execution.rs` — concrete durable move executor: creates/reopens private artifact roots, stages a cross-filesystem copy, displaces an overwritten destination, publishes, parks the source, removes a parked source and restores as the record's exact inverse. Real process-kill boundary contracts in `src-tauri/crates/explorer-platform/test_support/recovery_move_execution.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/forward_move.rs` — production durable-move orchestration: admission, binding a `MoveSpec` from admitted paths, promotion and execution; produces the `FileMutationReceipt` carrying a `MoveRecoveryReceipt`. Real-filesystem contracts in `src-tauri/crates/explorer-platform/test_support/recovery_forward_move.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/file_lock.rs` — owned OS-lock lifetime; fresh opens, contention/error distinction and evidence-preserving release on Unix/Windows.
- `src-tauri/crates/explorer-platform/src/files/recovery/file_lock/windows.rs` — exclusive Windows byte-range ownership beyond the nonce; drains overlapped completion before releasing request storage.
- `src-tauri/crates/explorer-platform/test_support/recovery_file_lock.rs` — real independent-handle contention, bounded readable evidence, unwind and subprocess-termination ownership contracts.
- `src-tauri/crates/explorer-platform/src/files/recovery/locks.rs` — Unix exact-file operation ownership with random nonces and OS locks; uncertain missing/replaced locks never imply abandonment.
- `src-tauri/crates/explorer-platform/src/files/recovery/storage.rs` — bounded immutable checksummed catalog, independent of SQLite, using private descriptor-relative files.
- `src-tauri/crates/explorer-platform/src/files/recovery/retirement.rs` — the one crash-safe retirement for every kind and the enforcement pass: tolerant root reopen, eligibility, plan capture and preflight, journaled side-car decision, per-root source-then-target removal, withdrawal of untouched decisions, deferral and measurement; failures preserve every artifact. Real interruption, capacity, unavailable-volume and old-version fencing contracts in `src-tauri/crates/explorer-platform/test_support/recovery_retirement.rs`; move contracts in `src-tauri/crates/explorer-platform/test_support/recovery_move_retirement/`.
- `src-tauri/crates/explorer-platform/src/files/recovery/replacement_retire.rs` — artifact-root observations for retirement: bounded payload measurement (excluding `manifest.intent`), plan capture and read-only preflight, verification against the captured plan, and exact planned removal of payload, manifest and root through `move_cleanup.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator/retirement.rs` — journal-row-then-catalog record retirement under the admission gate, exact owner/generation/digest verification, and catalog-only residue retirement for records with no journal row. Contracts in `src-tauri/crates/explorer-platform/test_support/recovery_record_retirement.rs`.
- `src-tauri/crates/explorer-platform/test_support/recovery_retention.rs` — pure budget, usage and disposal-policy contracts, including malformed/out-of-range settings and operation kinds without a retirement plan.
- `src-tauri/crates/explorer-platform/test_support/recovery_retirement.rs` — real-filesystem retirement: explicit discard, refusal to remove a sole original, automatic reclamation of a redundant parked copy, cleanup-failure evidence preservation, subprocess kills at every checkpoint and budget enforcement.
- `src-tauri/crates/explorer-platform/test_support/recovery_record_retirement.rs` — catalog-only residue retirement, indexed-record refusal, stale digests and incomplete records.

- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator/claim.rs` — exact abandoned-lock acquisition with unchanged catalog/checkpoint and fresh CAS generation; native contention, stale input, corrupt evidence and overlap contracts in `src-tauri/crates/explorer-platform/test_support/recovery_claim.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator/claims.rs` — shared effective ownership for reservation admission and recovery: verified idle completed operations protect retained artifacts, while active and incomplete operations retain full claims. Native alias, reacquisition and interprocess gate contracts live in `src-tauri/crates/explorer-platform/test_support/recovery_effective_claims.rs`; independent corruption and successive-replacement contracts live in `src-tauri/crates/explorer-platform/test_support/recovery_effective_claims_adversarial.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/forward_copy.rs` — production Linux overwrite preparation binds native source/target/root resources, then owns durable promotion, staging, displacement and publication. The prepared owner retains physical refresh paths across worker failure; `src-tauri/crates/explorer-platform/test_support/recovery_forward_copy.rs` tests real copy dispatch, restore, aliases, competing ownership and interrupted staging.
- `src-tauri/crates/explorer-platform/src/files/recovery/forward_copy/batch.rs` — ordered independent replacement execution with typed retained receipts, contained child panic, explicit suffix retirement, aggregate physical refresh and shared bounded diagnostics. Production singleton delegates this executor; real partial-effect/inverse tests are in `src-tauri/crates/explorer-platform/test_support/recovery_copy_batch.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/forward_copy/plan.rs` — whole-group exact replacement preparation: immutable native bindings and versions, atomic child reservations, refusal of an original no cleanup plan could record, common durable-intent/manifest preflight and exhaustive unstarted-owner cleanup. Single-copy production preparation shares this path. `src-tauri/crates/explorer-platform/test_support/recovery_copy_plan.rs` covers independent execution/restoration, stale bindings, cancellation and failed retirement.
- `src-tauri/crates/explorer-platform/test_support/recovery_operation_fixture.rs` — shared real-filesystem and coordinator fixture for promotion and abandoned-claim contracts.
- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator/promotion.rs` — catalog-first reservation promotion and compact phase CAS, with both retention budgets checked from decoded evidence inside the same admission-gated transaction so concurrent creation cannot race past them, exact lost-reply retry and distinct durable ownership; interruption, changed authority, bounded manifest and checkpoint-size contracts in `src-tauri/crates/explorer-platform/test_support/recovery_promotion.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator.rs` — process-shared admission, exact owner reclamation, validated catalog/index claims and protected storage; bounded catalog-only discovery survives SQLite loss without user-volume probes. Linux simple-entry runtime integrated; other operation roots remain pending.
- `src-tauri/crates/explorer-platform/src/files/recovery/coordinator/admission.rs` — atomic admission of independent child reservations with aggregate bounds, optimistic capture revision and cross-child conflict checks; single reservations share this path, and prepared-operation admission retries the complete read-only plan under the same revision fence. Child promotion/finish, rollback, aliases and process-exit contracts live in `src-tauri/crates/explorer-platform/test_support/recovery_batch_admission.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/runtime.rs` — lazy Linux coordinator initialization, admission and recovery requests on blocking workers; production overwrite policy keeps durable copies opt-in and retires default transient reservations; renderer subscriptions publish completed operations even after a requesting IPC future is lost, with initial catalog-only fallback when the index is unavailable. The shell supplies `settings::Settings` (retention budget) and `DirectoryChanges` (listings a completed copy/move changed) through `Runtime::with_ports` (#2043). Runtime publication/cancellation contracts in `src-tauri/crates/explorer-platform/test_support/recovery_runtime.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/context.rs` — explicit worker lease clones; only the logical owner may finish after all workers release ownership.

- `src-tauri/crates/explorer-platform/src/files/recovery/subscriptions.rs` — bounded exact-renderer recovery channels; monotonic subscription tokens fence reordered registration/release, pending acknowledgements roll back, and native retirement releases listeners. Ordering, capacity, reentrant callback and retirement contracts in `src-tauri/crates/explorer-platform/test_support/recovery_subscriptions.rs`.

### Native qualification tooling

- `e2e-tauri/specs/file-drag.spec.ts`, `e2e-tauri/helpers/native-drag.py` — real GTK file-transfer outcomes driven by XTest after admitting a private Xvfb, D-Bus and XDG environment; validates source removal and destination contents.
- `e2e-tauri/dnd-acceptance.ts`, `scripts/qualify-native-dnd.ts` — independent required native DnD contracts, verified-binary/run-bound receipts and fatal acceptance inside ordinary Linux smoke; `e2e-tauri/helpers/suppress-drag-status.c` provides a real GTK transport negative control. Contract tests: `tests/qualification/dnd-acceptance.test.ts`.
- `e2e-tauri/native-clipboard.ts` — independent OS clipboard probes for cross-window smoke: bounded asynchronous Windows PowerShell reads/external Copy with serializable failure diagnostics; X11 URI-list probes.
- `e2e-tauri/windows-clipboard-read.ps1` — independent direct CF_HDROP/DragQueryFileW reader, avoiding stalled Shell clipboard cmdlets; real empty/single/multi-file Unicode contracts in `clipboard-cross-window.spec.ts`.
- `tests/e2e-tauri/native-clipboard.test.ts` — cold-shell completion, direct Win32 command dispatch, timeout diagnostics, output validation and literal-path contracts for the native clipboard probes.

- `e2e-tauri/native-qualification.ts` — thin barrel re-exporting `e2e-tauri/native-qualification/*` (#886); import from it or the sibling modules interchangeably.
- `e2e-tauri/native-qualification/types.ts` — shared qualification type/interface declarations and the soak scenario list.
- `e2e-tauri/native-qualification/matrix.ts` — the pairwise `NATIVE_QUALIFICATION_MATRIX` plus fresh/warm native-window-state helpers.
- `e2e-tauri/native-qualification/stats.ts` — percentile/duration summary helpers shared by resource, timing and macOS phase reporting.
- `e2e-tauri/native-qualification/artifacts.ts` — bounded qualification artifact path resolution, atomic report writes and verified build-manifest reads.
- `e2e-tauri/native-qualification/soak.ts` — soak configuration resolution (env/diagnostic overrides) and per-seed soak artifact paths.
- `e2e-tauri/native-qualification/report.ts` — native qualification report assembly and late-sample RSS/WebKit-fd growth checks.
- `e2e-tauri/native-qualification/process.ts` — process-tree RSS sampling, logged qualification process execution, and native process start/stop/fixture-cleanup lifecycle (SIGKILL-rejection-vs-exit race per #910/#911).
- `e2e-tauri/native-qualification/readiness.ts` — the single macOS startup log marker parser used by both the readiness predicate and the report (#696), plus the direct-process readiness wait.
- `e2e-tauri/native-qualification/attribution.ts` — macOS startup/interactive-evidence report assembly, phase-attribution summaries and half-bounce qualification.
- `e2e-tauri/native-qualification/startup-progress.ts` — diagnostic summary of streamed `Startup(webview-progress)` lines (last mark, heartbeats after it); never used to qualify readiness (#936).
- `e2e-tauri/native-qualification/stall-evidence.ts` — bounded macOS capture for a timed-out (`sample-NN-stall/`, profiles live processes) or renderer-loss (`sample-NN-renderer-loss/`, waits for the WebContent crash report) startup sample: `ps`, `sample`/`spindump`, the sample's noise-filtered unified log and new DiagnosticReports (#936, #942).
- `e2e-tauri/native-qualification/renderer-loss.ts` — pure renderer-loss assessment (none/pending/recovered/failed), the recovered-loss limit, the `MacRendererLossError` message and WebContent crash-report identity (#942).
- `e2e-tauri/macos-ui-smoke.ts` — standalone Appium Mac2/XCTest pilot: exact bundled binary, unique listing fixture, native accessibility navigation outcome and retained evidence.
- `e2e-tauri/macos-pdf-preview.ts` — hosted Mac2 PDF outcome qualification: real page pixels, centered zoom, trusted pan, narrow docks and native replacement/error handling.
- `e2e-tauri/macos-display.swift` — measured CoreGraphics display identity and physical-pixel/point calibration for native screenshots.
- `e2e-tauri/macos-visual-capture.ts` — on-demand hosted-Mac evidence driver (#1750): layout x translucency x theme matrix of seeded settings, Mac2-driven tab open/switch/close/overflow, window stills with 4x inspect crops, and screen recordings; asserts nothing.
- `e2e-tauri/macos-visual-capture.swift` — capture helper: sets the desktop picture on every screen and lists an app's CGWindowList ids for `screencapture -l`.
- `e2e-tauri/macos_visual_capture.py` — Pillow helpers for the capture: high-contrast wallpaper, blank-image stats, crops, 4x nearest-neighbour inspect crops and per-action/per-burst contact sheets.
- `e2e-tauri/pdf_screenshot.py` — read-only Pillow screenshot oracle; measures solid PDF fixture landmarks inside native AX viewport bounds.
- `e2e-tauri/test_pdf_screenshot.py` — oracle negative controls for blank/wrong-page/cropped/scattered-color screenshots and Retina coordinates.
- `e2e-tauri/native-driver-transcript.ts` — owns piped native-driver output through child stdio closure and bounded final log flushing; failed or timed-out evidence fails session cleanup (#965).
- `e2e-tauri/native-process-group.ts` — bounded Linux cleanup of a native test session's detached driver/application process group, plus the exit-time reaper for a group whose session never started (WDIO skips `afterSession`).
- `e2e-tauri/gated-suites.ts` — run/skip/fail decision for native suites that need an opt-in build or fixture directory; `TAURI_E2E_REQUIRE_GATED=1` turns a missing prerequisite into a named failure (#774). Contracts in `tests/qualification/gated-suites.test.ts`.
- `e2e-tauri/specs/gated-describe.ts` — `gatedDescribe`, the Mocha adapter over that decision; separate from `specs/helpers.ts` because qualification tests import the helpers without Mocha types.
- `e2e-tauri/external-job-fixture.ts` — Linux native-test `PATH` fixture for a deterministic long-running fake Gemini CLI.
- `e2e-tauri/crop-pixel-oracle.ts` — serializable, bounded first-frame pixel and intrinsic-preview observers for native crop verification; preserves exact comparisons when decoder promises stall.
- `e2e-tauri/specs/external-job-timeout.spec.ts` — real CLI timeout/reap, withheld output and Jobs-panel error outcome.
- `e2e-tauri/diagnostics/artifact.ts` — shared best-effort diagnostic artifact writer: per-investigation log directory, ADR 0021 hashed file names, never masks the documented failure. Contract in `tests/qualification/diagnostic-artifact.test.ts`.
- `e2e-tauri/diagnostics/process-timeline.ts` — process-only `/proc` session-loss sampler: renderer/driver classification, bounded rolling samples, PID+start-time renderer lifetimes.
- `e2e-tauri/diagnostics/fresh-window.ts` — fresh-child launch/selection/first-lookup evidence records and `monitorFreshWindowOpen`.
- `e2e-tauri/diagnostics/warm-claim.ts` — `monitorWarmClaimExpiry`: abandoned warm-claim expiry artifact with pre-close renderer identities and first observed disappearances.
- `tests/qualification/warm-claim-process-timeline.test.ts` — contract for native warm-claim failure artifact, bounded late sample and no artifact on success.
- `tests/qualification/fresh-native-window.test.ts` — fresh-window selection skips pre-existing handles without executing script in them.
- `e2e-tauri/window-transfer-waits.ts` — renderer-side token and listing observers for a single asynchronous native WebDriver command.
- `e2e-tauri/owned-windows.ts` — the one handle scan: reads each URL through the driver and scripts only known, non-warm pages (fails closed on empty URLs; #885, #931). `specs/helpers.ts` binds it to the browser (`switchToWindowLabel`, `closeOtherWindows`, `parkedWarmWindow`).
- `e2e-tauri/diagnostics/window-transfer.ts` — incrementally persisted native runtime and per-window failure evidence.
- `e2e-tauri/soak/native-soak.spec.ts` — opt-in native window, plugin, preview, theme, DPI and input scenarios.
- `e2e-tauri/wdio.soak.conf.ts` — separate hours-long native qualification suite configuration.
- `scripts/build-native-qualification.ts` — clean-worktree debug/release native build (both hook gates when hooks are on) and exact binary provenance.
- `scripts/qualify-macos-startup.ts` — separate real Mac foreground-only and warm-probe samples with process survival and cleanup.
- `scripts/grant-macos-accessibility.sh` — CI-only, SIP-guarded Xcode Helper Accessibility grant for the Appium Mac2 pilot.
- `.github/workflows/macos-native-ui.yml` — hosted macOS production bundle build, Appium Mac2 run and outcome artifact upload.
- `scripts/run-native-soak.ts` — native soak configuration, run ownership and report finalization.
- `scripts/e2e-shards.mjs` + `scripts/e2e-shard-timings.json` — CI browser shards as whole spec files balanced by recorded per-file CI durations (`plan` → `--test-list`; `record` refreshes timings from `gh run view --log`, reading each test attempt's duration from the `[e2e-timing]` lines `scripts/e2e-timing-reporter.mjs` prints, so multi-worker jobs time correctly, #1368); contracts in `tests/e2e-shards.test.ts` (#1123). On PRs each shard plans only the specs `scripts/e2e-affected.mjs` selects from the PR diff (`--only`), skipping when its share is empty; pushes run everything (#1131).
- `scripts/e2e-affected.mjs` — maps a diff to affected browser specs through `map-feature.md` clusters (the union of the base and head maps when the map changes); ignores files the mock-backed suite never executes (src-tauri, tests, evidence, docs, root install scripts, website/ — #1974) and falls back to ALL for mock-invoke, hubs, config, dev-server scripts, e2e support and CI selection changes. With `--impact-map=` (#1368) the three PR tiers select through the coverage map (`scripts/impact-select.mjs`; `tests/e2e-affected-coverage.test.ts`), else per-engine PR selections (#1367): `--strict` (Chromium: ALL for any `src/` change), `--webkit` (cluster-mapped plus curated `browserName`/`@webkit` specs; ALL for `WEBKIT_SENSITIVE` paths or component styling), `--view-modes` (specs iterating `VIEW_MODES` reached through a view-mode component, run with `ALL_VIEW_MODES=1`), `--list-view-mode-specs`; a version-only diff selects none. Contracts in `tests/e2e-affected.test.ts`.
- `scripts/e2e-browser-build.mjs` + `scripts/serve-e2e-build.mjs` — the browser-test bundle (#1381): with `E2E_BROWSER_BUILD=1` the build emits every `/src/...` / `/node_modules/...` module a spec `import()`s in the page as a chunk at that URL (one shared instance with the app) and copies fetched fixtures; the server serves `build/` with SPA fallback, JS MIME for those chunks and 404 (never HTML) for a missing module. CI's browser shards use it via `E2E_BUILD_DIR` (`playwright.config.ts`). Contracts in `tests/e2e-browser-build.test.ts`.
- `scripts/impact-coverage.mjs` — the browser E2E test-impact map (#1368): Vite URL → repo path, the "exercised beyond module evaluation" rule, `merge` of per-test coverage records into `{commit, generatedAt, specs, tests, files, exercised, assets, lines, sets}` (per-file original-line test sets, git blob, mapped lines and V8 blocks), incomplete-spec detection from Playwright JSON reports, and `loadImpactMap` validation (malformed/empty/older than `MAX_MAP_AGE_HOURS` → fall back). Contracts in `tests/impact-map.test.ts`.
- `scripts/impact-collect.mjs` + `scripts/impact-lines.mjs` — collector side of the map: reduce one test's V8 block coverage to loaded/exercised files, covered original lines through each module's inline source map, fetched repo assets, and per-file-version metas (`e2e/impact-coverage.ts` calls them under `E2E_COVERAGE=1`).
- `scripts/impact-bundle.mjs` — bundle side of the collector (#1386): resolves a browser-test chunk's hidden source map to repository files and turns CDP function coverage into per-file covered/mapped lines; with `e2e-chunk-modules.json` (emitted by `scripts/e2e-browser-build.mjs`) an evaluated chunk loads every module it contains. Contracts in `tests/impact-bundle.test.ts`.
- `scripts/impact-map-source.mjs` — which `e2e-impact-map` artifact a PR trusts: the newest one produced by a dev push/schedule/dispatch run of ci.yml or e2e-impact-map.yml in this repository (#1386).
- `scripts/impact-regions.mjs` — static facts about diff lines (trivia / type-only / import / code), every function's start/body/end lines and import statements in order, from the TypeScript parser (Svelte script blocks offset; markup and styles are code).
- `scripts/impact-select.mjs` — pure coverage selection: per hunk the tests that entered the innermost enclosing function (method-level TIA), else every loader of the file; comment/type-only and new-import-binding proofs, import removal/reorder → file level, zero-coverage fallback, drift union (`withDrift`).
- `e2e/evidence-shots.ts` — gates `page`/`locator.screenshot({ path })` writes into the tracked `screenshots/` and `evidence/` dirs behind `CAPTURE_EVIDENCE=1` (worker fixture in `e2e/fixtures.ts`, #1123); contracts in `tests/e2e-evidence-shots.test.ts`.
- `e2e/material-pixels.ts` — solves what a translucent window paints (share of the material hidden, colour) from screenshots over a black and a white backdrop; `emulateReducedTransparency` (Chromium CDP). Used by `e2e/macos-vibrancy.spec.ts`, `e2e/translucency-opacity.spec.ts` (#1789) and `e2e/flat-layout-translucency.spec.ts` (#2224).
- `e2e/impact-coverage.ts` — opt-in (`E2E_COVERAGE=1`) per-test coverage collector wired as an auto fixture in `e2e/fixtures.ts`; covers every page, context and popup a test opens. `tests/e2e-fixture-imports.test.ts` keeps every spec on the shared fixtures so none escapes it.
- `scripts/bump-version.mjs` — `bun run bump-version <version>`: the release bump (#1800). Edits only the version token of package.json (the source tauri.conf.json reads), `[package] version` in Cargo.toml, the app's Cargo.lock entry and PKGBUILD's fallback `pkgver`, checking each edit with `version-only.mjs`; refuses non-SemVer input and a version without a dated CHANGELOG.md section. Contracts and the sources-agree check in `tests/bump-version.test.ts`.
- `scripts/version-only.mjs` — recognises a release version bump (only `version` in package.json (tauri.conf.json reads it, #1800), `[package] version` in Cargo.toml, local-crate versions in Cargo.lock, `pkgver` in PKGBUILD, plus CHANGELOG.md) by structured per-format comparison; anything else, malformed or added/deleted files are not version-only. Selectors then run e2e NONE, rust NONE and only text-related unit tests; contracts in `tests/version-only.test.ts` (#1367).
- `scripts/ci-jobs.mjs` — `report`: ci.yml gate jobs print each upstream shard's result and the step a failed/cancelled one stopped at (Actions API, diagnostics only); `auto-rerun`: decides whether `.github/workflows/ci-auto-rerun.yml` re-runs a failed first attempt (only install/setup-step failures, once). Contracts in `tests/ci-jobs.test.ts` (#1367).
- `scripts/update-channel.mjs` — release-side rules for the 1.28 → 0.28 version reset (#1783): `isReleasedAfter` (mirrors `release_order.rs`), `bridgeManifestProblem` (every release is "Latest" and republishes the v1.28.2 bridge's own `latest.json`, which `release.yml` verifies first, #1972) and the no-downgrade check before `release.yml` replaces the `update-channel` release's `latest-alpha.json`. Contracts in `tests/update-channel.test.ts`.
- `scripts/updater-manifest.mjs` — builds the signed self-update `latest-alpha.json` from the release assets and their `.sig` files (bundle-specific platform keys only; fails closed on any missing asset/signature or a signature that does not verify against `plugins.updater.pubkey`); run by `release.yml`, contracts in `tests/updater-manifest.test.ts` (#1679). `src-tauri/tauri.updater.conf.json` is the `--config` overlay release builds pass to enable `createUpdaterArtifacts`.
- `scripts/homebrew-cask.mjs` — renders the Homebrew cask (`Casks/tauri-explorer.rb` in `<owner>/homebrew-tap`) for a release from its aarch64 DMG: version, SHA-256, `auto_updates true`, zap paths; rejects malformed versions/digests. Run by `release.yml`'s `homebrew` job, contracts in `tests/homebrew-cask.test.ts` (#1876).
- `scripts/linux-repos.sh` — signed APT/RPM repositories (#2001, `docs/linux-repos.md`): `prepare` checks the signing key and exports its public half before the release build, `build` writes the GitHub Pages site; fails closed on a missing or wrong key. Tests: `tests/linux-repos.test.ts`.
- `scripts/test-linux-repos.sh` — install/upgrade/remove through real apt and dnf on clean systems, with stand-in packages carrying `packaging/linux-repos/`; run by `linux-repos.yml`.
- `scripts/publish-aur.sh` — pushes `packaging/aur/` with a release's version and checksums to the AUR as `tauri-explorer-bin`; run by `release.yml`'s `aur` job.
- `scripts/windows-signing.mjs` — decides from `WINDOWS_SIGNING` and the SignPath settings whether a release signs its Windows installers (fails closed when switched on but incomplete), and prints SignPath Foundation's release-notes credit. Run by `release.yml` and `windows-signing-check.yml`, contracts in `tests/windows-signing.test.ts` (#1978).
- `scripts/windows-signed-installers.ps1` — adopts SignPath's signed MSI/NSIS installers into the bundle directory after verifying publisher, timestamp and the app executable inside the MSI, then regenerates their updater `.sig` files (#1978, `docs/windows-signing.md`).
- `scripts/release-ci-gate.mjs` — run by `.github/workflows/release.yml` before tagging/building: requires a dev commit with the released tree to have a successful dev-push CI run, `smoke (ubuntu-latest)` and `gpui-platforms.yml` run, waiting for in-progress runs; contracts in `tests/release-ci-gate.test.ts` (#1367).
- `scripts/perf-fixtures.mjs` — deterministic flat large-folder fixtures (1k/10k/100k/500k sparse files, mixed names/sizes/mtimes, `manifest.json`) in a temp root outside the repo; `create`/`remove` (#983, `docs/performance.md`).
- `scripts/perf-real-app.mjs` — end-to-end folder-open and navigation timings (n/median/p95) against a real binary through tauri-driver under Xvfb with private XDG dirs; in-page MutationObserver + animation-frame marks, no app instrumentation (#983, `docs/performance.md`); `--scenarios memory` samples per-process RSS/PSS and anonymous memory by allocator, with retained/live-per-entry budget flags (#1416).
- `scripts/perf-listing-heap.mjs` — live JavaScriptCore heap per entry of the flat listing pipeline (decode, filter, sort, flat peek projection/rows), bundled from `src/lib` and run in WebKitGTK's `jsc` shell; `bun run perf:listing-heap` enforces the budget (#1416).
- `.github/actions/tauri-linux-deps/action.yml` + `apt.sh` — the one place CI installs Tauri's Linux apt packages: per-attempt timeout with retries and a `.deb` cache keyed by package list and simulated install plan (#1371). Contracts in `tests/ci-apt-install.test.ts`.
- `.github/workflows/ci-auto-rerun.yml` — `workflow_run` re-run of install/setup-bound CI and native-smoke failures, first attempt only (#1367).
- `tests/ci-playwright-container.test.ts` — the browser jobs' Playwright container tag equals bun.lock's `@playwright/test`, no per-shard install, and nested step/global timeouts (#1367).
- `tests/test-cache-version.test.ts` — the browser target hashes package.json with its version replaced by a placeholder, and nothing else (#1367).
- `scripts/unit-affected.mjs` — maps a PR diff to `vitest related` inputs: changed modules plus tests/helpers whose text names a changed file (or, for directory-scanning tests, its directory); config, lockfile, shared test setup/helpers/fixtures, deleted modules and CI selection changes run the full unit suite; contracts in `tests/unit-affected.test.ts` (#1175).
- `scripts/rust-affected.mjs` — maps a PR diff to the Cargo workspace members to `cargo test -p`: touched local packages (deepest package directory, or a Rust string literal naming an external fixture) plus their dependents from `cargo metadata`; Cargo.lock / workspace manifest / toolchain changes run everything; a modified `.rs` file `commentOnlyEdit` proves comment-only touches nothing (#1974); contracts in `tests/rust-affected.test.ts` (#1175).
- `scripts/test-selection.mjs` — shared selector rules for the three CI tiers: the git-diff input, the `{mode, reason, items}` result, and the escalations to a full run (more than `--max-files` changed files, unusual paths, unknown file types, selector failure). `tests/ci-test-selection.test.ts` runs ci.yml's own selection and test-step scripts against stubs.
- `scripts/test-cache.mjs` — CI test-result cache (#1176): runs a `turbo.json` task (`ci:unit`, `ci:rust`, `ci:e2e`) through Turborepo so an unchanged passing target is replayed; decides read/write access (`TEST_CACHE_WRITE`/`TEST_CACHE_READ`), searches artifacts by Turborepo hash across verified protected-dev CI push attempts, using target-specific pass records independently of other job failures, scopes them by OS, arch and runner image, expires entries before probing, hashes tool versions via `TEST_CACHE_TOOLCHAIN`, and writes the per-target record and hit-rate report; `explain` prints what a hash covers; contracts (including real-Turborepo fixtures and an inputs guard) in `tests/test-cache.test.ts`.
- `scripts/ci-test-unit.sh`, `scripts/ci-test-rust.sh`, `scripts/ci-test-e2e.sh` — the commands behind the cached `ci:unit`, `ci:rust` (fmt, clippy, tests) and `ci:e2e` (shard verify + Playwright) targets.
- `tests/qualification/native-soak.test.ts` — native qualification inputs, binary provenance, report and startup-marker contracts.
- `tests/qualification/native-runner-edge-cases.test.ts` — process exit, cleanup and artifact containment edge cases.
- `tests/qualification/macos-startup-phase-attribution.test.ts` — correlated macOS startup phase decomposition, retained unattributed residual (bound scaled with launch length) and half-bounce verdicts.
- `tests/qualification/macos-startup-progress.test.ts` — progress lines never change attributed parsing; timeout reports the last parser rejection and last streamed mark (#936).
- `tests/qualification/macos-startup-stall-evidence.test.ts` — stall evidence selection, bounds, spindump fallback, overall deadline and timeout-first error composition (#936).
- `tests/qualification/macos-startup-renderer-loss.test.ts` — retained #936 logs: recovered, pending, exhausted and unattributable losses; losses are never measured; the wait's recovery bound; report limit; renderer-loss evidence (#942).
- `tests/qualification/interactive-mac-startup-evidence.test.ts` — untrusted interactive Mac evidence ingestion: provenance, stated conditions, outcome timings and retained artifact containment.
- `tests/e2e-tauri/window-transfer-waits.test.ts` — stale-token, delayed-listing and duplicate-name contracts for renderer observers.
- `tests/e2e-tauri/owned-windows.test.ts` — complete-pass deadlines, closing handles, and never scripting warm or uncommitted pages.
- `tests/e2e-tauri/window-transfer-diagnostics.test.ts` — native-spec call-site coverage for partial failure artifacts and failing-window capture.
- `docs/testing/interactive-mac-startup-runbook.md` — operator procedure for producing the interactive Mac startup evidence JSON the qualification report ingests.

- `src-tauri/crates/explorer-platform/src/image_crop.rs` — bounded full-resolution crop encoding and EXIF orientation normalization (#681; save/UI integration pending).
- `src-tauri/src/files/image_crop.rs` — `capture_image_crop` Tauri command and `pub(crate)` re-exports over `src-tauri/crates/explorer-platform/src/files/image_crop.rs` (#2079).
- `src-tauri/crates/explorer-platform/src/files/image_crop.rs` — the crop `SourceRevision` (one retained handle observes, reads and re-verifies the source, #2043), plus bounded immutable capture, `SavePlan`, admitted staged copy and confirmed replacement execution behind `native-codecs` (#2079). Tests: `src-tauri/crates/explorer-platform/test_support/image_crop_capture.rs`.
- `src/lib/api/image-crop.ts` — typed crop capture/save IPC and native history settlement.
- `src/lib/api/mock-image-crop.ts` — synthetic PNG/JPEG browser fixtures that save actual cropped pixels into the mock listing; native formats and file safety are verified separately.
- `src/lib/state/image-crop-session.ts` — editor opening, crop coordinates, blob ownership and accepted-save lifetime.
- `src/lib/state/image-crop-effects.ts` — crop receipt publication through shared pane refresh and thumbnail invalidation.
- `src/lib/components/ImageCropEditor.svelte` — image editor surface fixed to its opening tool: core crop uses pixel/copy/replacement controls, while plugin AI openings show only their editor.
- `src/lib/components/ImageCropCanvas.svelte` — measured-image pointer/keyboard crop edges with fit/zoom and scroll panning.
- `src-tauri/crates/explorer-platform/src/image_crop/gif_crop.rs` — indexed GIF crop preserving frame regions, palettes, disposal, timing and looping.
- `src-tauri/crates/explorer-platform/src/image_crop/icon_crop.rs` — validates ICNS/embedded PNG/JP2 bounds and preserves original canvas sizes with transparent crop padding.
- `src-tauri/crates/explorer-platform/src/image_crop/svg_crop.rs` — bounded UTF-8/UTF-16 SVG crop using the captured viewport; independent-document clipping for static/CSS animation and same-document ordinary SMIL with explicit context refusals.
- `src-tauri/crates/explorer-platform/src/image_crop/webp_crop.rs` — lossless animated WebP crop of composited frames with retained timing/looping.

- `src-tauri/crates/explorer-platform/src/image_crop/png_crop.rs` — APNG raw-frame crop with preserved disposal/blending, separate default image, color metadata, 8/16-bit samples and normalized orientation.

- `src-tauri/vendor/explorer-avif/src/lib.rs` — owned Rust AVIF crop/decode interface to pinned native codecs; includes HDR reconstruction utilities.
- `src-tauri/vendor/explorer-avif/native/bridge.c` — lossless crop/animation/16-bit/gain-map encoding and MIAF orientation mapping.
- `src-tauri/vendor/explorer-avif/native/CMakeLists.txt` — offline checksum-verified source build with portable AOM and merged libavif static linkage.
- `src-tauri/vendor/explorer-avif/native/patch-sequences.cmake` — checked libavif writer corrections for one-frame sequences and unspecified repeat policy.

## Video playback — bounded native streaming (#970)

- `src/lib/components/VideoPreview.svelte` — explicit native-decoder playback controls, focused media keys, error fallback and synchronous source detachment.
- `src/lib/domain/video-preview.ts` — pure time/seek values and keyboard ownership, including held-key and Super handling.
- `src-tauri/crates/explorer-platform/src/files/video_info.rs` — bounded head/tail codec sniffing (MP4/MOV, Matroska/WebM, AVI) and `save_file_copy` for the unsupported-codec preview state: plain `fs::copy` after refusing any destination that is the source by file identity (#1588); contracts in `src-tauri/crates/explorer-platform/test_support/save_file_copy_test.rs`. Moved from the app in #2046; `src-tauri/src/files/video_info.rs` keeps the commands.
- `src/lib/state/video-preview-lifetime.ts` — two-phase capability adoption and cancellation; rejects late source URLs and releases once.
- `src/lib/state/video-companion-audio.ts` — Linux-only dropped-audio-track detection and the hidden `<audio>` follower (play/pause/seek/drift/volume/mute) (#1171).
- `src/lib/api/video-preview.ts` — acknowledged native-session acquisition, scoped preparation and release IPC.
- `src/test-support/video-preview-probe.ts` — hook-build-only DOM RPC observing native streaming counters.
- `src-tauri/src/files/media_preview.rs` — window/renderer-owned playback capability commands and lazy loopback server.
- `src-tauri/src/files/media_preview/http.rs` — bounded HTTP/1 byte-range responses, independent connection retirement and backpressure.
- `src-tauri/src/files/media_preview/range.rs` — exact single-byte-range planning with malformed/unsatisfiable contracts.
- `src-tauri/src/files/media_preview/service.rs` — scoped no-follow admission, pinned file identity, bounded workers and positioned chunk reads.
- `src-tauri/src/files/media_preview/audio.rs` — ffmpeg decode of a video's first audio stream into a private, capability-owned Opus/FLAC file for WebKitGTK without the source codec's decoder (#1171).
- `src-tauri/src/files/media_preview/metrics.rs` — native qualification-only read/chunk/connection/resource counters.
- `src-tauri/test_support/media_preview.rs` — real TCP and filesystem contracts for ranges, concurrent seeks, scope, replacement, overload and retirement.
- `e2e-tauri/video-observations.ts` — read-only native playback/transport observations, owned process RSS and unedited screenshot pixel qualification.
- `e2e-tauri/specs/video-preview.spec.ts` — actual native decoder/range/lifetime and encoded large-file performance outcomes.
- `e2e-tauri/specs/video-companion-audio.spec.ts` — opt-in native proof that an AAC video WebKitGTK cannot decode is audible through companion audio, follows volume/mute/fullscreen, and that native-audio and silent videos are left alone (#1171).
- `e2e-tauri/specs/video-preview-lifecycle.spec.ts` — actual List/Tiles decoded selection, warm-window activation and playing-owner destruction with capability/file-handle retirement.

- `src/lib/domain/image-generation-settings.ts` — provider-compatible image dimensions from resolution and source/explicit aspect ratio.
- `src-tauri/crates/explorer-platform/src/installed_plugins/queue.rs` — bounded startup requests staged by the Arch installer; uses the transactional package installer and quarantines failed requests to prevent stale downgrades.
- `src-tauri/crates/explorer-platform/src/installed_plugins/ownership.rs` — Linux profile lifetime lease acquired before recovery and released after brokers, the queue worker and lifecycle mutations settle. Refusals name the live holder from its owner record.
- `src-tauri/crates/explorer-platform/src/installed_plugins/owner_record.rs` — best-effort owner record (PID, executable, acquisition time, Linux start ticks) written into the profile lease after locking and liveness-checked by a refused process (#1433).
- `src-tauri/src/window_launch.rs`, `src/lib/state/native-launch.ts` — profile-scoped Linux secondary-process routing; preserves early requests and uses the existing frontend window launcher, or `windowTabsManager.createTab` for `--new-tab` launches. Targets the focused, else most recently focused (`FocusHistory`), visible Explorer window (#1478).

## Installed plugin packages

- `src-tauri/crates/explorer-platform/src/installed_plugins/cli.rs` — parses `--install-plugin` before GUI startup and reports whether the package was installed or queued for the next startup.
- `src-tauri/src/installed_plugins/mod.rs` — package Tauri commands over `src-tauri/crates/explorer-platform/src/installed_plugins/mod.rs`; implements `PluginHost` over the `AppHandle` and emits `plugins:changed` (#2036).
- `src-tauri/crates/explorer-platform/src/installed_plugins/mod.rs` — lifecycle admission barrier shared by every window, profile ownership bootstrap, startup install queue and notices, the `PluginHost` event-sink trait and the async package entry points the shell wraps (#2036).
- `src-tauri/crates/explorer-platform/src/installed_plugins/package.rs` — bounded archive/manifest validation, immutable payloads/index and declared frontend assets.
- `src-tauri/crates/explorer-platform/src/installed_plugins/file_view.rs` — plugin file views (`uiProtocol` 3, ADR 0035): groups of linked items as data, the `fileView.*` calls and the framed `plugin:file-view-update` push, with validation.
- `src-tauri/crates/explorer-platform/src/installed_plugins/ui_protocol.rs` — SDK v4 dependency-inverted declarative UI, contribution declarations, session RPC and effect types with validation.
- `src-tauri/crates/explorer-platform/src/installed_plugins/ui_protocol/detail_columns.rs` — a package's Details columns in the UI protocol: declaration, cells, sort key and length (#2279).
- `src-tauri/crates/explorer-platform/src/installed_plugins/backend.rs` — shared native RPC broker, durable job recovery, controlled CLI service and owned spools.
- `src-tauri/crates/explorer-platform/src/installed_plugins/lifecycle.rs` — declared state snapshots, preflight/commit/rollback journal and interrupted upgrade recovery.
- `src-tauri/crates/explorer-platform/src/installed_plugins/provenance.rs` — optional recording facade and host-retained publisher leases for core edits/rename.
- `src-tauri/src/file_picker.rs` — owned native open/save picker requests; replies are scoped to their creating window.
- `src/lib/plugins/installed.ts` — load/remove installed contributions and synchronize package changes between windows.
- `src/test-support/PendingLineageFixture.svelte` — mock provider’s Save and Delete controls for Folder Peek browser tests.
- `src/test-support/lineage-provider.ts` — browser-test `entryLineage` provider over the mock filesystem: install, update (fires `changed`), optional load delay and `labels` (`e2e/lineage-peek.spec.ts`, `e2e/lineage-prompt-labels.spec.ts`).
- `src/test-support/file-view-eligibility.svelte.ts` — reactive pending/answer and activation gate for browser file-view first-paint tests; imported only by the intercepted demo fixture.
- `src/lib/plugins/svelte-abi.ts` — the exact Svelte version precompiled packages must target, shared by `installed.ts` and `runtime-sdk.ts`; `tests/plugins/svelte-abi-contract.test.ts` pins it to package.json and Rust `SVELTE_VERSION`.
- `src/lib/plugins/runtime-sdk.ts`, `src/lib/plugins/svelte-runtime.d.ts` — frozen SDK and exact shared Svelte compiler/runtime bindings; host modules `ui/modal`, `ui/image-editor`, `ui/file-tiles` (capability `fileTiles`), `ui/file-tile` (capability `fileTile`, including `tileGridMetrics`); capability `tileSize` (`FileViewPane.tileSize`, file-tiles `size`); capability `jobRetry` (`PluginJobs.accept` registration `retry`).
- `src/lib/components/InstalledPluginSettings.svelte` — install, enable, remove and activation errors in the Plugins menu, built from the shared `SettingRow`/`SettingToggle`/`settings-button.css` chrome (#1529).

TraceExplorer's image UI, provider adapters and SQLite journal are maintained in https://github.com/xnmp/TraceExplorer rather than compiled into this host. Core crop outcomes remain covered in `e2e/image-crop.spec.ts` and `e2e/image-editor.spec.ts`.

- `src/lib/domain/settings-search.ts` — shared search filter for general and plugin Settings: each query word must start a word.
- `src/lib/domain/terminal-shortcut-binding.ts` — displayed binding for a terminal line-editing action (user override vs platform default); Settings-only, kept out of the startup `terminal-keys.ts`.
- `src/lib/domain/settings-rows.ts` — general Settings search terms per row (`SETTINGS_ROWS`) the cards of rows per section with platform-only rows (`settingsGroups`), and the sections and their search matches (`SETTINGS_SECTIONS`, `matchingSettingsSections`).

## Shared text services — new files

- `src/lib/components/ai/LanguageModelsSettings.svelte` — global language-model profiles, default/enabled controls and explicit check/test actions in Settings.
- `src/lib/components/ai/TextProfileEditor.svelte` — protocol-specific endpoint/model/executable, credential source and write-only key controls.
- `src/lib/domain/text-connections.ts` — pure profile/config validation and discriminated public text contracts.
- `src/lib/api/text-connections.ts` — typed native settings/credential/check/test commands and revision subscriptions.
- `src/lib/api/mock-text-connections.ts` — isolated browser fixture using the public validation/revision rules.
- `src/lib/state/text-connections.ts` — dirty draft/CAS, stale result/cancellation and cross-window event reconciliation.
- `src/lib/api/ai-text.ts` — default-profile describe/generate/cancel for core window features (`ai_text_*`, caller `window:<label>`).
- `src/lib/api/ai-agent.ts` — folder-agent describe/run/cancel (`ai_agent_*`, #1884): a CLI connection run in a folder with read-only file tools; reached by plugins through `ctx.agent`.
- `src/lib/domain/ai-agent.ts` — folder-agent request/result/description contracts and `agentRequestId` (plugin- and incarnation-scoped request IDs).
- `src/lib/domain/ai-filter.ts` — AI filter (#1506): bounded compact listing prompt (2000 entries / 60 KiB), reply validation against sent names, request state machine and status text.
- `src/lib/state/ai-filter.svelte.ts` — AI filter request owner per explorer (lazy with FilterBar): availability gate, staleness by request ID + captured path + installed predicate, cancellation.
- `src/lib/components/FilterBar.svelte` — lazy Ctrl+F filter box (moved out of NavigationBar); Alt+Enter AI filter, AI chip, hint and status line.
- `src-tauri/src/ai/mod.rs` — AI text/agent/connection Tauri commands: window callers, window-closed owner checks and the `ai:text-configuration-changed` emit (#2036).
- `src-tauri/crates/explorer-platform/src/ai/mod.rs` — native short-text service admission, owned cancellation/deadlines, settings entry points and safe committed revision notifications (an `emit` closure carries them to the shell, #2036).
- `src-tauri/crates/explorer-platform/src/ai/domain.rs` — native profile/request contracts, URL/default validation, non-secret context identity and safe errors.
- `src-tauri/crates/explorer-platform/src/ai/storage.rs` — cross-process locking, synced config replacement/CAS and resumable copy-if-unset legacy preferences.
- `src-tauri/crates/explorer-platform/src/ai/credentials.rs` — owner-scoped OS secrets and injectable test store; no secret reads in public settings output.
- `src-tauri/crates/explorer-platform/src/ai/adapters.rs` — bounded cancellable text HTTP and dispatch to the CLI adapter.
- `src-tauri/crates/explorer-platform/src/ai/cli.rs` — Codex/Claude Code CLI text adapter: isolation argv, allowlisted environment, managed-policy refusal, cached help probe, owned run and final-text parsing ([isolation notes](../shared-ai-cli-text-isolation.md)); folder-agent argv (Claude `Read,Glob,Grep` under `--restricted`, Codex permission profile) and `run_agent` (#1884).
- `src-tauri/crates/explorer-platform/src/ai/cli_tests.rs` — fake-CLI isolation, refusal, typed-failure and process-tree reaping tests.
- `src-tauri/crates/explorer-platform/src/ai/agent_folder.rs` — folder-agent working directory (#1884): `FolderPolicy`, a pure table-tested rule set applied to the canonical path (refuses root, home and its ancestors, dot-folders in home, OS system trees, trash, UNC shares) plus `resolve`.
- `src-tauri/crates/explorer-platform/src/ai/agent_tests.rs` — folder-agent folder policy table, argv/tool confinement, Codex runtime grant, `--max-turns` detection, output checks, HTTP-only refusal, separate agent quota, abort churn, hung folder resolution, configuration-change cancellation, two-slot queue, deadline and process-tree cancellation tests; opt-in real-CLI confinement probe (`AGENT_REAL_CLI`, `AGENT_REAL_CLI_PATH`).
- `src-tauri/crates/explorer-platform/src/ai/tests.rs` — native local HTTP/fake CLI, cancellation, capacity, credential uncertainty, cross-process CAS and migration outcome tests.
- `src-tauri/crates/explorer-platform/src/installed_plugins/text_service.rs` — active-only native reverse-text bridge with trusted incarnation identity and reserved cancellation capacity.
- `src-tauri/crates/explorer-platform/src/installed_plugins/process_run.rs` — `host.process.run` validation, admission, owned execution with bounded stdin, and typed pre-spawn refusal codes.

### Shared AI services implementation checkpoint

- `src-tauri/crates/explorer-platform/src/ai/image_migration.rs` — native receipt-gated legacy image connection cutover, write fencing and rollback import epochs.
- `src-tauri/crates/explorer-platform/src/installed_plugins/ai_operations.rs` — automatic original-output recovery, idle settlement and compatible retained-operation controls.
- `src-tauri/crates/explorer-platform/src/installed_plugins/diagnostics.rs` — bounded broker stderr storage and safe error classification.
- `src-tauri/crates/explorer-platform/src/installed_plugins/job_bridge.rs` — qualified native job registration, receipt observation, replacement-authority adoption, controls and origin snapshots.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_bridge.rs` — declared reverse-service routing, artifact callbacks and original-operation recovery.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_bridge_tests.rs` — private ledger and fake-transport fixtures for the real image service business boundary.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_graph.rs` — pure declared service dependency, enablement and pre-admission replacement compatibility validation.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_graph_tests.rs` — service graph version, identity, optional dependency and cycle contracts.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_host.rs` — host lifetime service store and legacy recovery compatibility.
- `src-tauri/src/native_file_drag/linux_html5.rs` — adopts WebKitGTK’s original HTML5 drag with shared, exact-source native signal and renderer retirement handling; never starts a competing GTK drag.
- `src-tauri/src/native_file_drag/wayland_intent.rs` — GNOME Wayland per-gesture source keyboard channel; freezes the first post-grab focus modifier snapshot independently of GTK cache and OS actions.
- `src-tauri/test_support/wayland_drag_intent_test.rs` — in-process Wayland compositor tests for late Ctrl, post-drop key changes, foreign connection/queue isolation and snapshot lifetime.
- `src-tauri/src/native_file_drag.rs` — async OS drag start (rejects shortcut sources before export), synchronous platform-completion retirement, sequence-bearing provenance and per-window receiver snapshots emitted before frontend channel reordering.
- `src-tauri/test_support/native_file_drag.rs` — native session ordering, completion-backlog interleavings, gesture-sequence admission, complete-set verification, successor retirement and later external same-path contracts.
- `src-tauri/crates/explorer-platform/src/process_supervisor.rs` — Unix parent-death process group anchor and bounded owned CLI output.
- `src-tauri/crates/explorer-platform/src/recovery_actor.rs` — fixed-worker generation recovery ownership, queue limits and original deadlines.
- `src/lib/api/mock-ai-presentation.ts` — mock command parity for native jobs and automatic AI settlement.
- `src/lib/api/native-plugin-jobs.ts` — native job snapshots, events and immutable-key controls.
- `src/lib/domain/ai-operations.ts` — native AI operation fixture metadata validation and action capabilities.
- `src/lib/domain/native-plugin-jobs.ts` — strict native job validation and revision merge rules.
- `src/lib/state/native-plugin-jobs.ts` — subscribe-before-snapshot job reconciliation and origin-scoped notifications.
- `src/test-support/modal/DirtyCloseDialog.svelte` — browser fixture for dirty nested modal ownership.
- `src/test-support/modal/PaneTestDialog.svelte` — contributed pane-dialog acceptance fixture with persistent draft, guarded close and local submit behavior.

- `src-tauri/crates/explorer-platform/src/installed_plugins/backend_native_tests.rs` — isolated production-broker fixture (platform test host) for held private validation, reverse quarantine, independent controls, rollback, retirement and publisher-aware shutdown.
- `src-tauri/crates/explorer-platform/src/installed_plugins/backend_native_recovery_tests.rs` — production-broker fixture (platform test host) seeding startup claims: readiness held until recovery, shutdown waits for in-flight recovery IO, no paid start.
- `src-tauri/crates/explorer-platform/src/installed_plugins/mutation_matrix_tests.rs` — provider/consumer × lifecycle action × every phase/job state invariants, crash recovery, late workers and incompatible required dependencies.
- `src-tauri/crates/explorer-platform/src/installed_plugins/ai_operations_model_tests.rs` — shrinking Proptest reference machine over real pre-admission, admission, artifact, job, recovery and lifecycle transitions; phased persistence, admission-free spools and independent work/delivery/byte/quota oracles.
- `src-tauri/crates/explorer-platform/src/installed_plugins/mutation_native_tests.rs` — production-broker fixture (platform test host): explicit removal cancels active work and releases custody without an AI veto.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_native_tests.rs` — production-broker fixture (platform test host): per-consumer status timeouts, transport-loss recovery, reverse RPC correlation and routing without Trace.
- `src-tauri/crates/explorer-platform/src/installed_plugins/service_native_kill_tests.rs` — production-broker fixture (platform test host): consumer SIGKILLed while the provider runs; both cancel/success gate orders settle once, without failure, replayed start or a retained artifact lease.
- `src-tauri/crates/explorer-platform/src/installed_plugins/startup_native_tests.rs` — production-broker fixtures (platform test host): unreadable AI storage keeps legacy backends and retries; startup recovery errors degrade instead of failing setup; a process without the profile never recovers live claims.

- `src/lib/domain/pane-dialog-keys.ts` — editable pane-dialog command input policy from registry declarations, independent of destination modality.

- `src/lib/domain/command-admission.ts` — shared pane/window destination admission, consumed by registry execution and keyboard routing.

## src-tauri/crates/explorer-core/src/ — Pure Rust directory engine (zero Tauri/WebView/UI deps, CI-guarded by `scripts/check-core-purity.mjs`, #2007).

- `lib.rs` — crate entry and public exports (`DirArena`, `PaneModel`, `RefreshPolicy`, `Vfs`, `OsVfs`, `MemoryVfs`, `wire_path`, `NameCollator`, `cmp_wire_names`, `cmp_native_names`, `CoreError`).
- `name_index.rs` — `NameIndex`: a listing's entries by name in one table of indices whose names stay in the arena; behind `DirArena::index_of`/`index_of_path` (#2433).
- `collation.rs` — the Name order both shells show (#2073): ICU4X `Intl.Collator`-equivalent order of lowercased wire names in the WebView's locale (POSIX `LC_CTYPE` on Linux like WebKitGTK, `sys-locale` on Windows/macOS; root under `cfg(test)`), ties by code point; `NameCollator::system`, `compare_wire`/`compare_native`, and a per-locale ASCII rank table (probe-validated) behind the arena's packed prefixes. Golden test `src-tauri/crates/explorer-core/test_support/collation_test.rs` over `tests/fixtures/name-collation.json`.
- `error.rs` — UI-agnostic `CoreError` enum mapped into `AppError` by the Tauri shell.
- `wire_path.rs` — canonical ADR 0031 bijective wire-path codec and path algebra shared by `explorer-core` and `src-tauri`.
- `dir_arena.rs` — contiguous SoA `DirArena`, zero-copy `RowRef<'a>` (whole-second `mtime_secs` for sorting/formatting plus `mtime_subsec_nanos` for content versions, #2046), packed 8-byte collation-rank sort prefixes (`collation.rs`), `O(N)` `top_k_indices`, parallel sorting; `cmp_name_ci` is the shared Name comparator every name sort and tie-break uses.
- `vfs.rs` — `Vfs` trait, Linux `getdents64` + parallel `fstatat` `OsVfs` (portable fallback elsewhere), `ScanMode::{Full, LazyName}`, and deterministic `MemoryVfs`.
- `pane_model.rs` — Rust-authoritative `PaneModel`, `StatusTotals`, sub-8 KiB `PaneDelta` / `Invalidate` reconciliation (a row changes when its sub-second mtime does, `DeltaEntry::modified_nanos`, #2046), and `RefreshPolicy` (debounce / `MAX_WAIT` / mutation deadline / storm interval / lag filter).


## src-tauri/crates/explorer-platform/src/ — Tauri-free shared backend services (CI-guarded by `scripts/check-core-purity.mjs`, #2022). The Tauri crate re-exports each module at its old `crate::<name>` path; `test-support` feature exposes the cfg(test) fault hooks to app tests.

- `lib.rs` — crate entry: `pub mod` for every moved service (`error`, `wire_path`, `process_ext`, `service_state`, `durable_dir`, `git_index_lock`, `search_cache`, ...).

- `error.rs` — unified command error type.
- `test_sandbox.rs` — Linux unit-test-only: a `ctor` before `main` points the XDG data/config/cache/state homes at a per-process dir in the temp dir (same filesystem as `tempfile` fixtures); `assert_trashed_privately` guards that a trashed fixture lands in that private home trash (#2114).
- `search_cache.rs` — bounded five-second cache of completed recursive Quick Open listings for watched roots; per-root invalidation revisions prevent an in-flight cold walk from republishing stale entries without discarding unrelated roots, and incomplete/cancelled walks are never published (#651).
- `wsl.rs` — WSL UNC path parsing (`\\wsl.localhost\<distro>\…` → distro + Linux path), shared by terminal/search/git delegation.
- `platform.rs` — host capabilities that shape recorded history: `TRASH_RESTORE_SUPPORTED` and the `TrashRestore` value passed to history admission (macOS has no trash restore).
- `task_registry.rs` — cancellable background task registry.
- `termination_signals.rs` — Unix only (moved from the app, #2170): SIGTERM/SIGINT/SIGHUP → disarm the session marker and call the shell's `request_exit`, falling back to the signal's default action after 5 s or on a second signal (#1686); runs on the platform executor.
- `process_ext.rs` — suppress console-window flash and own cancellable process trees; drain both pipes with optional output limits and continue cancellation after launcher exit.
- `wire_path.rs` — canonical wire text for native paths (#1592, ADR 0031): bijective encode/decode (invalid bytes ↔ U+EF00+byte), wire path algebra (`parent`/`file_name`/`join`), lossy display text and `refuse_escaped` for surfaces without phase-1 support. The only sanctioned native↔text conversion (`clippy.toml`). Tests: `test_support/wire_path_test.rs` (vectors + proptests), `test_support/wire_path_fs_test.rs` (real-filesystem regressions, mounted from `files/mod.rs`).
- `diagnostics.rs` — bounded, ordered completion diagnostics, independent of batch failures; lazy formatting stops at the output limit; bounded panic descriptions are shared by worker and replacement execution.
- `child_env.rs` — records the WebKitGTK renderer vars the app set itself (never user-set ones) and strips them (plus the restart marker) from child environments via `scrub_command`/`scrub_pty`/`scrub_names` at terminal, external-app and Linux trash launch seams (#1079).
- `git_common.rs` — shared git plumbing (used by git/git_log/git_actions and their cores), incl. `literal_repo_path`: the normalised repo-relative path check for SCM mutations, rejecting `.git` aliases everywhere (#1589); and `exact_case_index`, the index opened without `core.ignorecase` so mutations match paths exact-case.
- `git_badge_status.rs` — file-list Git badge status: `git rev-parse` + `git --no-optional-locks status --porcelain -z -unormal .` (WSL-delegated under `\\wsl.localhost`), rolled up per direct entry by precedence; `get_git_status_sync` is called by the Tauri `files/git_status.rs` commands and the GPUI shell (#2022).
- `git_scm.rs` — SCM status summary (`collect_status`: staged/changes/untracked/merge rows, intent-to-add, rename policy, Windows empty-diff hiding), `stage_paths` under `index.lock`, and `commit` (conflict and nothing-staged guards, amend); re-exported by `git.rs` here and the Tauri `src-tauri/src/git.rs` (#2022).
- `git_history.rs` — commit-graph reads behind `git_log.rs`, shared with the GPUI graph: `build_log`/`load_log` (cursor paging, `STALE_CURSOR_CODE`, path filter, branch subset, woven stashes), refs, cached branch authors, merge base, commit files and per-file diff (#2022).
- `git_graph_ops.rs` — local commit-graph mutations behind `git_actions.rs`, shared with the GPUI graph: checkout (incl. tracking), branch/tag create/delete/rename, cherry-pick, revert, merge, rebase, reset modes, stash apply/pop, fetch-all with cancellation, and `GitUndoAction` snapshots whose `undo` re-verifies refs/HEAD/worktree with CAS ref updates (#513, #2022).
- `git.rs` — SCM service (#53, moved #2042): the async, `TaskRegistry`-cancellable `git_status`/`git_diff`/`git_stage`/`git_unstage`/`git_discard`/`git_commit`/`git_apply_patch` (one hunk over stdin)/`git_init`/`git_repo_root`/`git_directory_scope` (physical repo-relative scope)/`git_add_to_gitignore` (anchored, escaped, never through a symlink)/`git_archive_untracked`/`git_trash_untracked`, on the executor. For `\\wsl.localhost\…` repos, root/status/diff/apply delegate to native `wsl.exe git` (porcelain=v2 `-z` parser) without a libgit2 open, falling back to libgit2 (#398, #425). Tests include `mod contract` (`tests/contract/fixtures/git_*.json`) and `mod v2` (parser vs real git, #1619).
- `git_actions.rs` — commit-graph mutation service (moved #2042): executor wrappers over `git_graph_ops`, the `cancel_git_network_operation` registry for fetch/pull/remote delete (ADR 0006), and `git_pull`'s phase sink (a closure; delivery failure stops the pull before the fast-forward). The blocking worker owns each id's registration, so a dropped future stays cancellable and releases its id when the work ends (#2089). Returns undo snapshots for branch/tag delete, branch rename, merge, and pull, and re-verifies refs/HEAD/clean-tree state before inverses (#513). Local-branch sync fast-forwards other branches via `git fetch .` on git ≥ 2.36 (refuses branches checked out/rebased/bisected in any worktree), else a conservative worktree-list + CAS fallback (#1590).
- `git_log.rs` — commit-graph history service (moved #2042): cancellable executor wrappers over `git_history` (`git_log`, refs, merge base, branch authors, commit files/diff); re-exports `git_history`.
- `git_branch_status.rs` — `git_branch_statuses`: trunk-aware merged / squash-merged (patch-id) / stale classification with bounded searches, cached per repository (#1081, moved #2042). Temp-repo tests in `test_support/git_branch_status_tests.rs`.
- `git_index_reset.rs` — `git_unstage` core: literal-path, exact-case index reset matching `git --literal-pathspecs reset` (only differing entries rewritten, skip-worktree kept, binary-searched index; #1589); `index_differs_from_tree` is discard's staged-change check. Moved from the Tauri crate (#2022).
- `git_index_lock.rs` — `with_locked_index`: every libgit2 index writer (stage, unstage, discard) holds `index.lock` from read to write, editing a private mtime-preserving copy and renaming it over `index.lock` then `index`, so a concurrent git command fails instead of being silently overwritten (#1617); `IndexCase` picks exact-case or the repository's `core.ignorecase` lookups.
- `process_ext/pipe_capture.rs` — shared Unix/Windows bounded stdout pipe capture with optional streaming and independently truncated prefix/suffix diagnostics; process-exit retirement drains queued bytes without a scheduling deadline.
- `process_ext/windows_job.rs` — attach suspended launchers to kill-on-close JobObjects before descendants can start.
- `process_ext/owned_tree.rs` — a long-lived child (plugin backend) and its descendants as one owner: process group or JobObject, killed before the child is reaped.
- `native_deadline.rs` — scoped monotonic native lock, queue and RPC budgets.
- `durable_dir.rs` — per-platform directory-entry durability barrier (Unix fsync, Windows writable directory-handle flush).
- `service_state/artifacts.rs` — captured inputs, reserved output stages, sealing, acquisition proof and retained artifact custody.
- `service_state/host_spools.rs` — shared atomic sealed-sidecar completion commit and derived identity recovery, immutable recorded stdout/stderr custody and empty-stream repair, generation-scoped recovery, persistence checkpoints, writer pins and quota-visible collection.
- `service_state/intents.rs` — immutable semantic admission identities and replay-conflict validation.
- `service_state/job.rs` — durable host job presentation and snapshot wire records.
- `service_state/job_store.rs` — transactional job revisions, acquired-output completion, participant-removal terminalization, quota-full delivery presentation, recovery and pruning.
- `service_state/mod.rs` — service ledger module boundary.
- `service_state/model.rs` — native package generations, artifact descriptors, admissions and quotas.
- `service_state/receipt.rs` — pure automatic settlement policy and strict canonical provider receipt validation including bounded Codex diagnostics.
- `service_state/receipts.rs` — durable monotonic receipt acceptance, shared session success witnesses, compatible preparation adoption grants, explicit participant removal, automatic dismissal and immutable execution evidence.
- `service_state/request.rs` — credential-free image request semantics and input/option validation.
- `service_state/rules.rs` — pure service ownership, phase, identity and quota rules.
- `service_state/store.rs` — SQLite service ownership transactions, all-phase participant inventory, durable generation retirement, retention and execution claims.
- `service_state/tests.rs` — private native ledger, custody, restart, corruption and commit-failure fixtures.
- `service_state/test_fs.rs` — per-ledger filesystem fault and power-loss oracle for creation, partial writes, rename, and unlink; tracks entry and content durability separately.
- `src-tauri/test_support/wire_path_listing_test.rs` — reserved-Unicode listing + rename regression (#1592) using the production listing and mutation; split from the wire-path codec tests in `explorer-platform`.
- `memory_release.rs` — Linux/glibc only (#1416, moved #2168; the app re-exports it at `crate::memory_release`): `configure_allocator` fixes glibc's mmap/trim thresholds at startup; `listing_encoded` (after a 10k+ listing is encoded, and once more at the next listing) and `listing_freed` (after the app's `listing_reaper` frees one) return arenas' freed pages with `malloc_trim`. Policy tests in `test_support/memory_release.rs`.
- `executor.rs` — the blocking-work executor seam replacing `tauri::async_runtime::spawn_blocking`: always one global multi-thread runtime (never the caller's), which the Tauri app points at its own runtime via `install` at startup (#2024).
- `os_recent/mod.rs` — `opened_times`/`opened_times_blocking` and the `OsRecentSource` adapter seam (newest-wins merge across sources; macOS Spotlight / Windows Recent `.lnk` adapters pending, #1526).
- `os_recent/xbel.rs` — Linux adapter: parses `$XDG_DATA_HOME/recently-used.xbel` (percent-decoded OsString bytes, newest of visited/modified), mtime+size-keyed parse cache, 8 MiB bound (#1526).
- `git_discard.rs` — `git_discard` core: validates and plans every path, then removes untracked ones (refusing any `.git` or ignored entry, #1615; Unix: through `files/contained_removal.rs`, #1618) before restoring tracked paths from HEAD with an exact-case index, all under `index.lock` (#1617) (unlinking a symlink first, #1604; refusing a non-empty directory in its place, #1606, or a file/symlink in a parent's place).

### src-tauri/crates/explorer-platform/src/files/ — Tauri-free file-operation core (#2024): identity-checked removal, trash/Recycle Bin listing and restore planning, the batch worker, recovery models/journal, drives, launchers. The app's `files/` re-exports each at its old `crate::files::` path; Tauri commands stay in the app as thin wrappers. Trash/restore orchestration is generic over `files::admission::Admit`; the app passes its recovery runtime (#2028).

- `src-tauri/crates/explorer-platform/src/files/emptiness.rs` — lazy folder-emptiness probe (#129, #2059): visible entries under the hidden-file rule, stopping at the first; unreadable or non-directory paths are not empty. The app's `is_directory_empty` command and the GPUI shell's ghosting both use it.
- `mod.rs` — module boundary with the original per-OS cfgs; `FileEntry`/`metadata_to_entry*`, `is_network_share`, `run_blocking`.
- `admission.rs` — the admission seam (#2028, #2043): `Settle`, `Plan`, `Admit` (admit a prepared selection, run it with the owner, retire), `Unadmitted` (prepare once on the platform executor, no owner) for hosts without the recovery coordinator, the recovery `Runtime`'s `Admit` and the only Linux/other-host admission fork, `admitted_execute`/`admitted_prepared`, the shared retirement warning and `changed`. Contracts in `src-tauri/crates/explorer-platform/test_support/admission.rs`.
- `recovery/mod.rs` — durable recovery: the models, SQLite journal (`schema.sql` unchanged), coordinator and lazy `Runtime` (#2043), with the `DirectoryChanges` port the shell implements.
- `src-tauri/crates/explorer-platform/src/files/native_directory.rs` — shared owned directory handle and platform implementation boundary; Unix trash/recovery reuse the same relative-access contract.
- `src-tauri/crates/explorer-platform/src/files/native_directory/unix.rs` — Unix no-follow relative access, exclusive rename, no-follow existence, typed removal and independent bounded enumeration; Linux mount ids (with a device fallback when `statx` is rejected) and mount-point detection.
- `src-tauri/crates/explorer-platform/src/files/native_directory/windows.rs` — Windows handle-relative no-follow traversal, exclusive creation/rename, typed removal and bounded independent enumeration; namespace durability remains unqualified.
- `src-tauri/crates/explorer-platform/src/files/native_directory/windows_folder.rs` — a Windows folder opened as itself, not where a link leads, to empty it or to rename into it.
- `src-tauri/crates/explorer-platform/src/files/native_directory/windows_security.rs` — creation-time protected current-user/SYSTEM descriptors and handle-based explicit/inherited child ACL validation.
- `src-tauri/crates/explorer-platform/src/files/permanent_delete.rs` — identity-bound permanent deletion (#739): Unix captures the prepared physical entry into a fresh private `.tauri-delete-*` sibling by no-replace rename through a verified parent handle, checks its `EntryVersion` before removal, restores substitutes, and classifies residue; Linux selections are a `prepared_selection` item that supplies admission claims. Windows keeps path-based removal.
- `src-tauri/crates/explorer-platform/src/files/prepared_selection.rs` — the one prepared-selection protocol (#879) shared by freedesktop trash and permanent deletion: source observation with alias dependencies into one `SelectionIndex`, the shared `MAX_PLAN_BYTES` memory budget over keys, observations, item plans and per-item failures, one aligned item per receipt key, `into_admission`, and in-order `run_next`. A `SelectionItem` keeps each operation's own capture, identity check and recovery reporting.
- `src-tauri/crates/explorer-platform/src/files/contained_removal.rs` — Unix removal of one repo-relative entry below a trusted root: root opened by its canonical path, ancestors below it opened `O_NOFOLLOW | O_DIRECTORY` from the root's handle, then `tree_removal` with a caller `admit` per entry and for every entry of a directory on entering it; reports symlinked / non-directory ancestors (SCM Remove, #1618).
- `src-tauri/crates/explorer-platform/src/files/tree_removal.rs` — the one Unix handle-relative recursive delete (#875) behind permanent deletion, replacement retirement and move cleanup: no-follow, identity-bound opens, constant descriptors via verified `..` ascent and name re-check before `rmdir`, a device + Linux mount-id fence, depth/entry bounds, and a `Removal` seam for caller admission, effects and durability. `Policy` sets only bounds, mount-evidence strictness and absent-root resumption; `Removal::entering` lets a caller see a directory before anything in it is unlinked.
- `mutation.rs` — committed-path receipt with optional FileEntry metadata and a native-only ordinary-copy PublishedEntry (physical path, parent identity, entry version); metadata cannot revoke a committed mutation.
- `batch/mod.rs` — supervisor-owned ledger for pooled and fresh thread-affine batches; shared read-only setup/execution/cleanup boundary retains partial receipts and actual worker ownership through cancellation.
- `src-tauri/crates/explorer-platform/src/files/batch/receipts.rs` — generic ordered receipt slots owned outside worker unwinding; shared by deletion and replacement execution, preserving family-specific stop, artifact and error policy.
- `batch/model.rs` — bounded stable batch admission, component-aware overlap rejection, and succeeded/failed/uncertain/unstarted outcome partitions.
- `trash.rs` — platform trash dispatch and exact receipt restore; Linux context setup and selection execution share one pooled job; ordered per-path outcomes and explicit UNC permanent-removal warnings (ADR 0017). Also the orchestration of forward deletion, permanent deletion, exact-copy Undo and restore (`delete`, `run_prepared`, `trash_publication`, `restore`, `restore_to_existing_parents`), generic over an `Admit` (#2028).
- `trash_inventory.rs` — in-app Trash (#863): `list_trash` enumerates the platform trash (Linux Freedesktop sources, Windows Recycle Bin via `trash::os_limited`, macOS `~/.Trash`, restorable only for items recorded by `trash_origins.rs`), registers each listed artifact behind an opaque ID, and `restore_trash_items` (in `file_mutation.rs`) refuses occupied destinations/missing parents before the exact restore engine runs. Real-filesystem contracts in `src-tauri/test_support/trash_inventory.rs` (Linux) and `src-tauri/test_support/trash_inventory_native.rs` (Windows, macOS). `restore`, `restore_to` and `delete` (registered IDs only, with per-item revalidation) run through an `Admit` (#2028).
- `trash_origins.rs` — Tauri Explorer's own record of where items it trashed came from (#863; macOS production use): identity lookup in the trash folder after deletion, an atomically replaced JSON record file, and identity-checked no-replace restore. Portable Unix logic tested in `src-tauri/test_support/trash_origins.rs`.
- `trash_artifact.rs` — native-only trash identities, restore requests and successful trash/restore receipts; restore can carry a fresh publication identity for its next inverse.
- `freedesktop_trash.rs` — Linux exact trash receipts, exclusive metadata publication, descriptor-relative no-replace moves, identity verification and restore.
- `src-tauri/crates/explorer-platform/src/files/freedesktop_trash/plan.rs` — read-only source/layout/candidate preparation; explicit directory create/open/repair steps, predeclared shared/personal fallback and mount-aware identity revalidation before exact execution.
- `src-tauri/crates/explorer-platform/src/files/freedesktop_trash/selection.rs` — trash's `prepared_selection` item: source-first selection observation, alias dependencies, bounded aligned plans, retained exact admission claims and immutable layout sharing; verified-copy inverses bind physical path, parent and version before effects and revalidate the observed parent when preparing each item.
- `trash_mounts.rs` — lossless Linux mountinfo parsing and mount-ID-aware trash placement, including bind mounts.
- `windows_recycle.rs`, `recycle_record.rs` — Windows recycling by one rename into the user's `$Recycle.Bin` folder after writing its `$I` record, with everything that cannot be proved safe left to the Shell (`Recycler::delete`); the record's format; tests in `src-tauri/crates/explorer-platform/test_support/windows_recycle.rs` (#2578, `docs/windows-file-operations.md`).
- `windows_purge.rs` — purging an item from the Windows Recycle Bin with our own removal, item before record, where it is certainly this user's (#2599); else the Shell. Tests in `src-tauri/crates/explorer-platform/test_support/windows_purge.rs`.
- `windows_restore.rs` — STA-owned Windows Shell delete/restore, exact Recycle Bin locators, source-verified callbacks and collision-preserving flags.
- `windows_paths.rs` — Windows ordinal path comparison and component-aware alias/ancestor rejection before destructive batch admission; receipt spellings remain unchanged.
- `trash_outcome.rs` — pure Windows delete callback classification; committed recovery warnings remain distinct from uncertain and unchanged outcomes.
- `restore_outcome.rs` — pure interpretation of Shell item completion, cancellation, source mismatch, and overwrite/merge veto evidence.
- `src-tauri/crates/explorer-platform/src/files/freedesktop_trash/inventory.rs` — read-only Freedesktop trash enumeration: home trash plus per-mount `.Trash/$uid`/`.Trash-$uid`, `.trashinfo` parsing, per-source issues, deadline-bounded parallel mount probing, and the exact artifact (metadata digest/identity, payload version) each listed item restores through. Tests in `src-tauri/crates/explorer-platform/test_support/freedesktop_trash_inventory.rs`.
- `src-tauri/crates/explorer-platform/src/files/freedesktop_trash/restoration.rs` — immutable exact restoration plans, per-resource shared admission, descriptor-relative missing-parent creation and per-batch identity-checked parent reuse; native target authority stays separate from display receipt keys.
- `drives.rs` — enumerate drives/volumes cross-platform; Linux mount-table fallback and udev label decoding. Mount-table/sysfs integration contracts against the private `enumerate_linux_drives` in `src-tauri/crates/explorer-platform/test_support/linux_drives_mounts.rs` (#926).
- `windows_drives.rs` — what Windows itself says of drives (#2604): letters, labels, USB, network drives (each asked on its own thread), the WSL distributions from the registry, and `WM_DEVICECHANGE` on a hidden window (`drives::watch_changes`). Tests in `src-tauri/crates/explorer-platform/test_support/windows_drives.rs`.
- `linux_volumes.rs` — UDisks2 filesystem discovery, stable volume identity, mount-table merge and click-to-mount adapter. Production-adapter isolated-D-Bus contracts (#677, #888) in `src-tauri/crates/explorer-platform/test_support/linux_removable_volumes.rs` (#926).
- `linux_gvfs_watch.rs` — session-bus `org.gtk.vfs.MountTracker` Mounted/Unmounted subscription that pushes `drives-changed` when GVfs Google Drive entries change (gvfsd-fuse raises no inotify events). Isolated-session-bus contracts stay in `src-tauri/tests/linux_gvfs_watch.rs`: `GvfsWatch` is ordinary public API, not a test-only seam.
- `linux_mount_watch.rs` — POLLPRI watch on `/proc/self/mountinfo` that pushes `drives-changed` when mount-table-derived drives (rclone FUSE, bind/manual mounts) change. The opt-in real-kernel/namespace test moved to `src-tauri/crates/explorer-platform/test_support/linux_mount_watch.rs` (#926); run via `cargo test --lib files::linux_mount_watch::privileged_tests -- --ignored` under the documented `unshare`.
- `linux_volume_monitor.rs` — one long-lived UDisks2 subscription (ObjectManager + PropertiesChanged + NameOwnerChanged) feeding a cached snapshot, 30 s backstop resync, reconnect/fallback, and `drives-changed` notifications.
- `external_apps.rs` — open files / image viewers / terminals externally.
- `open_with.rs` — Linux suitable GIO application catalogue and revalidated desktop-ID launch for regular files, without association changes; on Windows, the system Open with dialog on its own STA thread (#2199).
- `recycle_bin.rs` — opens the OS Recycle Bin view (#2112): Linux FileManager1 `trash:///` with a graphical-file-manager fallback only on definite unavailability, Windows `shell:RecycleBinFolder`, macOS `~/.Trash`. #660/#757 tests in `src-tauri/crates/explorer-platform/test_support/issue_660_*.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/journal.rs` — bounded opaque SQLite records, recognized schema, unique global generations, atomic multi-record admission and transactional compare-and-swap writes.
- `src-tauri/crates/explorer-platform/src/files/entry_version.rs` — shared bounded object/content/mode/ownership observations that survive link and rename operations; durable shape validation.
- `src-tauri/crates/explorer-platform/src/files/object_id.rs` — pure native-platform identity codec, full-width Windows IDs and separate volume equality; rejects foreign/untagged authority.
- `src-tauri/crates/explorer-platform/src/files/file_identity.rs` — native object/version capture from supplied handles, Unix metadata and descriptor-relative Linux stat; no-follow leaf semantics. `of_path` gives a path's identity without a data open (Save a Copy alias check, #1588).
- `src-tauri/crates/explorer-platform/src/files/file_identity/windows.rs` — FileIdInfo query on the supplied Windows handle, preserving volume serial and all 128 identifier bits without path fallback; the shared `file_id` FAT fallback (unsupported class → volume serial + file index, #793) used by `native_directory/windows.rs`, and attribute-only `of_path`.
- `src-tauri/crates/explorer-platform/src/files/windows_io.rs` — shared Win32/NT error-code conversion for directory access, recovery identity and locking.
- `src-tauri/crates/explorer-platform/src/files/recovery/checkpoint.rs` — ADR 0026 checkpoint engine shared by every durable kind: the unified `Phase`/`State`/retirement side-car, the `DurableKind` trait and the pure `Checkpoint::next` reducer plus validation, disposal and retention. Parameterized per-kind contracts in `src-tauri/crates/explorer-platform/test_support/recovery_checkpoint.rs`.
- `src-tauri/crates/explorer-platform/src/files/native_directory/permissions.rs` — Linux metadata-only directory pins, exact-descriptor chmod and guarded procfs fallback; macOS retains ordinary read-access requirements. Native substitution and fallback contracts in `src-tauri/crates/explorer-platform/test_support/native_directory_permissions.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/model.rs` — portable recovery IPC/history contracts and lossless decimal counters; platform-tagged native paths remain available to adapter tests.
- `src-tauri/crates/explorer-platform/src/files/recovery/durable_model.rs` — Unix executor authority, record version 3, catalog-digest checkpoints and the copy-replacement `DurableKind` implementation.
- `src-tauri/crates/explorer-platform/src/files/recovery/move_model.rs` — immutable planned move authority, native volume/resource/artifact validation and the move `DurableKind` implementation. Contract tests in `src-tauri/crates/explorer-platform/test_support/recovery_move_model.rs` and real catalog/reopen/fencing tests in `src-tauri/crates/explorer-platform/test_support/recovery_move_intent.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/move_capability_model.rs` — pure per-volume probe checkpoints, retained cleanup authority and mandatory capability validation; also classifies every platform's errno spelling of an unsupported exclusive rename.
- `src-tauri/crates/explorer-platform/src/files/recovery/move_cleanup.rs` — every kind's bounded native descendant snapshot: compact parent-index plan encoding charged at its exact size against a per-root share of one decision (`allowance`), admission walks, validated durable deletion plan and identity-checked resumption that refuses newly added/modified children; removal admits each entry against the plan through `src-tauri/crates/explorer-platform/src/files/tree_removal.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/native_path.rs` — bounded lossless native entry paths tagged with the operating system; rejects cross-OS records before decoding authority.
- `src-tauri/crates/explorer-platform/src/files/recovery/artifact_layout.rs` — on-disk names of an artifact root's private children (`original`, `publication`, `parked`) plus the shared exact-version child `probe`; part of the durable record format (#867).
- `src-tauri/crates/explorer-platform/src/files/recovery/retention.rs` — ADR 0023 retention positions and disposal rules (derived per kind by `checkpoint.rs`), storage budgets read from settings, and record/byte usage that separates unmeasured from unavailable. Contracts in `src-tauri/crates/explorer-platform/test_support/recovery_retention.rs`.
- `src-tauri/crates/explorer-platform/src/files/recovery/resources.rs` — bounded resource requests, native parent/entry identity capture and logical/physical-ancestor namespace conflicts; shared component encodings and minimal subtree frontiers bound index overhead; selection roles permit distinct hardlinks/shared layout dependencies while excluding source/artifact overlaps; private-directory ensures commute at entry scope while excluding exact ordinary claims and enclosing subtrees.
- `src-tauri/crates/explorer-platform/src/files/worker.rs` — shared blocking job ownership plus explicit-context workers that report whole results before context destruction; work/cleanup unwind separately and late cleanup diagnostics preserve successful receipts. `src-tauri/crates/explorer-platform/test_support/file_worker_completion.rs` covers result retention, blocked cleanup, waiter loss and subprocess double panic.

### src-tauri/crates/explorer-platform/src/ — services moved in #2027 (the app keeps their Tauri commands).

- `src-tauri/crates/explorer-platform/src/search.rs` — fuzzy search (nucleo). Two-pass walk: fast pass, then build-output trees (`target`, `node_modules`, …) deferred + score-penalized (#393); WSL UNC roots delegate the walk to the distro's `find` (#414); complete walks feed the shared listing cache (#651). Walks run on a dedicated bounded rayon pool, and any walk error (other than an unreadable directory) marks the walk incomplete and uncacheable (#1404, `test_support/issue_1404_walk_pool_test.rs`).
- `src-tauri/crates/explorer-platform/src/content_search.rs` — grep-across-files (ripgrep/grep crate).
- `src-tauri/crates/explorer-platform/src/thumbnails.rs` — image/video thumbnail generation + cache; `with_decode_gate` clamps concurrent decodes to `cores/4` (2-8, override `TAURI_EXPLORER_DECODE_PERMITS`, 0=off) and lowers decode-thread priority to avoid starving the webview compositor; `diag` module logs slow (`>100ms`) requests + rolling aggregates (#593); disk-cache pruning by write count or bytes written. Hot.
- `src-tauri/crates/explorer-platform/src/thumbnails/preview_rendition.rs` — `get_preview_image`: bounded header-only check, then a cached display-sized JPEG (4:4:4) / PNG (premultiplied downscale) rendition of large still rasters, ICC profile kept, in the thumbnail cache's `previews/` subdirectory with its own 300 MB budget (namespaced key, inflight lock, decode gate); small/animated/CMYK/GIF/SVG/rotated non-JPEG stay originals; every still AVIF gets one from the thumbnails' bundled decoder (`generate_avif`), since the webview may lack AVIF and the full-frame PNG fallback is capped (#2107). `allow_rendition_assets` (called first in `lib.rs` setup) adds that directory to the asset scope, which `$HOME/**/*` misses on Unix (leading-dot rule) (#1054).
- `src-tauri/crates/explorer-platform/src/thumbnails/png_rows.rs` — `decode_scaled`: a non-interlaced PNG decoded row by row straight to the rendition size, each band of rows reduced by the rendition's own area average (the bands `imageops::thumbnail` averages, so the result equals the whole decode's), holding the output and one band, never the frame; checked band sizing; `palette_ok` refuses an indexed PLTE that is not whole RGB entries (png 0.18 panics expanding it), also checked by the tile thumbnails' whole decode. Interlaced → None (whole decode) (#2142).
- `src-tauri/crates/explorer-platform/src/thumbnails/folder_preview.rs` — which images a folder tile shows (#146): up to three of its own, or of its only subfolder (#2631), and the fingerprint that says when they changed.
- `src-tauri/crates/explorer-platform/src/thumbnails/exif_preview.rs` — finds the camera's own preview in a JPEG's EXIF block, refuses one whose shape or recorded size is not the photo's, and trims letterbox bars; small thumbnails decode it instead of the photo (#2433).
- `src-tauri/crates/explorer-platform/src/exif.rs` — reads a JPEG's EXIF block from the file's head: its size, orientation and the date the camera took it (`DateTimeOriginal`, on the camera's clock); bounded, for hostile files (#2467).
- `src-tauri/crates/explorer-platform/src/wallpaper/mod.rs` — set desktop wallpaper (mac/Linux/Windows); returns `WallpaperOutcome { notice }` describing a partial result; `macos_outcome` logs every macOS result and passes only the short notice to the UI (#1731).
- `src-tauri/crates/explorer-platform/src/wallpaper/macos.rs` — macOS: store snapshot, NSWorkspace per `NSScreen` (objc2 on the main dispatch queue via `bounded::hand_off`: 10 s to start, 20 s grace once started; typed `ScreenResult`s), then on macOS 14+ wait for macOS's own save, return the wallpaper store to all-Spaces mode, atomic replace, WallpaperAgent reload (kickstart → killall under SIP, each command time-bounded) and post-reload verify with diagnostics; returns `Option<Partial { user, detail }>`; OS behind the injected `MacWallpaperOs` seam, flow serialised by a mutex (#1441, #1731).
- `src-tauri/crates/explorer-platform/src/wallpaper/macos_store.rs` — pure, fail-safe logic for the private `com.apple.wallpaper/Store/Index.plist`: image URLs from `Files` (14/15) or the nested `Configuration` plist (26), detect macOS's fresh entry for the image, rewrite to all-Spaces mode (`AllSpacesAndDisplays` ← that entry, `Spaces`/`Displays` emptied), `coverage` (incl. macOS 26's reloaded per-Space form), `kept_everywhere` (reloaded form must keep every Space/display recorded before the rewrite), rewrite keeps per-Space `Idle`, bounded `describe` for logs (#1441, #1731).
- `src-tauri/crates/explorer-platform/src/wallpaper/plist_bounds.rs` — pre-parse cost bounds for property lists: binary offset-table walk (expanded value count, depth, cycles) and XML element/depth scan, so shared-reference DAGs and deep nesting are refused before `plist` parses them (#1731).
- `src-tauri/crates/explorer-platform/src/wallpaper/bounded.rs` — `hand_off` (executor-generic PENDING/RUNNING/ABANDONED handoff: start deadline, then grace for started work, late runs are no-ops) and `run_command` (subprocess killed at its timeout, pipes drained) for the macOS wallpaper flow (#1731).
- `src-tauri/crates/explorer-platform/src/wallpaper/windows_picture.rs` — the file Windows is handed: WebP and GIF (by content) as a PNG copy in the app's local data folder, anything else as it is (#2129).
- `src-tauri/crates/explorer-platform/src/archive.rs` — ZIP compress/extract engine (#2068): `run` selects a free output, admits its recovery claims (Linux) through `files::admission::admitted_execute`, streams the zip walk on the executor with `zip-progress`/`unzip-progress` through an optional `ProgressSink`, cancels via `cancel_compress`/`cancel_extract` or when the shell's `lifetime::Owner` retires, enforces the zip-slip and zip-bomb guards, and returns the forward `MutationOutcome`. Admission, cancellation, renderer-detach and cleanup contracts in `src-tauri/crates/explorer-platform/test_support/archive_admission.rs`.
- `src-tauri/crates/explorer-platform/src/archive/listing.rs` — read-only ZIP listing (`list_archive_contents`, one directory level of entries, core's Name order) for the Preview pane (#2027).
- `src-tauri/crates/explorer-platform/src/palette.rs` — median-cut dominant-color extraction (`extract_palette`) for theme-from-image, behind `native-codecs` with `thumbnails`' decode limits (#203, #2068).
- `src-tauri/crates/explorer-platform/src/media_magic.rs` — image magic-byte checks shared by clipboard report images and `user_report.rs` attachments.

### src-tauri/crates/explorer-platform/src/ — services moved in #2040 (the app keeps their Tauri commands).

- `src-tauri/crates/explorer-platform/src/terminal.rs` — embedded terminal (PTY) core (#139): shell spawn, the window-label-owned registry (reserve → start → running, cancellation tokens), owner checks, OSC 7 cwd scanning, busy detection, zsh shim, `on_window_destroyed`; output/exit/cwd leave through callbacks. Shell entry points `terminal_reserve_id`/`spawn`/`write`/`resize`/`kill`/`status` take the owner label.
- `src-tauri/crates/explorer-platform/src/terminal/input.rs` — per-terminal input sequencer: admits `terminal_write` in sequence-number order (early arrivals held, repeats ignored), holds 64 KiB of pre-start typeahead (an overflow discards all of it), and feeds one writer thread per PTY through a channel (#882).
- `src-tauri/crates/explorer-platform/src/terminal/shell.rs` — the shell process (one thread waits for it, any other may end it) and the reader's sleep until there is output or the terminal is closed (#2605).
- `src-tauri/crates/explorer-platform/src/update_check.rs` — update-channel policy: `channel_notice` (plain-SemVer guard), `fetch_manifest`, `latest_release_notice(current_version)`, `UpdateOffer`, `is_github_url`, and the channel manifest/release URLs. Reads the `update-channel` manifest, not `releases/latest`.
- `src-tauri/crates/explorer-platform/src/update_check/eligibility.rs` — pure policy: which installs may replace themselves (Windows NSIS/MSI, installed macOS `.app`, an AppImage running from its own writable image); deb/rpm, unbundled, Arch and Nix installs stay notify-only. `Bundle` is the platform's view of Tauri's bundle type.
- `src-tauri/crates/explorer-platform/src/update_check/release_order.rs` — pure release chronology across the 1.28 → 0.28 version reset (#1783): era first (0.0–0.27, 1.0–1.28, then 0.28+ in version order); the updater's `version_comparator` and the notify-only comparison. Its order vectors (`src-tauri/test_support/release-order-vectors.json`, `[candidate, current, expected]`) are shared with `isReleasedAfter`'s tests in `tests/update-channel.test.ts` (#1803).
- `src-tauri/crates/explorer-platform/src/update_check/restart_fds.rs` — Linux: marks every descriptor above stderr close-on-exec before the update relaunch, so the new process does not inherit (and pin) the old AppImage's FUSE mount.
- `src-tauri/crates/explorer-platform/src/update_check/system_updater.rs` — which system updater (apt, dnf, `arch_install.sh`) delivers releases to this install (#2001): the registered repository file must exist and be enabled; fills `UpdateOffer.system_updater` for the notice.
- `src-tauri/crates/explorer-platform/src/self_update.rs` — Tauri-free signed self-update (#2209) mirroring `tauri-plugin-updater` v2: `Updater::check(current)` → `Update::download_and_install(progress)` → `InstallOutcome`; manifest platform keys, `Env` (OS, exe, `$APPDIR`/`$APPIMAGE`), `Transport` and `Spawner` seams, `install_latest` for the GPUI shell's `update_installer`. Signature verified before any write.
- `src-tauri/crates/explorer-platform/src/self_update/verify.rs` — minisign verification (base64 pubkey/signature as in tauri.conf.json) and the signed-version check.
- `src-tauri/crates/explorer-platform/src/self_update/install.rs` — per-OS install: AppImage temp-write + fsync + atomic rename, macOS `.app.tar.gz` extract + bundle swap (APFS exchange, else two renames with restore), Windows NSIS passive spawn.
- `src-tauri/crates/explorer-platform/src/self_update/tests.rs` — tests with a test-time minisign keypair, fake transport/spawner and temp dirs.
- `src-tauri/crates/explorer-platform/src/http_timeouts.rs` — shared bounded `ureq` agent (10 s connect, 30 s overall) for the update manifest and GitHub PR lookups (#1827), plus a stalled-server test fixture (`test-support`); the report relay keeps its own deliberate no-timeout policy.
- `src-tauri/crates/explorer-platform/src/media_duration.rs` — video length for the Details Length column (#995): native MP4 `mvhd` / Matroska `Info/Duration` header parsing with bounded sibling scans, ffmpeg `Duration:` fallback via `thumbnails::ffmpeg_path` with a kill deadline and capped stderr; bounds per ADR 0028. Behind `native-codecs` with `thumbnails`.
- `src-tauri/crates/explorer-platform/src/files/image_resolution.rs` — bounded header-only intrinsic raster dimensions (PNG/JPEG/GIF/WebP/BMP, 1 MiB read, 4 concurrent reads), no directory-listing overhead.
- `src-tauri/crates/explorer-platform/src/files/photo_info.rs` — `get_photo_info`: a photo's upright size and date taken, from its header, for the Images view (#2467); skips files that are only in the cloud, shares `image_resolution`'s read slots.
- `src-tauri/crates/explorer-platform/src/open_history.rs` — opaque app-data `open-history.json` read (missing/oversized → empty) and atomic write for the Details "Date opened" column (#1525).

### src-tauri/crates/explorer-platform/src/ — shell seams moved in #2046 (the app keeps their Tauri commands).

- `src-tauri/crates/explorer-platform/src/translucency.rs` — window material policy (#1757): `Material` (names, `from_name`, `is_windows_backdrop`), `windows_material(build)` (Acrylic from 22523, Mica from 22000), `platform_material()` and the `translucency_enabled` setting predicate with the pre-#1757 legacy keys. The Tauri `WindowEffect` mapping stays in the app's `translucency.rs`.
- `src-tauri/crates/explorer-platform/src/files/pdf_preview.rs` — bounded (64 MiB) regular-file PDF reads that never block on a FIFO, and `http`/`https`/`mailto` link checks before launching the default handler (#728–#730).

- `src-tauri/crates/explorer-platform/src/files/watch_observation.rs` — shared native (`notify`) observation generations, parent/root registration roles, callback failure/rescan recovery, partial recursive registration isolation and retry deadlines (ADR 0013; moved from the app, #2046).
- `src-tauri/crates/explorer-platform/src/files/watch_observation/test_doubles.rs` — `NativeHarness` (injected watcher factory with scripted failures, faults, blocking and event emission) and exact-path `subscribe_changes` receipts; `cfg(test)` or `test-support`.
- `src-tauri/crates/explorer-platform/src/files/watch_observation/spelling.rs` — the paths a watch is asked for by, and the native path each is registered under (PLAT-2).
- `src-tauri/crates/explorer-platform/src/files/search_observation.rs` — independent recursive-search watch worker, demand-incarnation fences and live coverage snapshots; never runs native work under a caller's lease mutex; `gate_registration` test hook (`test-support`).
- `src-tauri/crates/explorer-platform/src/files/search_watch.rs` — recursive search-cache coverage: `CacheInvalidation` (`GlobalSearchCache`, any `Arc<SearchEntryCache<T>>`), `recursive_observation` (notices → cache invalidation), `native_watcher`, and `SearchCacheWatch`, a complete `search::SearchCacheCoverage` for a shell without directory leases (covers a searched root until `release`). The app admits the same observation per directory lease in `src-tauri/src/files/fs_watcher.rs`.

### src-tauri/crates/explorer-platform/src/clipboard/ — OS clipboard backends and the ordered file-clipboard worker (#2027).

- `src-tauri/crates/explorer-platform/src/clipboard/mod.rs` — async clipboard API (`clipboard_publish`/`snapshot`/`claim_cut`/…, text/image reads, `paste_image`), the ordered `file-clipboard` worker behind the `FileClipboard` handle (jobs queued before awaiting, so cancelled IPC cannot drop accepted writes; the free functions use `FileClipboard::process()`, a test starts one over `fake_backend::FakeOs`, #2046) and one-time platform backend selection; publication notifies through a closure. `serve_wayland_test_compositor` re-exports the Wayland test compositor under `test-support`.
- `src-tauri/crates/explorer-platform/src/clipboard/backend.rs` — the platform seam: `ClipboardBackend` (worker-owned file-list read/write, owner token, selection owner, Cut admission; defaults fail closed) and `ClipboardReader` (stateless text/image reads).
- `src-tauri/crates/explorer-platform/src/clipboard/coordinator.rs` — `FileClipboardCoordinator`: revisioned app selection, external-change adoption, Cut ownership proof, failed-Copy-mirror fallback, CAS clear, rekey and the `CutLease` claim (#835, #871); `FileClipboardSnapshot` read-only accessors (`revision`, `entries`, `paths`, `operation`, `mirror_error`, #2046). Behavioural tests run on every platform against `fake_backend.rs`.
- `src-tauri/crates/explorer-platform/src/clipboard/fake_backend.rs` — in-memory OS clipboard (`FakeOs`, `Capabilities`) with configurable ownership/owner-identity capabilities and simulated external programs and failures; `FakeOs::file_clipboard` starts a production worker over it. Built for tests and, through `test-support`, for other crates' tests (#2046).
- `src-tauri/crates/explorer-platform/src/clipboard/change_counter.rs` — `CounterOwnership`: Cut ownership from a clipboard change counter (Windows sequence number, macOS `changeCount`) observed around a read-back of the write's private token (#877); pure, tested everywhere.
- `src-tauri/crates/explorer-platform/src/clipboard/content.rs` — report-screenshot image reads and paste-image-to-file over any `ClipboardReader`.
- `src-tauri/crates/explorer-platform/src/clipboard/report.rs` — Report Issue attachment routing (moved from the app, #2070): one copied video file wins over image data, several copied files are refused (copy one), otherwise the clipboard image, falling back to the copied file; `has_report_attachment` drives the button; `clipboard_has_report_attachment`/`clipboard_read_report_attachment` read the ordered file snapshot first. Tests: `src-tauri/crates/explorer-platform/test_support/report_clipboard_routing.rs`.
- `src-tauri/crates/explorer-platform/src/clipboard/file_uri.rs` — `file://` URI list and `x-special/gnome-copied-files` encoding/decoding (Linux; tested everywhere).
- `src-tauri/crates/explorer-platform/src/clipboard/linux/mod.rs` — `wl-clipboard`/`xclip` CLI adapter shared by the Linux backends, and the Linux text/image reader.
- `src-tauri/crates/explorer-platform/src/clipboard/linux/data_control.rs` — the Wayland Cut owner: the app binary's private early mode (`main.rs` → `run_clipboard_owner`) is an `ext`/`wlr` data-control source offering the file list plus the write's private token type; exits when replaced, or with a distinct code when the compositor lacks data-control (#927).
- `src-tauri/crates/explorer-platform/src/clipboard/linux/test_compositor.rs` — in-process `wayland-server` compositor with a seat and both data-control protocols (test fixture; `test-support` exposes `serve_on_socket` to other crates as `clipboard::serve_wayland_test_compositor`, #927, #2046): serves real `wl-clipboard` clients on a socket.
- `src-tauri/crates/explorer-platform/src/clipboard/linux/wayland.rs` — Wayland file-list backend: a held owner per write proves Cut by reading its token back while it runs (#877, #927); without data-control a `wl-copy --foreground` owner serves Copy and Cut is refused; `wl-paste` reads; simulated-compositor lifecycle/race tests and an ignored real test (private `cage`, or the in-process test compositor on a socket).
- `src-tauri/crates/explorer-platform/src/clipboard/linux/x11.rs` — X11 file-list backend: `clipboard-rs` multi-target owner with the private Cut token, `x11rb` selection owner; ignored real-Xvfb coordinator test.
- `src-tauri/crates/explorer-platform/src/clipboard/macos.rs` — macOS backend/reader: lossless Foundation file-URL encoding and ordered `NSPasteboard` item writes with a first-item private token and `changeCount` Cut ownership (#877), `clipboard-rs` file reads, `pbpaste`, `osascript`, and the AppleScript PNG parser; ignored real-pasteboard test run by rust-platforms CI.
- `src-tauri/crates/explorer-platform/src/clipboard/windows.rs` — Windows backend: native Win32 `CF_HDROP` file-list reads/writes (no process start on the ordered Copy/Cut/Paste path, #912) with `GetClipboardSequenceNumber` and private-token-format read-back for Cut ownership (#877); PowerShell `System.Windows.Forms.Clipboard` text/image reader; ignored real-clipboard test run by rust-platforms CI.

### src-tauri/crates/explorer-platform/src/ — AI text service and installed-plugin runtime (#2036; the app keeps their Tauri commands).

- `src-tauri/crates/explorer-platform/src/ai_rename.rs` — AI rename suggestions via the Gemini CLI (#145); the public `build_prompt` and its text-service split `text_prompt` (#2076).
- `src-tauri/crates/explorer-platform/src/app_shortcuts.rs` — Windows only: points the user's own Start Menu and taskbar shortcuts to the app at the chosen icon resource, which the taskbar draws (#2335); called by the GPUI shell's `ui/app_icon.rs`.
- `src-tauri/crates/explorer-platform/src/ai_organize.rs` — AI destination suggestions via the Gemini CLI (#158); the public `build_prompt` and its text-service split `text_prompt` (#2076).
- `src-tauri/crates/explorer-platform/src/gemini.rs` — shared Gemini API-key resolution for shelling out to the `gemini` CLI.
- `src-tauri/crates/explorer-platform/src/config_paths.rs` — `config_root`, `config_dir` and symlink-following `resolve_write_target`, re-exported by the app's `config.rs`; `ConfigRootOverride` gives real-platform tests a private root (`cfg(test)`/`test-support`, #2076).
- `src-tauri/crates/explorer-platform/src/portal_mode.rs` — `is_portal_mode`: whether this process is the Linux file-chooser portal backend, which never owns the plugin profile.
- `src-tauri/crates/explorer-platform/src/portal.rs` — xdg-desktop-portal FileChooser D-Bus service (Linux, #2155): option parsing, URI replies, `claim_bus_name` (DoNotQueue, before the shell's GUI toolkit starts, #1995) and `start_portal_service` over the shell's `PickerHost`; holds the process per request and per picker window and executes the idle policy's timers, bus-name release and exit (#1427).
- `src-tauri/crates/explorer-platform/src/portal/idle.rs` — pure idle-exit policy for the D-Bus-activated portal: request holds, generation-checked idle timers, open-window postponement, release-name-then-exit, replaced-executable fast exit (#1427).
- `src-tauri/crates/explorer-platform/src/portal/parent_identifier.rs` — pure, bounded validation of X11 XIDs and Wayland exported handles.
- `src-tauri/crates/explorer-platform/src/windows_console.rs` — `attach_parent_console` for the `--diagnostics` and `--install-plugin` command-line modes (Windows).
- `src-tauri/crates/explorer-platform/src/installed_plugins/test_host.rs` — the synchronous recording `PluginHost` the Linux native fixtures initialize the plugin host with.

### src-tauri/crates/explorer-platform/src/ — built-in image providers (#2076; the app keeps their Tauri commands and its `TauriJobEvents` sink).

- `src-tauri/crates/explorer-platform/src/github_remote.rs` — pure GitHub remote URL parser (`parse_github_remote`), `origin`-first remote selection (`selected_remote`/`remote_url`) and `git_issues_url_for_root` shared with the GPUI shell (#2079); used by `github.rs`.
- `src-tauri/crates/explorer-platform/src/github.rs` — GitHub PR services shared by every shell (moved #2089): `git_open_prs` (GraphQL with a token, REST otherwise; 120 s/60 s TTL cache with a revision that rejects pre-mutation fills; silent degrade, #449/#459), `git_issues_url` (#1055), failed Actions checks and logs through `gh` (`git_failed_ci_checks`, `git_failed_ci_check_log`), and confirmed PR mutations (`git_pr_action`: explicit `--repo github.com/owner/name`, cross-window admission, uncertain-outcome errors, badge eviction; `git_pr_context`; ADR 0005, ADR 0006). Tests: `src-tauri/crates/explorer-platform/test_support/github_pr_actions.rs`, `src-tauri/crates/explorer-platform/test_support/github_pr_mutation_repair.rs`.
- `src-tauri/crates/explorer-platform/src/git_avatar.rs` — `git_author_avatar` (moved #2089): privacy-gated GitHub noreply/opt-in Gravatar resolution, bounded image validation with full decode, negative results, and restart-safe disk cache with pruning (#514, ADR 0027).
- `src-tauri/crates/explorer-platform/src/service_endpoints.rs` — where `github` and `git_avatar` reach the network (#2097): GitHub API base, `gh` executable, avatar hosts and avatar cache root. Real values in release builds; `EndpointOverride` and the loopback `stub_server` under `cfg(test)`/`test-support`; `TAURI_EXPLORER_E2E_*` environment overrides under `e2e-hooks`.
- `src-tauri/crates/explorer-platform/src/nano_banana.rs` — Nano Banana image editing via the Gemini CLI: staged neutral-name source, `--allowed-tools edit_image`, cancellation kills and reaps the child, `redact_cli_stderr` strips API keys/Bearer tokens/query keys/local paths and bounds CLI error output (#2079), output staged through `plugin_job`.
- `src-tauri/crates/explorer-platform/src/upscale.rs` — `start_upscale_job`: uploads the image, runs the SeedVR2 queue job via `fal.rs`, stages the result through `plugin_job`.
- `src-tauri/crates/explorer-platform/src/fal.rs` — fal.ai REST helpers: API-key resolution (`FAL_KEY` fallback), CDN upload, queue submit/poll, result download, 30 s request bound.
- `src-tauri/crates/explorer-platform/src/image_operation.rs` — immutable provider input snapshots, mandatory traced image publication and worker terminal settlement shared by the Gemini and fal producers; `trace:changed` goes through the shell's `PluginJobEvents`.

### src-tauri/crates/explorer-platform/src/ — file history, mutation receipts, the transfer engine and the recovery runtime (#2043; the app keeps their Tauri commands, window registrations and subscriptions).

- `src-tauri/crates/explorer-platform/src/files/copy_session.rs` — the ordered-session engine: async orchestration with a supervisor-owned per-item receipt ledger, generic over the `Work` effect; an observer exposes stable phase boundaries to deterministic cancellation contracts.
- `src-tauri/crates/explorer-platform/src/files/copy_session/model.rs` — bounded ordered session intent, decisions and positional outcomes.
- `src-tauri/crates/explorer-platform/src/files/copy_session/control.rs` — renderer-owned session registration, non-reused conflict nonces and cancellation wakeups.
- `src-tauri/crates/explorer-platform/src/files/copy_session/ledger.rs` — supervisor-owned execution-order step ledger (`Requested`, `Merged`, `Emptied`) that grows when folders merge so Undo can reverse every step (#2485).
- `src-tauri/crates/explorer-platform/src/files/file_ops.rs` — CRUD: create/rename/copy/move/delete/symlink, streamed copies, cross-device moves and size walks; `path_matches_kind`/`check_paths_exist` kind checks (#2155).
- `src-tauri/crates/explorer-platform/src/files/archive_plan.rs` — pure compress/extract intent: validated sources, the chosen output, its recovery claims (write subtree on the output, read subtrees on the inputs), admitted execution bindings and both refresh parents.
- `src-tauri/crates/explorer-platform/src/files/move_plan.rs` — bounded move intent supplies source/target claims, admitted execution bindings and physical/requested refresh parents.
- `src-tauri/crates/explorer-platform/src/files/entry_plan.rs` — pure owned targets/requests for directory/file creation, rename, new text and symlink creation; forward history and the owned worker consume the same plan; Linux admission binds execution paths while retaining stable alias presentation and both refresh parents.
- `src-tauri/crates/explorer-platform/src/files/replacement.rs` — explicit retained ownership of overwritten destinations; no-replace rollback shared by copy/move, retained-original reporting after partial source cleanup.
- `src-tauri/crates/explorer-platform/src/files/publication.rs` — owns unpublished copy/write payloads in an exclusive physical staging directory; observed Linux ordinary-copy publication retains the staged version and uses opened-parent no-replace rename. Generic publication remains path-based.
- `src-tauri/crates/explorer-platform/src/files/anchored_copy.rs` — descriptor-relative tree copy with per-folder enumeration, pooled buffers, source version checks and progress/cancellation; native content, link, permission, substitution and interruption contracts in `src-tauri/crates/explorer-platform/test_support/anchored_copy.rs`.
- `src-tauri/crates/explorer-platform/examples/perf_ops.rs` — times listing, sorting, folder copy and delete, photo thumbnails and Quick Open keystrokes on fixtures it makes, to compare builds (#2433; results in `docs/arke-performance-survey.md`).
- `src-tauri/crates/explorer-platform/src/files/parallel_io.rs` — threads for trees of small files (`FanOut`), given only where every directory is on solid-state storage or in memory (Linux: mount source → `queue/rotational`; Windows: the volume's seek-penalty property); bounds how many directories are handed out at once. Used on Linux by the buffered `anchored_copy` and by `tree_removal` for permanent deletion (#2433), on Windows by `file_ops`' tree copy and `windows_removal` (#2444).
- `src-tauri/crates/explorer-platform/src/files/windows_removal.rs` — Windows folder removal (`remove_tree`): threads remove each entry relative to its open folder's handle, never through a link, and std's `remove_dir_all` goes through what is left where one fails (#2444).
- `src-tauri/crates/explorer-platform/src/files/windows_copy.rs` — one file copied by `CopyFileExW` with progress and Cancel; keeps modified time, attributes and alternate streams (#2444).
- `src-tauri/crates/explorer-platform/src/files/copy_state.rs` — what the threads of one copy share: `CopyProgress`, pooled buffers and the first failure, which stops them all; used by `anchored_copy` and `file_ops`' tree copy (#2444).
- `src-tauri/crates/explorer-platform/src/progress.rs` — byte-level progress + cooperative cancellation for streaming file ops; global events go through the shell's `ProgressSink`.
- `src-tauri/crates/explorer-platform/src/settings.rs` — the settings port: `Settings` and `SettingsFile`, the `settings.json` reader recovery budgets use (#2043).
- `src-tauri/crates/explorer-platform/src/launch_args.rs` — `[--new-tab] [PATH]` CLI argument parsing and launcher-artifact / AppImage CWD detection (`is_launcher_artifact_cwd`, `is_inside_appimage_mount`), shared across shells (#408, #1478, #1691, #2192).
- `src-tauri/crates/explorer-platform/src/lifetime.rs` — `Owner`, the cancellation token for a renderer, window or request lifetime; the app retires it from `renderer_owner`.
- `src-tauri/crates/explorer-platform/src/file_mutation.rs` — receipt and inverse projection for native mutations: delete/restore/rename forward effects, affected parents and the ordinary-copy/replacement inverse (`copy_inverse`).
- `src-tauri/crates/explorer-platform/src/file_history/action.rs` — action shape/capability admission and affected-parent projection.
- `src-tauri/crates/explorer-platform/src/file_history/execution.rs` — injected native inverse execution over the `Operations` host the app supplies, with ordered completed/opposite/remaining partitions.
- `src-tauri/crates/explorer-platform/src/file_history/mod.rs` — the Tauri-free history core the app's `file_history/mod.rs` service drives.
- `src-tauri/crates/explorer-platform/src/file_history/model.rs` — pure per-client/shared history admission, reserved forward/opposite ordering, partial settlement, branch/clear retirement and retained-history bounds.
- `src-tauri/crates/explorer-platform/src/file_history/plan.rs` — owned directional inverse requests and pre-execution refresh projection; preserves invalid leaves in their partial-execution position and derives move parents from recorded effect paths.
- `src-tauri/crates/explorer-platform/src/file_history/retention.rs` — complete history-entry budget for forward and inverse recovery; preserves unfinished work and a dependency-safe prefix of the opposite execution with explicit warnings.
- `src-tauri/crates/explorer-platform/src/file_history/service.rs` — shared Tauri-free mutation/history service (`MutationService`, `NativeOperations`, forward/inverse settlement and cross-platform recovery runtime helpers).
- `src-tauri/crates/explorer-platform/src/shared_history/mod.rs`, `src-tauri/crates/explorer-platform/src/shared_history/model.rs`, `src-tauri/crates/explorer-platform/src/shared_history/store.rs` — pure bounded history policy and cross-process SQLite transactions.

### src-tauri/crates/explorer-platform/src/ — settings, config watch, reports and load diagnostics (#2044; the app keeps their Tauri commands, the crash/log folders, the panic hook and the emitters).

- `src-tauri/crates/explorer-platform/src/config.rs` — JSON config file persistence (atomic, durable, symlink-following writes; `write_atomic_at`, `merge_config_file`), user theme and layout listing (#1595, #1306, #2093).
- `src-tauri/crates/explorer-platform/src/config_merge.rs` — per-key merge writes of a JSON config object (`merge_write_at`): re-read, apply only the changed keys, compare-and-retry before the rename, refuse a file that is not a JSON object (#2093); tests in `src-tauri/crates/explorer-platform/test_support/config_merge_test.rs`.
- `src-tauri/crates/explorer-platform/src/config_watch.rs` — watches the config dir (and symlink targets) and reports reloadable JSON / `themes/*.css` / `layouts/*.css` names after a debounce (`start_config_watcher`); `watched_config_name` is the allowlist. Symlink handover restores surviving descendant coverage after recursive ancestor retirement (#938, ADR 0004); contracts in `src-tauri/crates/explorer-platform/test_support/config_watch_nested_roots_test.rs` and siblings, public integration tests in `src-tauri/crates/explorer-platform/tests/config_watch_nested_root_test.rs` and `src-tauri/crates/explorer-platform/tests/config_watch_symlinks.rs`.
- `src-tauri/crates/explorer-platform/src/config_watch/settle.rs` — the debounce: one report for each burst of changes to a config file.
- `src-tauri/crates/explorer-platform/src/plugin_job.rs` — plugin-job scaffolding: `JobControl` (one cancel/publish decision point), `ImageJobRegistry`/`ImageJobGuard`/`cancel_image_job` (panic-safe job-id cancellation registry for built-in image jobs, #2079), job ids, output-path validation, staging, timeout wrapper, complete/error events through `PluginJobEvents`, and the traced image commit (`CommitTraced`, #2076).
- `src-tauri/crates/explorer-platform/src/user_report.rs` — report validation and submission (`submit_user_report`), full-description/environment body assembly without log tails, and ureq transport with uncertain-response handling.
- `src-tauri/crates/explorer-platform/src/user_report_github.rs` — optional GitHub token for reports (#1455): keyring-backed write-only token commands and direct GitHub REST issue creation as the token's user, with definite/uncertain failure classification.
- `src-tauri/crates/explorer-platform/src/crash_report.rs` — local crash capture (#184); `take_crash_report` returns a `kind` (`crash` / `unclean-exit`) and waits (bounded) for the startup session review.
- `src-tauri/crates/explorer-platform/src/session_marker.rs` — unclean-exit detection (#1686; release builds only unless `TAURI_EXPLORER_SESSION_MARKER=1`, never with `e2e-hooks`): each main process holds a locked `<log dir>/sessions/session-*.marker` for its lifetime, removed by `disarm` (`release_process_resources`) on every orderly exit; the next launch claims markers whose lock it can take and `classify`s them (other version, ended host session — boot/login/display —, covering crash file, else unclean → crash file). Tests: `src-tauri/crates/explorer-platform/test_support/session_marker_test.rs`; the real-process test is the app's.
- `src-tauri/crates/explorer-platform/src/environment.rs` — environment summary (distro, webview engine/version, Linux renderer mode and session, install category) probed once off the startup path; feeds `get_app_info`/About, the user-report environment block (budgeted within the relay ceiling), crash-file headers and one `Environment:` log line (#1683). Tests: `src-tauri/crates/explorer-platform/test_support/environment_test.rs`. The webview version comes from the shell's `set_webview_version_probe`.
- `src-tauri/crates/explorer-platform/src/recent_errors.rs` — opt-in "Recent errors" report section (#1685): bounded WARN/ERROR ring fed by a `RingLog` log-plugin Dispatch target, previous session read from the log file before the session-start offset; redacts `$HOME`; `recent_errors` command. Tests: `src-tauri/crates/explorer-platform/test_support/recent_errors_test.rs`.
- `src-tauri/crates/explorer-platform/src/recent_actions.rs` — in-process recent-actions trail (#1688; moved from the app, #2070): identifier-only (`sanitize`), newest 30; `record`/`render` back the app's commands, non-blocking `render_for_crash` the panic and frontend crash files. Tests: `src-tauri/crates/explorer-platform/test_support/recent_actions_test.rs`.
- `src-tauri/crates/explorer-platform/src/report_redaction.rs` — pure home-directory `Redactor` for report text (#1685): displayed/canonical/Debug-escaped/forward-slash/percent-encoded forms, path-boundary matches, case-insensitive on Windows, `/run/media/<user>/` segment. Tests: `src-tauri/crates/explorer-platform/test_support/report_redaction_test.rs`.
- `src-tauri/crates/explorer-platform/src/diagnostics_cli.rs` — `tauri-explorer --diagnostics` (#1687): dispatched first in `main.rs` (no window, webview, single-instance lock or log plugin); prints the environment summary, log folder, newest crash file and a bounded WARN/ERROR log tail. Pure `render`/`requested`; Windows attaches the parent console. Tests: `src-tauri/crates/explorer-platform/test_support/diagnostics_cli_test.rs`.
- `src-tauri/crates/explorer-platform/src/load_diagnostics/mod.rs` — slow directory-load records (#1022): merges the frontend record with the native trace and blocker and hands it to `persist.rs`; culprit naming (including an IPC-reply gap after a settled native command); `begin_listing` arms the fallback for watched listings.
- `src-tauri/crates/explorer-platform/src/load_diagnostics/fallback.rs` — native-only record for a watched listing still in flight after 7 s, settled with its outcome when the listing finishes; background refreshes are never armed.
- `src-tauri/crates/explorer-platform/src/load_diagnostics/trace.rs` — in-flight native listing traces: phase timeline, per-entry progress and stalled-entry slots, finished ring; untraced listings are no-ops.
- `src-tauri/crates/explorer-platform/src/load_diagnostics/filesystem.rs` — filesystem type/category for a path from the mount table (Linux mountinfo, macOS `getfsstat(MNT_NOWAIT)`, Windows UNC/`GetDriveTypeW`), after resolving symlinks that live on local mounts only; never stats the possibly hung directory.
- `src-tauri/crates/explorer-platform/src/load_diagnostics/store.rs` — bounded rotating JSON records under `<app log dir>/slow-loads/` (newest 20, replace by trace ID).
- `src-tauri/crates/explorer-platform/src/load_diagnostics/persist.rs` — record precedence (frontend beats native fallback; within a source settled beats late pending; re-checked against the file on disk), bounded in-memory session records, and one dedicated writer thread that also fills in the filesystem (time-bounded probe); `recent_slow_loads` reads disk on one reusable reader thread with a timeout.
- `src-tauri/crates/explorer-platform/src/load_diagnostics/report.rs` — slow-load culprit diagnosis, reportable record selection, trace-ID formatting, and UTF-16-bounded report formatting shared with native shells (#1022, #2188).

## src-tauri/crates/explorer-platform/test_support/ — unit-test bodies included by `#[path]` from the platform crate
- `copy_session.rs`, `session_cancellation.rs`, `move_session.rs`, `file_entry_execution.rs`, `file_move_recovery.rs` — ordered copy/move session, cancellation, entry execution and cross-device move recovery contracts through the recovery runtime (#2043).
- `recovery_context.rs`, `recovery_coordinator.rs`, `recovery_locks.rs`, `recovery_storage.rs` — worker lease, coordinator admission/reclamation, exact-file operation lock and checksummed catalog contracts.
- `recovery_move_retirement/` (`mod.rs`, `fixtures.rs`, `lifecycle.rs`, `readonly_umask.rs`, `planning_budget.rs`, `mount_boundary.rs`, `undo.rs`, `edited_destination.rs`, `enforcement_observability.rs`) — move retirement contracts split by concern (#887).
- `file_recovery_native_seed.rs` — feature-only (`e2e-renderer-recovery`) abandoned replacement fixture seeded through the production executor before any window exists.
- `anchored_copy.rs`, `archive_plan.rs`, `file_publication.rs`, `file_publication_regressions.rs` — anchored copy, archive plan, staged publication and copy/move publication regression contracts.
- `file_history_action.rs`, `file_history_execution.rs`, `file_history_model.rs`, `file_history_retention.rs`, `shared_history.rs` — history action, inverse execution, model and retention contracts; shared-history store and cross-process contracts.
- `config_watch_cleanup_return_test.rs` — config-watch return-retarget and failed-registration rollback contracts (#938, ADR 0004).
- `config_watch_registration_contracts_test.rs` — config-watch registration ownership contracts: watcher calls never under the plan lock, retired roots filtered (#913, #938).
- `user_report_media_contract.rs` — report attachment media signatures against `tests/contract/fixtures/report_relay.json`.
- `user_report_video.rs` — copied-video report attachment reads (`attachment_from_clipboard_files`).
- `report_clipboard_routing.rs` — clipboard report-attachment routing over a fake reader: video priority, copy-one, image fallback and preserved image errors (#2070).
- `recent_actions_test.rs` — recent-actions bound, order and identifier-only redaction (#2070).
- `diagnostics.rs` — bounded ordered completion-diagnostics contracts for `diagnostics.rs`.
- `issue_651_search_cache.rs` — Quick Open search-cache invalidation and TTL contracts (#651) for `search_cache.rs`.
- `wire_path_test.rs` — wire-path bijection, canonicality and shared-vector contracts over `tests/fixtures/wire-path.json` (#1592).
- `git_branch_status_tests.rs` — temp-repo `classify_branches` tests (merge, squash, partial squash, stale, protected trunk, bounded searches) for `git_branch_status.rs` (#1081; moved from `src-tauri/test_support/`, #2042).
- `src-tauri/crates/explorer-platform/test_support/memory_release.rs` — large-listing release policy: small listings never release, a large one releases now and once more at the next listing (#1416).
- `src-tauri/crates/explorer-platform/test_support/media_duration.rs` — MP4/MOV/Matroska header durations, unsupported/missing inputs and the real-ffmpeg fallback (#995).
- `src-tauri/crates/explorer-platform/test_support/media_duration_bounds.rs` — parser and ffmpeg-probe bounds (Matroska sibling budget and element/segment boundaries, short `mvhd`, a fake ffmpeg killed at its deadline, `Duration:` text in paths/tags ignored; ADR 0028).
- `src-tauri/crates/explorer-platform/test_support/watch_observation.rs` — native observation contracts over `NativeHarness` (moved from `src-tauri/test_support/`, #2046).
- `src-tauri/crates/explorer-platform/test_support/issue_660_recycle_bin.rs` — Recycle Bin `Trash/files` resolution from an absolute `XDG_DATA_HOME` or home, and terminal handlers rejected as graphical file managers (#660, #757; moved from `src-tauri/test_support/`, #2112).
- `src-tauri/crates/explorer-platform/test_support/issue_660_primary_launcher.rs` — FileManager1 fallback only after definite service unavailability, never on timeouts or denials (#757; moved from `src-tauri/test_support/`, #2112).
- `src-tauri/crates/explorer-platform/test_support/search_watch.rs` — `SearchCacheWatch` contracts: covered roots reuse listings until a change, failed roots recover, faults drop listings, release and cancellation (#2046).
- `src-tauri/crates/explorer-platform/test_support/save_file_copy_test.rs` — `save_file_copy` black-box contracts (#1588): no alias of the source can be the destination, special files never block, every other outcome is plain `fs::copy` (moved from `src-tauri/test_support/`, #2046).
- `src-tauri/crates/explorer-platform/test_support/image_resolution.rs` — header dimensions per raster format, replaced files re-read, and unavailable inputs yielding `None`.
- `src-tauri/crates/explorer-platform/test_support/photo_info.rs` — upright sizes, dates the camera never set, other formats and damaged EXIF blocks (#2467).
- `src-tauri/crates/explorer-platform/test_support/native_directory_contract.rs` — cross-platform real filesystem contracts for retained anchors, exclusive creation/rename, removal kinds, existence and invalid-name rejection.
- `src-tauri/crates/explorer-platform/test_support/prepared_selection.rs` — protocol contracts with an inert fake item: ordering, refused keys consume nothing, per-item failures stay aligned, mid-selection refusal, budget accounting, alias/overlap/container claims and artifact claims.
- `src-tauri/crates/explorer-platform/test_support/tree_removal.rs` — real-directory contracts: links and special files, admission order, depth/entry limits, swap-before-entry, moved-out and replaced-while-emptied directories, concurrently vanished names and the bounded fruitless-pass rule, fence decisions (including a root with its own device, as a btrfs subvolume has), a subprocess under a lowered descriptor limit, and ignored bind-mount namespace tests.
- `src-tauri/crates/explorer-platform/test_support/mount_namespace.rs` — private-namespace guard and self-unmounting bind mount shared by the ignored mount-boundary tests of every tree-removal caller.
- `src-tauri/crates/explorer-platform/test_support/freedesktop_trash_selection.rs` — native selection preparation budget (shared with permanent deletion)/candidate collisions, prefailed ancestor exclusion, late disappearance and shared-layout behavior.
- `src-tauri/crates/explorer-platform/test_support/recovery_object_id.rs` — full-width identity distinction, native/foreign codec contracts and malformed/wire-size bounds.
- `src-tauri/crates/explorer-platform/test_support/recovery_file_identity.rs` — real independent opens/hardlinks, retained-handle identity through path replacement and native leaf/device checks.
- `src-tauri/crates/explorer-platform/test_support/recovery_move_capability_model.rs` — unsupported-rename errno classification contract (ENOTSUP and EOPNOTSUPP are distinct on Darwin).
- `src-tauri/crates/explorer-platform/test_support/recovery_native_path.rs` — non-Unicode round trips and malformed/platform/size rejection through the actual durable path codec.
- `file_batch_worker.rs`, `file_batch_dedicated.rs`, `file_worker_completion.rs` — pooled/dedicated batch ledger and worker completion contracts.
- `freedesktop_trash.rs`, `freedesktop_trash_plan.rs`, `freedesktop_trash_inventory.rs`, `trash_restoration.rs` — Freedesktop trash receipts, layout planning, inventory and runtime-free restoration contracts.
- `native_directory.rs`, `native_directory_permissions.rs` — native directory handle and Linux permission-pin contracts.
- `permanent_delete.rs`, `trash_mounts.rs`, `trash_outcome.rs`, `windows_paths.rs`, `windows_restore.rs` — identity-bound deletion, mount-aware trash placement, Windows callback classification, path comparison and Shell restore contracts.
- `recovery_journal.rs`, `recovery_resources.rs`, `recovery_checkpoint.rs`, `recovery_move_model.rs` — durable journal, resource-key, checkpoint and move-model contracts.
- `src-tauri/crates/explorer-platform/test_support/preview_rendition.rs` — rendition sizing, encoding (alpha → PNG, ICC, 4:4:4, no halos), EXIF orientation, originals kept, cache keying, single decode under concurrency; PNG row decode equal to the whole decode (proptest over every layout), Adam7, damage the whole decode tolerates, ragged palettes, a frame past the budget (#1054, #2142).
- `src-tauri/crates/explorer-platform/test_support/png_fixtures.rs` — byte-level PNG fixtures (random samples in every layout, Adam7, chunk split/assemble with valid CRCs) shared by the rendition tests and the row-decode fuzz harness (#2142).
- `src-tauri/crates/explorer-platform/tests/png_rows_fuzz.rs` — fuzz harness for `thumbnails::png_rows`: random + structure-mutated PNGs under an allocation-tracking allocator (no panic, peak within output + bands, equal to the whole decode when both succeed); `PNG_FUZZ_CASES`/`PNG_FUZZ_SEED` scale a local run (#2142).
- `src-tauri/crates/explorer-platform/test_support/wayland_data_control_compositor.rs` — drives the Wayland Cut owner over the real wire protocol against `clipboard/linux/test_compositor.rs` (offers, token, replacement, no-data-control exit, request framing; #927).
- `src-tauri/crates/explorer-platform/test_support/clipboard_order.rs` — controlled native-worker write gates for ordered clipboard publication.
- `src-tauri/crates/explorer-platform/test_support/image_crop.rs` — crop encoder contracts over the checked-in fixtures (formats, orientation, animation, bounds).
- `src-tauri/crates/explorer-platform/test_support/image_crop_capture.rs` — crop capture, `SavePlan` validation, staged copy, confirmed replacement and AVIF/APNG/WebP/GIF animation contracts (moved from `src-tauri/test_support/`, #2079).
- `src-tauri/crates/explorer-platform/test_support/github_pr_actions.rs` — `git_pr_action` subprocess contracts through the checked-in `test_support/fixtures/github-gh.sh` launcher: argv/cwd, explicit repo, branch and remote rechecks, CLI errors and badge-cache invalidation (moved from `src-tauri/test_support/`, #2089).
- `src-tauri/crates/explorer-platform/test_support/service_endpoints_stub.rs` — offline contracts for `git_open_prs`, `git_failed_ci_checks` and `git_author_avatar` against the loopback stub, a fake `gh` and a private avatar cache root (#2097).
- `src-tauri/crates/explorer-platform/test_support/github_pr_mutation_repair.rs` — PR mutation repair contracts: explicit host, cross-window admission until reap, lost acknowledgement stays uncertain and is never replayed (ADR 0006, #1626; moved #2089).

## src-tauri/crates/explorer-gpui/ — Native GPUI shell, the released app

Not mapped here: the crate's `README.md`, `CLAUDE.md` and `docs/gpui-parity-backlog.md` are its map (`validate.py --coverage` skips it).
