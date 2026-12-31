# #2644: fullscreen transitions from the large preview card dropped focus

`WorkspaceView` wraps the preview in `preview::large_card` while `PreviewView::is_card()` is
true and mounts it directly on `#preview-overlay` when `fill_window()` expands it to fill the
window. Adding or removing the `#preview-card` wrapper changes the `ElementId` path of every
descendant, which drops `ElementState`-owned focus handles (such as `preview-fullscreen-exit`)
and leaves the window focused on a dead `FocusId`. Because neither `fill_window` nor
`step_back` called `self.focus.focus(window, cx)`, `PreviewView::key_down` stopped receiving
`Escape` and the card's toggle shortcut.

**Fix.** `fill_window` and `step_back` in `src-tauri/crates/explorer-gpui/src/ui/preview/card.rs`
both focus `self.focus`, matching `set_fullscreen(true)`.

**Lesson.** Any state transition that changes a view's wrapper hierarchy in GPUI invalidates
descendant `ElementState` focus handles; re-focus the view's own `FocusHandle` on the
transition.
