# #1944 — Square shadow wedges at split-pane island corners

A rounded island's outer `box-shadow` is invisible along a clip that sits
exactly on its edges, but not at its corners: between the curve and the
clip's square corner there is a wedge where the shadow still paints, cut off
at a hard edge. Floating Islands split panes showed it at every corner (grey,
or accent on the active pane) because `.pane-frame` (#1703) clipped with
`overflow: hidden` at the pane's own box, and the split container
(`[data-region="panes"][data-split]`) scrolls, so it clips too, with its
radius forced to 0.

- `.pane-frame` does not clip. The pane clips its own content and the
  creation motion clips frames spatially with `clip-path` (#1703 lesson),
  which only applies while it runs.
- The islands split container keeps `--layout-radius`, so its scroll clip
  rounds the outer corners instead of leaving the wedge.

Any ancestor clip that coincides with a rounded, shadowed island must either
sit outside the shadow's reach or share the island's radius. Regression:
`e2e/layout-themes.spec.ts` samples the gutter and an outer corner's pixels.
