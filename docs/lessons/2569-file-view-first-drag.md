# #2569 — The first drag after opening or closing a group selected nothing

**Symptom.** In a plugin file view, the first drag on empty background after a
press on a tile's count badge, caret, hover action or reference dot drew no
selection box. The second drag worked.

**Cause.** `PaneView::press_claimed` is how a child tells the pane's background
to skip the press that is bubbling up to it. The background's handler takes the
mark, so it lasts for one press. These controls set the mark and also stopped
the press (`own_press`, `cx.stop_propagation()`), so the background never took
it, and the mark was still there for the next press.

**Fix.** The controls only stop the press.

**Rule.** Claim a press or stop it, never both: a mark that only a later handler
clears must not be set by a handler that keeps the event from it.

Test: `the_first_drag_after_a_tiles_control_draws_the_band` in
`tests/ui/plugin_file_view.rs`.
