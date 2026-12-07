# GPUI visual-polish spec (WebView reference)

Source of truth: the Svelte app in this worktree. Every value is cited `file:line`
(paths under `src/` unless noted). Values assume the **default look**: theme `light`
or `dark`, **`premiumTheme` OFF** (default, `lib/state/settings.svelte.ts:178`), default layout
(`data-layout-base="default"`), icon pack `material` (default; see 6), Details view,
Linux/Windows (custom window controls, no macOS traffic lights).

Because `premiumTheme` is off, the `[data-premium]`-less fallback blocks win over the
accent-tinted values in the theme header (`themes/light.css:119-136`, `themes/dark.css:126-151`).
Use the "flat" columns below. Where a theme variable has two values, the table lists the flat one first.

Screenshots reviewed: `screenshots/feat/gpui-migration/compare/{tauri,gpui}-{details,palette,quickopen,preview,contextmenu}.png`
(1920x1080 captures; px figures quoted from them are at 1x).

---

## 12. Global tokens (read first; everything else references these)

### Typography
| Token | Value | Source |
|---|---|---|
| `--font-family` | `"Inter Variable","Inter",-apple-system,BlinkMacSystemFont,"Segoe UI Variable","Segoe UI","Cantarell","Noto Sans",sans-serif` | `routes/+page.svelte:383` |
| caption / body / subtitle / title | 11 / 14 / 16 / 20 px | `+page.svelte:384-387` |
| weights | normal 400, medium 500, semibold 600, bold 700 | `+page.svelte:388-391` |
| letter-spacing | tight -0.01em (body default), normal 0, wide 0.04em | `+page.svelte:392-394`, body `:81` of the style block (`letter-spacing: var(--letter-spacing-tight)`) |
| line-height | tight 1.2, normal 1.5 (body) | `+page.svelte:395-396` |
| code font | `"Cascadia Code","Fira Code","Consolas",monospace` (preview text/markdown code) | `components/PreviewTextDocument.svelte:35,184` |
| smoothing | `-webkit-font-smoothing: antialiased` | `+page.svelte` body block |

GPUI note: Inter is the right family; load Inter Variable as an embedded font (the WebView bundles it) rather than relying on system fallback. The GPUI screenshots render the system sans (Ubuntu/Cantarell look), which is the single most pervasive visual difference.

### Spacing / radii / motion / z
- Spacing: xxs 2, xs 4, sm 8, md 12, lg 16, xl 24 px (`+page.svelte:411-416`, block starting at the `/* Spacing */` comment).
- Radii: sm 8, md 12, lg 16, pill 999, window 10 (`+page.svelte:399-403`).
- Selection indicator width 3px (`+page.svelte:423`).
- Transitions: fast 80ms, normal 150ms, slow 250ms (all `cubic-bezier(0.25,0.1,0.25,1)` except slow `(0,0,0,1)`) (`+page.svelte:406-408`).
- Z: modal 1000, popover 1100, menu 1200, progress 1300, toast 1400 (`+page.svelte:426-430`).
- Text selection colour: accent @30% (`+page.svelte`, `::selection`).
- Scrollbar: 8px gutter, thumb pill, 3px transparent border (thumb visual 2px), idle `--text-tertiary` @55%, on hover-of-scroller accent @60% with 2px border, on thumb hover accent with 1px border (`+page.svelte`, `::-webkit-scrollbar*` block).

### Palette (hex / rgba, from `themes/light.css`, `themes/dark.css`)
| Token | Light | Dark |
|---|---|---|
| `--accent` | `#0066cc` (`light.css:21`) | `#4cc2f4` (`dark.css:22`) |
| `--accent-light` | `#60cdff` | `#98ecff` |
| `--accent-dark` | `#004a94` | `#0078d4` |
| `--text-primary` | `#1d1d1f` | `#e8e8ed` |
| `--text-secondary` | `#5d5d5d` | `#afafb4` |
| `--text-tertiary` | `#6b6b6f` | `#9f9fa2` |
| `--text-on-accent` | `#ffffff` | `#000000` |
| `--background-solid` | `#f5f5f7` | `#1c1c1e` |
| `--background-mica` | `rgba(245,245,247,0.88)` | `rgba(28,28,30,0.96)` |
| `--background-acrylic` (dialogs/menus) | `rgba(255,255,255,0.72)` | `rgba(38,38,40,0.92)` |
| `--background-card` (pane/titlebar fill) | `rgba(255,255,255,0.72)` | `rgba(44,44,46,0.6)` |
| `--background-card-secondary` (sidebar/status/preview fill) | `rgba(249,249,251,0.55)` | `rgba(38,38,40,0.5)` |
| `--surface-stroke` (flat) | `rgba(0,0,0,0.05)` (`light.css:121`) | `rgba(255,255,255,0.08)` (`dark.css:129`) |
| `--surface-stroke-flyout` (flat) | `rgba(0,0,0,0.03)` | `rgba(255,255,255,0.10)` |
| `--divider` (flat) | `rgba(0,0,0,0.06)` | `rgba(255,255,255,0.06)` |
| `--subtle-fill-secondary` (hover, flat) | `rgba(0,0,0,0.035)` | `rgba(255,255,255,0.07)` |
| `--subtle-fill-tertiary` (active, flat) | `rgba(0,0,0,0.022)` | `rgba(255,255,255,0.04)` |
| `--control-fill` | `rgba(255,255,255,0.7)` | `rgba(255,255,255,0.07)` (flat) |
| `--control-fill-secondary` | `rgba(249,249,249,0.5)` | `rgba(255,255,255,0.09)` (flat) |
| `--control-fill-tertiary` | `rgba(249,249,249,0.3)` | `rgba(255,255,255,0.04)` |
| `--control-stroke` (flat) | `rgba(0,0,0,0.05)` | `rgba(255,255,255,0.10)` |
| `--address-bar-bg` / `-stroke` | `rgba(0,0,0,0.04)` / `rgba(0,0,0,0.12)` (`light.css:60-61`) | `rgba(255,255,255,0.12)` / `rgba(255,255,255,0.18)` (`dark.css:65-66`) |
| `--address-bar-bg-hover` / `-stroke-hover` | `rgba(0,0,0,0.06)` / `rgba(0,0,0,0.18)` | `rgba(255,255,255,0.16)` / `rgba(255,255,255,0.24)` |
| `--address-bar-highlight` (inset top 1px) | `rgba(255,255,255,0.5)` | `rgba(255,255,255,0.04)` |
| `--focus-stroke-outer` (flat) | `#000000` | `#ffffff` |
| critical / success / caution | `#c42b1c` / `#0f7b0f` / `#9d5d00` | `#ff6b6b` / `#69db7c` / `#ffd43b` |
| `--icon-folder` | `#e8a800` (`light.css:104`) | `#ffc83d` (`dark.css:109`) |
| opacity tokens (sidebar/toolbar/content/titlebar/statusbar) | 1 | 0.94/0.94/0.92/0.94/0.94 in premium; **1 in flat** (`dark.css:146-150`) |

Shadows (premium shadows trimmed in flat mode):
- `--shadow-flyout` flat: light `0 8px 24px rgba(0,0,0,.12), 0 2px 8px rgba(0,0,0,.06)` (`light.css:134`); dark `0 8px 24px rgba(0,0,0,.5), 0 2px 8px rgba(0,0,0,.3)` (`dark.css:144`).
- `--shadow-dialog`: light `0 32px 64px rgba(0,0,0,.18), 0 4px 24px rgba(0,0,0,.1)`; dark `0 32px 64px rgba(0,0,0,.6), 0 4px 24px rgba(0,0,0,.35)` (`light.css:84`, `dark.css:89`).
- `--shadow-tooltip`: light `0 4px 12px rgba(0,0,0,.1)`; dark `0 4px 12px rgba(0,0,0,.45)`.
- `--shadow-card` flat: light `0 1px 3px rgba(0,0,0,.05), 0 0 1px rgba(0,0,0,.03)`; dark `0 1px 4px rgba(0,0,0,.2), 0 0 1px rgba(0,0,0,.15)`.

GPUI note: GPUI has `.shadow(Vec<BoxShadow>)` (multi-layer) and `.shadow_lg()` helpers (`gpui-pre-0.3.15/src/styled.rs`); build the shadows above as explicit `BoxShadow` vectors. There is no CSS-style `color-mix`; precompute alpha-over-solid colours in the theme module (formulas in 1).

---

## 1. Window

**Frame.** The main window is created in Rust with `.decorations(cfg!(target_os="macos"))` so Linux and Windows get **no OS title bar**; the app draws its own (`src-tauri/src/lib.rs:798-799`). `tauri.conf.json` declares `"windows": []` (`src-tauri/tauri.conf.json`, `app.windows`); the window is built programmatically at 1200x800 (`lib.rs:798`). `html` is transparent with `border-radius: var(--radius-window)` = **10px** and `overflow:hidden` (`+page.svelte`, `:global(html)`); `body` paints the theme and draws the border as **`box-shadow: inset 0 0 0 1px var(--surface-stroke)`** (not a CSS border) with the same 10px radius.

**Material.** Translucency is a platform material chosen in Rust (`src-tauri/src/translucency.rs:1-15`): macOS NSVisualEffectView vibrancy `Sidebar`; Windows 11 22H2+ acrylic, Win11 21H2 Mica; **Windows 10 and Linux: no material** (setting hidden). Applied only on macOS/Windows with `.transparent(true).effects(...)` (`lib.rs:853-855` area, `#[cfg(any(macos,windows))]`). So on Linux the WebView window is an opaque-colour window: `lib.rs:851-855` applies `.transparent(true)` only under `#[cfg(any(target_os = "macos", target_os = "windows"))]`, and `premiumTheme` (off by default, `settings.svelte.ts:96,178`) only toggles `data-premium` surface tints (`+page.svelte:112-123`); it never makes the window transparent.

