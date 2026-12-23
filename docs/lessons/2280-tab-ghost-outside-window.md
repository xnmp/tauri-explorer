# #2280 — a dragged tab's ghost ended at the window's edge on Windows

A GPUI window clips what it draws. On Wayland the compositor carries the tab
drag and its image; on Windows the app keeps the drag (the window holds the
mouse capture), so nothing drew the ghost outside.

`gpui-pre-windows/src/drag_image.rs` puts the same image in a layered,
click-through window under the pointer. `AnyDrag::outside_image` owns it, so
release, Escape and every other end of a drag remove it without a cleanup
path of their own. While it shows, no window draws its own ghost.

X11 and macOS also keep the drag in the app and still have no ghost outside:
`PlatformWindow::create_drag_image` returns `None` there.
