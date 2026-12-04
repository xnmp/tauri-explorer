# #2005 — Split panes shrink to fit; the workspace never scrolls

**Symptom.** Three split panes in an ~806 CSS px window (1129px at 140% zoom)
needed 3 × 240px plus dividers. `.pane-container` overflowed and scrolled:
a horizontal scrollbar sat under every pane. Under Floating Islands the scroll
container also clipped each split island's shadow at its own top and bottom
edges. Where the clipped shadow stopped, the gaps between panes changed colour
in a hard step, and the inner corners got a dark, square-cut wedge. #1944 had
already rounded the container to hide the outer-corner wedges.

**Decision.** Panes shrink to fit, as in Ghostty, tmux and most split-pane
apps. This supersedes the workspace scrolling that #975, #1061 and #1983 built
around: the activation reveal (`revealPane`, `createActivationReveal`) and the
canvas `min-width`/`min-height` are gone.

**How.**
- `paneGeometryFromMinima` uses the viewport as the canvas. Pane minima are
  soft. A split too short for both children's minima scales only their pane
  widths; dividers keep their full size, so nested panes shrink exactly like
  their siblings. At the threshold the scale is 1, so a shrinking window moves
  every pane continuously.
- `SplitGeometry.firstMin`/`secondMin` are those effective minima.
  Presentation hands them to the CSS split children (`--split-min`), so flex
  places each divider where the domain places the panes.
- `.pane-container` is `overflow: clip`, not a scroll container. In a
  Floating Islands split it is `overflow: visible`, and so is `.pane-layout`,
  so the islands' shadows run to the window edge like the sidebar's. Neither
  is a scroll container, so stale absolute bounds during a resize still cannot
  add gutters (#1703).
- Inline panels (Miller columns, SCM) used to widen the pane's minimum and
  scroll the workspace. Now they flex-shrink, and `domain/inline-panels.ts`
  fixes the order in which a narrow pane gives way:
  1. Panels keep their preference while the main view (file list or Git
     graph) keeps min(240px, half).
  2. Panels shrink to their own minimums (Miller 120, SCM 200).
  3. The main view gives way to its reserve, min(96px, half).
  4. Panels go below their minimums, in proportion to them.
  ExplorerPane renders the order as CSS minimums from custom properties, so
  it holds within the resize's own layout pass. Below 200px an SCM row's
  hover actions cover its middle: a click there landed on Discard. That is
  why the panels' minimums outrank the main view's 240px.
- A squeezed panel renders below its width preference. A resize drag starts
  from the rendered size (`ScalarResize.start(client, scale, rendered)`), or
  the handle sat in a dead zone until the preference fell below it. The
  preference's minimum still bounds the drag.
- VirtualList windowed from its `scrollTop` state, which follows scroll
  events a frame late. When a one-column tile grid widened, the row count
  shrank and the browser clamped the real offset at once, so the first frame
  rendered rows that were not on screen. Panes can now be one tile column
  wide, which exposed this. The window now uses `reachableScrollTop` (clamped
  to the content's scroll range).
- Soft Cards set `overflow: hidden` on the panes region, which made it a
  scroll container again (layout sheets load after component CSS). It is
  `clip` now.

**Gotcha.** Scaling a nested subtree's whole minimum also scales the dividers
inside it, so nested panes came out about 1.6px narrower than their siblings.
`dividerExtents` separates the fixed divider extent from the pane extent.

**Tests.** `tests/domain/pane-viewport.test.ts`: fit, no overlap, continuity
across the threshold, proportional shrink with inline widths, and presentation
minima agreeing with flex. `e2e/pane-viewport.spec.ts`: "split panes shrink to
fit a narrow window without a workspace scrollbar" in Default and Floating
Islands, and the dense-layout frame samplers now also assert that no pane
leaves the workspace.
