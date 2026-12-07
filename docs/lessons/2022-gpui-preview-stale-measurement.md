# GPUI preview: size the picture from this frame's bounds (#2022)

The native shell's preview gave the picture an explicit size fitted to its
area, computed in `render` from the area a `canvas` had measured in the
previous frame. When the measurement changed, the canvas called
`window.refresh()` to get a second render with the new size. But
`Window::refresh` does nothing while the window is drawing, and a canvas
prepaint runs mid-draw. No second frame came until some unrelated event
redrew the window:

- Entering fullscreen drew the docked pane's small picture in the
  window-sized overlay.
- Leaving drew the fullscreen-sized picture in the dock, where the area
  clipped it to a zoomed, cropped slice.

The headless tests missed this. `TestWindowExt::render_frame` calls
`refresh()` before every draw, and the fixtures' `settle` draws three
frames, so the stale size always converged before an assertion ran. The
real window draws one frame per change.

The rules:

- Never size an element from a measurement taken in an earlier frame, and
  never rely on `window.refresh()` from prepaint or paint. When layout
  depends on the container's size, build the child in prepaint and lay it
  out as a root (`ui/preview/fit.rs` `fit_to_bounds`, the same pattern as
  GPUI's `List`). This is also the WebView's own #1061 lesson: a deferred
  measurement paints one stale frame, and here it stayed.
- To test what the user sees after a toggle, read bounds from the frame
  the input drew, inside the same `update_window` as the click
  (`tests/ui_preview.rs` `click_then_bounds`), not after `settle`.
- Keep the measurement a rendition is sized for (the docked area) apart
  from fullscreen's, so leaving fullscreen can fetch the dock's rendition
  at once.

Fullscreen also hides the header and info rows, and its backdrop is an
opaque `--background-solid`, as in `PreviewPane.svelte`.
`fullscreen_covers_the_window_without_the_pane_chrome`,
`fullscreen_fits_and_centres_the_picture_in_its_first_frame` and
`leaving_fullscreen_restores_the_docked_picture_in_its_first_frame` fail
without the fix.
