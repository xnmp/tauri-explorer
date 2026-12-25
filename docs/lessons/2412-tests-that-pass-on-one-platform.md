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

**The same release, one push later.** Two tests with short deadlines failed on
busy runners. `a_hung_pdf_page_never_holds_up_an_svg` gave an SVG 5 s where its
neighbours took 13 s. `cli_cancellation_reaps_the_owned_process_tree` saw one
killed process still there after 3 s, seconds after a cold build (also on
2026-12-23). A model of that tree under load was always gone within 0.11 s, so
the cause is not known: a slow disk is the guess, and a failure now prints what
the survivor was waiting in.

**Rule.** A deadline that guards against "never" can be long: a process that
loops for ever or a lane that is blocked still fails it.

**And once more for v0.54.1.** The table for #2409 asked for a shown strip through
`show_window_controls`, which macOS ignores. GitHub had no Mac for the release
commit, so `release-gate` passed without that result; the log of the superseded
run before it had the failure. A test of the window's chrome sets
`AppState::window_os`, and with `WindowOs::Mac` Linux shows what a Mac will.
