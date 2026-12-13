# Native GPUI shell rules (#2022)

This crate lives only on `feat/gpui-migration`. Never merge it to `dev`, never
release it, and never open a PR for it until the user has tested it. Backend
extractions it needs land on `dev` separately, through
`crates/explorer-platform` (#2023).

## Scar tissue: read before porting

The WebView app holds years of bug fixes. Before you port a feature or change
behaviour here:

1. Filter `docs/gpui-lessons-index.tsv` by the feature column, or by the
   trigger words for what you are changing. It is a one-line index of every
   lesson, fix commit and path-scoped rule.
2. Open the matching rows in `docs/gpui-scar-tissue-ledger.md`. Its "Read
   before porting <feature>" section lists them by feature. Then read the
   source lesson or commit for each row that applies.
3. Rows may or may not apply. Judge each one, and do not anchor on one that
   does not fit.
4. When you port a RULE row, update its status in both files.
   - HONOURED-TESTED must name a test that fails when the rule is broken.
     Check that by reverting the code that honours it.
   - Fix any VIOLATED row you touch, writing its failing test first.

## Code map

Do not update `docs/code-map/` for this crate: `validate.py --coverage` skips it, and this file, the README and `docs/gpui-parity-backlog.md` are its map.

## Use the shared backend, do not reimplement it

Filesystem mutations, trash and Recycle Bin, removal, recovery, drives,
recents, launching files, search and git belong to `explorer-platform` or
`explorer-core`. If the code you need is still Tauri-coupled, extract it
there in a `dev` PR (#2023). Do not write a private `std::fs` version here.
The audit traced the shell's worst defects to exactly such reimplementations
in `model/fs_ops.rs`.

## Plugins and AI (ADR 0033)

The shell hosts plugins as data: contributions go through
`domain::contributions` and are drawn natively; package JavaScript is never
run and no web view is embedded. AI features call the host text service
through `AppState::ai` (`model::ai::TextService`), never a provider or the
Gemini CLI directly. Every AI request names its window's caller and an
owner check that trips when that window closes. API keys travel only as
`model::ai::Secret` from their masked field to the service (the AI
credential store, or for Nano Banana and Upscale the plugin storage the
WebView shares, read again at each job start; AI Rename's and AI
Organize's Gemini rows write that storage for the WebView only): never keep one in shell
state, log or render it. Image jobs start through `AppState::image_jobs`,
their keys come from `AppState::plugin_keys` (also the shared
`plugin.<id>.json` documents, AI Columns' among them) and package jobs from
`AppState::package_jobs`; folder-agent jobs (AI Columns) go through
`TextService::run_agent` with the window's `agent_caller`; tests install fakes (`tests/ui_image_jobs.rs`). Tests use `tests/common/ai.rs`'s scripted service and
`model::plugins::Memory`; nothing may touch the user's plugin profile or
keyring.

## Visual polish

Match the WebView's look as well as its behaviour. `docs/gpui-polish-spec.md`
holds measured values with source citations. Check every visible change on
the release binary (README § Run it). The side-by-side gallery is
`screenshots/feat/gpui-migration/gallery.html`. Headless tests have missed
real layout bugs: rows sized to their content instead of spanning the list.
For any list, table or form, include a bounds assertion that rows span their
container and columns line up.

## Layout themes

Layouts are data (README § Layout themes). Never branch a view on a layout
id or base: read the region's box from `ui::layout::tokens(window, cx)`
and draw it, and put new values in `domain::layout::LayoutTokens`,
resolved from the WebView's stylesheet in `LayoutTokens::resolve`. A
declaration that a Svelte component makes and a layout overrides goes in
`COMPONENT` with its source file; nothing else is native. Island panels go
through `ui::layout::panel` (GPUI paints inset shadows from the border box
and cannot clip children to rounded corners, so children must not paint
opaque fills into an island's corners: take the fill from the island or
round to its inner radius, and draw resize handles with
`ui::layout::edge_handle`/`split_handle`, never the kit's hairline;
`tests/ui_layouts.rs` checks all four corners of every island). To add
a layout: its stylesheet in `src/lib/layouts/`, a `Base` variant, a golden
test in `domain::layout`, a geometry scene in `scripts/parity/scenes.py`,
and a `compare.py --geometry` run. Lesson: `docs/lessons/2022-gpui-layout-tokens.md`.

## Layout invariants

Every new or changed surface (a list, grid, panel, form, dialog) gets a
layout-invariant check, not just per-item bounds asserts: build its
`Surface` with `tests/common/layout.rs` (`collect` for any scope,
`pane_surface` for a file-list pane) and run `assert_clean` across the
widths, zooms and fixtures it can meet. File-list changes must keep
`tests/ui_layout_invariants.rs` green; add a sweep axis there when a new
setting changes layout. Lay out in design pixels: divide measured window
sizes and scroll offsets by the zoom (`PaneView::design_viewport`) before
comparing them with design constants. README § Layout invariants has the
API.

## Visual parity harness

Batch branches do not edit the global summary counts; the coordinator runs `scripts/recount_parity.py --write` after each merge.

`scripts/parity/run.sh` captures the WebView app and this shell in the same
states (views, Miller, Folder Peek, previews, fullscreen, palette, Quick Open,
context menu, settings, cheatsheet, SCM, git graph, terminal, narrow
windows) on a private headless cage, and writes a pixel-diff report to
`target-parity/reports/<timestamp>/report.html` (gitignored). Rerun it
(`--no-build` reuses `target-parity/`, `--only a,b` reruns scenes,
`--compare-to <scores.json>` prints the per-scene delta) to check a visual
fix against the WebView; commit only `--summary-to`'s `scores.json` and
`findings.json`, never the images. A capture whose theme differs from the
user's `settings.json` fails its scene; the theme is whatever that file names
now (rule 3's "Everforest dark" was true when the rules were written; it was
flexoki-light on 2026-12-07). `scripts/parity/README.md` explains the
scenes, inputs and outputs. Never weaken these safety rules; earlier capture
runs leaked windows onto the user's screen three times:

1. **Never use the user's Hyprland session.**
   - Every process you start gets an environment with `WAYLAND_DISPLAY`, `DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE`, `HYPRLAND_CMD`, `XDG_SESSION_TYPE`, `DBUS_SESSION_BUS_ADDRESS` and `XDG_CURRENT_DESKTOP` all unset. Use `env -i` with a minimal allow-list (`PATH`, `HOME`, `LANG`, `USER`, plus what you set explicitly), or explicit `env -u …`.
   - Never run `hyprctl` except in the read-only monitor in rule 4.
2. **Private compositor.**
   - Run `cage` with `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1`, and `WLR_RENDERER=pixman` if needed.
   - Give it its own `XDG_RUNTIME_DIR` (a fresh `mktemp -d` with mode 0700).
   - The headless backend has no outputs on the real display. Because `WAYLAND_DISPLAY` is unset, wlroots cannot autodetect a nested Wayland backend. Set `WLR_HEADLESS_OUTPUTS=1` and size the output to 1920x1080 (`wlr-randr` is not installed, so use cage's or wlroots' environment options, or `-s`).
   - Apps inside it get `WAYLAND_DISPLAY=<cage socket>` and `XDG_RUNTIME_DIR=<private dir>`. Disable Xwayland in cage, or make sure no `DISPLAY` leaks.
3. **Private D-Bus and config.**
   - Launch every app under `dbus-run-session`. The Tauri app's single-instance plugin uses the session bus; without a private bus it could forward to the user's running instance and open a window in their session.
   - Private `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` under a temp dir.
   - Copy the user's `~/.config/tauri-explorer/settings.json` (Everforest dark, `premiumTheme: true`) and their `themes/`/`layouts/` dirs, if present, into that private config. Never write to the real `~/.config`, `~/.local/share`, or the user's recovery storage.
   - Put stub `xdg-open`, `gio`, `gtk-launch`, `$EDITOR` and `$VISUAL` (scripts that log and exit 0) first on `PATH`.
4. **Leak monitor.**
   - Before anything starts, record the user's Hyprland client list with `hyprctl clients -j` (the one allowed read-only call, run with the user's real environment).
   - Run a background loop that rechecks it every second during the whole run. If any client appears whose PID belongs to your process tree, or whose class is `tauri-explorer-gpui`, `tauri-explorer`, `tauri-pr*` or `cage`, or whose title contains your fixture names, kill your process tree by PID immediately and abort.
   - The user's own `tauri-explorer` window, already present, is the baseline. Never touch it.
5. **Process hygiene.** Kill only PIDs you started, including the WebView's `--te-wayland-clipboard-owner-v1` helper child. Never `pkill -f` or `killall`. When done, remove the temp dirs.
6. **Before the real run, do a dry run with a trivial client** (for example a `foot` terminal if installed, or the GPUI binary itself) for 5 seconds, with the leak monitor on. Confirm with `grim` against the private socket that a capture works, and that the user's Hyprland client list is unchanged.

Gotchas the harness already handles: the release Tauri binary forks and
`setsid`s at start (children are tracked by environment tokens, not only
ancestry); a fresh WebView pane ignores `viewMode` from settings, so views
are switched through the palette; wtype needs a pause before its first key;
pointer clicks need a pause after the move. The output is sized by
`parityctl mode`, since wlroots' headless outputs start at 1280x720.
The cage has no input devices of its own: a one-shot `wtype` or
`parityctl pointer` exiting used to drop the seat's keyboard or pointer,
leaving GPUI's window inactive (no caret) and deaf to motion until a new
enter, so `parityctl hold` keeps one keyboard and one pointer per scene
(parked on the bottom-right pixel) and the final capture keeps a blinking
caret's drawn phase (TILES-R1). Both apps run in a `bwrap` mount namespace
that hides the user's home, the real `/tmp` and every user mount, because
trash discovery walks every mount (HARNESS-T1); a jail that does not hold
aborts the run.

## Tests

- Write repro tests first and assert user-visible outcomes.
- Verify each fix by reverting it and watching its test fail.
- Use real temp dirs and real git repos. Never mock git.
- Fixtures go through the `ManualWatcher` and recording-launcher seams in
  `ui/app_state.rs`.
- Every suite that can trash, delete or write user data includes
  `tests/common` (`mod common;`): its sandbox sets private XDG homes before
  `main`, in the temp dir where `tempfile` makes fixtures, so trash lands in
  the private home trash. Never make a fixture on another filesystem
  (`tempdir_in` elsewhere) in such a suite, and call
  `common::sandbox::assert_trashed_privately` after a trash
  (`docs/lessons/2022-gpui-tests-trash-topdir.md`).
- The README lists the GPUI test gotchas.