**Correction (2026-12-05, round 2):** this section said the gradient in the WebView captures came from "the layered theme surfaces, not an OS blur". That was wrong. On the capture machine, the see-through window is the compositor's work. The user's Hyprland config sets `opacity 0.9` on every window whose class fully matches `tauri-explorer` (`~/.config/hypr/hyprland.lua:478`, rule `tauriexpl-opacity`; `theme.window_opacity` subtracts 0.06 in light mode, `theme.lua:40-47`). Its decoration blur then frosts the wallpaper behind the window (`hyprland.lua:217-231`: size 8, 2 passes, vibrancy 0.2). `hyprctl getprop <window> opacity` reports 0.9 for the running WebView window.

The GPUI shell's app_id is `tauri-explorer-gpui` (`explorer-gpui/src/ui/mod.rs`), which that rule does not match, so the GPUI window stays opaque. The faithful port keeps the app opaque on Linux, like the WebView. Painting 0.9 alpha in-app would make GPUI translucent on every compositor, which the WebView never is. The compare captures add the same rule at runtime for the GPUI class only (`hl.window_rule({ match = { class = "^tauri-explorer-gpui$" }, opacity = "0.90 0.90" })`, gone on the next Hyprland reload). Making the user's own rule cover GPUI is a dotfiles decision: either extend the class regex, or give GPUI the `tauri-explorer` app_id. The second would also apply `tauriexpl-picker-popup`, which floats any `tauri-explorer` window whose initial title does not end in " - Tauri Explorer".

**Surface stack (opaque/Linux case, light).**
- Body = `color-mix(--background-mica, --bg-opacity)` over `--background-solid`: `rgba(245,245,247,0.88)` over `#f5f5f7` (`+page.svelte`, `body`; `--window-base`, `layouts/window-surfaces.css:14`). `--bg-opacity` is set at runtime from a setting (`+page.svelte:109`), default 1.
- `.explorer` (app root) adds `backdrop-filter: blur(60px) saturate(125%)` over the same mica fill (`+page.svelte`, `.explorer`). This blur only has an effect when something translucent is behind it (macOS/Windows material, or a theme background image `.theme-background-layer`, `+page.svelte:562-571`).
- Pane fill = `--background-card` at `--content-opacity` (`window-surfaces.css:15`): light `rgba(255,255,255,0.72)` over the mica base. Effective flat colours:
  - Light pane ~ `#fdfdfd`-ish (white 72% over #f6f6f7); title bar uses the same card fill; sidebar/status/preview use `--background-card-secondary` (49-55% white) so they read **slightly greyer** than the pane.
  - Dark pane: `rgba(44,44,46,0.6)` over `rgba(28,28,30,0.96)`+`#1c1c1e` ~ `#2a2a2c`; sidebar/status `rgba(38,38,40,0.5)` ~ `#252527`.
- Under a native material (`:root[data-material]`) each surface is its opaque colour faded to `--material-surface-coverage` (default 0.82) (`window-surfaces.css:77-85`).

GPUI note: `WindowOptions.window_background = WindowBackgroundAppearance::Blurred` exists (`gpui-pre-0.3.15/src/platform.rs:2996-3016`; variants Opaque/Transparent/Blurred/MicaBackdrop/MicaAltBackdrop). Wayland honours it through `ext-background-effect` or KDE blur (`gpui-pre-linux-0.3.15/src/linux/wayland/window.rs:2506-2545`), silently a no-op elsewhere. To match the WebView on Linux (opaque), keep `Opaque` and paint the colours above; use `Blurred`/`MicaBackdrop` only on macOS/Windows with alpha 0.82 coverage. Window radius: GPUI client-side decorations take `set_client_inset`/`window_decorations` (`platform.rs:871,1480-1490`); draw a 10px-rounded root div with a 1px inset stroke `--surface-stroke` if running undecorated. Current GPUI options use the system title bar (`explorer-gpui/src/ui/mod.rs:67-81`, `appears_transparent:false`) so none of this exists yet.

**Title bar** (`components/TitleBar.svelte:222-234`):
- Height **38px**, flex `align-items:flex-end` (tabs sit on the bottom edge), background `--titlebar-surface` (= pane fill), bottom edge `box-shadow: 0 1px 0 var(--surface-stroke)`; in the default layout the shadow is removed and replaced by the tab outline plus 1px `padding-bottom` (`layouts/default.css:50-54`).
- Default layout shades the **strip** (not the active tab) with `--default-strip-shade`: light `color-mix(color-mix(text-primary 75%, accent) 10%, transparent)` (~ rgba(30,40,60,0.10) cool grey); dark `rgba(0,0,0,0.4)` (`default.css:30-33`). The **active tab is a hole in that shade**, so it shares the pane colour; outline = `color-mix(text-primary 10%, transparent)` (`default.css:36`). This is exactly the look in the WebView captures: grey strip, white active tab fused to the white pane, 2px accent top border.
- Window controls: container `align-self:center; margin-left:4px`; each button **34x30**, radius 8, icon 10x10 stroke 1px `currentColor`, colour `--text-secondary`; hover bg `--control-fill-secondary` + `--text-primary`; close hover bg `--system-critical` + white; press `scale(.95)` (`TitleBar.svelte:295-334`). Order: minimise, maximise/restore, close (`TitleBar.svelte:177-215`). Glyphs: `M0 5H10` / rect 1..9 / X `M1 1L9 9M9 1L1 9` round caps.
- The title bar is shown when integrated title bar OR window controls OR tab strip visible (`domain/titlebar.ts:31-37`); on Linux/Windows window controls default on, so **the row and the one tab show even with a single tab** (`titlebar.ts:26-28`, `showTabStrip` rationale `:44-66`). The controls follow `showWindowControls` (default on; the user runs with it off): off, a lone single-pane tab hides the whole row (2026-12-07, `domain/titlebar.rs`).

GPUI note: `gpui_component::TitleBar` exists (`gpui-component-0.12.0/src/title_bar.rs:47`, `TitleBar::window_options()` / `title_bar_options()` at `:64-86`; Linux client-side close via `on_close_window` `:100`). It supplies drag/double-click/controls, not tabs; compose the tab strip inside it. Height must be overridden to 38.

---

## 2. Tab strip

Container `.tab-area`: height **34px**, `padding-left:12px`, `gap:1px`, transparent (`components/window-tab-bar.css:105-118`).

**Tab** (`window-tab-bar.css:164-209`): height **30px**; padding `0 5px 0 12px`; gap 8px; `font-size:12px; weight 500; letter-spacing:-0.01em`; colour `--text-secondary`; radius `8px 8px 0 0`; **max-width 220px**; `border-top: 2px solid var(--surface-stroke)`; bg `--control-fill-tertiary` (inactive, but the default layout forces inactive bg transparent and border-top transparent, `layouts/default.css:90-93`). Separator: 1px `--divider` at 50% opacity, inset 8px top/bottom, right edge (`:231-240`), hidden next to the active tab (`default.css:96-98`) and on hover.
- **Hover (inactive):** pill overlay inset `4px 2px 3px 2px`, radius 8, fill `--control-fill-secondary`; text `--text-primary`; icon scales 1.05 (`:246-260,437`). Beside the active tab the pill keeps 10px clear on that side (`.tab.before-active` / `.after-active`, `:252-255`), so it never meets the foot's flare. GPUI: `tabs.rs` (the pill's `inset`), tested by `tests/ui_tabs.rs` `hovering_an_inactive_tab_shows_only_its_pill` in light and dark.
- **Active:** `border-top: 2px solid var(--accent)`; weight 600; colour `--text-primary`; fused to the pane via two 14px concave "fillet" feet (`--fillet: min(14px, tabWidth/2)`) drawn with radial gradients and a 1px `--surface-stroke` ring (`:288-332,349-379`). Side hairlines `--surface-stroke` stop at the fillet tangent. The circle inside each foot is a hole (transparent), not the strip's colour: whatever lies under it, the strip or a neighbour's hover pill, shows through. GPUI has no masks, so `fillet_foot` paints the flare as the border of a quad centred on the foot's outer top corner (border 15, outer radius 29, so the inner, transparent radius is 14) plus a 1px stroke ring. The tab scroller clips at its own box, so while the strip fits it overhangs the buttons after it by `TAB_BLEED` (15px, cancelled by a negative margin) and the last tab keeps its right foot; an overflowing strip keeps it in the scroll extent's trail. Tested by `every_active_tab_stands_on_both_feet` (only, first, middle and last tab, both ends of an overflowing strip; light and dark). In the default layout the tab background is transparent (hole in the shade) (`default.css:103-107`). Active min seed width 34px.
- **Icon:** folder glyph filled `--accent` at 0.85 opacity (1.0 active/hover) (`:432-451`); git-repo tabs use a branch icon (see capture: git-branch glyph in accent). Title: flex 1, max-width 150px, fades out at the right edge via a 16px mask instead of ellipsis (`:457-486`); tabs narrower than ~34px go icon-only (`.compact`, `:101-104`).
- **Close button:** 18x18, radius 4, `--text-tertiary`, margin-left -4px; `opacity:0` and scale .85 until tab hover; always visible on the active tab; hover bg `--control-fill-secondary` + `--text-primary` + scale 1.1 (`:497-540`). On inactive tabs it overlays the title end (absolute, right = pad-r).
- **New-tab (+) button:** 30x30, margin-left 4px, margin-bottom 2px, radius 6, 1px transparent border, colour `--text-tertiary`; hover bg `--control-fill-secondary`, border `--surface-stroke`, text primary, rotate 90deg (`:542-569`). Placed right after the last tab.
- Overflow: scroll buttons 24x30 and picker 30x30 radius 8 (`:87-95`); edge fade mask 24px.
- Drag-reorder: dragged tab opacity .5, dashed 1px accent outline, offset -3 (`:625-640`).
- Visibility rule: strip shows if >1 tab, or a renameable single tab, or the row is held open by window controls/integrated bar (`titlebar.ts:49-73`). On Linux/Windows that means **always**. With Show Window Controls off, one tab of one pane hides the row.

