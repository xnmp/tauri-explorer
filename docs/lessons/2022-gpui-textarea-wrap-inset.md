# GPUI multi-line editor: its own inset, its wrap reserve, and a frame-late row count (#2022)

The native shell's Tiles rename box (batch RN) sized itself as the WebView's
`autoSizeRename` does: the measured draft plus the box's padding and border
plus 8px to spare. Its text still broke inside words ("h.pn" / "g"), a stray
scrollbar thumb showed, and the box jumped sideways as the user typed.
Three things the kit does that the box did not account for:

- **The kit's multi-line editor (`Textarea`) insets its text by its own
  padding** (`Size::input_px()`: 10px each side at the default size, 4px at
  `xsmall`; `input_py()` down) and **wraps 10px short of its right edge**
  (`gpui-base` `RIGHT_MARGIN`). An editor as wide as the box's content wraps
  about 30px before the text reaches the box's edge. Its text also takes
  `input_text_size` (14px at the default size) and a 1.25rem line unless the
  `Textarea` itself is given `text_size` and `line_height`; a parent's text
  style does not reach it.
- **A new wrap width's row count lands a frame late** when the editor grows
  with `auto_grow` (`gpui-base` `element.rs`: "an auto-growing field takes the
  new count on the next"). An edit rewraps at once, but only at the cached
  wrap width. A box whose width follows the draft changes the wrap width on
  every keystroke, so for one frame the text is wrapped for the old width
  and the box is sized for the old row count: a line too many or too few,
  and the editor's scrollbar thumb when the text overflows.
- **A deferred element placed from a value its anchor measured in the
  previous frame draws one frame at the old place** (the rule in
  `2022-gpui-preview-stale-measurement.md`). The box read its left offset at
  render time from a cell the anchor set in prepaint, then called
  `window.refresh()`.

The rules:

- Give a wrapping editor a wrap width that does not change while typing:
  lay it out at the widest box's inner width, plus the editor's inset on
  both sides and its wrap reserve, pulled left by its inset. A narrower box
  around it shows nothing past its edge because the text only reaches that
  width once the box is at its widest (`ui/pane/edit_field.rs`
  `FieldLook::Wrapped`).
- Place a floating element from this frame's layout. A `canvas` drawn after
  the list is prepainted after it, so the bounds the anchor sets in its
  `on_prepaint` are current when the canvas lays the box out and places it
  (`PaneView::editor_anchor`, `editor_layer`, `place_editor` in
  `ui/pane.rs`), never a style value read at render. The same layer keeps
  the box alive, clipped away, while its row is not drawn.
- Derive sizes from the field's text where the frame is drawn, not from a
  value cached on its change event.
- Test what the user sees on the keystroke's own frame. The test platform
  draws dirty windows until they settle at every effect flush, so a box that
  corrects itself a frame later passes a bounds check. Record the first
  frame that drew each draft and compare it with where the box settles
  (`PaneView::rename_box_first_drawn`, `tests/ui_file_views.rs`
  `type_one_frame`).

`a_tiles_rename_box_holds_still_on_every_keystroke` fails with the editor at
its default inset (it wraps `hylian-crest.png` on opening), with the
previous-frame placement (the first frame of each keystroke is off centre)
and with a wrap width that follows the box (a frame one line too tall at
150%). `a_long_tiles_rename_wraps_between_words` fails with the old row
cap of 12 and with the default inset.
