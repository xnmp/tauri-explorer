# #2412: folder title tests failed only on macOS, and a scrollbar test only sometimes

**Symptom.** Two `pane_title` tests found no title on macOS. Separately,
`layouts::a_bar_shows_as_soon_as_its_content_is_measured` failed in about half
the runs on some Linux machines: "Detected activity on thread
`explorer-platform` ... Your test is not deterministic".

**Causes.** Both were the tests, not the app.

- The title tests left out the tab strip by skipping any text above 36 px. macOS
  draws no window controls, so a lone tab hides the strip and the title moves up
  into that band. `show_window_controls = false` reproduces it on Linux.
- `ui::init` starts platform work (`recovery::start`), whose threads wake GPUI's
  test scheduler. It panics on that unless `allow_parking` came first.
  `common::settle` calls it; this test never settled, so it raced.

**Rules.** Find a region by its element (`pane-column`), never by a pixel. Run a
test about the title row with the strip both shown and hidden. A test that calls
`ui::init` without `common::settle` calls `cx.executor().allow_parking()` first.
