# GPUI tab fillets: a hole must be transparent, and the scroller clips (#2022)

Two tab-strip bugs, both already fixed once in the WebView (#235, #1734):

- **The last tab had no right foot.** The tab scroller (`overflow_x_scroll`)
  clips at its own box. While the strip fit, that box ended exactly at the
  last tab's right edge, so the active last tab's right foot, which hangs
  14px outside it, was clipped away; only its left foot showed. The WebView
  pads its viewport by `TAB_BLEED` and cancels the padding with a negative
  margin. GPUI does the same while the strip fits (`Geometry::overhang`:
  15px more width and right padding, `mr(-15px)`, so "+" does not move). An
  overflowing strip already keeps the foot in the scroll extent's `trail`.
- **Hovering a neighbour of the active tab showed a dark square.** GPUI has
  no masks, so a foot was drawn as a square of the tab's fill with an
  *opaque* circle in the strip's colour on top. At rest that reads as a hole,
  but the circle is drawn after the neighbour's hover pill, so it painted
  the strip's near-black shade over the pill's corner. A concave shape must
  leave its hole transparent: the foot now paints its fill as the border of
  a quad centred on the corner (border 15, outer radius 29, leaving an inner
  radius of exactly 14), plus a stroke-only ring. The pill also keeps 10px
  clear beside the active tab, as in the WebView.

Rule: never fake a hole by painting the background colour over it. Anything
that can appear beneath it later (hover pills, selection, a theme with a
translucent strip) shows the fake.

Testing paint, not elements: `tests/ui_tabs.rs` reads `Window::painted_quads`
(test-support) and resolves the topmost quad at a point with a small model of
GPUI's quad shader (rounded corners, border band, content mask). GPUI splits
a rounded or bordered quad into an interior and edge strips, each masked to
its part, so test membership against every piece of an element, not the
first quad with its colour. `every_active_tab_stands_on_both_feet` and
`hovering_an_inactive_tab_shows_only_its_pill` fail with either fix reverted.
