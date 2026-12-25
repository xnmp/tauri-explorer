# A scrollbar that is chosen from the last frame's sizes needs one more frame

**Issue:** #2403. **Area:** `explorer-gpui`, `ui::scrollbar`.

## Symptom

A long Markdown file in the preview had a bare thumb: no track, no arrow
buttons (Bevel) and text running under the bar, until something else redrew
the pane. With the pointer over the preview it looked right, because hover
redraws.

## Cause

`scrollbar::shows` reads the scroll handle, which holds what the *last* layout
measured. The strip, the arrows and the content's padding are chosen from it
while rendering, so the frame in which the content first overflows draws
without them, and nothing asked for another. The thumb is painted by the kit
after layout, so it did appear.

## Fix

`scrollbar::Overlay` checks again in `on_prepaint`, after its scroller is laid
out, and calls `ui::redraw_after_frame` if the bar it left out is needed.

Only a *missing* bar asks. The room a bar takes can narrow the content until it
fits (a picture as wide as the pane), and correcting that way too would swap
between the two for ever.

## Test

`layouts::a_bar_shows_as_soon_as_its_content_is_measured`. It keeps the pointer
off the scroller and counts frame callbacks, since the usual `settle` renders
extra frames and would hide the fault. It also asserts that the frames end.
