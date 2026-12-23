# #2270: No magnifying glass over the preview on Windows

The preview already asked for `CursorStyle::ZoomIn` over a picture (a click
opens it fullscreen). Linux and macOS showed it. The vendored Windows platform
mapped both zoom cursors to the arrow, because Windows has no system zoom
cursor: browsers ship their own.

`vendor/gpui-pre-windows/src/zoom_cursor.rs` now draws the glass at the
system's cursor size, so no bitmap per display scale is needed, and
`util.rs::zoom_cursor` makes it an `HCURSOR` once. The arrow remains if Windows
refuses it.

Check every platform crate's `CursorStyle` mapping when a report says a cursor
is missing: the app's own test (`image_cursors`) passed all along. The drawing
has no Windows types, so `tests/zoom_cursor.rs` includes the file and checks it
on any platform. Only the `CreateIconIndirect` call needs Windows.
