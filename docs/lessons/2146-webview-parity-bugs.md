# #2146 — six WebView bugs found by the GPUI parity runs

The GPUI shell's pixel and behaviour parity runs compare it against this app;
these six differences were WebView defects, each now covered by a test that
fails on the previous dev.

1. **Peeked tiles lost Git status.** `TilePanelsView`'s `panelTile` gave
   `EntryName`/`GitStatusBadge` no `directory`, so statuses were looked up in
   the pane's folder. `TilePanel` now passes its folder's path to the tile
   snippet. Any row drawn for a folder other than the pane's must key its Git
   status by that folder (Details and List peeks already did).
2. **HTML preview double zoom.** WebKit does not carry the root's CSS `zoom`
   into a frame (Chromium does), so at 140% the frame laid out ~1792px instead
   of 1280px. The frame counter-zooms (`zoom: 1/z`, as the terminal does, #419)
   and folds the interface zoom into its paint `scale`, which is
   engine-independent.
3. **Git graph column menu misplaced under zoom.** It used the user-agent
   `clientToFixed`, which divides by zoom twice on every non-Chromium engine;
   current WebKit scales fixed offsets once (#1053). It now places itself on
   mount with `probeSingleScaleFixedOffset` + `fixedMenuPosition` (#993,
   #1945). The commit context menu (`use-git-graph-menu`) still uses
   `clientToFixed`.
4. **Git graph spurious horizontal scrollbar.** The body was sized to the
   integer `clientWidth`, which WebKit rounds past the fractional content box
   at fractional zoom (1600px at 140%: 894 vs 893.4), so a fitting table
   overflowed by under a pixel and drew a full-width bar (#975). The body is
   `max(100%, minimum)` in CSS. Binding `contentRect` instead was tried and
   raised "ResizeObserver loop completed" errors: the content box changes
   when the horizontal bar toggles.
5. **AI Columns: peeked rows marked asked.** The agent refuses folders no pane
   has open, the loader marked those rows asked, and the Details resolver
   cached their empty value, so opening the folder asked nothing until
   Refresh. The provider's `applies` now requires `ctx.agent.accepts(folder)`,
   so such rows are never requested until their folder is open. Fixing only
   the loader's `asked` set would not have helped: the resolver cache keeps
   any settled value per path + revision.
6. **AI Columns: agent quota.** Native admits 2 running + 4 queued agent jobs
   per window and refuses the rest (`capacity_reached`); one job per column
   and folder exceeded that with 7+ columns. All columns now share a
   two-slot gate in `activate.ts` (plugins may not import `$lib/state`, so
   `createPool` from `thumbnail-loads` is off limits: arch-lint), so each
   completion starts the next job.

Tests: `e2e/git-status-chips.spec.ts` (peeked tiles), `e2e/html-preview.spec.ts`
and `e2e/git-graph-header-layout.spec.ts` (fail on WebKit only:
`WEBKIT=1 ... --project=webkit`; headless Chromium propagates frame zoom, uses
overlay scrollbars and single-scales fixed offsets), and
`tests/plugins/ai-columns.test.ts` (peek rows through the real Details-column
resolver; seven columns against a 2 + 4 quota).
