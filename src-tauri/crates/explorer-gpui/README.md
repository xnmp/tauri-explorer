# explorer-gpui

The native GPUI shell for tauri-explorer (#2022, [ADR 0032](../../../docs/adr/0032-gpui-native-shell.md)).
It lives only on the `feat/gpui-migration` branch for user testing. It is
not merged to `dev` and not released. The Tauri shell remains the product.

## Run it

```sh
cd src-tauri/crates/explorer-gpui
cargo run --release -- [--new-tab] [FOLDER]   # opens FOLDER, or the current folder
```

Toolchain: Rust 1.100.0, pinned by `rust-toolchain.toml`. `gpui-pre` macros
need it, so rustup installs it on first build. Linux needs Vulkan; a GPU-less
machine works on lavapipe (`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json`).
Building on Linux needs the ALSA headers (`alsa-lib` on Arch, `libasound2-dev`
on Debian and Ubuntu) for `cpal`, which plays video previews' sound. Video
previews and video thumbnails need `ffmpeg` at run time (the FFmpeg path
setting, else PATH, else the platform's known install locations); without it
a video shows the WebView's unsupported message and its tile keeps its icon.

Settings live in `$XDG_CONFIG_HOME/tauri-explorer/settings.json`, the file the
Tauri app uses. Both shells share it on purpose: a setting changed in either
applies in the other, and an external edit applies live (the platform's
`config_watch` watches the config folder and follows a symlinked
`settings.json` to its target, re-resolving retargets; debounced 150 ms; only
`settings.json` changes reload anything, since this shell reads none of the
WebView's other config files). Saves write only the keys this shell changed since
it last read the file (a per-key three-way merge), so the WebView's own keys
and its concurrent edits survive. A file that is unreadable, not a JSON object
or over 4 MiB is never overwritten: the dialog shows the error, and the change
stays pending (a reload keeps it) until the file is usable again. An empty
file counts as `{}`. Writes go through a symlinked `settings.json`, even a
dangling one, to its final target, by an owner-only (0600) temp file and
rename, as the Tauri app writes it.
Bookmarks, recent folders and keybinding overrides persist to
`gpui-state.json` beside it. Keybindings stay there because the WebView keeps
its own in browser storage. Settings that older builds wrote into
`gpui-state.json` seed `settings.json` once, when that file does not exist yet.

## What works

This shell is a file manager core, not the whole app. The authoritative
spec-by-spec status is [docs/gpui-parity-ledger.md](../../../docs/gpui-parity-ledger.md).
In short:

- **Views:** Details, List and Tiles. The Thumbnail Size setting (Small to Extra Large) sizes tiles, and at Large and Extra Large a folder holding images shows up to three of them (the platform's folder preview). "Thumbnails in Details and List" puts 48px thumbnails in 58px Details rows and 62px List slots. Tiles shows image thumbnails, video frames and audio cover art (#823: through the platform's ffmpeg; a video's tile carries the video badge at its icon's corner, audio none) from `explorer-platform`'s `thumbnails` service (its disk cache under `$XDG_CACHE_HOME`), decoded off the UI thread four at a time, newest request first, and keyed by modification time to the nanosecond and size, so an edited image gets a fresh one even within the same second. The decoded-bitmap cache holds 512, but never evicts a thumbnail drawn in the last two seconds, so a window showing more tiles than that does not reload them in a loop.
- **Folder Peek** (setting, on by default; "Toggle Folder Peek", "Toggle Folder Peek Carets", "Peek into Folder", "Collapse All Peeks"): carets open folders in place. Details nests them with 22px levels and guide lines; List flows into sideways-scrolling columns where an open folder becomes a scrolling card under its header (edges with rows scrolled past fade), with a row grip, "+N more" (spill, then every row across columns) and Less; Tiles shows top-level folders in panels below, above or stacked under their row, an open folder's tile joined to its panel as one tab-and-page outline with a fading accent (a stacked panel's label joins its tile through a ribbon, the tile highlighted), panels growing open and collapsing shut over 150ms with the clicked row held on screen (instant with reduced motion), with spatial arrow keys. A drop onto a folder skips only items that are that folder or contain it; Ctrl-dropping into an item's own folder duplicates it. Loading/Empty/error rows, peeks watched and rescanned, filter matches inside peeks (#1510), Ctrl+A and type-ahead at the top level, two-step Escape, caret-less mode (a click toggles, double-click advises Enter once a minute, hover Open), and Ctrl+Shift+T restoring a tab's peeks. Holding a drag (in-window or files from another application) over a closed folder for 600ms springs a temporary peek open, closed again on leaving it or the drag's end. Card and band grips are keyboard separators (arrows, Home/End); Tiles panels fade their scrolled edges; the List reads as an assistive tree; a root reload re-lists peeks past the 16-watch cap; Compress refuses two items with one name. Off restores the flat Details/Tiles and the classic row-major List (List View Columns / max width settings, the List row's Columns submenu, Set List View Column Count). Expansion is session-only. Logic: `domain/folder_peek.rs`, `domain/list_flow.rs`, `domain/tile_panels.rs`, `domain/tile_outline.rs`, `domain/tile_motion.rs`, `model/peek.rs`.
- **Miller columns** ("Toggle Miller Columns" Alt+M E, "Miller Columns: Off/1/2/3 Layers", "Miller Columns: Toggle Hide Empty Folders"): the folder's nearest ancestors as columns left of the list (never the root), each listing its folders with the path's folder highlighted. The count is per pane (Settings `millerLayers` for panes without a choice) and splits and new tabs inherit it (#1964). Hidden folders follow the hidden-files setting; Hide Empty leaves out folders with no visible entries except the one on the path. A click navigates, and so do Enter and Space on an entry reached with Tab (it shows the focus ring; the pane's Open and Preview keys do not fire). A right-click opens the file menu on the folder, whose Delete, Cut, Copy and the rest act on it. Entries drag out, and drops on an entry or a column's background move into it (Ctrl copies). Shown columns are watched, and this app's own transfers, deletes, renames and creates re-read them at once (#598); a slow read can never overwrite a newer one (#1642). The right edge resizes the panel (120-600 px, saved). Logic: `domain/miller.rs`, `model/miller.rs`, `ui/pane/miller.rs`.
- **Details columns:** right-click the header for the column menu (Date modified, Type, Size, Length, Resolution, Date opened), opened at the pointer and kept onscreen at any zoom. The choice is the shared `columnVisibility` setting (WebView keys; files saved before a column existed show it with its default, and Date opened starts hidden). Each column resizes on its own. Resolution reads each image's header size through `explorer-platform`'s `files::image_resolution` as its row draws (keyed by modified time and size). Length reads video durations through the platform's `media_duration` the same way (keyed by modified time to the nanosecond and size, so a rewrite is read again). Date opened is the newer of the shared `open-history.json` (opens from this shell are recorded after a successful launch) and, with the "OS recent sources" setting, the OS's recently-used record (`os_recent`). Clicking the Length or Date opened header, or "Sort by Length", sorts by it (folders first, unknown values last). A sideways scroll of a wide grid survives keyboard moves, including Ctrl+End/Home across the virtual list. Logic: `domain/details_columns.rs`, `ui/pane/columns.rs`.
- **Selection:** click, Ctrl-click and Shift-click, keyboard navigation (with yazi keys), type-ahead, and marquee (rubber-band) selection in Details, List and Tiles. A press on the list's background starts the band; it selects the entries it overlaps as painted, Folder Peek rows, List card rows and Tiles panel tiles included (clipped to their card or panel), and skips status rows. Ctrl/Cmd adds to the selection; cursor and anchor stay put. The preview waits for the release (#1169). A release anywhere ends the drag; a move without the button, a window blur, a right press or a navigation cancels it. Logic: `domain/marquee.rs`, `ui/pane/marquee.rs`.
- **File operations:** inline rename and new file/folder, trash and permanent delete with confirmation (identity-checked, never crossing a mount, ADR 0019 trash placement, and a confirmed permanent delete offered where a volume has no usable trash), copy/cut/paste with conflict prompts that compare size and age, drag and drop. Every one runs through `explorer-platform`, admitted by its recovery runtime on Linux (`model/mutations.rs`): entry execution, the trash orchestration and the ordered copy/move session (`files::copy_session`), the code the Tauri app runs. The runtime shares the Tauri app's recovery storage, so its OS admission lock arbitrates between the two shells: an operation on entries the other is changing is refused, not raced.
- **Undo/redo:** Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z (and the palette's Undo / Redo / Redo (Alt)) over the platform's `file_history`, one history per window: rename, create, trash (restored from the trash), copy/paste (the copies trashed), move and drop (one entry per paste or drop, so one Undo reverts a multi-item drop). A toast reads "Undo: Renamed notes.md"; a refused Undo (something took the old name since) says why and changes nothing. A new operation discards Redo. Work settles into history, refreshes other windows' listings and leaves the jobs panel even if its window closes. Every pane showing a changed folder re-reads it.
- **File recovery** (palette "File Recovery", or the status bar's "N to recover"): operations the recovery runtime could not finish, such as a replacement interrupted by a crash, with Inspect, Restore, Discard… and Forget… (confirmed), Refresh and Reclaim space. Durable copy and move records need the opt-in `durable-recovery` feature, as in the app.
- **Open with…** (file menu, one regular file, Linux): the WebView's chooser over the platform's installed applications for the file; keyboard and Cancel, an error stays in the chooser, and a launch in progress keeps it open.
- **Jobs panel** ("File Operations", bottom right): a copy, move or delete still running after 1.5 s shows with its progress; copies and moves can be cancelled (what already moved stays undoable), and a finished job reads "Complete" for a moment. Copy and Cut go to the OS clipboard through `explorer-platform`'s clipboard worker (on Wayland the binary also serves as its owner helper, `run_owner_mode`), so other programs paste them and files another program copied paste here as a Copy. A Cut dims its items; a paste claims it first, so two pastes never move it twice, and a Cut another program replaced is never moved (#835, #871). With no files on the clipboard, a copied image pastes as a file.
- **Recycle Bin:** the sidebar's Recycle Bin opens `trash://` in the pane (tab "Recycle Bin"; the status bar counts its items). It lists every trash the platform reads, with original location, date deleted and size (sortable). Restore puts items back and refuses an occupied destination or a missing folder. Dragging rows onto a folder (in another pane, or a pane's listing) restores them there by ID (#1554). Delete Permanently asks first and removes by entry ID. File commands do nothing there.
- **Tabs and panes:** split panes with directional focus, copy/move to the other pane. Tabs size like Chrome's (#1705): up to 220px, the active one never under 120px, inactive ones shrinking to a 32px icon target (icon only under 64px); past that the strip scrolls (wheel, the ‹ › arrows) and reveals the active tab on every activation, new tab, close, resize and zoom, while New tab and the tab search stay outside the scroller. The search (shown once tabs crowd, #1881) filters by title and every pane's path; arrows, Enter or a click activate. Drag a tab to reorder it (#1749): past 5px the others move aside live around a dimmed placeholder with a ghost at the pointer, holding it at either end scrolls the strip, the release drops it there, and Escape, another button or a changed tab count cancels. The tab menu (`WindowTabMenu.svelte`, drawn natively at the pointer) offers Close, Close Others, Close to the Right, Duplicate (the whole pane layout) and Reopen Closed Tab. A split tab names each pane, dims all but the focused pane's name on the active tab and draws a miniature of its layout as its icon (#1935); a double click renames it, which saves the layout as a workspace that Workspaces: Open... restores (#228). Logic: `domain/tab_strip.rs`, `domain/tab_reorder.rs`, `ui/workspace/tabs.rs`, `ui/tab_search.rs`.
- **Chrome:** sidebar (bookmarks, removable drives and cloud/remote volumes from the platform's drive list, updated live on Linux; unmounted volumes mount on click; recent, whose header menu picks how many are listed and whose rows can be dismissed, a downvote), breadcrumbs with path editing and autocomplete, filter bar, status bar.
- **Terminal** (Alt+M T / "Terminal Here", "Toggle Terminal"; Settings → Experimental → Integrated Terminal, on by default; with it off, Terminal Here opens the `terminalApp` in the active folder through the platform's launcher): one shell per window under the panes, in `explorer-platform`'s PTY registry with this window as the owner (closing the window, or turning the flag off, kills it); hiding keeps it running. The grid is `alacritty_terminal` (the emulator Zed uses), painted as styled text runs with a block cursor, 5000 lines of scrollback on the wheel, and the emulator's replies (cursor reports) written back. A focused terminal owns every key but Quick Open, the palette, Ctrl+PageUp/Down and the toggle chord (a keystroke interceptor runs before bindings, `domain/terminal_keys.rs`); Ctrl+V (Cmd+V on macOS) pastes text, bracketed when the shell asks. The pointer selects as xterm.js does (drag: cells, double click: a word, triple click: the line; accent at 35%), Ctrl+C (Cmd+C) copies a selection (blank cells included) and is SIGINT without one, typing clears it, and Shift+PageUp/Down page the scrollback; wide characters take exactly two cells, and ligatures are off (`liga`, `calt`) so every character keeps its own cell as in xterm.js (Nimbus Mono PS, a common `monospace` match, shapes `fi`/`ffi` to one glyph). An application that tracks the mouse (1000/1002/1003, SGR 1006; `domain/terminal_mouse.rs`, as xterm.js 6.0.0 does it) gets clicks, drags (reported past the grid's edge while the button is held) and the wheel; Shift still selects off macOS and Shift+wheel sends nothing; in the alternate screen the wheel sends arrow keys; focus reporting (1004) sends `ESC[I`/`ESC[O`. Settings › Terminal › Line-Editing Shortcuts records keys for eight readline actions in the WebView's spelling (Cmd as "Ctrl" on macOS and Windows, Super ignored on Linux as WebKitGTK does; "Shift+?", "Shift+1"), which the terminal sends ahead of its own encoding. Alt+T, or files dropped on the panel (rows or the OS's; an accent outline while over it), types the paths, quoted for the spawned shell (POSIX, PowerShell, cmd, WSL). "Terminal Follows Explorer" cds the shell after the active pane (queued while a command runs, reconciled when a shell starts elsewhere, #1580) and "Explorer Follows Terminal" navigates on OSC 7, ignoring the echoes of its own cds. The palette follows the theme (`--terminal-*` pins). The top edge resizes it (96-800 px, saved as `terminalPanelHeight` once on release, through the preview dock's `domain/dock_resize.rs` machine: a blur, window resize, zoom change, hide or the flag turned off ends a drag where it was); as a Tab stop it steps 10 px with Up/Down and jumps to the bounds with Home/End; the grid refits and the PTY is resized. An exited shell offers Restart.
- **Themes:** every WebView colour theme, parsed at load time from the WebView's own CSS (`src/lib/themes/*.css`, embedded at build time; `domain/theme_css.rs`), plus user themes from `<config>/themes/*.css` through the platform's listing; Premium-off overrides apply, ids are listed once with the last definition winning (#585), and an unknown saved id draws the first theme. "Switch Theme..." previews as the selection moves, Enter or a click saves, Escape or a click outside restores (#251). User theme edits and removals redraw live through the config watcher. The bundled light and dark themes resolve exactly to the reference tokens (`the_bundled_light_and_dark_css_resolve_to_the_reference_tokens`).
- **Search:** Quick Open (Ctrl+P) runs `explorer-platform`'s streaming search (its recursive listing cached under the platform's `SearchCacheWatch`, held to the one root last searched), the WebView's walk, skip rules and backend score, with the WebView's ranking on top (`domain/quick_open.rs`): frecency and the filename bonus, recent and frecent paths anywhere, the pane's own entries, a 150 ms debounce, 20 rows, and the 10-row Recent list for an empty query. Ctrl+Delete or a row's button soft-downvotes a result (its folder forgets the newest half of its accesses and it leaves the recent list, #438), and Alt+D shows each row's score breakdown. Search in Files (Ctrl+Shift+F) runs the platform's ripgrep content search: a 200 ms typing pause, match case / regex / filenames only (Alt+C/R/F), five matches per file behind a "more" row, a filter, and Enter to open the match at its line. Command palette (Ctrl+Shift+P).
- **Preview pane:** Space toggles it (Space still types in inputs and type-ahead). It docks right, bottom, top or auto (Alt+Shift+P cycles; Auto follows the window's shape), resizes by dragging its edge (the draft follows the pointer in design pixels and is saved once on release; a window blur, window resize, zoom change, fullscreen or hiding the preview end it where it was, and moving the dock or a size set elsewhere drops it; `domain::dock_resize`) or from its focused separator (the dock's arrows step 10px, Home/End jump to the bounds), and persists its position and size. A top or bottom dock yields to a 120px file-list floor in a short window without changing its saved height. An SCM diff in a top or bottom dock puts its name, badge and Path in one row over its actions, keeping the lines at least min(96px, 40%) of the dock. Formats: images (contained fit with the card radius and shadow, pixel size; a large JPEG, PNG, WebP or BMP shows the platform's cached rendition at 1024/2048/3072px, fullscreen the original; going back to a shown image draws it at once, with no loading state, from a bounded revisit cache of 16 pictures or 48M decoded pixels that the preview clears when hidden, `domain::preview_image_cache`; a slow load keeps the previous image in place under a spinner shown after 150ms, with Pixels "—" until the new size is known, and an image whose header does not parse or whose decode fails, or that is over 200 MB or claims more than 16384px a side or 256 MB decoded (the platform decode limits, #208), shows "Cannot preview image"; the shell decodes every picture itself from one read, planned for what its decoder holds (a progressive JPEG's coefficients, an animation decoder's canvases), an animation past the budget as its first frame, SVGs from at most 16 MiB of source in a child process (this binary's `--te-svg-raster-v2` helper mode, `model::svg_raster`) under hard memory and CPU limits, one at a time, killed at 10 s or once no preview shows the picture (drawn again when shown again), at a side their filters' work affords (2048, 1024 or 512, else refused); a child that runs out of memory is tried again at 4096, 2048, then 1024 a side, and a crashing child fails that picture alone and writes no crash report; the revisit cache and an HTML page's pictures count what each decode produced, `model::picture`), text and code (monospace, wrapped as `.preview-text`, the first 200 lines of files up to 512 KB, binary detection; files in highlight.js's registered languages under 50,000 characters highlighted through syntect in the GitHub palettes), Markdown (with frontmatter as a properties panel whose keys stack over their values in a container under 202px; headings in `--accent-light`, fenced code highlighted with the WebView's highlight.js palettes through syntect, and tables, blockquotes and task lists drawn as the WebView's, `ui/markdown.rs`; TeX math where the WebView finds it, inline and as centred display blocks that scroll sideways, typeset by `katex-native` with KaTeX's fonts in the helper child, never on the UI thread: a formula shows its source until drawn, a file the selection passes over is never typeset, and drawn formulas are cached per expression while each preview keeps what it shows (up to 256 MiB; past it a formula shows its source, "too large to display"), and a formula that crashes the helper fails alone, `ui/preview/math.rs`) and HTML (laid out with its CSS by Blitz in the helper child, which runs no script and fetches nothing but `data:` pictures and fonts, `model::html_raster`: a page laid out 1280px wide, or the pane's width, drawn as 1024px tiles near the view and scaled like a picture, Fit by default; a bar zooms it out and in through the browser stops, to Fit or 100%, about the visible centre across and down, the pane scrolling sideways; the bar's buttons are Tab stops that Enter and Space press; a reload keeps the zoom and the old tiles until the new ones land, another file starts at Fit; a page the helper cannot draw (a crash, its deadline, nesting past 512 elements or holding more than 100,000, refused while it is parsed, `model::html_parse`) shows gpui-component `TextView`'s HTML reader, its text unstyled, `domain::html_zoom`, `domain::html_tiles`, `ui/preview/html.rs`), PDFs (`ui/preview/pdf.rs`: the bytes through the platform's bounded `read_pdf_bytes`, parsed and drawn only in the same helper child as SVGs by `hayro`, `model::pdf_raster`; one page at a time at the device size it is shown, redrawn when the shown scale moves 2%; a toolbar of page, zoom and fullscreen controls that tightens below 331px and drops the zoom group below 270px; zoom about the viewport's centre or the pointer, hand panning that never opens the link it started on, internal links to pages, web and mail links through the platform's `open_pdf_link`, fullscreen Left/Right turning pages before any pan or file step; `domain::pdf_view`), videos (`ui/preview/video.rs`, #970: probed and decoded by `ffmpeg` children, never in this process, into preview-sized frames and a half-second ring of sound kept on the file's timeline (late starts and gaps play as silence) and played through one output device per player by `cpal`, the sound's clock (less the device's latency) leading and a monotonic one when the file is silent or its sound fails; paused on the first frame, decoded at the stage's device size and again larger fullscreen, #665; play/pause, the speaker with a volume popup over the window (hover, keyboard focus, Tab into its slider, Escape, the wheel; unmuting from zero restores the last level, #1425), time, fullscreen and a seek bar, one row from 440px; a click enters fullscreen docked and plays or pauses fullscreen, a fullscreen double click leaves, #1926/#2010; Space/K, arrows, Home/End, M and F as the WebView's; a file ffmpeg cannot play shows the unsupported message naming its codec with Download and Open externally, a vanished one the unavailable message; End or a seek past the last frame shows the last frame, paused; the player, its children (probes included) and its frames in the GPU atlas go as soon as another file or none is shown, the preview hides or the window closes; the video badge sits at the content's corner; `domain::video_player`, `model::video`), audio files' cover art (the platform's 1024px frame, as the WebView's `audio-cover`; "Cannot preview video" without art), CSV tables (the WebView's: no stripes, a sticky header, one column template), folders and ZIPs (the platform's archive listing, with single-folder descent), and an info section (Size, Pixels, Modified) that can be hidden. Click an image or double-click text for fullscreen, where the arrows step through sibling files and Escape exits. A fullscreen image zooms with + / - / 0 or Ctrl+wheel at the cursor, pans by drag or the arrows while zoomed, and shows its zoom.
- **Git status:** "Toggle Git Status Indicators" (off by default, as in the WebView) shows a status letter chip and a tinted name in all three views, with folders rolled up from their contents. Edits anywhere in the repository, and staging or commits from outside, refresh them. A repository folder is drawn in the theme's `--icon-git-badge` with the branch glyph knocked out in `--icon-git-badge-glyph`, in every view. Ignored entries are never dimmed: the shared badge backend does not report them (in either shell).
- **Source Control panel:** Alt+M G or "Toggle Source Control Panel", per pane; the `showScmPanel` setting is the default for panes that have made no choice. It shows the branch, Staged / Changes / Untracked (and Merge) groups scoped to the browsed folder, stage and unstage per file and per group, and commit or amend (Enter commits). A merge or rebase in progress shows a banner, and conflicts block the commit. A fuzzy filter narrows the rows (a miss says so; a clean folder still reads as clean; Escape clears; commits are unaffected). Clicking a row shows its staged or unstaged diff in the preview pane (the platform's `git_diff`) until the explorer selects something, re-checked on every status reload so outside edits show (`model::git::WorkingDiff`, coalesced, #396). "Show history for this file" opens the pane's graph filtered to it. Rows select with a click or Up/Down (Enter opens the diff) and keep their buttons while selected. Discard and Remove ask in the WebView's words, Cancel first, and go through the shared `git_discard` (symlinks, renames, directories in a deleted file's place, nested repositories and smudge filters handled there); untracked files also offer Archive (under `.archive/`, ignored), Move to Trash and Add to .gitignore (anchored and escaped, per file or tree folder). Outside a repository the panel offers Initialize Repository; a merge, rebase, cherry-pick or revert in progress offers Abort, and a rebase Continue once resolved. The preview's diff has Open File, Stage / Unstage, Discard and Close, and per-hunk Stage / Unstage / Discard (`git_apply_patch`); after each the diff follows its file. With the preview open, a committed file clicked in the git graph shows its diff there, read-only. The message box resizes from its corner grip, and the palette has Toggle SCM Tree View.
- **Git graph:** Ctrl+Alt+G or "Git: Toggle Commit Graph" shows the history of the browsed repository in place of the pane's file list (per pane; the SCM panel stays beside it). It draws lanes, stretched merge edges across inline details (#390), branch/remote/tag/stash/HEAD chips, trunk-aware branch-status badges (`merged`/`squashed`/`stale`, #1081), author avatars (the resolved GitHub noreply or, with the separate "Use Gravatar" consent, Gravatar image, else the local initials; toggled from the header menu, no lookups while hidden, ADR 0027), GitHub PR badges beside their branch chips with an inline PR dropdown (body, comments, review threads, failed CI checks and their logs, Open on GitHub, Merge/Approve) and "Create pull request…" from a branch chip, all confirmed and recorded per repository so a pending action survives a remount (#448, #468, #1082), hover/select lineage tracing, a detached-HEAD badge, an uncommitted-changes row, and localized dates. Long histories load 300 commits at a time as the list scrolls and hydrate synchronously on reopen from an app-wide stale-while-revalidate snapshot cache that refreshes in the background and evicts on watcher/F5/SCM/graph mutations (#505). Selecting a row (click, Enter, arrows, or Ctrl+Up/Down along its branch line) expands inline commit details directly beneath it: optional commit metadata, a bounded scrollable app-font changed-files list with directory-prefix elision (#499, #500, #510), monospace inline per-file diffs (#221), and an inline commit box on Uncommitted Changes (`Ctrl+Enter`, `Commit (N)`, staged/unstaged/untracked/conflict sections, a resizable message box, stage buttons on row hover, #466), closed by its ✕ or Escape. Header right-click toggles Author/Date/Commit/Parent columns, detail metadata, merge muting, base-update merge muting (fed by the open PRs), and lineage tracing; gutter and column edges drag- and keyboard-resize across zooms with horizontal scroll (#341, #1082). Row, chip-scoped, and scroll-anchored `···` reference menus create, rename and delete branches and tags, check out (including tracking branches), cherry-pick, revert, merge, rebase, reset (soft/mixed/hard, confirmed), apply or pop stashes, and copy the hash or subject. Deletes are confirmed and Ctrl+Z undoes graph operations per repository after re-checking that refs still match. F5 fetches every remote as a cancellable network operation with a banner and Cancel (#528, #643; a branch checkout that lands behind its upstream offers a pull, and "Delete Remote Branch" and "Delete + remote" push the delete, each cancellable; one network operation runs at a time) (and optionally fast-forwards non-worktree local branches when `f5SyncsLocalBranches` is on, #1590), and the filter popover narrows by branch, branch search, author, local-only, hide remote-only, file path, and fork-point / merge-base jump (#1083, #1281). Operation outcomes ("Pull done", errors) still toast in the window when the graph was hidden meanwhile. Repository changes reload the graph, and while it is shown the palette offers live "Git: Checkout Branch …", merge, commit checkout/cherry-pick/rebase/jump and stash targets.
- **Settings (Ctrl+, or "Settings"):** the WebView's dialog, sections, labels and search. Every row drives behaviour that is already ported: theme (light, dark, system), zoom, sidebar/address bar/status bar visibility, nav-bar buttons (including Refresh), yazi keys, hidden files, hide empty folders in Miller view, delete confirmation, default view, recent-items count, Recycle Bin, preview pane options and font size, Git status indicators and the Git Commit Graph flag (off by default, as in the WebView). The Terminal section holds Terminal Follows Explorer and Explorer Follows Terminal, and Experimental the Integrated Terminal flag.
- **Keyboard Shortcuts ("Keyboard Shortcuts" or Settings → Open Keyboard Shortcuts):** every command that has a default shortcut (as the WebView lists them; one the user unbound stays, "Not set"), grouped by category with search, keys shown as the WebView shows them (arrows as glyphs, "Esc", "Del"). Click a shortcut to record a key, or the chord button for a two-step chord. Escape or Cancel stops recording. A conflicting key is reported, and Override unbinds the other command. Reset restores one command or all of them. Changes apply at once to the keymap, menus, tooltips, palette and cheatsheet, in WebView spelling (`Ctrl+Shift+P`). As in the WebView, a text field keeps plain, Shift- and Alt-only keys (and Ctrl+Alt): bindings that start with one never fire while a field has focus.
- **Shortcut cheatsheet (Ctrl+/):** the live bindings grouped by category, with a link to the editor.
- **Look:** the WebView's visual language (`docs/gpui-polish-spec.md`, gallery in `screenshots/feat/gpui-migration/gallery.html`). Inter is embedded. Linux and Windows get a custom 38px title bar holding the tab strip and the window controls, which the app draws whatever the decoration mode (`ui/window_chrome.rs`), with client-side decorations and a 10px window radius where granted; each control names itself in a tooltip (Maximize reads Restore while maximised). macOS keeps its native title bar and traffic lights and never draws the custom controls; its Appearance setting Integrated Title Bar ("requires restart") builds new windows with a transparent title bar, the tabs beside the traffic lights. Translucency picks the platform's material when a window is built (macOS vibrancy, Windows Mica or acrylic, none on Linux) and the Default layout fades uniformly over it; open windows keep the material they were built with. The tab strip starts past its surface's corner while the tabs fit comfortably and gives that room back as they crowd (`tabStripStart`). File icons are the WebView's Material two-tone SVGs, rasterised once per size and scale. Special folders (src, docs, assets and the rest of the WebView's table) carry their corner badge. Details has uppercase headers, resizable columns and full-row selection. The file list's context menu and the Details column chooser are our own (`ui/menus.rs`), with the WebView's icons and item set (unported items disabled). Toasts are the WebView's pills (`ui/workspace/notices.rs`), and a crash report from the last run is offered once in its banner. Scrollers carry the thin pill scrollbar (`ui/scrollbar.rs`). A tab inside a Git repository reads "repo › folder" with a branch glyph. The palette, Quick Open, sidebar, address pill, status bar and preview header follow the WebView, and every dialog sits on a modal backdrop.
- **Windows:** New Window (Ctrl+N or the palette) opens the active pane's folder in its view, at the window's size 30 px down and right, with the whole path selected in a focused address bar (typing replaces it; a first listing landing later never reselects or takes focus), skipping saved-state restoration (`A:164`, `0e3484c02`). Live windows' tabs and split layouts persist to `gpui-state.json` (`Store.session`) and restore on cold start (`ui::open_session_windows`), with restored inactive tabs staying deferred until first activation; a CLI path overrides the primary window's active pane. Closed split panes restore back into their tab at their original split position and ratio (#229), while closed tabs and closed windows share an app-wide stack (`AppState::closed_tabs`, persisted in `gpui-state.json`), so Ctrl+Shift+T in any window restores tabs closed elsewhere (`A:122`) or reopens a closed window with its path selected (`d9c8e661a`). Dragging a tab past 36 px vertically below the strip or onto the desktop tears it off into a new window (preserving split layouts, Folder Peek state and watchers, and selecting the moved path in the address bar); dropping it over another visible explorer window runs the 3-stage atomic transfer (`domain::tab_transfer`, #2007), retiring the source tab (or closing a last-tab source window) only after confirmed adoption and rolling back if the target is hidden, unready, non-explorer or closes on receipt. Each window has its own title, history, terminal and watches, all retired when it closes. A row dragged onto another window lands there, both windows re-read and report it, and either window undoes it (a shared history entry, `62370dd2b`). A drag GPUI keeps in-app moves (Ctrl copies); one GPUI hands to the OS on leaving its window reaches the other window as a file drop, which the shell recognises by its paths (`ui::mutations::AppDrag`) for the shared history, but copies, since a path match cannot prove the drag was ours (#1283; `docs/lessons/2022-gpui-cross-window-drag.md`). OS drops on a folder row go into that folder. A launch opens the session with its active pane in the launch folder: the path argument (read as wire text, so a non-UTF-8 name works; relative to `$OWD` when the AppImage itself runs it; never a Windows `\\?\` path), else the working directory, unless that is home, `/`, the executable's folder or inside an AppImage mount (#1691, `0b18a53d8`). On Linux one process serves each profile, like the WebView's single-instance routing: a later launch hands its folder to it over a socket under `$XDG_RUNTIME_DIR` and exits once the owner's main thread has taken it (each launch carries one id, so a retry never opens twice, and a request whose sender gave up is never opened), and the folder opens in a new window (with `--new-tab`, as a tab of the window focused last; `model::single_instance`, `ui::take_launch`, `ui::route_launch`). A quitting owner stops answering but keeps the profile until it exits, so a relaunch then waits and takes over; an owner that neither answers nor exits within 10 s makes the launch exit 1 with a message naming the owner's PID and how to close it, rather than start a second process on the same state. State files are written through a temp file of their own (stale ones are swept at start); a `gpui-state.json` that does not parse is kept as `gpui-state.json.corrupt-<ms>` and reported, never silently reset, and one that cannot be read is left alone and not saved over that session (`model::atomic_file`, `Store::open`). Logic: `domain/window_session.rs`, `domain/tab_transfer.rs`, `ui::WindowRequest`, `ui/mutations.rs`.
- **Report Issue** (Alt+I or the palette; the crash banner's Report…): bug or feature, title, description, contact, picked images and videos (checked by name, size and bytes), the crash the banner hands over, and opt-in recent errors (the platform's redacted ring, which the app installs as its logger), each previewed as sent. Submit closes at once behind a progress toast; the outcome names the issue, and a definite failure opens GitHub's new-issue form with the draft (never a truncated one). The text persists (`gpui-report-draft.json` beside `gpui-state.json`); a pending report is sent once and a newer draft survives it. Sent by `explorer_platform::user_report` with this shell's version. Logic: `domain/user_report.rs`, `model/user_report.rs`, `ui/report.rs`.
- **Plugins and AI** ([ADR 0033](../../../docs/adr/0033-gpui-plugin-hosting.md): a data-only host; package web UI is not run). Built-in plugins (Demo, AI Rename, AI Organize) contribute palette commands, file-menu actions and Preview-info sections (data: a heading, paragraphs and labelled rows, drawn under the preview's info at its inset; the Demo plugin's mirrors the WebView's) through `domain::contributions`; enabling or disabling one applies at once, an open palette included (#1270), and AI actions share one `AI ›` submenu (hover, click or Right). A failing contribution toasts `<Plugin>: <message>` and touches no other plugin (#782). The Plugins dialog (palette "Plugins", Settings → Open Plugins, "Install Plugin…") switches built-ins, holds AI Rename's settings, and installs, enables, disables and removes packages through the shared `installed_plugins` lifecycle; every package row says its interface runs in the WebView app, and a start failure stays on its row only while the package is enabled (#1597). The app initializes the shared plugin host at startup (profile ownership, package backends, the install queue) and shuts it down on quit. AI over the host text service (`explorer_platform::ai`, the default text profile): the filter bar's Alt+Enter AI filter (#1506, every outcome toasts, #1522), AI Rename's "Suggest rename…" dialog and the suggestion under the rename box (Tab takes it, #215), AI Organize's "Suggest destination…" (moves through the transfer path; a failed move stays with Retry), and Settings → AI → Language models (profiles, protocol, default, save with revision and conflict, local check, test generation, write-only API keys). Every request carries its window's caller and an owner check that trips when the window (or the Settings dialog, for a test) closes, and closing cancels it. Logic: `domain/ai_filter.rs`, `domain/ai_suggest.rs`, `domain/text_connections.rs`, `model/ai.rs`, `model/plugins.rs`, `ui/plugins.rs`, `ui/plugins_dialog.rs`, `ui/ai/`.
- **Image editor and clipboard images:** Crop Image… (palette, for one selected JPEG, PNG, GIF, WebP, BMP, SVG, AVIF or ICNS) opens the WebView's editor: the picture shows at once while the original is captured, then edges, corners and the selection drag or step with the keyboard, the pixel fields commit on blur or Enter and step with Up/Down and their spin buttons, and the view zooms, fits and pans. Save copy and the confirmed Replace go through the platform crop encoder with the source re-verified first, and a Replace redraws the thumbnail and preview. Paste (no files on the clipboard) and Paste Image (Ctrl+Shift+V) show the pending card until the image is saved. Package editing tools are N/A (ADR 0033). Logic: `domain/image_crop.rs`, `model/image_crop.rs`, `ui/image_editor.rs`, `ui/clipboard.rs`.
- **Other:** zoom, directory watching (a pane or repository watch follows its folder when it is deleted and recreated or replaced, inode reuse included), About (version and environment facts).

Not ported yet:

- **SCM:** syntax highlighting of diff lines; an uncommitted file clicked in the git graph keeps its inline diff (the WebView moves it to the preview when its SCM store owns the repository).
- **Content views:** the preview dock's separator has no Tab stop, so its keyboard steps are unreachable (a press leaves the keyboard where it was, as in the WebView; NV2-PR1-1); the folder previews' tilted photos and emblems. Folder Peek lacks lineage peeks (open, blocked on shared prerequisite #19: the host-side entry-lineage provider; today their only source is a plugin's JavaScript `registerEntryLineage`, which the shell does not run, ADR 0033). Markdown previews draw no images, but nor the WebView's placeholder link or alt text in their place (PR2-PR1-1). The video copy's save dialog carries its title only on Linux (`PV-b-R3a`). HTML previews are pictures of the page Blitz lays out in the helper, so their text cannot be selected, their links do nothing and `position: fixed` boxes sit at the top of the page (`LB:html-preview-r3`). Tab reaches each pane's navigation buttons, Details separators and list; the window's other WebView stops (window tabs and title bar buttons, sidebar entries, breadcrumbs and their folder carets, the Details header's column buttons, preview and status bar controls) are not Tab stops yet (DV-TAB-1).
- **Selection and history:** undo for archive operations (the shell has none). The marquee does not auto-scroll at the list's edge (neither does the WebView's).
- **Extensions and integrations:** package web UI (file views, tiles, dialogs, Preview targets, drop targets: N/A by ADR 0033; Preview-info sections are drawn natively from contribution data, backlog PR1-R1), plugin file icons and Details columns, AI-generated Details columns (the folder-agent service is not wired), Nano Banana and Upscale providers, image-job progress and the AI operations panel, package jobs in the jobs panel, icon packs.
- **Text fields** (`ui/field.rs`, drawn from each input class's CSS): no fill/edge transitions; the filter pill has no inset highlight, no AI chip or 280px AI width, and its AI status sits beside the pill rather than in a popup below it (backlog `KIT-1`, `KIT-2`).
- **Settings and shortcuts:** Settings has no GitHub report-token row (it waits on the token report route); the hacker theme's monospace UI font and powerline breadcrumbs.
- **Windowing:** on Windows, Mica needs build 22621 or later and the blur is GPUI's legacy acrylic, and neither is kept while the window is inactive (backlog `W2-R1`, L:1903). Warm windows: N/A (decided by coordinator 2026-12-09). The WebView pre-warms a hidden window only to hide WebKit web-process start-up; this shell has no web process to warm (headless debug Ctrl+N first frame about 16 ms, `ui_windows::measure_new_window_creation_to_first_paint`). A release-build real-compositor timing is still pending.
- **Reports:** Attach from clipboard and copied videos (the routing is the Tauri crate's `clipboard/report.rs`), the recent-actions section (its trail is the Tauri crate's `recent_actions.rs`), slow-load diagnostics (no watchdog or formatter), the GitHub-token route, Open Logs Folder, image thumbnails in the attachment list, and a clickable issue link in the success toast.

Shortcuts are generated from the same command ids and defaults as the WebView
registry (`src/lib/state/commands/*.ts`). Every command present in both
shells has the same default.

## Layout

| Layer | Rule |
|---|---|
| `src/domain/` | Pure rules ported from `src/lib/domain` (formatting, naming, fuzzy ranking, navigation resolution, selection, command registry, theme tokens, Git presentation and SCM rules, git graph lane layout / ref chips / branch filters / palette targets, the wire-path boundary). No GPUI. |
| `src/model/` | Stateful, GPUI-free models: `PaneState` (over `explorer-core`'s `PaneModel`), `Workspace` tab/split topology, fs operations, the persisted store, the Quick Open and Search in Files streams over `explorer-platform`, thumbnail loads, the OS clipboard seam, directory and repository watchers, Git badge and SCM loads, the git graph's ticketed history/page/detail state and its operations with the undo ledger (over `explorer-platform`'s `git_history` and `git_graph_ops`, shared with the Tauri commands). Unit tested against real temp repositories. |
| `src/ui/` | GPUI views that render the model and turn input into model calls. Window-level routing lives in `workspace.rs`, and each file list is a `pane.rs` entity. |

Seams that tests depend on (in `ui/app_state.rs`):

- `AppState::watcher` holds a `DirWatcher`. It is `NotifyWatcher` in the app and `ManualWatcher` in tests, because GPUI's deterministic test scheduler panics on wakeups from inotify's thread. `watch_repo` is its recursive repository watch (one per pane with indicators on); changes to `.git/*.lock` are ignored so our own reads never feed back.
- `AppState::themes_dir` is where user themes are read (`themes/` beside `settings.json`; tests set their own). `AppState::themes` is the parsed catalog; `reload_user_themes` re-reads it off the UI thread and only the newest read lands.
- The terminal's registry owner is unique per panel in the process (`ui::terminal::owner_label`): the platform registry is process-wide, and test apps all number their first window 1, so window ids alone let one test's teardown kill another's shell. `tests/ui_terminal.rs` sets `SHELL=/bin/sh` once per process, since the platform spawns `$SHELL`.
- `AppState::os_clipboard` is the `OsClipboard` seam: `Platform` (the shared clipboard worker) in the app, and the in-process `Memory` double, with the same Cut lease rules, everywhere else. Tests never touch a real clipboard. `tests/clipboard_interop.rs` checks `Platform` against a real X11 clipboard and `xclip`; it is ignored by default and refuses to run outside a private X server (`env -u WAYLAND_DISPLAY PRIVATE_X11_CLIPBOARD=1 xvfb-run -a cargo test --test clipboard_interop -- --ignored`).
- `AppState::report_sender`, `url_opener` and `recent_errors` are Report Issue's relay, browser fallback and recent-errors source. `AppState::new` refuses to send or open anything; only `ui::run` wires the platform relay, the github.com-only opener and the `RingLog` excerpt, so a test can never send a report. `report_draft_file` is `None` (memory only) unless set.
- `AppState::ai` is the host text service (`model::ai::TextService`): the platform's in the app, `Refusing` otherwise; the AI suites install `tests/common/ai.rs`'s scripted fake, so no test reaches a provider, the OS keyring or `ai-connections.json`. `AppState::packages` is the installed-package lifecycle (`model::plugins::Packages`): the platform's in the app, an in-memory catalogue otherwise. `tests/platform_ai_plugins.rs` drives both platform ports for real in a private XDG profile, with a loopback OpenAI-compatible fake and no credential.
- `AppState::launcher` opens files with the default app through `explorer-platform`'s `external_apps::open_file`. Tests record the calls instead, so a test can never run `xdg-open`.
- `AppState::open_with` lists a file's installed applications and launches the chosen one (`files::open_with`); tests list real GIO fixtures from a private XDG profile and record launches. `AppState::open_history_file` is in memory unless the app wires the shared `open-history.json`, and `AppState::config_watcher` is the platform's watcher in the app and `ManualConfigWatcher` in tests.
- `AppState::blocking` chooses where blocking filesystem work (listings, probes) runs: `BlockingPool::Platform` (the app: `model::platform`'s Tokio blocking pool, which grows, so a hung mount cannot starve it) or `BlockingPool::Executor` (tests: GPUI's scheduler, deterministic under fake time).
- File mutations always run on the platform runtime, off GPUI's test scheduler. `ui::mutations::tracked`/`in_turn` count them while in flight (minus those waiting on a conflict prompt), and `tests/common/mod.rs::settle` keeps running the scheduler, in real time, until `ui::mutations::settled`. Each in-memory `AppState` (tests) gets its own recovery storage: one storage's admission claims the shared Trash folder, so concurrent trash operations under one storage refuse each other (`docs/lessons/2022-gpui-recovery-storage-per-state.md`).

Trash, delete, restore, the Recycle Bin listing and drives are `explorer-platform` services. They run on the Tokio runtime in `model/platform.rs`, which the shell installs as the platform executor at startup. Tests that drive them (`tests/ui_trash.rs`) use the private `XDG_DATA_HOME` every suite sharing `tests/common` gets (`tests/common/sandbox.rs`), `allow_parking`, and a bounded real-time wait.

Paths are wire strings end to end (ADR 0031). Filesystem calls go through
`domain::wire::native`, text goes through `wire::display`, and native paths
come back only through `wire::to_wire`. The repo's `clippy.toml` bans lossy
conversions, so this stays enforced.

## Layout themes

Layouts are data: the shell reads the WebView's own stylesheets
(`src/lib/layouts/*.css`, compiled in with `include_str!`) and the user's
`layouts/*.css` beside `settings.json`, and resolves them to
`domain::layout::LayoutTokens` for the window's settings and theme. No view
branches on a layout's id.

- `domain::layout_css` parses the stylesheets into rules and runs the
  cascade the browser would: root attributes (`data-layout-base`,
  `data-layout`, `data-theme`, `data-premium`, `data-density`), the
  `[data-region="..."]` a rule targets, specificity then order,
  `@media (max-resolution: 1.99dppx)` against the display scale, `@property`
  initial values, `var()` with fallbacks and cycle detection, and
  `calc`/`min`/`max` over lengths. Sheet order is the WebView's:
  `window-surfaces.css`, `default.css`, `floating-islands.css`, the lazily
  loaded base (Hairline Ledger, Soft Cards), the user's file, then
  `compact-density.css` while Compact is on (`docs/layout-themes.md`
  § Precedence). Hostile input (unclosed comments, deep nesting, huge
  files) falls back to Default with a reason; it never panics.
- `domain::layout` resolves the tokens: each region's `Panel` (fill, radius,
  border, shadows, opacity), the gap and insets, the window body's
  gradients, the status bar, the navigation bar's toolbar fill and rule,
  the preview body's divider, the panel resize handles (Default's line or
  Floating Islands' gutter grip), the split divider's line and grip, the
  terminal island's margins and the terminal's own top rule (unless a
  layout's `border` shorthand replaces it), and the tab seam. A user
  layout's id is its file name, `.css` included, as in the WebView (they
  share `settings.json`, and `data-layout` carries it). Declarations the layouts override but the component stylesheets
  make (`Sidebar.svelte`, `PaneContainer.svelte`, `ExplorerPane.svelte`, the
  status and title bars) are a native table (`COMPONENT`), each row naming
  its file: there is no CSS for them to parse here.
- `ui::layout` turns tokens into GPUI: `tokens(window, cx)` (cached per
  layout, theme, premium, compact, status bar, revisions and scale),
  `panel` (a bordered panel's inset shadows go on a padding-box layer,
  since GPUI insets from the border box), `edge_handle` and
  `split_handle` (what the preview's, the terminal's and the split's resize
  handles paint, in place of the kit's hairline), `body` (the gradient body
  as one 512-texel square stretched over the window when its layers scale
  with the box, else a half-resolution raster per window size) and `seam`
  (the island tab seam as a 4x4 supersampled raster, `domain::island_seam`:
  a wide strip draws as a left piece cached without the strip's width,
  quads for its plain middle and a small right corner, so a resize does
  not raster the tab again). CSS blur is GPUI sigma x 2.
  GPUI cannot clip children to an island's rounded corners, so a child
  takes its fill from the island (the preview body) or rounds itself to
  the island's inner radius (the terminal). The terminal counter-zooms as
  in the WebView (#419): `Panel::counter_zoomed` keeps its outline and
  shadows at their CSS size.
- Switch Layout... (`view.switchLayout`) shares the theme picker
  (`ui::theme_picker::Kind::Layout`): arrows preview live through
  `ActiveLayout::preview`, Escape restores, Enter saves `layoutTheme`.
  `setting.toggle.floatingIslands` and `view.toggleCompact` keep the
  WebView's ids. The config watcher's `Reload::Layouts` re-reads user
  layouts off the UI thread (`AppState::reload_user_layouts`).

To add a layout, add its stylesheet to `src/lib/layouts/` (the WebView's
built-in list) and a `Base` variant with its `include_str!` in
`domain::layout`. If it styles a region the tokens do not cover yet, add
the token, resolve it in `LayoutTokens::resolve` from the region's
properties, and draw it where the region renders; if a component
declaration it overrides is missing, add its row to `COMPONENT` with the
file it comes from. Add a golden test of its values, a scene in
`scripts/parity/scenes.py` (`layout_scene`, which sets `geometry`), and
run the harness with `compare.py --geometry`. A user layout needs no code:
drop `name.css` in the layouts folder with an `@extends` base; its id
and `data-layout` value is `name.css`.

Soft Cards' and Hairline Ledger's component restyles (tab shapes, the
ledger's monospace font, toolbar and row rules, row insets, sidebar
markers) and Compact's row and chrome heights come from `LayoutTokens`
too. Each split pane has its own navigation bar, and without the sidebar
Floating Islands hoists the active pane's Miller columns into a left
island. A panel whose card a child paints inside its border
(`Panel::edge_fill`, Soft Cards) gets its border composited over the
container's own fill, since GPUI blends a border over its quad's fill.

## Layout invariants

`tests/common/layout.rs` checks what must hold for any rendered surface, in
every configuration, on the last drawn frame:

1. Every visible item lies inside its surface's content across the axis it
   does not scroll along (rows cut by the scroll edges are fine; Details
   wider than its pane may scroll sideways), and every item in a container
   (a Folder Peek panel or card, a Miller column) inside that container.
2. No two visible items or containers overlap.
3. Rows span their container; grid tracks are equal, evenly spaced and fill
   the width as `repeat(n, minmax(0, 1fr))` does.
4. Nothing sits under a scrollbar that shows. `ui::scrollbar` draws a
   `scrollbar-strip` element while its bar shows; the checker finds those.
5. Text is laid out inside the item or part that owns it (wrapped or
   ellipsised), never past its cell.

Checking a new surface:

```rust
mod common;
use common::layout::{self, Axis, Role};
use gpui_kit::test::TestWindowExt as _;

let s = cx.update_window(handle, |_, w, _| {
    let content = layout::Rect::of(w.find("my-list").bounds());
    layout::collect(w, "my list", &["my-list"], content, Axis::Y, |id| {
        id.starts_with("my-row-").then_some(Role::Item)
    })
}).unwrap();
layout::assert_clean(&s, "my list at 280px");
```

`collect` walks every `.test_support()` element whose path passes through
the named scopes, gives each id a `Role` (`Item`, `Container`, `Clip`,
`Part`, or `None` to skip), links parents by element path, owns each
`test_text` by the deepest node on its path, and picks up scrollbar strips.
Add `Span`s and `Grid`s for rows and tracks that must fill their box. A
file-list pane in any view is `layout::pane_surface(window, pane, cx)`.
`check` is pure, so a hand-built `Surface` tests the checker itself.

`tests/ui_layout_invariants.rs` sweeps the panes: Details, List, Tiles and
Miller, each with and without a Folder Peek, at pane widths 280-1920, zoom
100/150/50%, preview on and off, one and two panes, over long names, 70
images, an empty folder and a deep nest, in every built-in layout
(Default, Floating Islands, Hairline Ledger, Soft Cards). It runs every
width for one window and a rotating sample elsewhere, the layout rotating
per group (528 configurations, about 35 s in a debug build);
`LAYOUT_SWEEP=full` runs every configuration, each window in one layout
per group so every configuration meets every layout across the four
windows (2688, about 85 s), and `LAYOUT_SWEEP=all` every configuration in every layout
in every window (10752). The sweep fails past an average of
`CASE_BUDGET_SECS` per configuration: paint work that grows with the
window (a raster keyed by its size) shows up there first
(`docs/lessons/2022-gpui-layout-sweep-raster-cost.md`).

## Third-party licences

The HTML preview's layout engine brings in crates under licences other
than MIT/Apache-2.0 (all compiled into the binary, unmodified, from
crates.io):

- **MPL-2.0** (file-level copyleft: the source of these files, and of any
  changes to them, must stay available under MPL-2.0; it does not extend
  to this crate's own code): Servo's `stylo`, `stylo_atoms`,
  `stylo_derive`, `stylo_dom`, `stylo_static_prefs`, `stylo_traits`,
  `selectors`, `cssparser`, `cssparser-macros`, `app_units`,
  `dtoa-short`, `to_shmem`, `to_shmem_derive` and `uluru` (`stylo_taffy`
  is MIT, Apache-2.0 or MPL-2.0).
- **BSD-3-Clause**: `alloc-no-stdlib` and `brotli-decompressor` (the
  latter BSD-3-Clause or MIT): binary distributions reproduce their
  copyright notice and licence text.

`cargo metadata --format-version 1 | jq -r '.packages[] | "\(.name) \(.license)"'`
lists every dependency's licence.

## Test it

```sh
cargo test                                   # 618 unit + 492 headless UI tests
cargo clippy --all-targets -- -D warnings
```

The UI tests in `tests/ui_workspace.rs`, `tests/ui_preview.rs`, `tests/ui_settings.rs`, `tests/ui_git.rs`, `tests/ui_git_graph.rs`, `tests/ui_trash.rs`, `tests/ui_peek.rs`, `tests/ui_marquee.rs`, `tests/ui_miller.rs`, `tests/ui_details.rs`, `tests/ui_tabs.rs`, `tests/ui_search.rs`, `tests/ui_thumbnails.rs`, `tests/ui_clipboard.rs`, `tests/ui_history.rs`, `tests/ui_recovery.rs`, `tests/ui_open_with.rs`, `tests/ui_details_metadata.rs`, `tests/ui_terminal.rs` (a real `/bin/sh` in a PTY, no window), `tests/ui_themes.rs`, `tests/ui_row_thumbnails.rs`, `tests/ui_thumbnail_size.rs`, `tests/ui_windows.rs` (several headless windows), `tests/ui_report.rs` (a recording relay and opener), `tests/ui_scm.rs`, `tests/ui_ai_filter.rs`, `tests/ui_plugins.rs`, `tests/ui_plugins_dialog.rs` and `tests/ui_language_models.rs` (the scripted text service and in-memory packages) open the
real workspace over temp directories (real git repositories, driven with the git CLI, for the two git suites) and drive
it with simulated keys and clicks. They assert results on disk, in git and in the listing. No display is needed.

Paste and drop: the platform's ordered session plans each item when its
turn comes and checks it again when it runs (`files::copy_session`); the
shell only answers its conflict events (`ui::mutations::run_transfer`,
Replace / Skip / Replace All / Skip All / Cancel; dismissing the prompt is
Cancel) and trims a Cut clipboard to the items that did not move. Transfers
from this process run one at a time, across all windows, so a conflict
describes the folder as the previous transfer left it. A drop skips items
that are the target folder or contain it; Ctrl-dropping into an item's own
folder duplicates it.

Known limitations:

- `domain/paths.rs` handles only Unix path spelling (`/` separators and a
  `/` root), so the address bar and Up are not Windows-ready.
- A transfer's result toast goes to the pane that started it. If that pane
  closes first, errors are not shown. The clipboard is still trimmed.
- An Undo while another of this window's operations is still running is
  refused ("File operations are still in progress"), as in the app. The
  jobs panel's progress is per item for small files; the byte progress of
  one large file is untested headlessly.
- The Recycle Bin view is Details-only (no List or Tiles), and the trash has
  no watcher: items trashed by another program appear on the next visit or
  F5. Its background menu's "Open in System File Manager" reports that this
  build cannot open the system trash: the launcher is still the Tauri app's
  `system::open_recycle_bin` (`KIT-B-R1`).
- Git: if the recursive repository watch cannot register (inotify limit),
  badges stop auto-refreshing for that repository until the pane leaves it.
  Closing the Source Control panel during a stage or commit drops that
  operation's error toast. After navigating within a repository, the panel
  shows the previous folder's rows until the new status lands.
- Keybindings: as in the WebView, resetting a command whose default another
  command took with Override gives both the key; the editor flags both rows
  "Conflict" and the later-registered one wins.
- Git graph: local graph operations (checkout, merge, rebase, reset, …)
  cannot be cancelled, as in the WebView; network operations (F5's fetch,
  pull, remote branch delete) can. A cancelled push may still have reached
  the remote. Operations run one at a time per graph view (two panes on one
  repository each have their own queue; git's own locks still apply). The
  undo ledger is per repository and lasts for the session (not persisted);
  a refused undo consumes its receipt, as in the WebView. Stash rows act on
  their `stash@{n}` position from the last reload, and an open delete/reset
  confirmation is not re-checked if the repository changes underneath it
  (the WebView behaves the same).

GPUI facts that cost time:

- A text field binds keys of its own (Ctrl+Delete deletes a word), and bindings run before key listeners, so a surface that must own such a key while a field has focus takes it in `cx.intercept_keystrokes` (Quick Open's downvote, the terminal's keys).
- Key bindings dispatch before `on_key_down` listeners. Input's Enter and Escape propagate after it handles them, so the inline editor wrapper must own them, or the list's OpenSelected and ClearSelection also fire.
- On Wayland, deactivating the window blurs the focused input. Blur handlers check `window.is_window_active()`.
- Trash goes to the home trash only for a file on the home trash's filesystem; anything else goes to its mount's topdir trash (`/tmp/.Trash-$UID`), which the user's Recycle Bin lists. Undoing a copy trashes too. `tests/common/sandbox.rs` (any suite with `mod common;`) sets private XDG data/config/cache/state homes before `main`, inside the temp dir where `tempfile` fixtures live, so both conditions hold; a fixture made with `tempdir_in` on another filesystem would still leak. `common::sandbox::assert_trashed_privately(root)` checks a trash landed privately (`docs/lessons/2022-gpui-tests-trash-topdir.md`). The sandbox does not cover macOS or Windows, which trash through the OS.
- Test modules must not `use gpui_kit::*`, because it shadows `#[test]` and the build fails with a recursion-limit error.
- `.test_support()` makes an element addressable by `window.find(id)`. It needs an `.id()` and must come before `.track_focus()`.
- `TextareaState::set_value` and `set_placeholder` need the `Window`. Subscribe with `cx.subscribe_in` and spawn with `cx.spawn_in` / `update_in` to have one.
- Assert on rendered text by tagging it with `gpui_kit::base::TestTextExt::test_text` and reading `gpui_kit::base::test_support::texts(window)`. A `Textarea` is focused in tests by clicking `("input", entity_id)`.
- Bindings resolve in the deepest key context first, so graph-only commands (F5 fetch, Ctrl+Z undo, Ctrl+Up/Down) bind in a `GitGraph` context on the graph's root and shadow the Workspace's F5/Ctrl+Z only while it has focus.
- A focus handle that is not rendered swallows keys: when the graph replaces the list, focus must go to the graph's handle (`PaneView::focus`), never the list's.
- `InputState::set_value` does not emit `InputEvent::Change`; tests that need a change listener type into the focused input instead.
- gpui-component `PopupMenu` labels are not recorded by `test_support::texts`; tests pick menu items by index (separators count). The file menu's and the toasts' text is recorded (`test_text`), and `WorkspaceView::toasts` lists what is on screen.
- A binding predicate's `!Context` checks the whole focus stack, so `Workspace && !Input` keeps a binding out of every gpui-base text field (`Input` is their key context).
- User keybindings: `KeyBinding::load(keystrokes, action, context_predicate, …)` builds a binding at run time. `cx.clear_key_bindings()` drops every binding, gpui-component's included, so `actions::rebind` keeps the non-`Run` ones (`cx.key_bindings()`) and re-adds them before ours.
- Recording keys: `cx.intercept_keystrokes` runs before binding dispatch, and `cx.stop_propagation()` there stops the action. GPUI still delivers that key to `on_key_down` listeners, so the dialog marks it consumed and its own Escape handling skips it.
- Several windows: settings change in one global; each workspace applies the difference in its `cx.observe_global_in::<AppState>` callback. `window.appearance()` with `observe_window_appearance` resolves the "system" theme.
- `.test_support()` changes the element's type in test builds, so helpers that return `Stateful<Div>` leave it off and callers add it.
- `window.click(id)` fails on an element scrolled out of view; filter long lists in tests before clicking a row.
- Dialogs go through `ui::modal`, not gpui-component's `Dialog` (it forces its own shadow and a fixed width). A confirmation is a `modal::Dialog` spec opened with `modal::open`; the workspace draws the top one in its `confirm` layer, so it needs no exit animation and closes in the same update. `modal::is_open(window, cx)` is the test's question; `WindowExt::has_active_dialog` no longer sees anything. Overlay dialogs (Settings, About, Plugins, ...) take their chrome from `modal::card(id, width, Card::…, tk)`.
- A module that glob-imports `gpui_kit::*` gets gpui's `test` attribute macro: a `#[cfg(test)] mod tests { use super::*; #[test] … }` there recurses ("recursion limit reached while expanding #[test]"). Import the items the tests need by name.
- Toasts are the shell's own layer (`ui/workspace/notices.rs`), stacked bottom-right as in the WebView; code with a `Window` but no workspace dispatches `ShowToast`. gpui-component notifications are no longer used (at their default, top-right, they covered the toolbars and swallowed clicks).
- `uniform_list` items are not hit-testable through `window.find`. Measure the container that holds the list instead (the bin's `bin`).
- Keep text inputs outside the `FILE_LIST` key context (the SCM panel is a sibling of the list, not a child), or Enter also fires OpenSelected.
- `svg()` paints a one-colour alpha mask. Multi-colour icons go through `cx.svg_renderer().render_parsed(..)` into a `RenderImage`, drawn with `img(ImageSource::Custom(..))`, which is told the window's scale factor. Cache by artwork and device pixels (`ui/icons.rs`). usvg cannot read CSS `var()`, so the Material SVGs are rewritten to their fallbacks first.
- GPUI clips to rectangles: a rounded parent does not round its children. The workspace root takes `window_corner_radii`, and the picker footer takes `rounded_b`.
- An `overflow_x_scroll` container turns vertical wheel events sideways unless it also has `.restrict_scroll_to_axis()`. Details needs that, or the wheel scrolls the grid instead of the rows. The reverse holds for a y-only `uniform_list`: GPUI turns a sideways wheel into a vertical scroll unless `list.style().restrict_scroll_to_axis = Some(true)` (`axis_locked` in `ui/pane.rs`; `uniform_list` has no builder method for it).
- gpui-component's `TitleBar` hides its window controls unless `window.window_decorations()` is `Client`, and Hyprland and other tiling compositors grant server-side decorations, so the shell draws its own title row and controls (`ui/window_chrome.rs`). The test platform's minimise, zoom and window move are `unimplemented!()`: tests measure the controls but never click them. On Windows the controls must not handle presses at all (`docs/lessons/2022-gpui-windows-caption-buttons.md`). Tabs inside the bar call `window.prevent_default()` on mouse down, so the press does not start a window move, and `cx.stop_propagation()` on click, so a double click does not maximise. The title bar's row cannot shrink below its content (`flex_shrink_0`), so the tab strip lays its tabs out in an absolutely positioned layer: in flow, the strip's own width fed back into the room it measured and pushed New tab off a narrow window. Window-level key listeners (`on_key_event`) only fire on the focus path, and key bindings run before `capture_key_down`, so Escape during a tab drag goes through `intercept_keystrokes`.
- Mouse events dispatch against the last drawn frame's listeners, without drawing first (only key events draw first). Window-level gesture listeners (`window.on_mouse_event` in a canvas paint) must therefore be registered in every frame and stay idle without a gesture: registered only while a drag exists, they miss a release that arrives before the next frame, leaving a band on screen or a tab press alive. Tests that call `render_frame` between events cannot see this; `tests/ui_marquee.rs` and `tests/ui_tabs.rs` dispatch a press and its release in one update.
- Style an `Input` through refinement: `.appearance(false)` drops the border and fill, `.text_size(..)` sizes the text, and `.px(0).py(0)` removes the padding.
- `PopupMenu` fixes item height near 28px and uses `theme.radius`, and Shift+F10 opens it at its trigger's bottom-left. The file list therefore draws its own menu: a `deferred(anchored())` child of the pane, holding focus in the `PopupMenu` key context to reuse gpui-component's Up/Down/Enter/Escape bindings, and handling `ShowContextMenu` itself to anchor under the cursor row. `ElementExt::on_prepaint` records that row's bounds. `TextView` has no hook for heading colour. Dialogs draw their backdrop with `modal::backdrop` (`Modal.svelte`'s `rgba(0,0,0,.3)`, `.5` in a dark theme).
- GPUI has no letter-spacing, and no element backdrop filter (modal blur).
- GPUI's default line height is 1.618 (phi), not CSS's; the workspace root sets the body's 1.5. A box sized by its text otherwise comes out ~1.6px taller per 13px line.
- A percentage padding resolves against the containing block's width (CSS rules), so `py(relative(0.2))` on a short, wide box can exceed its height and squeeze a child to nothing. Inset with `top(relative(..))`/`bottom(relative(..))` instead, which resolve against height (`docs/lessons/2022-gpui-percentage-padding.md`).
- `Input::h` sizes only multi-line inputs; a single-line `Input` is 32px tall from its size preset. Set its height through the style refinement (`Styled::h(input, ..)`).
- `TextView`'s `markdown_block_parser` / `markdown_block_renderer` hooks hand any mdast block (headings, code) to the shell's own elements (`ui/markdown.rs`).
- Element ids built from tuples (`("picker-item", ix)`) are `NamedInteger`s, so `find_all("picker-item")` does not match them; probe `try_find((name, i))` instead.
- To prove a handler leaves the UI thread, dispatch in one `update_window` and paint in the next without `run_until_parked`. `Window::dispatch_action` is deferred until its update ends, and `TestAppContext::dispatch_action` (like the `run`/`keys` helpers) parks the executor, which runs background tasks too, so a synchronous and an off-thread handler look the same there.
- `on_mouse_move` fires only while its element is hovered. A gesture that must follow the pointer anywhere (the marquee) registers `window.on_mouse_event` listeners for `MouseMoveEvent`/`MouseUpEvent` from a `canvas` paint closure each frame while it runs, in the Capture phase so no child can swallow them.
- `window.content_mask()` read in an element's prepaint is the visible area of every scroller around it; `on_prepaint` plus the mask gives a painted, clipped hit rect (the marquee's `record_hit`).
- Pointer gestures on the release build: `cargo build --release --example capture_pointer`, then run it with `CAPTURE_POINTER="wait:2500;down:900,500;drag:600,255"` (window-logical pixels). The script plays through GPUI's own dispatch, so captures on the hidden output never move the real cursor. `key:ctrl-p` and `type:text` steps go through `Window::dispatch_keystroke`, so keyboard flows need no compositor input either. Let the screenshot wait longer than the script: a capture taken while steps are still pending shows the state before them. Thumbnail and rendition tests and captures need a private `XDG_CACHE_HOME`, or they write to the user's thumbnail cache.
- A window whose last input was a key ignored file drops in stock GPUI: `Window::dispatch_event` switches the input modality to the mouse on `MouseMove`/`MouseDown` but not on `FileDrop` events, and `HitboxId::is_hovered` (which `on_drop` and `drag_over` need) is false under keyboard modality, so a key pressed before or during an OS drag lost the drop (TM review H2, backlog `TM-R1`). The vendored gpui-pre carries the fix (§ Third-party code). Tests drive the platform's real sequence (Entered, Pending, Submit) with no pointer move or press of their own (`ui_terminal::an_os_drop_after_a_key_press_lands_on_every_drop_surface`, `an_os_drop_with_a_key_pressed_mid_drag_lands`, `ui_windows`' OS-drop tests).
- File pickers: `cx.prompt_for_paths` queues on the test platform; answer with `TestAppContext::simulate_path_prompt_response` (`tests/ui_report.rs::pick`). A window's title is `VisualTestContext::from_window(handle, cx).window_title()` (`Window::window_title` is macOS-only). The test platform refuses to hand a drag to the OS, so an OS-promoted drag is simulated by a `FileDrop(Exited)` in the source window before the drop.
- A view's release is not its window's close: anything holding a strong `Entity` (a test fixture, a spawned task) keeps it alive. Work owned by a window (AI requests, the rename box's suggestion through `AppState::ai_owners`) ends on `cx.on_window_closed` as well as `on_release` (`ui::workspace::ai_filter::WindowAi`; `docs/lessons/2022-gpui-window-close-vs-release.md`).
- gpui-component binds Tab (focus traversal) and, in the `PopupMenu` context, Left/Right (`SelectLeft`/`SelectRight`), so `capture_key_down` never sees them: the rename box takes Tab for its suggestion through `cx.intercept_keystrokes`, and the file menu's submenu opens and closes on those actions. A handler that updates the workspace cannot run inside the workspace's own update; plugin contributions run from `window.defer`.
- Advance the fake clock with `cx.executor().advance_clock(..)` to pass debounces (`SUGGEST_DEBOUNCE`, `SEARCH_DEBOUNCE`, the refresh cadence); `background_executor().now()` is that clock, so `Instant` arithmetic in the model stays deterministic.

## Third-party code

`vendor/gpui-pre` is gpui-pre 0.3.15 from crates.io (gpui-kit 0.12.0's default GPUI; Apache-2.0, `vendor/gpui-pre/LICENSE-APACHE`), wired in through `[patch.crates-io]` in `Cargo.toml` and excluded from this workspace. Its `examples/` directory and the `[[example]]` tables naming it are left out; nothing else differs but one patch, in `src/window.rs`'s `Window::dispatch_event`, so that an OS drag counts as pointer input (TM review H2; offer it upstream, then drop the vendored copy):

```diff
             PlatformInput::KeyDown(_) => InputModality::Keyboard,
             PlatformInput::MouseMove(_) | PlatformInput::MouseDown(_) => InputModality::Mouse,
+            PlatformInput::FileDrop(
+                FileDropEvent::Entered { .. }
+                | FileDropEvent::Pending { .. }
+                | FileDropEvent::Submit { .. },
+            ) => InputModality::Mouse,
             PlatformInput::Touch(_) => InputModality::Touch,
```

`vendor/gpui-base` is gpui-base 0.12.0 from crates.io (the input element gpui-kit 0.12.0's `Input` and `Textarea` draw; Apache-2.0, `vendor/gpui-base/LICENSE-APACHE`), wired in and excluded the same way. Its `tests/` and `benches/` directories and the `[[test]]`/`[[bench]]` tables naming them are left out; the unpatched copy was built and the rename tests run before the patch. The patch (each hunk marked `explorer-gpui patch`) is in `src/input/base/state.rs`, `base/element.rs`, `editor/display_map/text_wrapper.rs`, `display_map.rs` and `wrap_map.rs`; offer it upstream, then drop the vendored copy:
- `InputBaseState::set_row_align(Option<TextAlign>)`: a text area's rows take one alignment instead of each paragraph's reading edge (`.tile-rename { text-align: center }`, `RN-R1`). Each wrapped row is aligned by its own width, a centred row without the break space that ends it (CSS hangs it); the caret, selections and clicks already go through the same `LineLayout::row_x`. `set_text_align` stays one-line only, as upstream.
- `InputBaseState::set_placeholder_color(Option<Hsla>)` and `placeholder_paint_color()` (what the element paints it in): the placeholder's colour (`::placeholder`, `KIT-A-R2`). gpui-component's `Input` projects its theme's muted colour onto the editor style every frame, so that cannot carry a field's own.
- `InputBaseState::press(&MouseDownEvent)`: a press that the shell's own frame around the editor took (the rename box's edge and padding, the `<textarea>`'s own in the WebView), handled as the editor's own press at the given position, which the caller moves inside the text area (`TXT-R2`). The editor's mouse-down handler is private and its hitbox is only its content area.
- `InputBaseState::set_hanging_spaces(bool)` (with `DisplayMap`/`WrapMap`/`TextWrapper::set_hanging_spaces` and `measured_wrap_ranges_hanging` in `editor/display_map/`): spaces and tabs before a soft-wrap break do not count toward the row's width, as CSS's `white-space: pre-wrap` hangs them (`TXT-R1`). Off by default, so only the Tiles rename editor wraps differently from upstream; lines carrying inline elements still go through gpui-pre's `LineWrapper`, unchanged.