GPUI note: `gpui_component::tab::{TabBar, Tab}` exist (`tab/tab_bar.rs:52`, `tab/tab.rs:535`; variants `.pill() .outline() .segmented() .underline() .folder()` at `tab_bar.rs:100-124`, `.max_width()` `:138`, `.prefix()/.suffix()` `:154-160`). `.folder()` is the nearest to Chrome-style fused tabs; the concave fillets and strip hole need custom paint (a `canvas`/path or a pre-baked 9-slice). A pragmatic version: grey strip div, active tab div with accent 2px top border and pane-coloured bg, 8px top radii, no fillets.

---

## 3. Sidebar

Container width **240px default**, min 180, max 400, persisted `explorer-sidebar-width` (`components/Sidebar.svelte:12-16`). Surface `--sidebar-surface` (= `--background-card-secondary` fill; in the default layout shares the pane colour, `default.css:119-120` note), right edge `box-shadow: 1px 0 0 var(--divider)` (`Sidebar.svelte:42-54`). Vertical scroll.

`.nav-section` padding 4px (`FilesSidebarView.svelte:604-608`). Dividers between sections: 1px `--divider`, margin `6px 12px` (`:610-614`).

**Section header** (`:616-640`): button, padding `6px 8px`, gap 6, radius 4, **11px, weight 600, UPPERCASE, letter-spacing 0.04em**, colour `--text-tertiary`; hover bg `--subtle-fill-secondary`. Chevron 12x12, path `M4 3L7 6L4 9`, stroke 1.25 round, colour tertiary, rotates 90deg when expanded (`transition 80ms`) (`:331-333`, `.chevron.expanded` `:644`). Labels: "Bookmarks", "Drives" (when any), "Cloud" (when any), "Recent" (`:331-338,464,499,546-552`).

**Row (`.nav-item`)** (`:655-670`): padding `7px 12px`, gap **10px**, **min-height 34px**, radius 8, **font 13px**, colour `--text-primary`; hover `--subtle-fill-secondary`, active `--subtle-fill-tertiary`; focus 2px `--focus-stroke-outer` outline inset. `.section-content` has `gap:1px; padding-left:4px` (`:648-653`). Icons: 16x16 viewBox 16, **stroke 1.25, round caps/joins, no fill**, `color` set inline per row. Drive-detail text 11px tertiary (`:711-716`).

**Per-row icon colours** (`domain/quick-access.ts:25-29`, rendered at `FilesSidebarView.svelte:353-375`):
| Row | Glyph | Colour |
|---|---|---|
| Downloads | arrow down onto tray line `M8 2V10M8 10L5 7M8 10L11 7M3 12H13` | `#0078d4` |
| Documents | page with folded corner + 3 text lines (15x15) | `#2b579a` |
| Pictures | rect 12x10 r1 + dot + mountain line | `#008272` |
| Videos | rect 9x8 + camera wedge | `#a855f7` |
| Music | two-note path | `#f472b6` |
| Recycle Bin (`:433-439`) | bin outline + two inner bars | `#d97706` |
| Drive/removable (`:474-477`) | rect 12x8 r1.5 + dot + two tabs | `#10b981` |
| Cloud (`:521-523`) | cloud outline | `#3b82f6` |
| User bookmark | folder outline, 15%-opacity fill | `--icon-folder` (or named-folder colour) |
| Recent item | filled folder at 70% | `--icon-folder` |

Default Bookmarks content: Downloads, Documents, Pictures, Videos, Music, then Recycle Bin (if `showRecycleBin`) (`:342-440`). **There is no "Home" row in the WebView** (GPUI adds one; remove or hide it). Recent section: below a divider, header "RECENT" with chevron, rows = folder icon + name (truncate), hover shows 18x18 remove button right 8px (`:722-740`). Drop highlight: accent 10% fill + 2px dashed accent outline (`:742-747`).

GPUI note: `gpui_component::sidebar` module exists (`gpui-component-0.12.0/src/sidebar/`); but the WebView row spec is simple enough to hand-build (div 34px, `.gap_2p5()`, `.rounded(px(8))`). Icons: bundle the stroke SVGs above as assets and tint via `text_color`.

---

## 4. Address bar / breadcrumbs

Bar (`components/NavigationBar.svelte:467-476`): height **40px**, padding `4px 10px`, gap 6, bg `--navbar-surface` (= `--background-card-secondary`; transparent under a material), `border-bottom: 1px solid var(--divider)`. Nav buttons container gap 2: back/forward/up each **28x28**, radius 8, glyph colour `--text-primary`, disabled opacity .4, hover `--subtle-fill-secondary`, press scale .96 (`:485-534`). Hidden when bar < 400px wide.

**Field** (`.breadcrumbs-container`, `:541-555`): height **30px**, padding `0 10px`, **radius 999 (full pill)**, bg `--address-bar-bg`, `1px solid --address-bar-stroke`, `box-shadow: inset 0 1px 0 --address-bar-highlight`, flex 1. Hover: bg/stroke -hover (`:571-574`). Focus-within/editing: border `--accent`, bg `--control-fill-secondary`, ring `0 0 0 2px accent@15%` (`:561-565`).

**Crumb** (`:576-591`): padding `3px 8px`, gap 4, **13px weight 500**, colour `--text-primary`; background `--breadcrumb-bg` which is **transparent in flat mode** (the 12px-radius accent-tinted pills only exist with premium, `light.css:67-71,128-132`); radius 8 (`--radius-sm`) fallback; hover `--subtle-fill-secondary`. **Current (last) crumb:** weight 600, colour `--accent` (`:652-656`), bg transparent in flat. Root/anchor (home) crumb: padding `3px 4px`, colour `--text-tertiary`, 16x16 home-outline icon (`:593-596`). Drive anchor icon green `#10b981` (`:624-628`).

**Separator:** chevron-right in `--text-tertiary` between crumbs, in a `caret-btn` (padding `4px 2px`, radius 3; hover bg `--subtle-fill-secondary`, text primary) (`:658-682`); this is also the sibling-folder dropdown trigger. Ellipsis crumb opacity .5.

GPUI note: `gpui_component::breadcrumb` exists (`src/breadcrumb.rs`) but a bespoke row (pill container `.rounded_full()`, `.border_1()`) is closer. Needs: pill container with 1px stroke and bg; last segment accent + semibold; home icon first.

---

## 5. Details view

**Column headers** (`components/DetailsView.svelte:345-443`): sticky grid, padding `6px 16px`, bg `--column-header-surface` (= `--background-solid`; transparent under a material), `border-bottom:1px solid var(--divider)`. Each header: flex, gap 6, padding `4px 8px`, radius 3, **11px, weight 600, UPPERCASE, letter-spacing 0.04em**, colour `--text-tertiary`; hover bg `--subtle-fill-secondary` + `--text-primary`; active sort column `--text-primary`; sort glyph arrow (opacity .7), e.g. "NAME ↑". Column separators: 1px `--divider`, inset 20% top/bottom, centred on an 8px resize handle at the column's right edge (`:366-389`); hover tints accent@30%.

**Default columns** (`domain/detail-columns.ts:3-14`): Name 300 (min 150), Date modified 180, Type 140, Size 100, Length 90 (min 60), Resolution 160, Date opened 180 (hidden by default), Prompt 260 (lineage only). Default visibility: date, type, size, length, resolution on; opened off (`composables/use-column-resize.svelte.ts:15`). Grid template = widths in px in that order (`detail-columns.ts:25-27`); header row and each row share it. Labels as shown: "Date modified", "Type", "Size", "Length", "Resolution" (upper-cased by CSS). In the capture, the Name column gets ~318px of the row because rows add 16px side padding + 3px bar.

**Row** (`components/FileItem.svelte:296-315`): grid same template, padding `4px 16px`, **height 32px** (`--details-row-height`, `state/layout.svelte.ts:106`; compact density 22px, hairline 28px), `border:1px solid transparent; border-left-width:3px`, radius 8, colour `--text-primary`. Names 14px body (via `EntryName`).
- **Hover:** bg `--subtle-fill-secondary`; active `--subtle-fill-tertiary` (`:317-323`).
- **Selected** (`:330-345`): bg **accent @ 8%** (`color-mix(accent 8%, transparent)`), **left border 3px solid `--accent`**, radius `0 8px 8px 0` (square left), **full row width** (spans the whole list, not just the columns; capture shows it across to the preview divider). Selected+hover: bg `--subtle-fill-tertiary` (so hover darkens only slightly) (`:343-345`).
- Cut/hidden/empty-folder: text `--text-secondary`, icon opacity .5-.55 (`:352-366`). In-clipboard tint `rgba(0,120,212,.06)` + 1px `rgba(0,120,212,.2)` border (`:368-371`). Drop target `rgba(0,120,212,.15)` + 1px accent outline.
- **Name cell:** gap 10; icon box **22x22**; text ellipsis; **expand caret** (`.peek-caret`) 22x24 slot, glyph `--text-secondary`, hover bg `--subtle-fill-tertiary`, radius 8, only on folders (visible `>` at x~283 in the capture), `margin-right:-10px` (`:290-293`). Selected peek rows draw the bar at the row's indent.
- **Date / Type / Size / Length / Resolution cells:** **11px**, colour `--text-tertiary`, ellipsis (`:443-455`). Size and Length **right-aligned**, `padding-right:8px`; Length tabular-nums (`:457-465`). Empty values render "—" at opacity .3 (`.empty-cell`, `:467-469`); Resolution shows "—" for non-images, Size shows "—" for folders. Type text e.g. "File folder", "CSV File", "Markdown Document", "BIN File" (`domain/file-types.ts:27`, fallback `${EXT} File` `:260ish`). Date is relative ("now", "2m").
- Name colour is `--text-primary` (14px). Date/type/size are visibly smaller and greyer than the name; GPUI currently uses 13px/secondary for all.

