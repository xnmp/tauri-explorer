# A drag payload is built for every drawn row (#2297)

- `on_drag` takes its payload when the row is drawn, not when a drag starts.
  Putting the selected paths in it costs rows × selection on every frame:
  seconds, with a large folder selected. Payloads hold an empty cell that the
  drag-start callback fills.
- Look for the same shape in anything a frame asks of the whole folder.
  `has_media_entries` re-read the listing each frame; it is kept until the
  listing changes.
- The regression test compares a selected frame with an unselected one on the
  same machine, so a slow CI runner does not fail it.
