# #2011 — Preview containment asserted a pane floor #2005 removed

**Symptom.** After #2006 (split panes shrink to fit) dev-push CI went red on
WebKit only: `preview-containment.spec.ts` "minimum right dock at 150% in a
narrow window" reported both file lists at 61.67 CSS px, below the spec's
96px "usable width". Chromium passed at ~132px; the #2006 PR run passed only
on retry.

**Cause.** The check assumed every pane keeps a usable file list. That held
while the workspace scrolled and panes kept their minimums. #2005 made pane
minimums soft: an 800px window at 150% zoom is 533 CSS px, and beside the
sidebar and a 160px preview a pane may be narrower than 96 CSS px. Engine
differences (font metrics, zoomed-rect model) decide which side of 96 it lands.

**Fix.** Assert the contract the layout defines instead of a window-independent
number: within its pane row, a file list keeps min(96, row) alone and
min(96, half the row) beside inline panels (`domain/inline-panels.ts`). The
check compares rects from the same engine, so it holds under either WebKit's
or Chromium's zoomed-rect model, and on failure it reports the row, siblings,
panes, sidebar and preview widths.

**Lesson.** When a layout decision changes what is guaranteed (hard → soft
minima), grep the browser specs for absolute size floors that encoded the old
guarantee; WebKit-only CI shards are where they surface first.
