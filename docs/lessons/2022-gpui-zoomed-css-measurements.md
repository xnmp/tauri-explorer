# GPUI: read the WebView's zoomed CSS before copying a number (#2022)

The parity report (2026-12-07) compared captures at the user's 140% zoom.
Three of its findings were the WebView's CSS zoom at work, not values to
copy as written.

- **Viewport units scale with the zoom.** The WebView zooms with
  `document.documentElement.style.zoom`, and the engine in the captures
  (WebKitGTK: the real Linux app) scales `vh`/`vw` inside it too. WebView2
  on Windows is unverified. The palette's `topOffset="15vh"` therefore puts the box
  0.15 × zoom of the window down: ~210px of 1000 at 140%, where GPUI drew
  150px (`ui::picker::top_offset`). The cheatsheet's `80vh` behaves the
  same way. Any `vh`/`vw` length ports as `fraction × window × zoom`
  (Search in Files' `10vh`/`80vh` in `ui/content_search.rs` do not yet).
- **Borders snap, box shadows do not.** A 1px CSS border at 140% paints one
  device pixel (the engine snaps border widths), so the navigation bar's
  rule is a single row. The status bar's `box-shadow: 0 -1px 0` is 1.4
  device pixels at a fractional offset and straddles two rows; the report
  read it as "two lines" (#313a3f and #364045). It is one divider above the
  bar, drawn outside its height.
- **Composite colours have more than one layer.** The sidebar's #495052
  edge is `default.css`'s inset rule (the ink at 18%) *under* the resize
  handle's 1px `--divider`. Matching it needs both, in that order.

Also from this pass: the inset card round GPUI's file list showed a
pane-coloured line 7px into the Details header. It was the card's
transparent top border over its own background, under a header that
started after the 4px gutter; a lone pane in the WebView has its top edge
above its own navigation bar, so the fix is no top edge, not a colour.

Rule: before porting a measured value from a zoomed capture, find the CSS
that produced it and check whether zoom, snapping or layering changed it.

Tests: `tests/ui_chrome.rs` reads painted quads at points
(`common/paint.rs`), so a colour assertion covers what is on top, not which
element exists: `the_palette_and_quick_open_open_where_the_webview_puts_them`,
`the_file_list_is_flush_with_the_sidebar_and_ruled_like_the_webview`.
