# Layout themes

A **layout theme** controls the structure of the window: spacing between
panels, borders, corner radii, panel surfaces, chrome density and the Details
row height. It is independent of the **colour theme** (Settings → Appearance →
Color Theme), which supplies the palette. Any layout can be combined with any
colour theme.

These layouts are built in:

| Layout | Id | What it does |
| --- | --- | --- |
| Default | `default` | The flat, edge-to-edge layout. The active tab owns the window: tab, sidebar, toolbar, list and status bar are one surface, only the strip round the tabs is shaded, and one outline runs round the tab and along the strip's base (#1856). A rule a step darker than that outline separates the sidebar from the file pane (#1879). Ships in the startup CSS. |
| Floating Islands | `floating-islands` | Rounded panels floating over the window backdrop (#277, #434). Ships in the startup CSS. |
| Hairline Ledger | `hairline-ledger` | Square, dense panels ruled by 1px hairlines, all chrome in its monospace (file names and previewed documents keep the theme's face, #1879) and an inverted Details row selection (List entries, peek cards included, and tiles are ruled instead: inverted, separate List cells read as black blocks). The active tab owns the window as in Default, square and without feet: tab, sidebar, toolbar and list share the content surface, the tab strip is paper, and one hairline runs round the tab and along the strip's base (#1871). Loaded on demand. |
| Terminal | `terminal` | The native app only, where it replaces Hairline Ledger (a saved `hairline-ledger` loads as Terminal; the browser demo keeps the old layout, #2362). Panels are 1px frames with their titles set in the border, the focused pane's in the accent; everything is in the system's monospace, icons are outlines, a selection is a solid accent bar, and the status bar shows key hints. A Background Image shows behind every panel. |
| Bevel | `bevel` | The native app only (#2388): a 90s desktop. Every panel, button, field, menu, tab and scrollbar has a two-pixel lit and shaded edge mixed from the colour theme's own surfaces, panels have title bars (the focused one's in the accent), scrollbars have arrow buttons, and nothing is rounded, translucent or shadowed, so a Background Image does not show. Suggests the Pixel icons while Icon Theme follows the colour theme. Works with any colour theme; **Classic** is the grey and navy it was drawn for. |
| Frame | `frame` | The native app only (#2628): one solid window frame with rounded glass openings cut into it. Every pane, Miller column, preview, terminal and source control panel is its own opening with a thin light rim and soft inner shadow (the focused pane's glass is more solid). The address bar (or folder title when hidden), preview header, single-tab window controls and focused pane's status bar sit in rounded notches cut out of the openings' corners, and tabs sit on a glass strip along the top with the active tab rising out of the solid frame. A Background Image shows through the openings and the strip. Works with any colour theme, light or dark. |

Choose one in **Settings → Appearance → Layout**, with **Switch Layout...** in the
command palette (live preview while you move through the list), or with
**Toggle Floating Islands Layout**.

Soft Cards is retired (#2629): a saved `soft-cards` loads as Floating Islands, and so
does a user layout's `@extends soft-cards`.

**Compact** (Settings → Appearance → Compact, or **Toggle Compact Mode** in
the command palette) is a density, not a layout (#1878): it tightens
whichever layout is applied, built-in or your own. The title bar, tabs,
toolbar, status bar, column header and sidebar entries get shorter, Details
rows drop to 22px and List rows to a 26px slot, and Tiles keep about three
quarters of their gaps and padding (the tile, icon and name keep their size).
On Default that is 30px title bar, 26px tabs, 32px toolbar and 20px status
bar, the sizes of the former Compact layout (#1548). See
[Compact density](#compact-density) for what a layout can tune.

## Installing a custom layout

1. Settings → Appearance → Layout → **Open folder**. This creates and
   opens `<config>/layouts/`:
   - Linux: `~/.config/tauri-explorer/layouts/`
   - macOS: `~/Library/Application Support/tauri-explorer/layouts/`
   - Windows: `%APPDATA%\tauri-explorer\layouts\`
2. Save a `.css` file there, for example
   [`docs/examples/layouts/roomy-cards.css`](examples/layouts/roomy-cards.css).
3. Pick it in the Layout selector. No rebuild or restart is needed.

Saving the file re-applies it in every open window. Adding or removing files
updates the selector the next time it opens.

File rules: a plain file name ending in lowercase `.css` (no sub-folders, no leading
dot), UTF-8 text, at most 512 KiB. The file name is the layout's id and is what
settings store, so renaming a file deselects it.

## Metadata

An optional leading comment names the layout:

```css
/*
 * @name Roomy Cards
 * @description Roomy rounded cards on a quiet backdrop.
 * @extends floating-islands
 */
```

| Key | Meaning |
| --- | --- |
| `@name` | Name shown in the selector. Defaults to the file name in title case (`dense-grid.css` → "Dense Grid"). |
| `@description` | Shown in the layout picker. |
| `@extends` | Built-in base: `default` (the default), `floating-islands`, `hairline-ledger` (Terminal in the native app), or `terminal`, `bevel` or `frame` (native app only). The base's stylesheet and structural arrangement apply first and your file cascades on top. An unknown value means `default`, and so does `compact`, the former Compact layout (#1878): its surfaces were Default's, and its sizes are now the Compact setting. |

`@extends floating-islands` also takes the Floating Islands *arrangement*:
the sidebar lies on the window body, the active tab's surface; a lone pane's
Miller columns have their own island; and split dividers widen into 8px gaps.

### Resize handles

Every resize handle (sidebar, source control, preview, terminal, file
inspector) is one component, and split dividers draw the same line, so the
`--resize-*` variables restyle them together (#1925). In Default and Hairline
Ledger panels, a `--resize-line-width` hairline is always
drawn on the panel edge; hover or keyboard focus grows it to a
`--resize-active-width` accent bar after `--resize-hover-delay`, and a drag
shows the bar at once. Floating Islands draws no line: the gutter between
islands is the handle, and a 3×24px capsule grip appears centred in it on
hover or focus, stretching to 48px in `--resize-active` while dragging (Soft
Cards shows its split grip the same way). A layout that wants the gutter
style sets `--resize-outward` (how far the hit area reaches beyond the panel
edge, default 3px so it stays off the neighbour's content) and styles `[data-region="resize-handle"]::before` as
`src/lib/layouts/floating-islands.css` does. The terminal is counter-zoomed
(#419); its handle scales the variables itself.

The comment must be the first thing in the file and must be closed; a file
whose leading comment never closes is rejected rather than half-applied.

## Variables

The application reads these custom properties. Set them on `:root`. Unset
variables keep the Default value shown.

| Variable | Default | Applies to |
| --- | --- | --- |
| `--layout-gap` | `0px` | Gap between sidebar, panes, preview and Miller island. |
| `--layout-inset` | `0px` | Padding around the panel area (any `padding` value). |
| `--layout-frame`, `--layout-frame-active` | none | Native app only: a `1px solid <colour>` frame round each panel with its title in the top edge, and the focused pane's. They replace the panels' own borders. |
| `--layout-frame-title` | the frame's colour | Native app only: the titles' colour. |
| `--layout-title-raise` | `0px` | Native app only: how far a pane's top left corner rises round its folder title (Show Folder Title). At `0px` the title is the pane's first line instead. A layout with a `--layout-frame` titles its panes itself. |
| `--layout-status-hints` | `off` | Native app only: `on` puts key hints in the status bar. |
| `--layout-place-address-bar` | `row` | Native app only: `notch` puts each pane's address bar in a top-left cutout notch. |
| `--layout-place-pane-title` | `edge` | Native app only: `notch` puts a hidden-address-bar folder title in the top-left cutout notch. |
| `--layout-place-preview-header` | `inside` | Native app only: `notch` puts the preview's filename and type badge in a top-left cutout notch. |
| `--layout-place-status-bar` | `bottom` | Native app only: `notch` moves the status bar into a bottom-right notch on the focused pane. |
| `--layout-place-single-tab-controls` | `titlebar` | Native app only: `notch` hides the tab strip for a lone tab and puts window controls in the top-right notch. |
| `--layout-tab-strip-extent` | `full` | Native app only: `tight` ends the glass tab strip after `+` when window controls are off and the window is translucent. |
| `--layout-cutout-*` | none | Native app only: solid frame surface (`frame`), focused/unfocused opening fills (`fill-focused`, `fill-unfocused`), rim line (`edge`, `edge-width`), inner shadow (`shadow`, `shadow-blur`, `shadow-dy`), radii (`window-radius`, `surface-radius`, `opening-radius`, `notch-outer-radius`, `notch-inner-radius`), notch heights (`notch-height`, `title-notch-height` for a folder's title alone, `status-notch-height`) and glass tab strip geometry (`tab-raise`, `tab-radius`, `tab-fillet`, `strip-fill`). |
| `--layout-sidebar-dividers` | drawn | Native app only: `none` drops the rules between sidebar sections. |
| `--layout-radius` | `0px` | Corner radius of the sidebar, pane area, preview island. |
| `--layout-border` | `none` | Border of those panels (any `border` value). |
| `--layout-shadow` | `none` | Shadow of those panels (any `box-shadow` value). |
| `--layout-surface` | theme card colour | Background of the file panes and preview. |
| `--layout-chrome-surface` | theme chrome colours | Background of title bar, sidebar, toolbar, column header and status bar. |
| `--layout-app-surface` | native-material tint | Window body (`[data-region="app"]`) under native material. Unset, Default paints nothing there (its surfaces fade themselves, see Flat layout below) and other layouts get the theme tint (the theme base at `--material-window-coverage`). Floating Islands sets its own (see below). |
| `--layout-hairline` | `var(--divider)` | Rule colour between chrome regions. |
| `--layout-row-height` | `32px` | Details row height, in `px`, clamped to 20–64. Virtual scrolling and marquee selection follow it. |
| `--layout-row-inset` | `0px` | Horizontal inset of every Details row inside the file list. The column header's text moves in by the same amount, so columns stay aligned; a selection or focus outline then never touches the panel edge. |
| `--resize-hit` | `10px` | Hit area across every resize handle and split divider. It is centred on the drawn line and never changes layout (#1925). |
| `--resize-line` | `var(--layout-hairline)` | Resting colour of a handle's line. `transparent` hides it. |
| `--resize-line-width` | `1px` | Resting width of that line. |
| `--resize-active` | `var(--accent)` | Colour of the line (Floating Islands: the grip) on hover, keyboard focus and drag. |
| `--resize-active-width` | `3px` | Width of the line on hover, keyboard focus and drag. |
| `--resize-hover-delay` | `250ms` | Delay before hover or keyboard focus shows the active line, so passing the pointer over an edge does not flash it. A drag shows it at once. |
| `--layout-compact-titlebar-height` | `30px` | Title bar height at compact density. |
| `--layout-compact-tab-height` | `26px` | Tab (and window control) height at compact density. |
| `--layout-compact-toolbar-height` | `32px` | Toolbar height at compact density. |
| `--layout-compact-status-bar-height` | `20px` | Status bar height at compact density. |
| `--layout-compact-row-height` | `22px` | Details row height at compact density; it replaces `--layout-row-height` while Compact is on. |

Colour theme variables (`--text-primary`, `--background-card`, `--accent`,
`--surface-stroke`, `--divider`, ...) are available for building colours, which
keeps a layout working with every palette.

Scrollbars belong to the colour theme: the thumb and track read the
`--scrollbar-*` tokens documented beside the global rule in
`src/routes/+page.svelte` (#1920). A layout may inset the track with
`margin` on `::-webkit-scrollbar-track` but should leave the
thumb's colours alone, and must not set `scrollbar-width` or `scrollbar-color`,
which in WebView2 replace the styled scrollbar with the native one.

## Hooks

Elements a layout may style carry a stable `data-region` attribute. Class
names are internal and change without notice; `data-region` names do not.

| `data-region` | Element | State attributes |
| --- | --- | --- |
| `backdrop` | Decorative background layer behind the app | |
| `app` | The whole window surface | |
| `titlebar` | Title bar containing the tab strip | Floating Islands: `data-tab-hole="left right"` (the active tab's opening, CSS px) |
| `tab-strip` | Window tab strip | |
| `tab-list` | The row holding the tabs, exactly as wide as they are | |
| `tab` | One window tab | `aria-selected="true"` on the active tab |
| `tab-fillet` | Curves joining the active tab to the content | `data-side="left\|right"` |
| `tab-key-shadow` | Layouts whose active tab owns the window (Floating Islands, Default, Hairline Ledger): inline SVG under the tab strip holding the strip shade (with the active tab's hole and the shade pockets outside the surface's rounded top corners) and the tab's key shadow | |
| `tab-edge` | Same layouts: inline SVG outline, the active tab plus the top edge and corners of its surface (#1785) | |
| `main` | Area below the title bar | |
| `sidebar` | Sidebar container (outer box) | |
| `sidebar-body` | Sidebar painted body | |
| `sidebar-section-header` | Section headings (Quick Access, Drives, ...) | |
| `sidebar-item` | One sidebar entry | |
| `sidebar-icon` / `sidebar-label` | Its icon and label | |
| `miller-island` | Miller columns hoisted into their own panel | |
| `miller` | Miller columns strip | |
| `panes` | The pane area | `data-split` when it holds more than one pane |
| `pane` | One explorer pane | `data-active` on the focused pane of a split |
| `resize-handle` | Resize handle of the sidebar, source control panel, preview, terminal and file inspector (#1925). Its `::before` is the drawn line | `aria-orientation`; `data-edge="left\|right\|top\|bottom"` (the panel edge it sits on); `data-inset` when its hit area lies inside a clipping panel; `data-dragging` while it is being dragged |
| `split-divider` | Divider between split panes. Its `::before` draws the same line as `resize-handle`, from the same variables | `aria-orientation`; `data-dragging` while it is being dragged |
| `split-grip` | The grip on a split divider: hidden in Default, the gutter capsule in Floating Islands | |
| `toolbar` | Pane navigation bar | |
| `address-bar` | Breadcrumb / path field | |
| `file-list` | File list of any view | `data-view="details\|list\|tiles"` |
| `column-header` | Details column header | |
| `row` | One entry, in every view (scope with `[data-view]` on `file-list`) | `aria-selected="true"` when selected |
| `entry-name` | An entry's file name, in every view, and its rename field (#1879) | |
| `[data-cell]` | Details cells: `name`, `date`, `type`, `size`, `length`, `resolution` | |
| `preview` | Preview panel wrapper | |
| `preview-body` | Preview panel content | `data-fullscreen` while fullscreen |
| `scm` | Source control panel | `data-island` when floating |
| `terminal` | Terminal panel (counter-zoomed, #419: scale lengths by `var(--app-zoom)`) | |
| `status-bar` | Status bar | |

Root (`<html>`) attributes describe the window and can scope rules:

| Attribute | Meaning |
| --- | --- |
| `data-layout` | Applied layout id (`default` after a fallback). |
| `data-layout-base` | Applied built-in base. |
| `data-density` | `compact` while the Compact setting is on (#1878); absent otherwise. |
| `data-theme` | Active colour theme id. |
| `data-native-backdrop` | A native window material is behind this window (the Translucency setting). The body is transparent; paint opaque surfaces only where you want them. |
| `data-material` | Which material: `vibrancy` (macOS), `acrylic` (Windows 11 22H2+) or `mica` (earlier Windows 11). The page tints the window body with the theme base. |
| `data-preview-fullscreen` | A preview is fullscreen. |

Before #1757 these were platform-specific attributes. A user layout that
targeted them needs updating:
- `data-macos-material` and `data-transparent-window` are now `[data-material="vibrancy"]`.
- `data-win-backdrop` is now `[data-material="acrylic"]` or `[data-material="mica"]`.
- `[data-native-backdrop]` still matches all of them.

### Floating Islands surfaces

Under a window material (any `data-material`), Floating Islands reads a
small theme contract.
Set these on `:root` in a colour theme; unset, the defaults apply.

| Variable | Default | Meaning |
| --- | --- | --- |
| `--island-surface` | light: `--vibrancy-island-card`, else `--background-card` at 30% (#1953); dark: `--background-card` over `--background-solid`, composited into one opaque colour | Colour of every island, painted as one layer at the island's alpha (#1789). Light themes give a translucent colour on purpose; its own alpha then scales the island's share (see below). |
| `--island-body-coverage` / `-dark` | `0.15` / `0.3` | Share of the material the window body hides. |
| `--island-coverage` / `-dark` | `0.983` / `0.545` | Total share an island (panes, preview, Miller) hides, body included. |

The "Translucency Opacity" setting (Appearance, shown while Translucency is
on, default 55%) overrides all four values inline on the root, so it beats a
theme's own; `domain/vibrancy-opacity.ts` maps the slider and its default
reproduces the table above. Lower is more see-through. Up to 85% the mapping
is the one v0.28/v0.29 shipped, so a saved value keeps its look. From there
`--material-opaque` eases from `0` to `1` at 100% (#2321), where the window is
solid, as without the material (the window body opaque, a theme's
`--vibrancy-tint` included). It also sets
`--island-strip-shade` / `-dark` (`0.35` / `0.5`, the opaque strip's `0.62` /
`0.9` at 100%), `--material-surface-coverage` (default `0.82`, see Flat
layouts) and `--material-window-coverage` / `-dark` (default `0.15` / `0.55`),
the share of the material the window tint of other layouts hides. The
variables are removed when there is no material.

Alphas compound over the body, so an island's own alpha is derived:
`island alpha = 1 - (1 - coverage) / (1 - body coverage)`. Each island paints
one layer at that alpha, never a base layer under its colour (#1789: that
compounded, and dark islands hid 0.64 instead of 0.545). With an opaque
island colour (every dark theme) the island hides exactly its coverage. A
translucent light island colour hides the alpha times its own alpha: Light
and Solarized Light (`--vibrancy-island-card` at 0.3) hide 0.40 at the
default, sidebar 0.33; Tahoe (0.5) 0.55 and 0.44. Engines without CSS
relative colour paint dark islands in the base lifted 10% toward white, as
before #1789. The window body is the theme base
nudged 6% toward the accent; a theme's `--vibrancy-tint` or a layout's
`--layout-app-surface` still wins. Under `prefers-reduced-transparency`
every surface is opaque.

Windows acrylic adds a grey luminance floor of its own and ignores any tint
(#1966). Under `[data-material="acrylic"]` the page resolves the window body
(`--material-window-fill`, every layout) and the island fill, subtracts the
neutral offset that cancels that floor (`domain/material-compensation.ts`,
`state/acrylic-compensation.ts`) and paints the results from
`--acrylic-window-fill` and `--acrylic-islands-fill`. Layouts and themes keep setting the
uncompensated fills; macOS vibrancy, Mica and reduced transparency are
unchanged. Only dark themes are compensated: on light acrylic the floor lifts
surfaces toward a colour a light theme already has, and the large offsets
over-correct bright wallpapers and cost text contrast.

The active tab owns the whole window below the strip (#1785): the tab is a
hole in the strip shade through which the window body, its surface, shows.
That surface runs edge to edge under every island and the status bar, with
rounded top corners (`--layout-radius`) where the shade wraps round it, and
the only outline is the tab plus the surface's top edge. The rest of the
strip is shaded (35% light, 50% dark). Islands keep their own outlines and
sit `--layout-gap` below the strip.
Islands carry no `backdrop-filter`: it made each island the containing block
of fixed overlays, so menus opened offset, and the webview cannot sample the
native material anyway. Context menus and modal cards are opaque.

### Default surfaces

Default (#1856) and Hairline Ledger (#1871) draw the same tab seam as Floating Islands, flat: square
surface corners, no tab shadow, and the strip shaded over the surface
colour. The title bar, sidebar and toolbar take `--layout-chrome-surface`
when a layout sets it, else the content pane's own surface; the column
header and status bar keep their opaque chrome tones (rows scroll under the
header, and the status bar's warning text is tuned against its tone). The
title bar's bottom row lies below the strip's base and carries the
outline's base, so the whole outline stays inside the bar and the bar never
stacks over menus and dialogs in the window. A layout that extends Default and rounds its panels with
`--layout-radius` keeps the tab's surface square unless it also sets
`--islands-surface-radius`.

Hairline Ledger colours the seam in its own stylesheet: the strip is its
paper (`--layout-chrome-surface`), the title bar, sidebar and toolbar take
its content surface (`--layout-surface`), the outline is `--layout-hairline`,
and the tab has no feet (its `tab-fillet` is not displayed, so the marks
read a zero fillet and draw square corners).

### Flat layout (Default) under a material

Default fades the opaque window uniformly (#1789): every surface
hides `--material-surface-coverage` of the material (Translucency Opacity:
0.74 at 20%, 0.82 at the default, 1 at 100%; never less than the panes hid
before) and keeps exactly its opaque colour. Each surface (title bar, sidebar,
each pane frame, split divider, preview, status bar) paints one colour: its
fill over the window base, composited into one opaque colour with CSS
relative colour syntax (`routes/+page.svelte`), at that coverage. The window
body paints nothing, and a surface's border sits on its own background, so no
border is a slit of bare material. The pane's surface is on its frame, so an
inactive split pane's dimming fades only its content. The title bar and
sidebar are the surface the active tab owns (see Default surfaces above), so
they are the pane's colour at the same coverage, and the tab's hole in the
strip shade shows exactly that; the strip shade lies on it as on an opaque
window. Chrome stacked on a
surface (active tab, navigation bar, Details column header, Miller columns,
the source control panel) paints nothing under a material: a translucent
layer on a translucent layer compounds, hiding more of the material and
pulling the colour toward its own. So they are the pane's colour; the column
header's darker band and Miller's own tone exist only on an opaque window.
The terminal stays opaque (xterm paints its own background), and popups
paint the card over the theme base, opaque. Engines without relative colour
keep the window as before #1789. A layout's `--layout-surface` /
`--layout-chrome-surface` still win on the elements.

### Compact density

The Compact setting (#1878) puts `data-density="compact"` on the root and
injects one more stylesheet (`src/lib/layouts/compact-density.css`) after
every layout stylesheet, your file included. Its rules are scoped to
`:root[data-density="compact"]`, so they outrank a layout's `:root [...]`
rule on specificity and a base-scoped one on order. It changes only the
vertical dimension (heights, vertical padding, text size); horizontal
padding, radii and colours stay your layout's.

A layout honours Compact by setting no fixed size that the density sheet
does not override, and tunes its compact sizes with the
`--layout-compact-*` variables above rather than by fighting the sheet:
Floating Islands sets `--layout-compact-status-bar-height: 16px` (its status
bar is already 18px). To restyle something else at
compact density, scope a rule to `:root[data-density="compact"]` and give it
one more attribute or class than the density rule (for example
`:root[data-density="compact"][data-layout] [data-region="toolbar"]`).
`--layout-row-height` set on `:root` is ignored while Compact is on; set
`--layout-compact-row-height` instead.

The tab seam (`tab-key-shadow`, `tab-edge`) measures the rendered tab, so
it follows compact heights with no extra rules. Tiles spacing is not CSS:
the virtualized grid computes it (`domain/tile-layout.ts`).

### Hairline Ledger under a material

It fades with the flat layouts' `--material-surface-coverage` (#2224), from the
theme's cards composited over its base (`--material-card-opaque`,
`--material-card-secondary-opaque`, `layouts/window-surfaces.css`). It is
gapless, so it fades like Default: the window body paints nothing, its content
surface and paper are their colours at that coverage, and the navigation bar
and column header on the pane paint nothing. A user layout that sets an opaque
`--layout-surface` without a `[data-material]` branch hides the material.

### Native window material

Native material is a separate window capability, never part of a layout. A
layout must look right both with and without it: scope translucent surfaces
to `:root[data-native-backdrop]` and keep them opaque otherwise.

The one **Translucency** setting turns it on wherever the platform has a
material (#1757); the native side picks which (`src-tauri/src/translucency.rs`)
and publishes it to every page. A window's material is fixed when the window
is created, so the setting reaches new windows and the next launch.

## Precedence

1. Application styles (component CSS, colour theme).
2. Floating Islands and Default rules, scoped to `:root[data-layout-base="floating-islands"]` and `:root[data-layout-base="default"]`.
3. The base stylesheet of a lazily loaded built-in (Hairline Ledger).
4. Your layout file.
5. The compact density stylesheet, while the Compact setting is on (#1878).

Layout stylesheets are inserted after all application CSS, so a rule of equal
specificity wins. Component rules are usually a single class, which an
attribute selector merely ties; prefix rules with `:root` (as in
`:root [data-region="row"]`) to outrank them reliably. Avoid `!important`
except to override a rule the application keys on state you cannot match.

The colour theme is applied independently and is never reset by a layout
change, and vice versa.

## Minimal example

```css
/* @name Tight */
:root {
  --layout-gap: 4px;
  --layout-radius: 6px;
  --layout-row-height: 26px;
}
:root [data-region="row"] { border-radius: 4px; }
```

A full example covering spacing, borders/radii, surfaces, split panes and
native material is in [`docs/examples/layouts/roomy-cards.css`](examples/layouts/roomy-cards.css).
Hairline Ledger (`src/lib/layouts/hairline-ledger.css`) is written against the
same contract and is a larger reference; `compact-density.css` shows the compact density rules.

## Fallback and recovery

The selected layout falls back to **Default** when its file is missing,
unreadable, empty, over the size limit, has an unclosed leading comment,
parses to no CSS rules, or (for a built-in) its stylesheet fails to load. The selection itself is kept, so restoring the file
restores the layout. A notice explains the failure once, and the Layout
setting shows the reason with **Reset to Default**.

If a layout makes the window unusable:

- Settings → Appearance → Layout → **Reset to Default**, or run
  **Switch Layout...** from the command palette (Ctrl+Shift+P).
- Or delete or rename the file in the layouts folder; the window returns to
  Default as soon as the change is noticed.
- Or set `"layoutTheme": "default"` in `<config>/settings.json`.

The last applied layout is cached so it paints on the first frame after a
restart. Layouts whose stylesheets total more than 256K characters are not
cached and briefly paint Default at startup.

## Migration

The former **Floating Islands** toggle (`floatingIslands`) became the
`layoutTheme` setting. Settings saved by older versions migrate once: the
toggle, or the macOS vibrancy / Windows backdrop options that used to imply
islands, select `floating-islands`. Native material settings are otherwise
unchanged and now combine with any layout.

The macOS **Window Vibrancy** / **Native Blur** toggles and the Windows
**Window Backdrop** / **Backdrop Opacity** options became one
**Translucency** setting with the **Translucency Opacity** slider (#1757).
Either platform's former setting turns Translucency on, and a Windows
Backdrop Opacity becomes the slider value that gives islands the same alpha.

The **Compact** layout (`"layoutTheme": "compact"`, #1548) became the
**Compact** setting (#1878). A saved `"layoutTheme": "compact"` loads as
`"layoutTheme": "default"` with `"compact": true`, which keeps its
heights (Default's horizontal spacing and 13px tab text replace the old
layout's tighter ones), and is written back that way. The id is folded whenever settings load, not
once, so a value written again by an older build migrates too. A user
layout with `@extends compact` resolves as Default; turn Compact on to get
the tighter sizes back.
