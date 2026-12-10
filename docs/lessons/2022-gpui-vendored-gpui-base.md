# Patching the GPUI input element: vendor gpui-base, not gpui-component (#2022)

Batch TXT needed two things gpui-kit 0.12.0's text inputs could not do: centre
a text area's rows (`.tile-rename { text-align: center }`, `RN-R1`) and give a
field its own placeholder colour (`::placeholder`, `KIT-A-R2`). Gotchas:

- **The input element lives in `gpui-base`, not `gpui-component`.**
  `gpui_kit::component::input::{InputState, TextareaState}` are re-exports of
  `gpui_base::input::InputBaseState<M>`; drawing, wrapping, caret and hit
  testing are `gpui-base/src/input/base/element.rs` and
  `editor/display_map/text_wrapper.rs`. Vendor that crate
  (`vendor/gpui-base`, `[patch.crates-io]`, README § Third-party code).
- **Alignment already had one seam for every path.** `LineLayout::row_x` is
  where a wrapped row starts; painting, `position_for_index` (caret,
  selections, `range_to_bounds`) and `closest_index_for_position` (clicks) all
  go through it. Set `LineLayout::align` and they agree; do not shift the
  painted text alone, or a click lands a glyph away. `set_text_align` stays
  one-line only: its horizontal-scroll arithmetic assumes one line.
- **CSS hangs a soft-wrap break space; the kit's row width includes it.**
  Centring by the shaped row's width puts every wrapped line half a space
  left of the WebView's. Centre by the width up to the trimmed end.
- **`Input` re-projects the editor style every frame.** gpui-component's
  `Input::render` calls `set_editor_style` with `cx.theme().muted_foreground`,
  so a shell's own `set_editor_style` is overwritten before paint; a
  per-field colour needs its own state field that the projection does not
  touch.
- **Text colour and inset shadows are not observable headlessly.** The test
  platform has no renderer, and `Window` exposes only quads and underlines.
  Route the element's paint through a getter the test can read
  (`placeholder_paint_color`), and draw a 1px inset highlight as a quad edge
  (`field::top_highlight`), which `painted_quads` sees and which also sits
  inside the border as CSS's inset shadow does (GPUI paints inset shadows
  from the border box).
- **`use super::*` in a module that glob-imports `gpui_kit::*` shadows
  `#[test]`** with `gpui_kit::test`, which fails as "recursion limit reached
  while expanding `#[test]`". Import the items under test by name.
- **Build the vendored copy unpatched first** (and run a suite against it),
  so a later failure is the patch's, not the vendoring's. The lockfile
  change is the crate's `source`/`checksum` lines only.
- **The editor's hitbox is its content area only.** A frame the shell
  draws around it (the rename box's edge and padding) swallows presses
  that the WebView's `<textarea>` takes as its own. Clamping the press into
  the content area and handing it to the editor (`InputBaseState::press`,
  a public wrapper over the private mouse-down handler) keeps Shift, drag
  and double-click as on the text; recomputing an offset in the shell
  would not (`TXT-R2`).
- **An input's plain text does not wrap through gpui-pre's `LineWrapper`.**
  gpui-base has its own break search (`measured_wrap_ranges` in
  `editor/display_map/text_wrapper.rs`, with monospace and summed-width
  shortcuts); `LineWrapper::wrap_line` runs only for lines carrying inline
  elements. Both counted a break's trailing spaces toward the row, so a
  space typed at a full row took the word down. CSS `pre-wrap` hangs them:
  measure each candidate up to its trimmed end. Gate it per input
  (`set_hanging_spaces`) and skip the whole-line shortcuts when it is on,
  since they compare widths that include the spaces (`TXT-R1`).
