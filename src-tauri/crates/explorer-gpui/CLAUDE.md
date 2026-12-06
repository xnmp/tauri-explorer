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

## Use the shared backend, do not reimplement it

Filesystem mutations, trash and Recycle Bin, removal, recovery, drives,
recents, launching files, search and git belong to `explorer-platform` or
`explorer-core`. If the code you need is still Tauri-coupled, extract it
there in a `dev` PR (#2023). Do not write a private `std::fs` version here.
The audit traced the shell's worst defects to exactly such reimplementations
in `model/fs_ops.rs`.

## Visual polish

Match the WebView's look as well as its behaviour. `docs/gpui-polish-spec.md`
holds measured values with source citations. Check every visible change on
the release binary (README § Run it). The side-by-side gallery is
`screenshots/feat/gpui-migration/gallery.html`. Headless tests have missed
real layout bugs: rows sized to their content instead of spanning the list.
For any list, table or form, include a bounds assertion that rows span their
container and columns line up.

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

## Tests

- Write repro tests first and assert user-visible outcomes.
- Verify each fix by reverting it and watching its test fail.
- Use real temp dirs and real git repos. Never mock git.
- Fixtures go through the `ManualWatcher` and recording-launcher seams in
  `ui/app_state.rs`.
- The README lists the GPUI test gotchas.
