# Layout themes in the native shell are the WebView's CSS, resolved (#2022)

## What happened

The GPUI shell had no layout themes: Floating Islands, Soft Cards, Hairline
Ledger and user layouts are stylesheets over the WebView's DOM. Porting
each layout as Rust (a `match` on the layout id in every view) would have
copied hundreds of values out of `src/lib/layouts/*.css`, drifted the first
time a stylesheet changed, and left user layouts unsupported.

## The approach

The shell compiles the WebView's layout stylesheets in and runs the part of
the CSS cascade that layouts use (`domain::layout_css`): root attribute
selectors, `[data-region]` targets, specificity then order, the dppx media
query, `@property` initial values, `var()` and `calc`/`min`/`max`.
`domain::layout::LayoutTokens::resolve` reads each region's box from the
cascade into data (`Panel`, the gap, insets, status bar, tab seam), and the
views draw the data. A user layout is one more sheet in the cascade.

Rules worth keeping:

- **Honour real specificity.** Floating Islands scopes its variables to
  `:root[data-layout-base="floating-islands"]`, so a user file's plain
  `:root { --layout-gap: ... }` loses to them in the browser. The resolver
  must reproduce that, not "user wins": a test that expected the user's
  plain `:root` to win was the bug, not the resolver
  (`domain::layout::tests::a_user_layout_builds_on_its_base`).
- **Component declarations are native, and cited.** What a layout
  overrides but a Svelte component declares (the sidebar's surface, the
  split pane's accent border, the status bar's 28px) has no stylesheet to
  parse; `COMPONENT` lists each with its source file. Keep it to those.
- **CSS box model vs GPUI.** CSS paints inset shadows inside the padding
  box; GPUI paints them inside the border box, where a bordered island's
  border covered the 1px contact line. A bordered panel's inset shadows go
  on a padding-box layer (`ui::layout::panel`). CSS `blur` is twice GPUI's
  `blur_radius` (sigma). GPUI snaps borders to device pixels; the WebView
  antialiases a 1.4px border.
- **GPUI cannot clip children to rounded corners.** An island's children
  must not paint opaque backgrounds into its corners (the sidebar body's
  background moved to its container).
- **Translucent chrome must stay translucent.** The islands' status bar is
  transparent so the islands' shadows show beneath it; compositing its fill
  over the body colour made it an opaque band that cut the shadows off.
- **Chrome inside an island draws the layout's values, not the theme's.**
  The navigation bar painted the theme's opaque card colour, square, over
  the pane island's rounded top corners; Floating Islands makes the
  toolbar transparent. Likewise the sidebar's resize handle drew Default's
  divider over the island's edge, where the layout draws nothing at rest
  and a grip in the gap. Both read tokens now (`toolbar`, `resize`);
  `tests/ui_layouts.rs::islands_keep_their_corners_and_gutters_clear`.
- **Absolute children sit in the padding box, in both engines.** The
  resize strip's `right: -8px` is measured from inside the island's 1px
  border, so it reaches 7px past the border; tests that expect the outer
  edge are wrong, not the layout.
- **Pin a bounds-recording canvas to its parent's corner.** GPUI places an
  absolute child without insets at its static position, after the parent's
  padding (CSS would too). The tab's `canvas(...).absolute().size_full()`
  reported bounds 12px right of the tab, and the island seam cut the
  selected tab's hole there, offset from its outline. Add `.top_0().left_0()`
  (`tests/ui_layouts.rs::the_island_seam_follows_the_selected_tab`).
- **The WebView's component boxes carry layout too.** A lone
  `.explorer-pane` has a 1px transparent border round its navigation bar
  and list; the shell drew it round the list only, so the bar sat 1px high
  and wide in every layout. `.preview-island` is its dock's size plus the
  island border. Measure the WebView's boxes, not just the layout's.
- **Views re-render on layout data.** A preview or a reloaded user layout
  changes no setting, so the workspace observes `ActiveLayout` and the
  layouts revision; otherwise the window keeps drawing the old layout.

## Verification

Golden tests pin the resolved values against the stylesheets
(`domain::layout::tests`), `tests/ui_layouts.rs` checks each region's box
and painted radius and border, `tests/ui_layout_invariants.rs` rotates
every built-in layout through its sweep, and the parity harness compares
island scenes region by region (`scripts/parity/geometry.py`,
`compare.py --geometry`).
