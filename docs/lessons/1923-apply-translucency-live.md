# #1923: Translucency applies to open Windows windows

- **Tauri's `transparent` can be redone on a live Windows window.** At creation
  it stands for a DWM blur-behind region, a zero-alpha WebView2 background and
  a zero-filled client area. `src-tauri/src/translucency/live.rs` redoes or
  undoes all three with the material.
- **Clearing a window's background colour erases nothing.** tao has no class
  brush, so the colour already painted stays under the material. Paint zeros
  (`Color(0, 0, 0, 0)`) instead of passing `None`. The main window hides this
  mistake: it is built without a colour, so only a Ctrl+N window, or an on, off,
  on sequence, shows it.
- **The page is opaque whenever page and window could differ.** It turns
  translucent after its window and opaque before it, so a slow or failed native
  change is never a transparent page on an opaque window.
- **An inactive window needs its frame activated by hand.** A window that turns
  translucent while in the background has already had its deactivation, so the
  #1903 subclass would not hear another one (`keep_backdrop_while_inactive`).
- **macOS keeps the creation-time material.** wry only ever turns WKWebView's
  `drawsBackground` off, so going back to opaque is not supported there.
- **Disabling blur-behind takes no region.** `DwmEnableBlurBehindWindow` with
  `fEnable: false` and a region returns `E_INVALIDARG`. The window still looked
  opaque, because the page covers it; only the log showed the failure.
- **Verify on real Windows, over a high-contrast backdrop.** The browser tests
  mock the native side and pass with every native mistake above.