GPUI note: `gpui_component::table` / `list` exist (`src/table`, `src/list`), but a custom virtualised `uniform_list` with a CSS-like grid (fixed px widths) is simpler. Selection = one div `.w_full().border_l(px(3)).border_color(accent).bg(accent.opacity(0.08)).rounded_r(px(8))`.

---

## 6. File icons

Default pack: `material` (`domain/icon-themes.ts:5-9`: unset suggestion -> `material`). Rendered by `FileIcon.svelte` -> `MaterialFileIcon.svelte`: a 16x16 `<svg viewBox="0 0 48 48">` `<use>` of a symbol in `components/icons/material-sprite.svg` (sources `components/icons/material/*.svg`, 44 files) (`MaterialFileIcon.svelte:7-20`). Icons are **filled, two-tone, flat shapes** (a coloured page/shape with a white glyph), not outlines. Per-category override vars `--icon-document/code/image/archive/media/executable` and `--icon-file-tint` are **unset in light/dark**, so the SVG's own fallback colours apply:

| Identity (ext -> identity `file-icon-identity.ts:109-135`) | Fill colours (from the SVG) |
|---|---|
| file / text (txt, log, unknown e.g. .bin) | body `#8a9bb5`, folded corner `#c5d2e1`, white lines |
| markdown (md) | `#2384e8` with white "M↓" |
| json | braces stroke `#efb51b`, centre dot `#00bdca` |
| spreadsheet (csv, xlsx) | `#14773f` / `#23bd66`, white grid |
| word (doc, docx) | `#165bb4` / `#2498ea` |
| presentation | `#b84d2b` / `#ed8650` |
| pdf | `#ea3751` / `#ff8a9b` |
| image | `#553b87`, `#a867e8`, `#ee53b7`, `#fff2d8` |
| archive | `#38404c` body, `#f4a519` / `#ffd45e` |
| audio | `#9b53ea` / `#e637bb` |
| video | `#35414d` / `#fa684d` |
| code (generic) | `#3995be` / `#81d8ec` |
| typescript / javascript | `#1976d2`,`#29b6f6` / `#252830`,`#ffa51f`,`#ffcf29` |
| python / rust / go / java | `#078bd0`,`#ffd43b` / `#bd482d`,`#f5683a` / `#008ba6`,`#00b8ce` / `#208db7`,`#f18b35` |
| html / css / sass | `#ef642e`,`#ff9452` / `#6557e8`,`#8e81fc` / `#d764a2`,`#f1a6d0` |
| yaml / config / shell | `#e65a73`,`#fa9a9a` / `#43bdd0`,`#778ca8` / `#338b71`,`#8de1ad` |
| executable / shortcut | `#3e9cbf`,`#5bd2b1` / `#398dce` |
| database / font | `#209eaa`,`#74d3d1` / `#9270d6` |
| git / docker | `#ed6645` / `#259bdc`,`#6ad4ed` |

(Colour list generated from `components/icons/material/*.svg` fills; category mapping `file-icon-identity.ts:19-26`.) The legacy "classic" pack colours come from `domain/file-types.ts` `FILE_COLOR_MAP` (`:144-190`, e.g. txt `#2b579a`, csv `#217346`, json `#f5a623`, md `#083fa1`, pdf `#d13438`, zip `#744da9`, default `#6d6d6d` via `getFileIconColor` `:267`); only used if the user picks Classic.

**Folders** (`components/FolderIcon.svelte`): small = 18x18 viewBox at 16px, two filled paths (body full opacity + tab at .6) in `--icon-folder` (**light `#e8a800`, dark `#ffc83d`**, fallback `#ffb900`) (`FolderIcon.svelte:11,28-31`). Special names overlay a glyph from `icons/folder-glyphs/*.svg` (src, docs, assets, tests, images, node, git, .vscode, ...) (`special-folder-icons.svelte.ts`); git repo folders tint `--icon-git-badge` (= `--accent`) with a branch decoration; symlinked folders get an arrow. In the capture, `assets`/`docs`/`src` show the gold folder with a small glyph and a git/link decoration. GPUI draws plain outline folders and outline file glyphs; port the material sprite (render the same 48-unit SVGs via `svg().path(...)`/asset) and recolour folder to `--icon-folder`.

GPUI note: gpui supports `svg()` elements with asset paths and `text_color` tinting, but multi-colour SVGs render monochrome through `svg()` (it uses the alpha mask); for two-tone icons rasterise to PNG at 16/32px or use `img()`.

---

## 7. Status bar

(`components/StatusBar.svelte:72-130`) Height **28px**, padding `0 16px`, bg `--statusbar-surface` (= `--background-card-secondary`), top edge `box-shadow: 0 -1px 0 var(--divider)`, font **11px**, colour `--text-secondary`. Left group gap 8: "8 items (3 folders, 5 files) — 244.4 KB" in `--text-secondary`, separator "|" (`--text-tertiary`, opacity .5), then "1 selected (6 bytes)" in **`--accent`** (`.selected-info`). Right: current path, `--text-tertiary`, ellipsis with `direction: rtl; text-align:right` (so the **tail** of the path is kept and the start truncates; the leading "/" is dropped visually, as in the capture).

GPUI note: `gpui_component::status_bar` exists (`status_bar.rs:42-58`, `.left()/.right()`); colours/size must be set per above. GPUI currently matches layout but selection text isn't accent-coloured in the details capture ("1 selected" is blue in both; keep) and the font is 11px in both; the path should truncate from the left.

---

## 8. Preview pane

Dock width **280px** default (min 160, max 600) (`domain/preview-size.ts:12`, `settings-numbers.ts:16`). Pane (`PreviewPane.svelte:441-456`): `border-left:1px solid var(--divider)`, bg `--preview-surface` (= `--background-card-secondary`), inset var `--preview-info-inset: 16px`.

**Header** (`:636-666`): flex column gap 6, padding `16px 16px 14px`, `border-bottom:1px solid var(--divider)`. **Name:** 14px, weight 600, `--text-primary`, ellipsis. **Type badge** below it: inline-flex, **10px, line-height 1, uppercase, letter-spacing .03em, weight 500**, colour `--accent`, bg `accent @12%`, padding `3px 8px`, **pill radius**. E.g. "TEXT DOCUMENT", "MARKDOWN DOCUMENT". (GPUI puts name and badge on one line with a sentence-case grey badge; it should stack.)

**Content** (`.preview-content`, flex 1, scroll). Text preview: padding 16, monospace 12px (`--preview-font-size`), line-height 1.6, `--text-secondary`, pre-wrap (`PreviewTextDocument.svelte:33-43`). Markdown: padding 16, 12px, line-height 1.65, `--text-secondary`; headings colour **`--accent-light`** (light `#60cdff`, dark `#98ecff`), weight 600, line-height 1.3, margin `14px 0 6px`; h1 1.4167em with `border-bottom:1px solid var(--divider)`, padding-bottom 4; h2 1.25em; links accent; inline code mono, bg `--subtle-fill-secondary`, padding `1px 4px`, radius 3; `pre.md-code` bg `--subtle-fill-secondary`, 1px `--divider` border, radius 8, padding `10px 12px`, margin `8px 0`; ul/ol padding-left 22; blockquote 3px accent left bar, tertiary text; tables 1px divider borders, th bg `--subtle-fill-secondary` (`PreviewTextDocument.svelte:56-252`). Syntax colours: `themes/syntax.css`.

**Info section** pinned to the bottom (`PreviewPane.svelte:802-838`): `border-top:1px solid var(--divider)`; each row flex space-between, **11px**, padding `8px 16px`, `border-bottom: 1px solid var(--divider)` (last none); label `--text-tertiary`, value `--text-secondary` right-aligned ("Size 6 bytes", "Modified 2m"). Empty state: centred 40px page glyph at .25 opacity + caption, tertiary, padding 32 (`:623-634`).

GPUI note: the GPUI capture already has the info rows right; fix the header stack, the markdown heading colour (it renders black h1), and the border-left divider.

---

## 9. Command palette and Quick Open

Shared modal host `Modal.svelte` with `align="top"`, `topOffset="15vh"` (`CommandPalette.svelte:165-166`, `QuickOpen.svelte:240`): overlay `position:fixed; inset:0; background: rgba(0,0,0,0.4); backdrop-filter:none` (top-aligned variant), `padding-top: 15vh` (`Modal.svelte:238-246`); non-top modals use `rgba(0,0,0,.3)` + `blur(4px)` (`:218-222`). **Opens with no animation** (`:245`).

**Dialog box** (`CommandPalette.svelte:253-261`, `QuickOpen.svelte:390-398`): width **600px** (max 90vw), bg **`--background-solid`** (opaque), `1px solid --surface-stroke`, radius **16px**, shadow `0 25px 50px -12px rgba(0,0,0,.25)`, `overflow:hidden`.

**Input row:** padding 16, gap 8 (palette) / 12 (quick open), `border-bottom:1px solid var(--divider)`. Palette prompt glyph ">" **18px weight 600 `--accent`** (`:273-278`); Quick Open uses a 16px search (magnifier) icon in `--text-tertiary` (`:410-413`). Input: transparent, **no border, no outline, no focus ring**, 16px, `--text-primary`, placeholder `--text-tertiary` ("Type a command..." / "Search files..."). (GPUI draws a bordered, blue-ringed text box: wrong.)

