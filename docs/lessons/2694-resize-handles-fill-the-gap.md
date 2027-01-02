# A gap between panels is the resize handle, all of it (#2694)

**Symptom:** Frame's split divider was hard to grab, and the sidebar's resize line lit
up at the sidebar's edge, which nothing in that layout marks, and not in the gap.

**Cause:** the handles kept sizes made for panels that touch. The UI kit's strip is
fixed at 9px, whatever the gutter or the zoom; the preview's and the terminal's strips
reached 4px and 0px out of their panels; and Frame drew Default's line on the panel's
edge. The WebView had `max(--resize-hit, --pane-divider-size)` and nobody ported it.

**Fix:** the strip's reach comes from the layout's tokens (`layout::split_reach`,
`layout::edge_reach`), and Frame uses Floating Islands' grip in the gap's middle.

**Rules:**

- A layout that sets panels apart sets `--resize-outward` to its gap and a grip, never
  a line.
- A handle drawn inside a clipping panel cannot be grabbed outside it. Lay the strip
  over the panel from its dock (`resize_strip`, preview and terminal), `deferred`, or
  a neighbour drawn later covers the grip and takes the press too. Popovers that may
  cross a panel's edge then need `with_priority(1)`.
- Start a drag from the dock's whole size. The preview's inner frame leaves out Frame's
  title row, so a top or bottom preview jumped by 38px.
- A wider strip shows any jump to the pointer, so a drag must keep the grab offset.
- Test both ends of the gap, at 100% and at another zoom
  (`chrome::the_whole_gap_between_two_panels_resizes_them`).
