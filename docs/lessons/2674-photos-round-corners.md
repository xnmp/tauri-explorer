# #2674 — Image view: photos crossed the pane's round corners

- **Symptom:** On Floating Islands a scrolled photo's square corner stuck out past the pane's rounded one.
- **Root cause:** GPUI clips to rectangles, and the photos' scroller reached the pane's top and bottom edges.
- **Fix:** The scroller stops where the corner has curved clear of the photos' side margin (`corner_rise`): a few pixels on a round layout, none on a square one.
- **Regression test:** None automated: it is a paint overlap, checked in off-screen renders.
