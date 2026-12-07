# GPUI image editor: focus, Tab and orientation (#2022, batch IE)

Porting the crop editor (`ui/image_editor.rs`) hit four GPUI behaviours that
the WebView does not have.

**Test windows start inactive.** `cx.on_focus`/`cx.on_blur` listeners (and so
`InputEvent::Focus`/`Blur` from an `InputState`) fire only when the window is
active: GPUI compares focus paths of the previous and current frame and
treats an inactive window's path as empty. A test of commit-on-blur therefore
saw nothing commit after Tab. Call `w.activate_window()` in the fixture
(`tests/ui_image_crop.rs`); the real app's windows are active.

**Key bindings run before key-down listeners.** A dialog that cycles focus in
`capture_key_down` on "tab" also gets the window root's Tab binding
(`focus_next` by tab stops), so each press moved two steps and skipped every
control that is not a tab stop. Bind Tab and Shift+Tab to the dialog's own
actions in its `key_context` (as `open_with.rs` does) and cycle there.
`the_keyboard_reaches_every_control_and_stays_inside` fails without it.

**Focus must scroll its control into view.** A narrow, zoomed window scrolls
the editor card; WebKit scrolls a focused button into view, GPUI does not.
`cycle` scrolls the card to the focused target's section
(`ScrollHandle::scroll_to_item`).

**GPUI does not apply EXIF orientation.** It draws a JPEG's stored pixels,
while the crop edges address the oriented grid. The capture normalizes a
still-tagged preview through the save codec, so the picture, the edges and
the saved pixels agree (`platform_image_crop::an_oriented_jpeg_preview_is_upright`).
PNG and WebP previews arrive normalized from `canonical_preview` already.

A click on a crop handle is a zero-length drag: the release commits the
pointer's pixel, exactly as the WebView's `pointerup` does, so a click can
move an edge by the rounding of its centre. Tests focus handles with Tab, as
the WebView spec uses `element.focus()`.

**A scrolling card gets no scrollbar gutter.** The WebView's card scrolls
with a classic scrollbar that takes its width from the content box; GPUI's
`overflow_y_scroll` reserves nothing. The card draws the shell's
`scrollbar::vertical` and adds its gutter to the right padding while
`scrollbar::shows` (`the_editor_fits_every_window_and_zoom`). Note that
`@media (max-width: …)` reads the window, not the app zoom: compare the
window width, not the design width.

**Number inputs step.** `<input type="number">` steps by one on Up/Down and
on its spin buttons, firing `change` at once; a GPUI `Input` does neither.
`gpui_kit::base::NumberInput` with `controls_right()` and an `on_step` that
commits gives both (`domain::image_crop::step_text` holds the HTML
`stepUp`/`stepDown` rules).

**`img(path)` caches app-wide.** The opening picture drawn with `img(path)`
stays decoded in the app's asset cache under that path. After a Replace,
the preview pane then served the pre-crop pixels (and every opened image
stayed resident). Closing the editor drops the atlas entry and removes the
asset, as `PreviewView::evict_images` does
(`a_replaced_image_is_not_served_from_the_opening_picture`).
