# Opening a Tiles peek moved the row it was opened from

A recording showed the first row jumping up and every column shifting left when
one of its folders was peeked. Three causes, all from the panel's height
reaching things it should not:

- **The scrollbar's gutter came out of the columns.** The panel made the grid
  overflow, so the grid was laid out again 8px narrower. Now only the plain
  rows' own overflow narrows it (`PaneView::tile_row_width`). The bar a panel
  brings stands in the grid's 8px padding; the 8px more that a 3D-edges bar
  needs is always kept clear.
- **A stale scroll offset.** That width change made `same_grid` false, so the
  anchor was skipped and the panel layout drew at the previous peek's offset. A
  small panel that fitted jumped too. With one width there is one grid.
- **The reveal.** A panel could take 70% of the viewport, which with its row did
  not fit a short pane. `height_bounds` now leaves room for the row.

The plain grid and the panel layout also place cells by one rule (`tile_cell`):
flex against absolute boxes differed by half a pixel.

What must still move glides for 150ms (`tile_anchor::Glide`). The new layout and
scroll offset apply at once and each row is drawn displaced by a shrinking
amount, so there is no scroll to animate, no ghost, and the wheel works during
it. The earlier port of the WebView's motion (removed 2026-12-22, `FP-R3`) mixed
whole geometries and scrolled every frame.

- A glide belongs to the folder it ran in: one left mid-glide for a folder of as
  many rows drew that folder displaced.
- Compare tile bounds exactly (`assert_eq!`) in a "does not move" test. A
  tolerance hides the half pixel.
