# #2598: the large card loaded its picture again each time

With the preview pane hidden, closing the card hid the preview, and a hidden
preview forgot every picture. The card also made the docked pane's rendition of
a picture before it showed the original it needs.

**Fix.** Hidden, the preview keeps its last few pictures (`HIDDEN` in
`preview_image_cache.rs`), and a load for the card asks for the original alone
(`PreviewView::is_large`: `modal` is set before `fullscreen`). A preview that goes
with its window now lets go of what it remembered.
