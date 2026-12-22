# GPUI: rasters keyed by window size made the layout sweep "hang" (#2022)

After batch L ported the layout themes, `cargo test --test
ui_layout_invariants` took 211 s instead of about 20 s, and
`LAYOUT_SWEEP=full` ran for many minutes; under load it looked hung. The
spinning thread was not waiting on anything: it was painting.

Floating Islands and Hairline Ledger draw the tab seam, and Floating
Islands the window body's gradients, from CPU rasters (GPUI has no masks,
path blur or radial gradients). Both rasters were keyed by the window's
size, so every resize rasterised the whole window width again, per pixel,
in a debug build: a 3500 px strip at 3x (a dual-pane window at 150% on the
test window's 2x scale) took 0.3 s, the body 0.07-0.4 s, and the sweep
resizes up to three times per configuration. Measured per configuration:
Floating Islands 1.16 s, Hairline Ledger 0.32 s, Default 0.055 s, Soft
Cards 0.047 s. Two test-side multipliers made it worse: `LAYOUT_SWEEP=full`
crossed every configuration with every layout in every window (10752
configurations, four times the pre-L matrix), and the sweep left each
finished window open, so every later layout change (a global setting)
repainted all of them.

Not the cause: `ui::layout::tokens` resolving the cascade (once per
configuration), and `common::settle` polling (it loops only while a file
mutation is in flight; the sweep makes none).

Fix, in the order it paid:

- `Seam::raster_columns` computes each run of identical columns once (the
  strip only changes along x at its corners, the tab's flanks and the
  shadows' reach) and blurs only the columns it shows; bit for bit the
  per-pixel raster (`the_fast_raster_matches_the_per_pixel_one`).
- `Seam::pieces` splits a wide strip into a left piece keyed without the
  strip's width (`Seam::left_key`, a four-entry cache), the plain middle
  painted as quads of its one column, and the small right corner, so a
  resize no longer rasters the tab (`the_pieces_compose_the_whole_strip`,
  `the_left_piece_survives_a_resize`).
- A body whose layers scale with the box (`backdrop::scale_free`: radial
  gradients, linear ones at multiples of 90deg) rasters once, 512 texels
  square, and stretches; any other body keeps a per-size raster within
  `backdrop::BODY_TEXELS`.
- The sweep closes each window when it is done, and `LAYOUT_SWEEP=full`
  gives each window one layout per group (every configuration meets every
  layout across the four windows); `LAYOUT_SWEEP=all` is the 4x matrix.
  The sweep asserts an average wall-time budget per configuration.

Default sweep: 211 s to 34 s. Lesson: a raster keyed by something that
changes every frame of a resize (the window size) is a per-frame cost;
key it by what its pixels depend on, and measure it in a debug build,
where the tests run.
