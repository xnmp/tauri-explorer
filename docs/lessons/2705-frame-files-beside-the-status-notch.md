# An opening's corner notch is not a band (#2705)

**Symptom:** in Frame the files stopped at the top of the status bar's notch across the
whole pane, cutting icons in half beside it and leaving the corner empty.

**Cause:** the opening padded its content by the notch's height over the full width.

**Fix:** the files fill the opening and the frame drawn over them hides what is under the
notch. The notch's height joins the paste icon's in `PaneView::end_room`, the room the
lists already scroll past their end and keep the cursor above.

**Rules:**

- Anything that covers a list's bottom corner adds to `end_room`. Do not pad the list.
- Bars at that edge end at the notch: `PaneView::with_vertical` for a vertical one,
  `PaneCutout::status_width` for a horizontal one.
- List's columns fill the height and have no end to scroll past, so they stop above it.