**List:** container `max-height: 400px`, scroll; list padding 8 (`:294-303`). **Row** (`.command-item`/`.result-item`): flex, gap 12, padding `10px 12px`, **radius 12**, hover `--subtle-fill-secondary`, **selected = solid `--accent` bg with `--text-on-accent` text** (`:305-323`). Visible rows ~ 9.5 in the 400px area (row pitch 41px in the capture: 10+10 padding + ~21 line).
- Palette row: **category column** (11px, UPPERCASE, letter-spacing .05em, `--text-tertiary`, **min-width 80px**, left of label) (`:325-337`; selected: on-accent @70%), then **label** (flex 1, **14px, weight 500**) (`:339-346`), then **right-aligned shortcut chips** (`:372-405`): each key is a `<kbd>` min-width 20, **height 20**, padding `0 6px`, bg `--subtle-fill-tertiary`, `1px solid --control-stroke`, **radius 4**, 11px, `--text-secondary`, centred; keys joined with a "+" glyph (12px tertiary) between chips, gap 2. Selected row chips: bg `rgba(255,255,255,.2)`, no border, on-accent text. Toggle badge (ON/OFF) 10px bold pill (`:348-370`).
- Quick Open row (`QuickOpen.svelte:466-570`): file icon, then two lines: **name 14px/500** over **path 12px `--text-tertiary`** (ellipsis), then right pills (`recent`/score/kind: 11px, padding `2px 6px`, radius 4, bg `--subtle-fill-secondary`); directory rows get a **2px left border `--icon-folder`** (padding-left 10) and a gold "folder" kind chip; section label ("RECENT"): padding `8px 16px 4px`, **11px, 600, UPPERCASE, .05em**, tertiary (`:557-564`). Selected: accent bg, path/score on-accent @80%, icon forced white (`filter: brightness(0) invert(1)`), downvote button (24x24, appears on hover/selected).
- "No results": centred, 14px, `--text-secondary`, padding 24 (`:611-620`).

**Footer hint bar** (`:418-447` / `:643-672`): flex gap 16, padding `10px 16px`, bg `--background-card-secondary`, `border-top:1px solid var(--divider)`; each hint = chip(s) + 12px tertiary label: "[↑][↓] Navigate  [Enter] Execute  [Esc] Close" (palette); Quick Open adds "[Ctrl+Del] Downvote", "[Alt+D] Debug". Chips same kbd style as above.

GPUI note: `gpui_component::kbd::Kbd` exists (`gpui-component-0.12.0/src/kbd.rs:13`; `Kbd::new(Keystroke)`, `Kbd::label("Ctrl")` at `:41`, `.outline()` `:69`, `.appearance(bool)` `:63`, `binding_for_action` `:75`): use one `Kbd::label` per key with a "+" between. `gpui_component::command` exists (`src/command/{command,item,state}.rs`) with `CommandItem::label/icon/action/checked`, but its list styling will not match the category-column layout; build the row manually and reuse `Kbd` for chips. The input must be a borderless `Input` (`gpui_component::input`) with `appearance(false)`/no focus ring; the dim backdrop is a full-window `bg(black.opacity(0.4))` div.

---

## 10. Context menu

