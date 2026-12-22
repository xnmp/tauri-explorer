# GPUI: lay out in design pixels, and check layouts as invariants (#2022)

A narrow pane of a wallpaper folder in Tiles drew a grid wider than the
pane: tiles cut off on the right, mid-label. `PaneView::tile_columns`
computed the column count from the pane's measured width in window pixels
against `gridMinWidth` in design pixels, with the zoom hard-coded to 1
(`let scale = 1.0`, a placeholder from the first shell commit). Tiles were
then drawn at `tk.px(min_width)`, which is zoomed. At 150% a 280px pane got
two 126px columns (plus padding) in 280px. Even at 100% the count ignored
the scrollbar gutter, and each tile kept the fixed minimum width instead of
sharing the row, so the grid never filled the pane as the WebView's
`repeat(n, minmax(0, 1fr))` does.

The same unit mix was everywhere a layout model met the measured viewport:

- List's column flow took its rows per column from the unzoomed height, so
  at 150% the last rows ran out of the pane under the horizontal bar.
- Tiles with Folder Peek panels built the panel model from window pixels
  and compared window-pixel scroll offsets with design-pixel row offsets,
  so rows overlapped at any zoom but 100%. The model's tile height also
  left out the tile's 3px selection underline, which the WebView's
  `rowHeight` counts.
- Details wider than its pane padded its row list above the horizontal bar,
  but a uniform list clips to its padding box, so rows scrolled past the
  bottom still painted under the bar.
- A stretched tile kept its folder caret at the minimum width's icon
  corner, not its own (`left: calc(50% + icon / 2 - 14px)`).

Fix: `PaneView::design_viewport` divides the zoom out of the measured size;
every layout model works in design pixels and converts scroll offsets both
ways. `domain::tile_grid` ports `autoFillColumns` over the pane's width (not
the scrollport's, so the scrollbar never reflows the grid), and tiles are
`flex_1` tracks; panels take the row less the gutter while the grid scrolls.
Details rows sit in a clipping port whose margin, not padding, reserves the
bar.

## Why per-item tests missed it

Every earlier layout test asserted one element in one configuration: this
tile is 108px at Medium, this row spans the list at 100% in a 1200px
window. None ran at 150%, in a 280px pane, with a scrollbar showing, or with
a peek open at 50%, and the bugs lived only there. A green per-item test was
evidence about its own configuration and nothing else.

`tests/common/layout.rs` now states what must hold everywhere (items inside
their content and containers, no overlaps, rows and tracks filling their
box, nothing under a shown scrollbar, text inside its cell) and checks it on
the drawn frame. `tests/ui_layout_invariants.rs` runs it across views,
peeks, widths, zooms, the preview, one and two panes and four fixtures. It
found all five bugs above on its first run.

Rule: a new surface gets an invariant check across the configurations it
can meet, not a bounds assert in the one the author looked at. Never compare
a measured window size or scroll offset with a design constant without
dividing out the zoom.

Tests: `tiles_fit_a_narrow_pane_at_every_zoom`,
`a_stretched_tile_keeps_its_caret_on_the_icon`,
`list_columns_fit_the_pane_height_at_every_zoom`,
`tile_panels_lay_out_without_overlap_at_every_zoom` and
`details_rows_stop_above_the_sideways_scrollbar`, each verified failing with
its fix reverted; `every_pane_layout_holds_its_invariants` is the sweep.
