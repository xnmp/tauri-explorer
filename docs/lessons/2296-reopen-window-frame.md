# #2296: the app reopens where it was closed

- **Owner.** Each `SavedWindow` in the session holds its `frame`; the bounds
  and display observers keep it current, so a quit needs no save of its own.
- **Save `window.bounds()`, not `window_bounds()`.** The latter is the frame to
  *restore to*: on Windows it is where a snapped window was before the snap, and
  a minimized window loses that it was maximized. `inner_window_bounds()` leaves
  out the shadow margin that opening a window on Linux counts in, so the window
  would shrink on every launch.
- **A frame is only good with its display.** macOS origins are relative to it,
  and Windows centres a window whose bounds are not on the display it is given.
  Both report a jump to another display after the new bounds, so the frame
  follows the display observer too.
- **macOS opens a window by its content size**, while its bounds include a native
  title bar: saving the bounds would grow the window by the bar every launch.
- **`SetWindowPlacement` counts from the work area**, so a top taskbar pushed
  windows down (patched in `vendor/gpui-pre-windows`).
- **Wayland** lets no app choose its position, so only the size returns.
- **The test platform cannot show any of this**: it has one display and no
  maximize or minimize. An independent read of the platform code found it.