(`components/ContextMenu.svelte:878-1034`) Position fixed at the cursor, clamped to the viewport after a measuring frame. Surface: `linear-gradient(--background-acrylic) over --background-solid` (light ~ `#fcfcfc` white 72% over #f5f5f7; dark `rgba(38,38,40,.92)` over #1c1c1e), `1px solid --surface-stroke-flyout`, radius **16px**, shadow `--shadow-flyout`, **min-width 220px**, padding 6. Reveal: 140ms clip-path wipe, no opacity animation (`:904-917`).
- **Item:** flex, gap 12, padding `9px 14px`, radius 8, 13px, `--text-primary`; hover `--subtle-fill-secondary`; active `--subtle-fill-tertiary`; icons 16px `--text-secondary` (leading, optional); label flex 1. **Height 34px:** an item is a `<button>`, whose UA `line-height: normal` (Inter: 1.21, 15.7px) sits under the 16px glyph, so the glyph sets the row (the parity rerun measured GPUI's 13px/1.5 rows ~2px taller at 100%).
- **Focus:** the menu focuses its first enabled item however it opened (`menuEl.querySelector(...).focus()`), and Up/Down/Home/End move that focus. Focus draws `.menu-item:focus-visible`, a 2px `--focus-stroke-outer` outline at -2px, and no fill: always from the keyboard (Shift+F10), from the pointer only when WebKit's heuristic makes that script focus visible (after the keyboard lit the row, e.g. type-ahead then right-click on that row). A hover fills the row and moves no focus.
- **Shortcut hint:** **plain text, not chips**: 12px `--text-tertiary` right-aligned (`ContextMenuHint.svelte:14-19`), e.g. "Enter", "Ctrl+X", "F2", "Delete".
- **Danger** (Delete): text and icon `--system-critical`.
- **Divider:** 1px `--divider`, margin `4px 8px`; first-child divider hidden (`:962-971`).
- **Section label:** 10px, 600, UPPERCASE, .06em, tertiary, padding `6px 14px 4px`.
- Check mark: accent, right; submenu arrow tertiary right; submenu: same surface, `left:100%; top:-6px`, min-width 120 (AI 180), flips left/up when out of bounds.

Capture note: the WebView capture `tauri-contextmenu.png` did not actually capture an open menu (only the selected row), so the visual reference for the menu is this CSS; the GPUI capture shows a 128px-wide menu with 28px rows, no icons, positioned at bottom-left rather than at the cursor/row.

GPUI note: `gpui_component::menu` exists (`src/menu`; `PopupMenu`); it is the natural base. Set min width 220, item padding 9/14, rounded(16) container with 1px stroke and the flyout shadow.

---

## 11. Toasts and dialogs

**Toasts** (`ToastOverlay.svelte:57-169`): container fixed `bottom:16px; right:16px`, column-reverse, gap 8, z 1400. Toast: **pill** (radius 999), bg `--background-solid`, `1px solid --surface-stroke`, 11px, padding `8px 16px`, `--shadow-tooltip`, enter 200ms translateY(8px)->0 + fade; variants by text colour only: clipboard `--accent`, cut `--system-caution`, error `--system-critical` with border `rgba(196,43,28,.2)`, success `--system-success` with border `rgba(15,123,15,.2)`; links bold underlined. Progress toast: spinner arc (16px, 900ms), `--text-secondary`. Image-paste toast: column, radius 12, width min(320px,100vw-64), 5px accent/stroke striped bar.

**Crash/notice banner** (`CrashNotice.svelte:46-91`; visible in all WebView captures): fixed, bottom 40px, centred, max-width min(720px, 100vw-32px), padding `10px 16px`, radius **8px**, bg `--background-solid`, `1px solid --surface-stroke`, shadow `0 4px 16px rgba(0,0,0,.18)`, 13px, gap 16; buttons padding `4px 10px`, radius 5, 12px, `1px solid --control-stroke` on `--control-fill`; primary "Report..." is `--accent` bg, on-accent text.

**Dialogs** (`modal.css:11-235`): card bg `--background-acrylic` over `--background-solid`, `1px solid --surface-stroke-flyout`, radius **16**, padding **24**, **min 360 / max 480 width**, `--shadow-dialog`, entrance 250ms clip-path wipe. Backdrop `rgba(0,0,0,.3)` (+`.5` in dark scheme) with `backdrop-filter: blur(4px)` (`Modal.svelte:218-260`). Title `h2` 16px/600 `--text-primary`, margin-bottom 16; subtitle 11px secondary. Input: padding `10px 12px`, bg `--control-fill`, 1px `--control-stroke`, **2px bottom `--control-stroke-secondary`**, radius 8, 14px; focus: border + bottom `--accent`; error `--system-critical`. Actions: right-aligned, gap 8, margin-top 24; buttons **min-width 100**, padding `8px 16px`, radius 8, 14px/500: secondary (`--control-fill` + 1px stroke), primary (`--accent` bg, on-accent text, hover `--accent-dark`), danger (`--system-critical`, white; hover `#a61b0f`; dark scheme `#dc3545`/`#c82333`); focus outline 2px `--focus-stroke-outer` offset 1; press scale .98. Delete dialog: 48x48 critical icon centred, centred copy 14px/1.5 secondary with primary-coloured bold names, entry list bg `--subtle-fill-secondary` radius 8 max-height 120 (`DeleteDialog.svelte:153-220`).

GPUI note: `gpui_component::notification::Notification` (`notification.rs:114-217`, `info/success/warning`) and `gpui_component::dialog` exist; override to the pill/16px-card styles above.

---

## Punch list (GPUI vs WebView, ranked by visual impact)

Statuses are from the 2026-12-05 polish pass. They were verified on the release binary against `screenshots/feat/gpui-migration/compare/`.

Ranking reflects how much of the screen the difference touches and how obvious it is at a glance.

1. **No custom window chrome / tab strip** (sections 1, 2). WebView has a 38px grey strip with a fused white active tab (git icon, title, close x, "+") and min/max/close controls; GPUI has no title bar at all in the capture. Biggest silhouette difference. **Status:** DONE (2026-12-05) with residuals. `ui/workspace.rs::render_title_bar` puts a 38px gpui-component `TitleBar` on Linux and Windows (client-side decorations). It holds the always-visible tab strip: 30px tabs, 12px/500 type (600 when active), a 2px accent top border on the active tab, a close button that shows on hover, separators and "+". The bar keeps drag and double-click to maximise. Window controls follow the WebView geometry; batch D (2026-12-07) draws them in-app whatever the decoration mode (`ui/window_chrome.rs`), so Hyprland and other server-decorated compositors get them too (headless-verified; pixel check pending). On Windows the buttons act through the native caption hit test only; that path is unverified until a Windows run. Round 2: a tab inside a repository shows the branch glyph and "repo › folder" (`titlebar::git_tab_label`, a port of `gitTabDisplay`). The root is resolved with each listing load, so watcher reloads keep it current. Other tabs show the accent folder, or a special folder's icon. Batch D: the active tab's 14px concave fillets (the right one drawn with the next tab, above its hover pill), the inset hover pill, a 16px title fade instead of a clip, and inactive close buttons that overlay the title (headless-verified; pixel check pending).
2. **Typeface** (12). GPUI renders the system sans; WebView renders Inter at 11/13/14px with -0.01em tracking. Affects every pixel of text. **Status:** DONE. Inter Regular, Medium, SemiBold and Bold are embedded (`assets/fonts`, OFL) and set as `theme.font_family`. Not done: GPUI has no letter-spacing, so the -0.01em and 0.04em tracking is absent.
3. **Selection treatment in Details** (5). WebView: full-width row, accent @8% tint, 3px solid accent bar, square left corners. GPUI: a rounded blue pill that stops at the Size column (~x=1008) with a thinner bar. Fix width (span the list) and radii. **Status:** DONE. Rows span the grid at 32px with accent 8%, a 3px bar and square left corners. Test: `details_rows_span_the_grid_and_cells_sit_under_their_headers`.
4. **Column header typography and missing columns** (5). WebView: 11px/600 UPPERCASE tertiary with 0.04em tracking, hairline separators, plus Length and Resolution columns; GPUI: sentence-case 13px, only four columns, no separators or border-bottom. **Status:** DONE. Headers are 11px/600 uppercase tertiary with hairline resize separators and a bottom divider. Length and Resolution columns were added (Resolution shows "—"; image dimensions are not read yet). Size is right-aligned. A narrow pane scrolls sideways instead of clipping (`a_narrow_details_view_scrolls_sideways_instead_of_clipping`). Not done: no tracking.
5. **File and folder icons** (6). WebView: filled two-tone Material icons (green sheet for csv, yellow braces for json, blue M↓ for md) and gold special folders with glyphs, expand carets on folders; GPUI: monochrome outline glyphs and plain outline folders, no carets. **Status:** DONE with residuals. The WebView's Material two-tone SVGs are rasterised per (artwork, device px) into an `IconCache` (`ui/icons.rs`, `domain/file_icons.rs`). Folders show link and repository decorations. Round 2: the special-folder table is ported exactly (`domain/special_folders.rs` from `special-folders.ts`: 28 kinds, names, hues, the Drive palette and the bottom-left badge boxes), with a unit test over the table. assets, docs and src now carry their badges. Not done: folder-peek carets (Folder Peek is not ported).
6. **Surface colours and layering** (1, 12). WebView: pane, sidebar, preview and status bar are distinct tonal layers with 1px dividers (sidebar right edge, nav bottom, header bottom, preview left); GPUI: one flat `#fafafa` field with a floating rounded white content card and no dividers. Reproduce the `--background-card` / `--background-card-secondary` stack. **Status:** DONE. The sidebar, nav bar and status bar sit on the pane surface (card over background), with 1px dividers on the sidebar's right edge, under the nav bar and under the header. There is no floating card.
7. **Command palette** (9). WebView: accent-filled selected row, uppercase category column, label, right-aligned `Ctrl + L` kbd chips with "+" separators, ">" prompt, borderless input, footer hint bar (Navigate / Execute / Esc Close), 16px radius, dim 0.4 backdrop; GPUI: bordered blue-ringed input, soft tint on selected row, inline lowercase category, mono-ish chips without separators, no footer, no prompt, taller list with no max-height. **Status:** DONE. 600px box, 16px radius, 0.4 backdrop at 15vh, ">" prompt, borderless 16px input, uppercase category column, kbd chips split on "+" and "then", an accent-filled selected row, a footer hint bar, and a 400px list cap. Test: `palette_box_rows_and_backdrop_match_the_webview_geometry`.
8. **Quick Open** (9). WebView: "RECENT" section label, two-line rows (name over path), folder icon with gold left border, "recent" pill, accent-selected row, footer; GPUI: empty "No files found" with no recents. **Status:** DONE. RECENT label, two-line rows (name over path), a gold left border on folders, a "recent" pill and the footer. The Downvote and Debug hints are omitted because those features are not ported.
9. **Sidebar** (3). WebView: "BOOKMARKS" uppercase with chevron, 34px rows at 13px, coloured stroke icons (blue/navy/teal/purple/pink/amber), Recycle Bin row, Recent section, no Home; GPUI: "Bookmarks" title-case, extra Home row, no chevron, no Recycle Bin or Recent, smaller icons. **Status:** DONE. 240px wide, 34px rows at 13px, BOOKMARKS and RECENT uppercase headers with chevrons that collapse their section, coloured glyphs, Recycle Bin and a Recent section, and no Home row. Test: `sidebar_rows_span_it_and_sections_collapse`.
10. **Address bar** (4). WebView: 30px full-pill field with 1px stroke and tinted fill, home icon, chevron separators, current crumb accent + semibold; GPUI: borderless row of plain crumbs, no pill, current crumb not accented. **Status:** DONE. A 30px pill with stroke and tinted fill, a home anchor, chevron separators, and the current crumb in semibold accent.
11. **Preview header and markdown** (8). WebView: name over an uppercase accent pill badge, divider, heading in `--accent-light` (#60cdff) at 1.4167em with underline, code block with 8px radius; GPUI: single-line name + grey sentence-case badge, black heading, no header divider. **Status:** PARTIAL. The header is now the name over an uppercase accent pill, with a divider. Batch D: TextView's block-parser hook hands headings and code blocks to `ui/markdown.rs`, which draws headings in `--accent-light` (h1 1.4167em over a divider) and fenced code highlighted with the hljs GitHub palettes (syntect), unwrapped in a sideways scroller, without a language label, at 8px (headless-verified; pixel check pending).
12. **Context menu** (10). Wrong size (128px vs min-width 220), 28px rows vs 38px, no 16px radius/flyout shadow, wrong anchor position (bottom-left instead of cursor). WebView capture lacks a real menu; use the CSS values in section 10. **Status:** DONE (round 2). The file list draws its own menu (`ui/menus.rs` `FileMenu`, model in `domain/menu.rs`), because gpui-component's PopupMenu fixes the item height and takes its radius from the global theme. It has a 220px minimum, 6px padding, 9/14px items (37.5px), 13px/1.5 type, a 16px radius with the flyout shadow and stroke, plain-text 12px tertiary hints, Delete in `--system-critical`, uppercase 10px section labels, an accent check, and tidied separators. Shift+F10 opens it under the cursor row with the first item lit; Up and Down skip separators and disabled rows; Escape and outside clicks close it. Tests: `shift_f10_opens_the_menu_under_the_cursor_row_and_the_keyboard_drives_it` and `the_file_menu_matches_the_webview_geometry`. Batch D: 16px stroke icons on every item, the WebView's full item set (unported features disabled, listed in the parity ledger), and the Details column chooser on the same `FileMenu` in its `.column-menu` style (headless-verified; pixel check pending). Not done: the reveal wipe, submenus; the tab menu still uses PopupMenu.
13. **Window radius and border** (1). 10px radius, inset 1px stroke. GPUI shows a different frame treatment. **Status:** DONE where client-side decorations apply: `window_radius` is 10px, with a 1px `window_border` stroke, and the root rounds its children to match. Under server-side decorations the compositor draws the frame.
14. **Toast / notice banner** (11). **Status:** DONE (batch D), headless-verified; pixel check pending. Pill toasts 16px inside the bottom-right corner with the variant colours, glyphs, a 200ms rise-and-fade, one per type and the WebView's durations, for clipboard copy/cut, Copy Path and every pane, SCM, graph and drive error (`ui/workspace/notices.rs`, `domain/toast.rs`). The crash banner offers the newest report from the shell's own crash folder once; Report… opens a plain `.txt` copy, and consumed reports are pruned at startup. The image-paste progress card is drawn (batch IE; pixel check pending). Not done: progress toasts, the update notice (this shell has no release channel), toast links.
16. **Shortcut cheatsheet** (round 2). **Status:** DONE. The WebView's CSS asks for `min(860px, 100vw - 48px)` with 250px columns, but `.modal-card` caps it at 480px (`modal.css:20-21`), so it renders one column. Its `max-height: 80vh` is scaled by the app's CSS zoom: at 140% the card is 112% of the window, centred, title above the top edge, which the parity report read as a full-height sheet with no title. Batch D's claim rested on the width cap alone; the height now follows the same rule (item 41, `the_cheatsheet_is_80vh_times_the_zoom_and_centred`).
15. **Dialog chrome** (11). Not compared in the PNGs; spec captured for later. **Status:** PARTIAL. Every dialog sits on a modal backdrop (`theme.overlay`: black at 0.3, 0.5 in dark), and settings section headers are semibold Inter. Not done: no backdrop blur. GPUI has no element backdrop filter (only `WindowBackgroundAppearance::Blurred` for the whole window, which blurs what is behind the window, not the app's own content), so `backdrop-filter: blur(4px)` cannot be reproduced.

### Batch D (2026-12-07)

Every item below is headless-verified (bounds, element presence, text, and colour functions unit-tested for light and dark); its pixel check is pending user approval.

17. **Preview docking** (8). The navigation bar lives in the pane column, as `ExplorerPane` holds it: a right dock runs from the title row to the status bar and the address bar stops at its left edge; top and bottom docks sit above the navigation bar and under the pane. Test: `the_right_dock_runs_full_height_beside_the_navigation_bar`.
18. **Resolution column** (5). "W × H px" from `explorer_platform::files::image_resolution`, read lazily per row and keyed by content version. Test: `resolution_shows_the_image_header_size`.
19. **Tab pitch** (2). With the window controls drawn, 18 tabs in a 1900px window sit at the WebView's ~93px pitch. Test: `a_crowded_strip_matches_the_webview_tab_pitch`.
20. **File-name size** (5, 12). The cause was twofold: Details names were 14px, but `.name-details` is 13px; and GPUI's default line height is 1.618, not the body's 1.5 (the root now sets it). Text renders greyscale (`TextRenderingMode::Grayscale`, the equivalent of `-webkit-font-smoothing: antialiased`). Test: `details_names_are_13px_on_a_1_5_line_with_greyscale_glyphs`.
21. **Ghosting** (5). Empty folders are probed lazily (listings carry no emptiness, #129) and ghosted with hidden and cut entries: icon at 0.55 (0.8 selected), 0.5 when cut, secondary name, in Details, List, Tiles and Miller. The WebView's Miller columns do not ghost; this shell does, as the audit asked. A probe stops at the first visible entry (as `is_directory_empty` does), and this app's own transfers re-ask about the folders they change, so a folder copied into stops looking empty in its parent's pane (#678). Tests: `hidden_empty_and_cut_entries_are_ghosted_in_every_view`, `a_folder_stops_looking_empty_once_the_app_copies_into_it`.
22. **Header separators** (5). They had zero height: a percentage padding resolves against the containing block's width. Now a 1px `--divider` over the header surface (light #e7e7e8, dark #29292b), inset 20%. The audit's ~#dddce3 was read from a capture composited over the wallpaper. Test: `header_separators_draw_a_hairline_at_each_column_edge`.
23. **Scrollbars** (12). The thin pill (`ui/scrollbar.rs`) on the file lists, palette, Quick Open, Search in Files, Settings, the keybinding editor and the cheatsheet; the palette list's 400px cap includes its padding. The gutter is reserved, as `::-webkit-scrollbar` does: an overflowing list's rows stop short of the bar, which takes the presses over it (`rows_stop_short_of_the_scrollbar`). Not done: peek cards and panels' own scrollers, Miller, sidebar, preview; the "scroller hovered" thumb state. Tests: `every_scroller_carries_the_thin_scrollbar`, `the_palette_list_is_capped_at_400px`.
24. **Tile labels** (5). Two lines with an ellipsis (GPUI's breaker is UAX #14, so hyphen and word breaks match), never wider than the tile; 12px corners, 12/12/2/2 selected. Test: `tile_labels_wrap_to_two_lines_inside_their_tile`. The ellipsis itself is a pixel check. Correction (item 36): the claim held only for names longer than the whole track. The tile had no side padding, so `photo-01.png` fit on one line and neighbours nearly touched; the label now wraps inside `.tile-item`'s padding.
25. **Preview info rows** (8). 11px, 8/16 padding, dividers between rows, a 34px pitch, tertiary labels and secondary values. Test: `preview_info_rows_span_the_pane_at_the_webview_pitch`.
26. **Navigation glyphs** (4). The WebView's 1.5px chevrons and arrow, the 14px folder (or home) anchor, a 40px bar. Test: `the_navigation_bar_is_40px_with_28px_buttons_and_a_14px_anchor`.
27. **Smaller items.** Quick Open's selected icon is a white silhouette; picker input rows are 60px (palette) and ~52px (Quick Open); the status path reads right-to-left; the settings filter has no focus ring and an accent border on focus; off switches composite over the dialog card; cheatsheet rows sit at 26.5px; Search in Files rows run full width (at `--radius-sm`, 8px, as the CSS has it, not square); Miller chevrons use the WebView's 7px glyph. No modal backdrop blur (see 15).

### Window chrome parity (2026-12-07)

From the parity report `screenshots/feat/gpui-migration/parity/2026-12-07/report.html` (items 1, 2, 6, 7, 9, 10, 17) and the user's reports. Headless-verified with painted-quad colour checks (`tests/ui_chrome.rs`); the pixel check is the coordinator's harness rerun. Captured at 140% zoom in Everforest dark (`premiumTheme` only changes theme variables, which Everforest does not split).

28. **Title row** (1, 2). `showWindowControls` is now a setting (an Appearance row, hidden on macOS as in the WebView, and the "Toggle Window Controls" command, offered everywhere as the WebView's is). The row renders while the strip has something to show (`showTabStrip`): two or more tabs, a split (renameable) lone tab, or drawn controls. The strip ends a pixel above the bar's base, where the tab outline (`--default-tab-edge`, the ink at 10%: #3d4246 in Everforest) runs edge to edge on the pane's surface, with a gap under the active tab and its feet (`default.css`: `padding-bottom: 1px`).
29. **File list is flush** (1). No 4px gutter, 8px corners or card border round the pane. `.explorer-pane` is square with a 1px border that only a split colours (accent active, divider inactive); a lone pane under the shared navigation bar has no top edge (the WebView's lies above its own bar), which was the stray pane-coloured line 7px into the Details header.
30. **Rules** (1, 3). Sidebar edge: `default.css`'s inset rule (ink at 18%) under the resize handle's 1px `--divider` on the sidebar's last pixel (#495052 composite in Everforest). Navigation bar: `--divider` over the pane's surface (#363f45), not over the window base. Status bar: `box-shadow: 0 -1px 0 var(--divider)` above it, over whatever ends there, and no border of its own (at 140% the shadow's 1.4px straddles two device rows, which the report read as two lines). Details header: line height 1.5, which gives the 52px measured at 140% (the header is a `<button>`, whose line height the UA stylesheet may reset; the measurement, not the cascade, sets this).
31. **Sidebar resize** (3). `ResizeHandle.svelte`: a 10px strip reaching 3px over the list, divider at rest, a 3px accent bar after a 250ms hover or at once while dragged, drag in design pixels saved to `sidebarWidth` on release, Left/Right ±10 and Home/End from the keyboard once focused (`domain/panel_resize.rs`, `ui/sidebar/resize.rs`). The keyboard ring on the handle itself and Tab focus are not drawn.
32. **Selection and focus** (5). A folder that just listed selects its first entry, and so does entering the Recycle Bin; the focused pane's cursor row draws the 2px `--focus-stroke-outer` ring over its border box as `:focus-visible` (`domain::focus_ring`, see "Focus ring and menu actions" below; earlier this item had it on from start-up, which the second parity run showed is wrong); the selection bar is `--selection-indicator-width` at the zoom (4px at 140%). The ring is drawn in Details, List and Tiles (tested in Details), and a selected peek row keeps the ring's colour on its edge. The scaffold's 1px half-accent border round an unselected focused cursor row, which had no WebView source, is gone. Not matched: navigating to the folder already shown keeps its selection (the WebView reselects the first entry), and an emptied filter clears the selection (`filter-auto-select`, ported earlier).
33. **Palette and Quick Open** (9). The box sits `15vh` down under the WebView's CSS zoom (0.15 × zoom of the window); the empty prompt is `--text-tertiary` (the picker draws it; gpui-component's own placeholder takes `muted_foreground`, the secondary colour, which other inputs still use). Commands whose `when` is false are left out: Go Back/Forward/Up, the selection commands (the Recycle Bin's own selection counts there), Clear Selection unless something is selected or the cursor is inside a peek (`canEscapePeek`), next/previous tab, reopen tab, pane commands without a split.
34. **Narrow window and List** (4, 5). Back/forward/up/refresh sit in a 2px-gap group hidden while the bar's content box is 400px or less (`@container`); the flush list gives the Resolution header its 12px back at 900px. Classic List at 1600px and 140% has three columns, as the WebView.
35. **Terminal** (+page.svelte). The panel is a sibling of `.main-content`: full window width, under the sidebar.

Not done here: split panes keep one shared navigation bar (the WebView has one per pane, so its buttons hide per pane), the active split pane's glow and the inactive one's 0.7 opacity and hover border, the sidebar handle's own keyboard ring and Tab stop (and its 250ms delay under keyboard focus), the Cloud & Remote sidebar section, the tab strip's start offset (`tabStripStart`, ~5px), the title bar's #1b2023 vs #1b1f23 shade, and the horizontal scrollbar overlapping the last half row. Measurement callbacks elsewhere (pane viewport, Details header) still call `window.refresh()` mid-frame, which GPUI ignores; the navigation bar and breadcrumbs now schedule the redraw after the frame.

### Content parity (2026-12-07)

From the parity report (items 3, 4, 5, 8, 11-16, 18). Headless-verified; the pixel check is the coordinator's harness rerun. The tiles (sweep and thumbnail test), Markdown, cheatsheet and SCM tests run the layout checker; the CSV, graph, checkerboard, code, fullscreen and peek-status tests assert bounds and paint directly. An independent review (2026-12-07) found and this pass fixed: peek statuses keyed by a `/`-split parent (none on Windows), a reused load ticket after a peek reopened, no watch on a peeked outside repository, fullscreen pictures and the checkerboard still at the app zoom, missing highlight.js built-in aliases, table alignment the WebView's CSS overrides, quote markers kept on quoted task items, image alt text dropped, the date locale read from `LC_TIME` (now `g_get_language_names`' order, read once) and en_CA, and SCM letters ignoring `--system-*-text`.

36. **Tiles** (5). Thumbnails are cropped to their square: `img` adopts the bitmap's aspect ratio unless one is set, and Taffy let it size the element past `size_full`, so photo-13 (800x1920) drew ~67x160 at 140% over its label (`cover_image`, `a_portrait_or_landscape_thumbnail_is_cropped_to_its_square`; `Rule::Image` in `tests/common/layout.rs`, portrait and panorama images in the sweep). Tiles carry `.tile-item`'s padding (12/8/10, small 6/4/6) and 1px side border, so names wrap inside them (`tile_names_keep_the_tiles_side_padding`) and the row pitch is `rowHeight` (105 at small, was 100). An unknown file's Tiles icon is the `file-label` sheet with its extension (`BIN`; `an_unknown_files_tile_shows_its_extension_label`).
37. **Code and text previews** (8). A file in one of highlight.js's registered languages under 50,000 characters is `PreviewContent::Code`, tokenised by syntect in the GitHub palettes; code and text both follow `.preview-text` (16px padding, 1.6 line height, pre-wrap with break-all). Tests: `code_and_text_wrap_inside_the_preview_and_code_is_highlighted`, `code_files_are_highlighted_and_huge_or_unknown_ones_stay_text`. Grammars syntect lacks (Kotlin, Swift, SCSS, INI/TOML) render in the base colour.
38. **Markdown** (8). Tables, blockquotes and task lists, against `PreviewTextDocument.svelte`: tables are drawn here (content-width columns side by side, header on the subtle fill, 4px 8px cells, sideways scroll; cell text keeps bold/italic/strike/code/link marks); blockquotes take a 3px accent bar, 2px 12px padding and tertiary text; lists with a task item keep their bullets and draw a 13px box (accent with a check, or the control fill) before the text. Test: `markdown_tables_quotes_and_task_lists_draw_like_the_webview`. Cells are left-aligned whatever the `:-:` markers say (`th, td { text-align: left }`), and an image stands as its alt text. Not done: table cells keep one line (the WebView wraps them before scrolling); the box is not the native checkbox's exact rendering.
39. **Folder Peek** (5). A repository peeked from outside it shows its chips and tints: each open peek folder's statuses load from its own repository, keyed by the tree's parent path, and that repository is watched while a peek is open in it (`PeekBadges`, `a_repository_peeked_from_outside_shows_its_entries_statuses`). Each peek folder still runs its own uncancellable status load. A Tiles panel has its grip (52x14, a 38x4 pill on the far edge; drag sets the band's preferred height, `a_tile_panels_grip_sits_on_its_far_edge_and_drags_its_height`). Not done: the grip's keyboard separator (arrows, Home/End). The 20px height gap was the tile pitch (item 36).
40. **CSV and image previews** (8). CSV is drawn here instead of gpui-component's DataTable: no stripes, the preview font, 28px `csvRowHeight` rows, a solid header that stays put, one column template (`csv_rows_are_plain_28px_lines_under_a_solid_header`). Images sit on the 6px 3%-white checkerboard of `.preview-image-container` (`an_image_preview_sits_on_a_checkerboard`). The fullscreen pane cancels the app zoom, so its zoom pill, 28px exit button, checkerboard and a picture's natural size are unscaled (`fullscreen_chrome_ignores_the_app_zoom`); fullscreen text keeps the app zoom, as the WebView zooms it back.
41. **Cheatsheet** (11). `80vh` times the zoom, centred (see item 16). Key names are the WebView's display names (`shortcut_label`: Del, Esc, arrow glyphs) in the cheatsheet, the context menu and the palette; the persisted spelling is unchanged.
42. **Source Control** (scm). The branch line's Tree/List toggle (`scmTreeView`) and the tree view (folders with depth guides, collapse per repository); the message box as a filled field; Amend above a full-width 26px accent Commit; the filter as a filled field with its icon; 22px rows and headers; row buttons only while hovered; status letters in the status colour mixed 75/25 with the text. Test: `the_scm_panel_draws_and_groups_like_the_webview`. Letters use a theme's `--system-*-text` / `--accent-text` shade when it sets one. Not done: the message box's resize grip, the palette's Toggle SCM Tree View command, and buttons on a selected or focused row (the panel has no row selection).
43. **Git graph** (git-graph). No title row or Filter button (the branch filter is an icon in the header's lanes column); the navigation bar gives way to the graph; outlined `.ref` chips; dates in the locale's order (`17 Nov 2026` under en_AU); the `···` references menu on rows with refs. Test: `the_graph_header_chips_and_reference_menu_follow_the_webview`. The date order follows the UI language as WebKitGTK reads it (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`). Not done: avatars (network), the `merged` branch-status badge, the references menu's per-ref scoped actions (it lists the refs, then the commit's actions), month names outside English, and the system region on Windows and macOS (an unset environment gives the US order).
44. **Icons** (6). A repository folder is `var(--icon-git-badge, #f05033)`: Git red in a theme that does not set it (Everforest), the accent in most bundled themes (`repository_folders_take_the_git_badge_or_git_red`).
45. **Sidebar** (3). Cloud & Remote lists the GVfs/rclone Google Drive on every platform (#2056) with the provider's mark (`cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark`).
46. **Small items.** Settings open at an AI section first (heading, help and a disabled switch; language models are not ported); the context menu ends with a disabled `AI ›` row. That row is a deliberate divergence on request: the WebView shows it only when an AI plugin contributes items, so a default WebView install has none.

### Focus ring and menu actions (2026-12-07, second parity run)

47. **Focus ring** (main-list, narrow-tiles, images-tiles, miller). The ring is `:focus-visible`, as the captures show the WebView: a fresh window's first row has none (soft selection only); the keyboard moving the cursor (navigation keys, type-ahead) shows it; a pointer press hides it; focus handed back after keys (the palette, a dialog) shows it (`main-details`); a view switch leaves no row focused, so no ring until the keyboard moves the cursor (`main-list`, `main-tiles`, `peek-list`); a new tab's or split's first focus restores the last state (#1729, `tabs-3`), from Ctrl+T or from the palette; opening or leaving a folder and committing a rename focus a row by script, so the ring follows the last input (Enter or Go Up after a click shows it, a double-click does not). A right press on the row that already has focus moves no focus and keeps the ring. Not done: the state is app-wide where the WebView's is per window (a click in one window hides another's ring), and the WebView's behaviour for Tab into the list and a keyboard pane switch was not captured. State machine: `domain::focus_ring::RowFocusRing`; tests `the_first_entry_starts_selected_and_the_ring_follows_the_keyboard`, `the_ring_after_the_palette_a_view_switch_and_a_new_tab_follows_the_webview`. Tiles selection: accent 8% fill plus the 3px bottom underline (`TileSurface.svelte:112-117`); with no ring at rest the underline shows, and under the ring it takes `--focus-stroke-outer` as the WebView's `border-bottom-color` does. Derived from captures: the WebView's code says a view-layout change restores the recorded ring, but its List/Tiles captures after a palette switch show none, and this follows the captures.
48. **Context menu** (context-menu). 34px rows (item 10), focus as item 10's **Focus** (`the_menu_focuses_open_and_rings_it_as_the_webview_does`). A pointer-opened menu now keeps the keys: GPUI focuses a tracked element on mouse down after its listeners, so the list took focus back from the menu it had just opened; the right-press listener ends with `prevent_default`.
49. **Menu actions.** Compress to ZIP, Extract Here and Extract to Folder over `explorer_platform::archive` (jobs-panel progress and Cancel, history reservation as the app's `archive.rs`); Create Symlink (`<name> - Link`) over `EntryPlan::symlink`; Set as Desktop Background for images over the platform `wallpaper` (an `AppState` seam); Hide/Unhide over `manual-hidden.json` with Toggle Manually Hidden Files showing them ghosted. Tests in `tests/ui_workspace.rs`: `compress_and_extract_run_over_the_platform_archive_engine`, `a_cancelled_compression_leaves_nothing_and_says_so`, `create_symlink_links_the_entry_beside_it`, `set_as_desktop_background_goes_through_the_wallpaper_backend`, `hide_and_unhide_follow_the_manual_hidden_file`. Hiding the cursor's row hands the cursor to the row now in its place; a change to `manual-hidden.json` starts from the file on disk, so the WebView's edits since start-up survive. Not done: manually hidden names are filtered from the pane's own listing only, not from peek levels, Miller columns or the auto-enter descent; the jobs panel has no Retry for archive jobs; Open in Terminal and the AI submenu stay disabled.
50. **Report attachments.** Attach from clipboard (one screenshot or one copied video, `clipboard::report`) and the opt-in Recent actions section; the shell records commands by WebView id and navigations by kind (`nav:navigate`, `nav:history`, `nav:parent-fallback`). Like `executeCommand`, a command whose `when` refuses it is not recorded. Tests in `tests/ui_report.rs`. Not done: the dialog does not re-probe the clipboard while it stays open (the WebView probes on open too).


### Layout themes (2026-12-07, batch L)

51. **Floating Islands** (`islands-*` parity scenes, `compare.py --geometry`). Values resolved from `src/lib/layouts/floating-islands.css` (`domain::layout`, golden test `floating_islands_resolves_its_stylesheet_values`): 8px gap, insets 8/6/4/6 (6 at the bottom without the status bar), 14px radius, a 1px `--surface-stroke` border, five shadows (inset 0 .5px white 9%, the inset contact line 0 -1px black 10% at 1dppx and -0.5px 20% at 2dppx, drops 0.5/1/3 15%, 2/4/12 20%, 5/12/32 15%), an 18px transparent status bar with no rule, the terminal island's 2/6/6/6 margin, a transparent toolbar with a `--surface-stroke` rule, no preview body divider, and gutter resize handles (8px outward, stopping 14px short of the ends, a 3x24 `--text-tertiary` capsule centred in the gap, 48px in the accent while dragging, nothing at rest). Measured at 1600x1000 (900x700 narrow), 140% and 100% (`screenshots/feat/gpui-migration/parity/islands-2026-12-07/`): island bounds, gaps and corner patches within a device pixel of the WebView, fills, strokes and the shadow under each island within 3 levels, in main, light, light-flat, dark, dark-flat, zoom100, narrow, narrow-dark, terminal, preview and default-main (11 of 14 scenes). The selected tab's seam hole now lines up with its outline (it sat 12px right: its bounds canvas was an unpinned absolute child, placed after the tab's padding; `tests/ui_layouts.rs::the_island_seam_follows_the_selected_tab`); the tab's right edge is 3 device pixels short of the WebView's in `islands-tabs-3`. GPUI rules: CSS blur is twice GPUI's sigma; a bordered island's inset shadows sit on a padding-box layer; GPUI cannot clip children to rounded corners, so nothing inside an island paints an opaque fill into its corners (the navigation bar draws the layout's transparent toolbar); a lone `.explorer-pane`'s 1px transparent border frames the navigation bar and list (`explorer-pane`), and `.preview-island` is the dock's size plus its border. Not done: a split gives each WebView pane its own navigation bar inside its island where the shell shows one above them; a neighbour's drop shadow does not show through an island's translucent fill (GPUI shadows are not clipped to the outside of their box, so fills are composited opaque), a faint gradient at the preview island's leading edge in the WebView; GPUI snaps a 1.4px border to one device pixel. Tests: `tests/ui_layouts.rs`.
52. **Switch Layout...** (`view.switchLayout`, settings' Layout row): the theme picker over layouts with live preview, Escape restores, Enter saves `layoutTheme`; user layouts reload through the config watcher. `setting.toggle.floatingIslands` and `view.toggleCompact` keep the WebView's ids. Soft Cards, Hairline Ledger and Compact resolve their panels, gaps, insets, rules and seam colours through the same tokens; their component restyles (tab shapes, the ledger's monospace and row rules, compact row and chrome heights) are not drawn yet (`docs/gpui-parity-backlog.md`).
