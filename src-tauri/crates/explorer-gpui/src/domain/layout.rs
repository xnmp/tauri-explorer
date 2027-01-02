//! Layout themes as data (#2022): the WebView's layout stylesheets
//! (`src/lib/layouts/*.css`, embedded at build time, plus user layouts in
//! `<config>/layouts/*.css`) resolved through [`layout_css::Cascade`] into
//! typed [`LayoutTokens`] the shell's chrome reads. Nothing here is
//! transcribed from a layout: a value either comes from the CSS or from the
//! component stylesheet it overrides, which the native rules below cite.
//!
//! How a layout applies (`docs/layout-themes.md`, `state/layout.svelte.ts`):
//! the startup sheets (`window-surfaces.css`, `default.css`,
//! `floating-islands.css`, all scoped by `data-layout-base`), then the lazily
//! loaded base sheet (Terminal, Bevel: plain `:root` rules), then
//! the user's file, then `compact-density.css` while Compact is on. The root
//! carries `data-layout-base`, `data-layout`, `data-theme`, `data-premium`
//! and `data-density`, plus `data-material`/`data-native-backdrop` when the
//! window has a native material (`Context::material`: macOS vibrancy,
//! Windows acrylic or mica; never on Linux) and the reduced-transparency
//! media query when the system asks for it (`Context::reduced_transparency`).
//!
//! The native rules (component CSS the layouts override, cited per field)
//! are the only hand-written values: [`COMPONENT`].

use std::collections::HashMap;
use std::sync::LazyLock;

use explorer_platform::translucency::Material;

use crate::domain::bg_animation;
use crate::domain::file_icons::IconPack;
use crate::domain::layout_css::{self, Cascade, Env, Invalid, Num, Rule};
use crate::domain::material_compensation;
use crate::domain::theme::Rgba;
use crate::domain::theme_css;
use crate::domain::vibrancy_opacity::{self, TRANSLUCENCY_OPACITY_DEFAULT};

/// The built-in layout every unknown or broken id falls back to.
pub const DEFAULT_ID: &str = "default";
pub const FLOATING_ISLANDS_ID: &str = "floating-islands";
pub const TERMINAL_ID: &str = "terminal";
pub const BEVEL_ID: &str = "bevel";
pub const FRAME_ID: &str = "frame";

/// A saved or `@extends` layout id as it is called now: Terminal replaced
/// Hairline Ledger (#2362).
pub fn current_id(id: &str) -> &str {
    match id {
        "hairline-ledger" => TERMINAL_ID,
        "soft-cards" => FLOATING_ISLANDS_ID,
        id => id,
    }
}

/// A built-in base: the stylesheet and arrangement a layout starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Base {
    Default,
    FloatingIslands,
    Terminal,
    Bevel,
    Frame,
}

impl Base {
    pub const ALL: [Base; 5] = [
        Base::Default,
        Base::FloatingIslands,
        Base::Terminal,
        Base::Bevel,
        Base::Frame,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Base::Default => DEFAULT_ID,
            Base::FloatingIslands => FLOATING_ISLANDS_ID,
            Base::Terminal => TERMINAL_ID,
            Base::Bevel => BEVEL_ID,
            Base::Frame => FRAME_ID,
        }
    }

    /// `@extends` value: an unknown one, and `compact` (the former Compact
    /// layout, #1878), mean Default.
    pub fn from_id(id: &str) -> Base {
        Base::ALL
            .into_iter()
            .find(|b| b.id() == current_id(id.trim()))
            .unwrap_or(Base::Default)
    }

    /// Its stylesheet.
    fn css(self) -> &'static str {
        match self {
            Base::Default => DEFAULT_CSS,
            Base::FloatingIslands => FLOATING_ISLANDS_CSS,
            Base::Terminal => TERMINAL_CSS,
            Base::Bevel => BEVEL_CSS,
            Base::Frame => FRAME_CSS,
        }
    }
}

const WINDOW_SURFACES_CSS: &str =
    include_str!("../../../../../src/lib/layouts/window-surfaces.css");
const DEFAULT_CSS: &str = include_str!("../../../../../src/lib/layouts/default.css");
const FLOATING_ISLANDS_CSS: &str =
    include_str!("../../../../../src/lib/layouts/floating-islands.css");
const TERMINAL_CSS: &str = include_str!("../../../../../src/lib/layouts/terminal.css");
const BEVEL_CSS: &str = include_str!("../../../../../src/lib/layouts/bevel.css");
const FRAME_CSS: &str = include_str!("../../../../../src/lib/layouts/frame.css");
const COMPACT_CSS: &str = include_str!("../../../../../src/lib/layouts/compact-density.css");

/// The WebView's user-layout limit (`config::list_layouts`).
pub const MAX_LAYOUT_BYTES: usize = 512 * 1024;

/// One selectable layout.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub base: Base,
    /// The user's stylesheet (`None` for a built-in).
    user: Option<Vec<Rule>>,
    /// Why the file cannot apply; the layout then draws as Default.
    pub invalid: Option<Invalid>,
}

/// The built-ins, then valid-or-not user layouts in file-name order.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutCatalog {
    layouts: Vec<LayoutDef>,
    /// The built-in sheets in cascade order, each with the one base it loads
    /// for. `None`: a startup sheet, scoped by its base attribute and always
    /// loaded (Default's and Floating Islands').
    sheets: [(Option<Base>, Vec<Rule>); 6],
    compact: Vec<Rule>,
}

impl Default for LayoutCatalog {
    fn default() -> Self {
        Self::new(&[])
    }
}

/// A user layout's name from its file name (`dense-grid.css` → "Dense
/// Grid"), as the WebView's `layoutNameFromFilename`.
fn title_case(file: &str) -> String {
    let stem = file.strip_suffix(".css").unwrap_or(file);
    if stem.trim_matches(['-', '_', '.', ' ']).is_empty() {
        return file.to_string();
    }
    stem.split(['-', '_', '.', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A user file's id: its file name, `.css` included, as the WebView's
/// (`layout-theme.ts`, `isLayoutFilename`), so a choice saved by either
/// app resolves in the other and `:root[data-layout="x.css"]` matches in
/// both. `None` for a name the WebView does not list (no folder, no
/// leading dot, at most 255 bytes).
pub fn user_layout_id(file: &str) -> Option<&str> {
    let ok = file.len() > 4
        && file.len() <= 255
        && file.ends_with(".css")
        && !file.starts_with('.')
        && !file.contains(['/', '\\', '\0']);
    ok.then_some(file)
}

impl LayoutCatalog {
    /// `user`: `(file name, css)` pairs as the platform lists them.
    pub fn new(user: &[(String, String)]) -> Self {
        let mut layouts: Vec<LayoutDef> = Base::ALL
            .iter()
            .map(|&b| {
                let meta = layout_css::meta(b.css()).unwrap_or_default();
                LayoutDef {
                    id: b.id().to_string(),
                    name: title_case(b.id()),
                    description: meta.description.unwrap_or_default(),
                    base: b,
                    user: None,
                    invalid: None,
                }
            })
            .collect();
        let mut files: Vec<&(String, String)> = user.iter().collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (file, css) in files {
            let Some(id) = user_layout_id(file) else {
                continue;
            };
            let parsed = if css.len() > MAX_LAYOUT_BYTES {
                Err(Invalid::Empty)
            } else {
                layout_css::meta(css)
            };
            let rules = layout_css::parse(css);
            let (meta, invalid) = match parsed {
                Ok(m) if rules.is_empty() => (m, Some(Invalid::NoRules)),
                Ok(m) => (m, None),
                Err(e) => (layout_css::Meta::default(), Some(e)),
            };
            let def = LayoutDef {
                id: id.to_string(),
                name: meta.name.unwrap_or_else(|| title_case(id)),
                description: meta.description.unwrap_or_default(),
                base: Base::from_id(meta.extends.as_deref().unwrap_or(DEFAULT_ID)),
                user: invalid.is_none().then_some(rules),
                invalid,
            };
            layouts.retain(|l| l.id != def.id);
            layouts.push(def);
        }
        Self {
            layouts,
            sheets: [
                (None, WINDOW_SURFACES_CSS),
                (None, DEFAULT_CSS),
                (None, FLOATING_ISLANDS_CSS),
                (Some(Base::Terminal), TERMINAL_CSS),
                (Some(Base::Bevel), BEVEL_CSS),
                (Some(Base::Frame), FRAME_CSS),
            ]
            .map(|(base, css)| (base, layout_css::parse(css))),
            compact: layout_css::parse(COMPACT_CSS),
        }
    }

    pub fn layouts(&self) -> &[LayoutDef] {
        &self.layouts
    }

    /// The layout `requested` draws: itself when it is listed and valid,
    /// else Default (a missing or broken file keeps the selection, so
    /// restoring the file restores it).
    pub fn resolve(&self, requested: &str) -> &LayoutDef {
        let requested = if requested == "compact" {
            DEFAULT_ID
        } else {
            current_id(requested)
        };
        self.layouts
            .iter()
            .find(|l| l.id == requested && l.invalid.is_none())
            .unwrap_or(&self.layouts[0])
    }

    /// Why `requested` does not draw, for the fallback notice: missing, or
    /// the file's own problem.
    pub fn fallback_reason(&self, requested: &str) -> Option<String> {
        if requested == DEFAULT_ID || requested == "compact" || requested.is_empty() {
            return None;
        }
        match self.layouts.iter().find(|l| l.id == current_id(requested)) {
            None => Some(format!("Layout \"{requested}\" was not found")),
            Some(l) => l.invalid.map(|e| {
                let why = match e {
                    Invalid::Empty => "is empty, unreadable or too large",
                    Invalid::UnclosedComment => "has an unclosed leading comment",
                    Invalid::NoRules => "has no CSS rules",
                };
                format!("Layout \"{}\" {why}", l.name)
            }),
        }
    }

    fn cascade<'a>(&'a self, def: &'a LayoutDef, compact: bool) -> Cascade<'a> {
        let base = self
            .sheets
            .iter()
            .filter(|(base, _)| base.is_none_or(|b| b == def.base))
            .map(|(_, rules)| rules);
        Cascade::new(
            base.chain(&def.user)
                .chain(compact.then_some(&self.compact)),
        )
    }
}

/// The colour theme a layout resolves against.
pub struct ThemeVars<'a> {
    pub id: &'a str,
    pub dark: bool,
    pub premium: bool,
    /// A theme variable's raw value (`--accent` → `#205ea6`).
    pub lookup: &'a dyn Fn(&str) -> Option<String>,
}

/// What a layout is resolved for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Context {
    pub compact: bool,
    /// Device pixels per CSS pixel of the window (its scale factor; the app
    /// zoom is CSS `zoom` in the WebView, which leaves it alone).
    pub dppx: f32,
    pub status_bar: bool,
    /// The native window material this window was built with (`None` on Linux
    /// or when translucency was off at window creation).
    pub material: Option<Material>,
    /// `translucencyOpacity` (20–100%, default 55): drives the coverage vars
    /// when `material` is `Some`.
    pub translucency_opacity: u32,
    /// `prefers-reduced-transparency: reduce`: makes translucent surfaces solid.
    pub reduced_transparency: bool,
}

impl Context {
    pub const fn opaque(compact: bool, dppx: f32, status_bar: bool) -> Self {
        Self {
            compact,
            dppx,
            status_bar,
            material: None,
            translucency_opacity: TRANSLUCENCY_OPACITY_DEFAULT,
            reduced_transparency: false,
        }
    }
}

/// One box shadow (CSS pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Rgba,
}

/// A colour stop: the colour and its position as a fraction of the ray.
pub type Stop = (Rgba, f32);

#[derive(Debug, Clone, PartialEq)]
pub enum Gradient {
    /// `angle` in degrees (180 = top to bottom).
    Linear { angle: f32, stops: Vec<Stop> },
    /// Ellipse radii and centre as fractions of the box.
    Radial {
        radii: (f32, f32),
        at: (f32, f32),
        stops: Vec<Stop>,
    },
}

/// A painted background: gradient layers (topmost first) over a colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Background {
    pub layers: Vec<Gradient>,
    pub color: Rgba,
}

impl Background {
    pub fn solid(color: Rgba) -> Self {
        Self {
            layers: Vec::new(),
            color,
        }
    }

    pub fn is_flat(&self) -> bool {
        self.layers.is_empty()
    }
}

/// A panel's box: its fill, corners, border and shadows.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    /// May be translucent or transparent: it lies over the window body.
    pub fill: Rgba,
    pub radius: f32,
    pub border: Option<Stroke>,
    pub shadows: Vec<Shadow>,
    /// The whole panel's opacity (an inactive split pane fades, #1699).
    pub opacity: f32,
}

/// `a` to `b` at `t`, interpolated in premultiplied sRGB as CSS
/// transitions do (a transparent end keeps the other's hue).
pub fn mix_premultiplied(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (aa, ba) = (a.3 as f32 / 255.0, b.3 as f32 / 255.0);
    let alpha = aa + (ba - aa) * t;
    let ch = |x: u8, y: u8| {
        if alpha <= 0.0 {
            return 0;
        }
        let p = x as f32 * aa + (y as f32 * ba - x as f32 * aa) * t;
        (p / alpha).round().clamp(0.0, 255.0) as u8
    };
    Rgba(
        ch(a.0, b.0),
        ch(a.1, b.1),
        ch(a.2, b.2),
        (alpha * 255.0).round() as u8,
    )
}

impl Panel {
    /// Whether nothing is drawn round the fill, nor its corners cut.
    fn is_flat(&self) -> bool {
        self.radius <= 0.0 && self.border.is_none_or(|b| b.color.3 == 0) && self.shadows.is_empty()
    }

    /// The panel `t` (0..1) of the way from `self` to `to`, as a CSS
    /// transition draws it (`ExplorerPane.svelte`'s border, box-shadow and
    /// opacity): colours in premultiplied sRGB, lengths linearly, a missing
    /// border or highlight as a transparent one and a shorter shadow list
    /// padded with transparent zero shadows (CSS Backgrounds 3 § 7.1).
    pub fn mix(&self, to: &Panel, t: f32) -> Panel {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let f = |a: f32, b: f32| a + (b - a) * t;
        let color = |a: Rgba, b: Rgba| mix_premultiplied(a, b, t);
        let clear = |c: Rgba| Rgba(c.0, c.1, c.2, 0);
        // Both ends of a part, a missing one as the other's `faded`.
        fn ends<T: Copy>(a: Option<T>, b: Option<T>, faded: impl Fn(T) -> T) -> Option<(T, T)> {
            let either = a.or(b)?;
            Some((
                a.unwrap_or_else(|| faded(either)),
                b.unwrap_or_else(|| faded(either)),
            ))
        }
        let border = ends(self.border, to.border, |s| Stroke {
            color: clear(s.color),
            ..s
        });
        let shadow = |i: usize| {
            let (a, b) = (self.shadows.get(i).copied(), to.shadows.get(i).copied());
            ends(a, b, |s| Shadow {
                inset: s.inset,
                x: 0.0,
                y: 0.0,
                blur: 0.0,
                spread: 0.0,
                color: clear(s.color),
            })
        };
        Panel {
            fill: color(self.fill, to.fill),
            radius: f(self.radius, to.radius),
            border: border.map(|(a, b)| Stroke {
                width: f(a.width, b.width),
                color: color(a.color, b.color),
            }),
            shadows: (0..)
                .map_while(shadow)
                .map(|(a, b)| Shadow {
                    inset: b.inset,
                    x: f(a.x, b.x),
                    y: f(a.y, b.y),
                    blur: f(a.blur, b.blur),
                    spread: f(a.spread, b.spread),
                    color: color(a.color, b.color),
                })
                .collect(),
            opacity: f(self.opacity, to.opacity),
        }
    }

    /// Whether it reads as an island: rounded, outlined or lifted.
    pub fn is_island(&self) -> bool {
        self.radius > 0.0 || self.border.is_some() || self.shadows.iter().any(|s| !s.inset)
    }

    /// The panel drawn on an element that counter-zooms itself to a net
    /// zoom of 1 (`TerminalPanel.svelte`'s `style:zoom`, #419): its border
    /// and shadows stay their CSS size at any app zoom, so they are scaled
    /// by `1 / zoom` here to come out unzoomed. Its radius (and margins)
    /// re-apply `--app-zoom` in the stylesheets, so they keep the zoom.
    pub fn counter_zoomed(&self, zoom: f32) -> Panel {
        if zoom <= 0.0 {
            return self.clone();
        }
        let k = 1.0 / zoom;
        Panel {
            border: self.border.map(|b| Stroke {
                width: b.width * k,
                ..b
            }),
            shadows: self
                .shadows
                .iter()
                .map(|s| Shadow {
                    x: s.x * k,
                    y: s.y * k,
                    blur: s.blur * k,
                    spread: s.spread * k,
                    ..*s
                })
                .collect(),
            ..self.clone()
        }
    }
}

/// The title row's tab seam (the active tab owns the window, #1785).
#[derive(Debug, Clone, PartialEq)]
pub struct TabSeam {
    /// The title bar's height (`[data-region="titlebar"]`, 38 / Compact 30).
    pub titlebar_height: f32,
    /// One tab's height (`[data-region="tab"]`: 30 / Compact 26).
    pub tab_height: f32,
    /// A tab's `margin-bottom` above the strip's base (Terminal: 6px; 0
    /// elsewhere).
    pub tab_margin_bottom: f32,
    /// The window controls' height (`.control-btn`, 30; compact: the
    /// layout's `--layout-compact-tab-height`, 26).
    pub control_height: f32,
    /// Explicit leading padding on `[data-region="tab-strip"]` when a layout sets it
    /// (Terminal: 10px; None: default lead / surface-radius clearance).
    pub strip_padding_left: Option<f32>,
    /// The gaps the strip draws (`window-tab-bar.css`: 1px each): `.tab-area`'s, before New tab and the search button,
    /// and `.tab-list`'s, between tabs.
    pub strip_gap: f32,
    pub list_gap: f32,
    /// The strip around the tabs.
    pub shade: Rgba,
    /// The title bar's own fill, under the shade (None: the window body).
    pub titlebar: Option<Rgba>,
    /// The outline round the tab and along the surface's top edge.
    pub edge: Rgba,
    /// The surface's top corners (`--islands-surface-radius`; 0 where the
    /// tab does not own the window).
    pub surface_radius: f32,
    /// The active tab owns the window: the title bar draws its seam
    /// (`tabOwnsWindow`: Default and Floating Islands; a base fact, not
    /// CSS). Terminal's tabs are boxes of their own.
    pub owns_window: bool,
    /// The active tab's even lift and right-falling key shadow.
    pub lift: Option<Rgba>,
    pub key: Option<Rgba>,
    /// The tab's top corners before narrowing to half its width.
    pub tab_radius: f32,
    /// An inactive tab's hover pill (`.tab:hover:not(.active)::before`),
    /// unless a layout hides `[data-region="tab"]::before` (Terminal).
    pub hover_pill: bool,
    /// The pill's corners: `var(--radius-sm)` whatever the tab's own.
    pub pill_radius: f32,
    /// The tab's bottom corners (0 for attached tabs).
    pub bottom_radius: f32,
    /// The active tab's own background fill when it draws as a standalone card.
    pub active_fill: Option<Rgba>,
    /// The active tab's border when it draws as a standalone card (Terminal).
    pub active_border: Option<Stroke>,
    /// The border of a tab at rest, where the layout draws one (Terminal).
    pub border: Option<Stroke>,
    /// The active tab's shadows, where a layout gives it any.
    pub active_shadows: Vec<Shadow>,
    /// Whether the active tab draws the 2px `--accent` top bar (Default / Floating Islands).
    pub active_accent_bar: bool,
    /// Full-height right hairline between inactive tabs, where a layout draws one.
    pub right_rule: Option<Rgba>,
    /// Whether inactive tabs draw the half-height `::after` separator.
    pub show_separator: bool,
    /// The concave feet flare the tab into its surface.
    pub fillets: bool,
    /// The active tab's title, when the layout colours it (Terminal: the
    /// accent).
    pub active_text: Option<Rgba>,
    /// Inactive tab titles, when the layout dims them.
    pub inactive_text: Option<Rgba>,
    /// The title bar's row under the strip where the outline's base runs
    /// (`default.css`: `padding-bottom: 1px`; 0 where the strip ends at the
    /// bar's bottom).
    pub base_row: f32,
    /// An inactive tab's left and right padding (`--tab-pad-l`/`-r`, 12 and
    /// 5). The active tab keeps 12 and 5:
    /// `.tab-area .tab.active` (0,3,0) outranks a layout's tab rule.
    pub pad: [f32; 2],
    /// The active title's weight is semibold (`.tab.active`) unless
    /// a layout's `[aria-selected]` rule sets a lighter one.
    pub active_semibold: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutTokens {
    pub id: String,
    pub base: Base,
    /// `--layout-gap` between the sidebar, Miller island, panes, preview.
    pub gap: f32,
    /// The gutter between split panes (`--pane-divider-size`,
    /// `layoutStore.paneDividerSize`): 8px where panes float apart
    /// (Floating Islands), none where they are flat ([`Self::flat_split`])
    /// and only the divider's line parts them, 6px everywhere else.
    pub pane_divider: f32,
    /// `.main-content`'s padding: top, right, bottom, left.
    pub inset: [f32; 4],
    /// `--layout-radius`.
    pub radius: f32,
    /// The window body (`[data-region="app"]` over `body`): opaque over
    /// the window's base colour, unless a backdrop (`Self::backdrop`) or a
    /// native material shows through it.
    pub app: Background,
    pub sidebar: Panel,
    /// The sidebar's rule beside the file pane (an inset or outer 1px line).
    pub sidebar_rule: Option<Shadow>,
    pub sidebar_style: SidebarStyle,
    /// A lone pane's container (`[data-region="panes"]`).
    pub panes: Panel,
    /// Each pane of a split, and the focused one's border and glow.
    pub split_pane: Panel,
    pub split_active: Panel,
    /// An inactive split pane under the pointer (`.explorer-pane.inactive:hover`):
    /// its opacity and border.
    pub split_hover: Panel,
    /// Whether split panes are one surface, with nothing drawn round any of
    /// them (Default). The inactive one's dimming then leaves its title be.
    pub flat_split: bool,
    pub preview: Panel,
    pub miller: Panel,
    /// The Miller columns' own fill (`[data-region="miller"]`:
    /// `--miller-bg`, card-secondary; transparent in Floating Islands, where
    /// the island or pane shows through).
    pub miller_fill: Rgba,
    /// Column titles are set in capitals (`[data-region="miller-header"]`).
    pub miller_caps: bool,
    /// The islands arrangement (`layout-theme.ts`: the base, not the CSS,
    /// owns it): a single-pane tab hoists its Miller
    /// columns into their own left island (`millerHoistedToIsland`, #434).
    pub hoists_miller: bool,
    /// How far a pane's corner rises round its folder title
    /// (`--layout-title-raise`); 0, and the title is the pane's first line
    /// instead (`domain::pane_title`).
    pub title_raise: f32,
    pub scm: Panel,
    /// `[data-region="scm"]`'s margin: top, right, bottom, left.
    pub scm_margin: [f32; 4],
    pub terminal: Panel,
    /// The terminal island's margin: top, right, bottom, left.
    pub terminal_margin: [f32; 4],
    /// The terminal panel's own top rule, unless the layout's `border`
    /// replaces it (Floating Islands: the island's outline).
    pub terminal_rule: Option<Rgba>,
    pub status_bar: StatusBar,
    pub toolbar: Toolbar,
    pub address_bar: AddressBar,
    pub column_header: ColumnHeader,
    pub row_style: RowStyle,
    pub tab: TabSeam,
    /// The preview body's divider on its docked edge, if drawn.
    pub preview_rule: Option<Rgba>,
    /// Panel resize handles (`[data-region="resize-handle"]`).
    pub resize: ResizeHandle,
    /// The divider between split panes (`[data-region="split-divider"]`).
    pub split_divider: SplitDivider,
    /// `--layout-row-height` (Details rows), clamped to 20–64.
    pub row_height: f32,
    /// The panels' frames, where the layout draws them with their titles in
    /// the border (Terminal, `--layout-frame*`).
    pub frame: Option<Frame>,
    /// Cutout openings and glass tab strip (`--layout-cutout-*`, Frame, #2628).
    pub cutout: Option<Cutout>,
    /// Where chrome elements sit (`--layout-place-*`, #2655).
    pub placement: Placement,
    /// The icons the layout suggests while Icon Theme follows the colour
    /// theme (Terminal: Minimal's outlines, in the text colour).
    pub icons: Option<LayoutIcons>,
    /// Whether `body` uses a monospace typeface (Terminal).
    pub chrome_mono: bool,
    /// Whether file names, and with them all the window's text, take the
    /// chrome's monospace.
    pub text_mono: bool,
    /// The named families of the chrome's monospace stack, in order
    /// (generic names dropped), which a shell walks as WebKit does; empty
    /// for the system's monospace alone (Terminal).
    pub mono_stack: Vec<String>,
    /// What shows under the window body: the wallpaper and the theme's
    /// animation (AUD-1).
    pub backdrop: Backdrop,
}

/// Where a pane's address bar sits (`--layout-place-address-bar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressBarPlace {
    #[default]
    TopRow,
    TopLeftNotch,
}

/// Where a pane's folder title sits when the address bar is hidden
/// (`--layout-place-pane-title`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneTitlePlace {
    #[default]
    Edge,
    TopLeftNotch,
}

/// Where the preview pane's name and type badge sit
/// (`--layout-place-preview-header`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewHeaderPlace {
    #[default]
    Inside,
    TopLeftNotch,
}

/// Where the window's status bar sits (`--layout-place-status-bar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusBarPlace {
    #[default]
    BottomRow,
    FocusedPaneBottomRightNotch,
}

/// Where window controls sit when only one tab is open
/// (`--layout-place-single-tab-controls`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SingleTabControlsPlace {
    #[default]
    HoldTitleRow,
    TopRightNotch,
}

/// How far the glass tab strip runs when window controls are off
/// (`--layout-tab-strip-extent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabStripExtent {
    #[default]
    FullWidth,
    TightWhenNoControls,
}

/// Data-driven chrome placement options resolved from `--layout-place-*` (#2655).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Placement {
    pub address_bar: AddressBarPlace,
    pub pane_title: PaneTitlePlace,
    pub preview_header: PreviewHeaderPlace,
    pub status_bar: StatusBarPlace,
    pub single_tab_controls: SingleTabControlsPlace,
    pub tab_strip_extent: TabStripExtent,
}

/// Cutout openings and glass tab strip parameters (`--layout-cutout-*`, #2628).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cutout {
    pub frame: Rgba,
    pub fill_focused: Rgba,
    pub fill_unfocused: Rgba,
    pub edge: Rgba,
    pub edge_width: f32,
    pub shadow: Rgba,
    pub shadow_blur: f32,
    pub shadow_dy: f32,
    pub window_radius: f32,
    pub surface_radius: f32,
    pub opening_radius: f32,
    pub notch_outer_radius: f32,
    pub notch_inner_radius: f32,
    pub notch_height: f32,
    pub status_notch_height: f32,
    pub tab_raise: f32,
    pub tab_radius: f32,
    pub tab_fillet: f32,
    pub strip_fill: Rgba,
    /// The frame's bulge round a split divider's grip: how far it reaches into
    /// the openings, and its length along the divider.
    pub grip_rise: f32,
    pub grip_length: f32,
}

impl Cutout {
    pub fn radii(&self) -> crate::domain::cutout_shape::OpeningRadii {
        crate::domain::cutout_shape::OpeningRadii {
            opening: self.opening_radius,
            notch_outer: self.notch_outer_radius,
            notch_inner: self.notch_inner_radius,
        }
    }

    pub fn paint(&self) -> crate::domain::cutout_shape::OpeningPaint {
        crate::domain::cutout_shape::OpeningPaint {
            frame: self.frame,
            edge: self.edge,
            edge_width: self.edge_width,
            shadow: self.shadow,
            shadow_blur: self.shadow_blur,
            shadow_dy: self.shadow_dy,
        }
    }
}

/// A panel's 1px frame with the panel's title set in its top edge
/// (`ui::layout::framed`), in place of the regions' own borders:
/// `--layout-frame`, `--layout-frame-active` (the focused pane's) and
/// `--layout-frame-title`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub line: Rgba,
    pub active: Rgba,
    pub title: Rgba,
    /// Drawn as a raised box under a title bar instead of a line broken round
    /// its title (Bevel).
    pub bevel: Option<Bevel>,
}

/// The shades of a two-tone 3D edge (`--layout-bevel-*`) and of the title bars
/// that go with it (`--layout-caption-*`), Bevel's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bevel {
    /// What raised things are made of.
    pub face: Rgba,
    /// The lit edge, outer then inner.
    pub light: Rgba,
    pub soft: Rgba,
    /// The shaded edge, inner then outer.
    pub shade: Rgba,
    pub dark: Rgba,
    /// What content sits on, sunken.
    pub well: Rgba,
    /// The focused panel's title bar, left to right, and its ink.
    pub caption: (Rgba, Rgba),
    pub caption_ink: Rgba,
    /// Every other panel's.
    pub idle: Rgba,
    pub idle_ink: Rgba,
}

/// `--theme-icon-pack`, where a layout sets it, and the one colour it draws
/// the pack in (`--icon-file-tint`), if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutIcons {
    pub pack: IconPack,
    pub ink: Option<Rgba>,
}

/// The settings a window's backdrop is resolved for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropInputs {
    /// Background Opacity (`--bg-opacity`), 0..1.
    pub bg_opacity: f32,
    /// A Background Image is set.
    pub wallpaper: bool,
    /// Motion is allowed (not `prefers-reduced-motion`).
    pub motion: bool,
}

/// The layers under the window body (`+page.svelte`: the html background,
/// `.theme-background-layer` and `AnimatedBackground`'s canvas, all under
/// `body` and `.explorer`).
#[derive(Debug, Clone, PartialEq)]
pub struct Backdrop {
    /// The window's own colour under everything: the theme's opaque
    /// `--background-solid` (transparent over a native material). The
    /// WebView's `html` paints `explorer-bg` (the body's computed, possibly
    /// translucent colour) over the web view's default instead; the two
    /// differ only below full Background Opacity.
    pub base: Rgba,
    /// The wallpaper shows: an image is set and the layout leaves
    /// `[data-region="backdrop"]` displayed.
    pub wallpaper: bool,
    /// The wallpaper layer's opacity (`opacity: var(--bg-opacity)`).
    pub opacity: f32,
    /// `[data-region="app"]`'s `backdrop-filter` blur (CSS px), which also
    /// blurs the wallpaper under it.
    pub app_blur: f32,
    /// `[data-region="app"]`'s `backdrop-filter` `saturate()` factor
    /// (`1.25` for `saturate(125%)`, `1.0` when omitted or over a material).
    pub app_saturate: f32,
    /// The theme's animation and its colours, when the layout lets it show
    /// (whether or not motion is currently allowed, so turning reduced
    /// motion on mid-run keeps the last frame visible and frozen).
    pub animation: Option<(bg_animation::Kind, bg_animation::Colors)>,
    /// Whether animations may advance (`!prefers-reduced-motion`).
    pub motion: bool,
}

impl Backdrop {
    /// Anything is drawn under the window body, which then stays
    /// translucent (`LayoutTokens::app`).
    pub fn shown(&self) -> bool {
        self.wallpaper || self.animation.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusBar {
    pub height: f32,
    pub pad_x: f32,
    pub font_size: f32,
    pub mono: bool,
    pub fill: Rgba,
    /// The hairline above it (`box-shadow: 0 -1px 0 …`), if any.
    pub rule: Option<Rgba>,
    /// It lists key hints in place of the folder's path, which a framed path
    /// bar already shows (`--layout-status-hints: on`, Terminal).
    pub hints: bool,
}

/// Sidebar item & section header styling resolved from `[data-region="sidebar-*"]`.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarStyle {
    pub item_min_height: f32,
    pub item_pad_x: f32,
    pub item_pad_y: f32,
    pub item_radius: f32,
    pub item_font_size: f32,
    pub section_pad_top: f32,
    pub section_pad_bottom: f32,
    /// `.section-header`'s side padding (8px).
    pub section_pad_x: f32,
    pub section_radius: f32,
    pub section_font_size: f32,
    pub section_bold: bool,
    pub section_color: Option<Rgba>,
    /// Section titles are set in capitals.
    pub section_caps: bool,
    /// A rule divides the sections (`--layout-sidebar-dividers: none` drops
    /// it).
    pub dividers: bool,
    /// The current folder's row: its fill and ink, where the layout marks it
    /// (`[aria-current="page"]`, Terminal).
    pub current: Option<(Rgba, Rgba)>,
    /// A layout may replace sidebar icons with 8×8 colour squares (#1871).
    pub square_markers: bool,
    pub mono: bool,
}

/// Address bar & breadcrumb styling (`NavigationBar.svelte`, `--breadcrumb-*`,
/// `[data-region="address-bar"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct AddressBar {
    pub height: f32,
    pub radius: f32,
    pub pad_x: f32,
    pub fill: Option<Rgba>,
    pub border: Option<Stroke>,
    pub crumb_bg: Option<Rgba>,
    pub crumb_hover_bg: Option<Rgba>,
    pub crumb_active_bg: Option<Rgba>,
    pub crumb_text: Option<Rgba>,
    pub crumb_separator: Option<Rgba>,
    pub crumb_radius: f32,
    pub crumb_gap: f32,
    pub crumb_font_size: f32,
    /// Whether the `›` chevron draws between crumbs. A theme that sets
    /// `--breadcrumb-chevron-display: none` (hacker's powerline segments)
    /// leaves the carets as bare, still clickable, boxes.
    pub chevron: bool,
    pub mono: bool,
    /// The 1px line along the pill's inside top edge, the colour of its
    /// `box-shadow: inset 0 1px 0 <colour>` (`--address-bar-highlight`);
    /// `None` where a layout sets another shadow or none (Terminal).
    pub highlight: Option<Rgba>,
    /// Current folder crumb draws as an accent pill in the focused pane and
    /// bold text in unfocused panes (`--layout-crumb-active-pill: focused`).
    pub active_crumb_pill: bool,
}

/// Details column header styling (`[data-region="column-header"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnHeader {
    pub min_height: f32,
    pub pad_y: f32,
    pub button_pad_y: f32,
    pub button_radius: f32,
    pub bold: bool,
    /// Column names are set in capitals.
    pub caps: bool,
    pub mono: bool,
    pub fill: Option<Rgba>,
    pub rule: Option<Rgba>,
}

/// Selected row presentation in Details vs List/Tiles (#2261).
#[derive(Debug, Clone, PartialEq)]
pub struct RowSelection {
    /// Custom selected background (`None` uses the theme's `selection()`).
    pub bg: Option<Rgba>,
    /// Custom keyboard-focused selected background (`None` uses the theme's
    /// `selection_focus()` unless `bg` is a fixed non-accent colour like
    /// Terminal's solid accent).
    pub focus_bg: Option<Rgba>,
    /// Custom foreground text colour (Terminal: `--text-on-accent`).
    pub fg: Option<Rgba>,
    /// 1px border/ring colour.
    pub ring: Option<Rgba>,
    /// Custom keyboard focus ring `(colour, inset_px)` for `:focus-visible`
    /// (Terminal draws `--text-on-accent` inset 2px inside the bar).
    pub focus_edge: Option<(Rgba, f32)>,
}

/// File list row geometry and decoration (`--layout-row-inset`, `[data-region="row"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct RowStyle {
    pub inset: f32,
    pub radius: f32,
    /// Bottom hairline rule between rows in Details and List, where a layout draws one.
    pub rule: Option<Rgba>,
    pub details_font_size: f32,
    pub cell_font_size: f32,
    pub cell_mono: bool,
    pub details_selected: RowSelection,
    pub other_selected: RowSelection,
}

/// A panel's resize handle (`ResizeHandle.svelte`): a strip reaching
/// `outward` past the panel edge, stopping `end_inset` short of its ends.
/// Without a `grip` it draws a full-length line on the edge's inner pixel
/// (`rest_width` at rest, `active_width` hot); with one, a capsule centred
/// `grip_at` from the strip's outer side, of `girth` × the grip's length.
#[derive(Debug, Clone, PartialEq)]
pub struct ResizeHandle {
    pub outward: f32,
    pub end_inset: f32,
    pub rest: Rgba,
    pub hot: Rgba,
    pub dragging: Rgba,
    pub rest_width: f32,
    pub active_width: f32,
    pub grip: Option<Grip>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Grip {
    pub girth: f32,
    /// Its length while hot, and while dragging.
    pub len: f32,
    pub drag_len: f32,
    /// The capsule's distance from the strip's outer side.
    pub at: f32,
}

/// The divider between split panes (`PaneLayoutView.svelte`'s
/// `.pane-divider`): a line centred in the gutter, `rest_width` at rest and
/// `active_width` in `hot` while hovered or dragged (`None`: the layout
/// hides it, `::before { display: none }`), and the grip a layout may show.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitDivider {
    pub line: Option<Rgba>,
    pub hot: Rgba,
    pub rest_width: f32,
    pub active_width: f32,
    pub grip: Option<SplitGrip>,
}

/// The split divider's grip (`[data-region="split-grip"]`), a capsule
/// centred on the divider, `girth` across and `len` (`drag_len` while
/// dragging) along it. Each colour carries the grip's opacity in that
/// state (Floating Islands: invisible at rest).
#[derive(Debug, Clone, PartialEq)]
pub struct SplitGrip {
    pub rest: Rgba,
    pub hot: Rgba,
    pub dragging: Rgba,
    pub girth: f32,
    pub len: f32,
    pub drag_len: f32,
    /// Draw four centred dots instead of a solid capsule (`--layout-split-grip-style: dots`).
    pub dots: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Toolbar {
    pub fill: Rgba,
    pub rule: Option<Rgba>,
    pub height: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub button_size: f32,
    pub button_radius: f32,
    pub button_border: Option<Stroke>,
}

/// `[data-region="$name"]`, then `$rest`: a selector as the cascade keys it.
macro_rules! region {
    ($name:literal $($rest:literal)*) => {
        concat!("[data-region=\"", $name, "\"]" $(, $rest)*)
    };
}

/// The component stylesheets the layouts override (the native rules): each
/// rule is the declaration the component itself makes, under its file.
const COMPONENT: &str = r#"
/* routes/+page.svelte: body and .explorer (the app root) fill with the
   theme's mica at Background Opacity; .main-content */
body, [data-region="app"] {
  background: color-mix(in srgb, var(--background-mica) calc(var(--bg-opacity, 1) * 100%), transparent);
}
[data-region="app"] { backdrop-filter: blur(60px) saturate(125%); }
[data-region="main"] { padding: var(--layout-inset, 0px); gap: var(--layout-gap, 0px); }

/* Sidebar.svelte: .sidebar-container; PaneContainer.svelte: .pane-container;
   +page.svelte: .preview-island */
[data-region="sidebar"], [data-region="panes"], [data-region="preview"] {
  border-radius: var(--layout-radius, 0px);
  border: var(--layout-border, none);
  box-shadow: var(--layout-shadow, none);
  background: transparent;
}

/* Sidebar.svelte: .sidebar, section headers and items */
[data-region="sidebar-body"] {
  background: var(--layout-chrome-surface, var(--sidebar-surface));
  box-shadow: 1px 0 0 var(--layout-hairline, var(--divider));
}
[data-region="sidebar-section-header"] {
  padding: 6px 8px;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 600;
}
[data-region="sidebar-item"] {
  min-height: 34px;
  padding: 7px 12px;
  border-radius: 8px;
  font-size: 13px;
}

/* ExplorerPane.svelte: .explorer-pane, and in a split .inactive. The panes of
   a split are flat, one surface that lines divide (#2425); the WebView's are
   cards with a ring round the active one. */
[data-region="pane"] {
  background: var(--layout-surface, var(--pane-surface));
  border-radius: 0;
  border: 1px solid transparent;
  box-shadow: none;
}
[data-region="pane"]:not([data-active]) {
  opacity: 0.7;
}
[data-region="pane"]:not([data-active]):hover {
  opacity: 0.9;
}

/* PreviewPane.svelte */
[data-region="preview-body"] {
  background: var(--layout-surface, var(--preview-surface));
  border-left: 1px solid var(--layout-hairline, var(--divider));
}

/* ResizeHandle.svelte: the strip and its line (::before);
   PaneLayoutView.svelte: the split divider's line and grip */
[data-region="resize-handle"] { --resize-outward: 3px; }
[data-region="resize-handle"]:is([data-edge="left"], [data-edge="right"]) { top: 0; }
[data-region="resize-handle"]::before, [data-region="split-divider"]::before {
  background: var(--resize-line, var(--layout-hairline, var(--divider)));
}
[data-region="resize-handle"]:is(:hover, :focus-visible)::before,
[data-region="resize-handle"][data-dragging]::before,
[data-region="split-divider"]:is(:hover, :focus-visible)::before {
  background: var(--resize-active, var(--accent));
}
[data-region="split-grip"] { display: none; background: var(--text-tertiary); }

/* MillerColumns.svelte */
[data-region="miller-island"] { border-radius: 0; background: transparent; box-shadow: none; }
[data-region="miller"] { background: var(--miller-bg, var(--background-card-secondary)); }

/* TerminalPanel.svelte: .terminal-panel */
[data-region="terminal"] {
  margin: 0;
  background: var(--background-solid);
  border-top: 1px solid var(--divider);
  border-radius: 0;
  box-shadow: none;
}

/* ScmPanel.svelte: .scm-panel (its surface is transparent under a window
   material, window-surfaces.css, DLGPOS-R1) */
[data-region="scm"] {
  margin: 0;
  border: none;
  border-radius: 0;
  background: var(--scm-panel-surface, var(--background-card));
  box-shadow: none;
}

/* StatusBar.svelte */
[data-region="status-bar"] {
  height: 28px;
  padding: 0 16px;
  font-size: 11px;
  background: var(--layout-chrome-surface, var(--statusbar-surface));
  box-shadow: 0 -1px 0 var(--layout-hairline, var(--divider));
}

/* NavigationBar.svelte (the address bar's shadow is .breadcrumbs-container's
   inset top highlight) */
[data-region="toolbar"] {
  height: 40px;
  padding: 4px 10px;
  background: var(--layout-chrome-surface, var(--navbar-surface));
  border-bottom-color: var(--layout-hairline, var(--divider));
}
[data-region="toolbar"] button { border-radius: 8px; }
[data-region="toolbar"] > div:not([data-region]) > button { width: 28px; }
[data-region="address-bar"] {
  height: 30px;
  padding: 0 10px;
  border-radius: 9999px;
  box-shadow: inset 0 1px 0 var(--address-bar-highlight, rgba(255, 255, 255, 0.04));
}
[data-region="address-bar"] button { font-size: 13px; }

/* DetailsView.svelte, FileItem.svelte */
[data-region="column-header"] {
  min-height: 0px;
  padding: 6px 16px;
  background: var(--layout-chrome-surface, var(--column-header-surface));
  border-bottom-color: var(--layout-hairline, var(--divider));
}
[data-region="column-header"] button { padding: 4px 8px; border-radius: 3px; font-weight: 600; }
[data-region="row"] { border-radius: 8px; }
[data-region="file-list"]:not([data-view="tiles"]) { font-size: 13px; }

/* TitleBar.svelte: .titlebar, .control-btn (compact-density.css sizes the
   buttons by aria-label), .tab */
[data-region="titlebar"] {
  height: 38px;
  background: var(--layout-chrome-surface, var(--titlebar-surface));
}
[data-region="titlebar"] button[aria-label="Close"] { height: 30px; }
[data-region="tab"] { height: 30px; border-radius: 8px 8px 0 0; }
[data-region="tab"][aria-selected="true"] { border-top: 2px solid var(--accent); }
"#;

/// [`COMPONENT`], parsed.
static COMPONENT_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| layout_css::parse(COMPONENT));

/// A window control, as the compact sheet selects it.
const CONTROL: &str = region!("titlebar" " button[aria-label=\"Close\"]");
const RESIZE: &str = region!("resize-handle");
const RESIZE_SIDE: &str =
    region!("resize-handle" ":is([data-edge=\"left\"], [data-edge=\"right\"])");
const RESIZE_LINE: &str = region!("resize-handle" "::before");
const RESIZE_HOT: &str = region!("resize-handle" ":is(:hover, :focus-visible)::before");
const RESIZE_DRAG: &str = region!("resize-handle" "[data-dragging]::before");
const SPLIT_LINE: &str = region!("split-divider" "::before");
const SPLIT_LINE_HOT: &str = region!("split-divider" ":is(:hover, :focus-visible)::before");
const SPLIT_GRIP: &str = region!("split-grip");
const SPLIT_GRIP_HOT: &str =
    region!("split-divider" ":is(:hover, :focus-visible) [data-region=\"split-grip\"]");
const SPLIT_GRIP_HOT_ALL: &str = region!("split-divider" ":is(:hover, :focus-visible, [data-dragging]) [data-region=\"split-grip\"]");
const SPLIT_GRIP_DRAG: &str =
    region!("split-divider" "[data-dragging] [data-region=\"split-grip\"]");
/// `.divider-handle` in a row split (`PaneLayoutView.svelte`): 3 × 24px,
/// 48px long while resizing. No layout restyles its size.
const SPLIT_GRIP_SIZE: (f32, f32, f32) = (3.0, 24.0, 48.0);

const CLEAR: Rgba = Rgba(0, 0, 0, 0);

fn visible(color: &Rgba) -> bool {
    color.3 > 0
}

/// Resolution state: the cascade, the window and the theme.
struct Resolver<'a> {
    cascade: Cascade<'a>,
    component: Cascade<'a>,
    env: Env,
    theme: &'a ThemeVars<'a>,
    /// Inline root custom properties (`document.documentElement.style`),
    /// which outrank every stylesheet rule (Translucency Opacity coverage).
    inline_vars: HashMap<String, String>,
}

impl Resolver<'_> {
    /// A root custom property: inline overrides first, then the layout's
    /// cascade, then the theme's.
    fn var(&self, name: &str) -> Option<String> {
        if let Some(v) = self.inline_vars.get(name) {
            return Some(v.clone());
        }
        self.cascade
            .get(&self.env, "", &format!("--{name}"))
            .map(str::to_string)
            .or_else(|| (self.theme.lookup)(name))
    }

    /// The winning declaration of any of `props` on an element matched by
    /// every selector of `chain` (least specific first). A layout's rule
    /// beats a component's (layout selectors are `:root[...]`-prefixed, so
    /// always more specific); among either, the later selector of the chain
    /// wins, and within one selector the later property of `props` (a
    /// longhand after its shorthand).
    fn winner<'p>(&self, chain: &[&str], props: &[&'p str]) -> Option<(&'p str, &str)> {
        [&self.cascade, &self.component].iter().find_map(|sheets| {
            chain.iter().rev().find_map(|t| {
                props
                    .iter()
                    .rev()
                    .find_map(|p| Some((*p, sheets.get(&self.env, t, p)?)))
            })
        })
    }

    /// `value` with every `var()` substituted (custom properties the
    /// element itself declares first, then the root's) and every `calc()`
    /// folded.
    fn expand(&self, chain: &[&str], value: &str) -> Option<String> {
        let lookup = |name: &str| {
            let local = format!("--{name}");
            chain
                .iter()
                .rev()
                .find_map(|t| self.cascade.get(&self.env, t, &local))
                .map(str::to_string)
                .or_else(|| self.var(name))
        };
        layout_css::expand(value, &lookup).map(|v| layout_css::eval_calcs(&v))
    }

    fn color_of(&self, value: &str) -> Option<Rgba> {
        theme_css::color(value, &|_| None, self.theme.dark)
    }

    /// A root variable as a colour.
    fn var_color(&self, name: &str) -> Option<Rgba> {
        self.color_of(&self.expand(&[""], &format!("var(--{name})"))?)
    }

    fn var_px(&self, name: &str) -> Option<f32> {
        px(&self.expand(&[""], &format!("var(--{name})"))?)
    }

    fn value(&self, chain: &[&str], prop: &str) -> Option<String> {
        self.expand(chain, self.winner(chain, &[prop])?.1)
    }

    fn px(&self, chain: &[&str], prop: &str) -> Option<f32> {
        px(&self.value(chain, prop)?)
    }

    fn color(&self, chain: &[&str], prop: &str) -> Option<Rgba> {
        self.color_of(&self.value(chain, prop)?)
    }

    /// A side's own border (`border-left`, …) or a `border` no
    /// `border-color` follows.
    fn edge(&self, chain: &[&str], prop: &str) -> Option<Stroke> {
        border(&self.value(chain, prop)?, self.theme.dark)
    }

    fn hidden(&self, target: &str) -> bool {
        self.value(&[target], "display").as_deref() == Some("none")
    }

    fn background(&self, chain: &[&str]) -> Option<Background> {
        background(&self.value(chain, "background")?, self.theme.dark)
    }

    fn fill(&self, chain: &[&str]) -> Rgba {
        self.background(chain).as_ref().map_or(CLEAR, flatten)
    }

    fn radius(&self, chain: &[&str]) -> f32 {
        self.value(chain, "border-radius")
            .and_then(|v| px(words(&v).first()?))
            .unwrap_or(0.0)
    }

    fn border(&self, chain: &[&str]) -> Option<Stroke> {
        let stroke = self.edge(chain, "border")?;
        // The colour is the shorthand's unless a `border-color` wins it.
        let color = match self.winner(chain, &["border", "border-color"]) {
            Some(("border-color", v)) => self.expand(chain, v).and_then(|v| self.color_of(&v)),
            _ => None,
        };
        Some(Stroke {
            color: color.unwrap_or(stroke.color),
            ..stroke
        })
    }

    fn shadows(&self, chain: &[&str]) -> Vec<Shadow> {
        self.value(chain, "box-shadow")
            .map(|v| shadows(&v, self.theme.dark))
            .unwrap_or_default()
    }

    fn opacity(&self, chain: &[&str]) -> f32 {
        self.value(chain, "opacity")
            .and_then(|v| layout_css::number(&v))
            .map_or(1.0, Num::value)
    }

    fn panel(&self, chain: &[&str]) -> Panel {
        Panel {
            fill: self.fill(chain),
            radius: self.radius(chain),
            border: self.border(chain),
            shadows: self.shadows(chain),
            opacity: self.opacity(chain),
        }
    }

    /// The panel of a container whose child `body` paints inside the border,
    /// over the container's own fill: the card shows both.
    fn card(&self, container: &str, body: &[&str]) -> Panel {
        let panel = self.panel(&[container]);
        let body = self.fill(body);
        if !visible(&body) {
            return panel;
        }
        Panel {
            fill: over_any(body, panel.fill),
            ..panel
        }
    }

    /// Whether the winning `font-weight` is semibold or heavier. The
    /// `--font-weight-*` scale is the app root's (`+page.svelte`), not a
    /// theme's, so it is read here; no weight at all means the component's
    /// own semibold.
    fn semibold(&self, chain: &[&str]) -> bool {
        let Some((_, raw)) = self.winner(chain, &["font-weight"]) else {
            return true;
        };
        let name = raw.trim().trim_start_matches("var(--font-weight-");
        if name.starts_with("normal") || name.starts_with("medium") {
            return false;
        }
        name.parse().map_or(true, |weight: f32| weight >= 600.0)
    }

    /// Whether a heading keeps its component's capitals.
    fn caps(&self, chain: &[&str]) -> bool {
        self.value(chain, "text-transform").as_deref() != Some("none")
    }

    fn is_mono(&self, chain: &[&str]) -> bool {
        self.value(chain, "font-family")
            .is_some_and(|v| v.to_ascii_lowercase().contains("mono"))
    }

    fn edges(&self, chain: &[&str], prop: &str) -> Option<[f32; 4]> {
        edges(&self.value(chain, prop)?)
    }

    fn padding(&self, chain: &[&str], default: [f32; 4]) -> [f32; 4] {
        let mut out = self.edges(chain, "padding").unwrap_or(default);
        for (edge, side) in out.iter_mut().zip(["top", "right", "bottom", "left"]) {
            *edge = self.px(chain, &format!("padding-{side}")).unwrap_or(*edge);
        }
        out
    }
}

/// A `px` length (`0` included).
pub fn px(value: &str) -> Option<f32> {
    match layout_css::number(value)? {
        Num::Px(v) => Some(v),
        Num::Plain(0.0) => Some(0.0),
        _ => None,
    }
}

/// The family names of a CSS `font-family` list, unquoted, without the
/// generic keywords (`monospace`, `ui-monospace`, ...), which name no
/// installed family.
pub(crate) fn font_stack(value: &str) -> Vec<String> {
    const GENERIC: &[&str] = &[
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "ui-rounded",
        "emoji",
        "math",
        "fangsong",
    ];
    value
        .split(',')
        .map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'').trim())
        .filter(|f| !f.is_empty() && !GENERIC.contains(&f.to_ascii_lowercase().as_str()))
        .map(str::to_string)
        .collect()
}

/// Splits at top-level whitespace (not inside parentheses).
fn words(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    for (i, c) in value.char_indices() {
        match c {
            '(' => {
                depth += 1;
                start.get_or_insert(i);
            }
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    out.push(&value[s..i]);
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(s) = start {
        out.push(&value[s..]);
    }
    out
}

/// A `box-shadow` list (`none` is empty). A shadow whose colour does not
/// resolve is dropped, as a browser drops the declaration's colour.
pub fn shadows(value: &str, dark: bool) -> Vec<Shadow> {
    if value.trim() == "none" {
        return Vec::new();
    }
    theme_css::args(value)
        .into_iter()
        .filter_map(|one| {
            let mut inset = false;
            let mut lengths = Vec::new();
            let mut color = None;
            for w in words(one) {
                if w == "inset" {
                    inset = true;
                } else if let Some(v) = px(w) {
                    lengths.push(v);
                } else {
                    color = theme_css::color(w, &|_| None, dark);
                }
            }
            let at = |i: usize| lengths.get(i).copied().unwrap_or(0.0);
            (lengths.len() >= 2).then(|| Shadow {
                inset,
                x: at(0),
                y: at(1),
                blur: at(2),
                spread: at(3),
                color: color.unwrap_or(Rgba(0, 0, 0, 255)),
            })
        })
        .collect()
}

/// A `border` shorthand (`none`, or width, style and colour in any order).
pub fn border(value: &str, dark: bool) -> Option<Stroke> {
    let mut width = None;
    let mut color = None;
    let mut style_none = false;
    for w in words(value) {
        match w {
            "none" | "hidden" => style_none = true,
            "solid" | "dashed" | "dotted" | "double" => {}
            w => match px(w) {
                Some(v) => width = Some(v),
                None => color = theme_css::color(w, &|_| None, dark),
            },
        }
    }
    let width = width.unwrap_or(3.0); // CSS `medium`
    (!style_none && width > 0.0).then(|| Stroke {
        width,
        color: color.unwrap_or(Rgba(0, 0, 0, 255)),
    })
}

/// Four box edges from a 1–4 value shorthand (top, right, bottom, left).
pub fn edges(value: &str) -> Option<[f32; 4]> {
    let v: Option<Vec<f32>> = words(value).into_iter().map(px).collect();
    match v?.as_slice() {
        [a] => Some([*a; 4]),
        [a, b] => Some([*a, *b, *a, *b]),
        [a, b, c2] => Some([*a, *b, *c2, *b]),
        [a, b, c2, d] => Some([*a, *b, *c2, *d]),
        _ => None,
    }
}

fn stop(s: &str, dark: bool) -> Option<(Rgba, Option<f32>)> {
    let s = s.trim();
    if let Some((c, p)) = s.rsplit_once(' ') {
        if let Some(Num::Percent(v)) = layout_css::number(p) {
            return Some((theme_css::color(c, &|_| None, dark)?, Some(v / 100.0)));
        }
    }
    Some((theme_css::color(s, &|_| None, dark)?, None))
}

/// Fills unpositioned stops evenly between their positioned neighbours.
fn positions(raw: Vec<(Rgba, Option<f32>)>) -> Vec<Stop> {
    let n = raw.len();
    let given = |i: usize| match raw[i].1 {
        None if i == 0 => Some(0.0),
        None if i + 1 == n => Some(1.0),
        position => position,
    };
    let spread = |i: usize| {
        let prev = (0..i).rev().find(|&j| given(j).is_some())?;
        let next = (i..n).find(|&j| given(j).is_some())?;
        let (a, b) = (given(prev)?, given(next)?);
        Some(a + (b - a) * (i - prev) as f32 / (next - prev) as f32)
    };
    // Positions never go backwards (CSS clamps each to the largest before).
    let mut last = f32::MIN;
    (0..n)
        .map(|i| {
            last = given(i).or_else(|| spread(i)).unwrap_or(0.0).max(last);
            (raw[i].0, last)
        })
        .collect()
}

fn gradient(value: &str, dark: bool) -> Option<Gradient> {
    let v = value.trim();
    let stops = |parts: &[&str]| -> Option<Vec<Stop>> {
        let stops: Option<Vec<_>> = parts.iter().map(|s| stop(s, dark)).collect();
        stops.map(positions)
    };
    if let Some(inner) = theme_css::function(v, "linear-gradient") {
        let parts = theme_css::args(inner);
        let angle = match *parts.first()? {
            a if a.ends_with("deg") => Some(a.trim_end_matches("deg").trim().parse().ok()?),
            "to bottom" => Some(180.0),
            "to top" => Some(0.0),
            "to right" => Some(90.0),
            "to left" => Some(270.0),
            _ => None,
        };
        return Some(Gradient::Linear {
            angle: angle.unwrap_or(180.0),
            stops: stops(&parts[usize::from(angle.is_some())..])?,
        });
    }
    let parts = theme_css::args(theme_css::function(v, "radial-gradient")?);
    let (size, at) = parts.first()?.split_once(" at ")?;
    let pair = |s: &str| {
        let pct = |s: &str| match layout_css::number(s) {
            Some(Num::Percent(v)) => Some(v / 100.0),
            _ => None,
        };
        match s.split_whitespace().collect::<Vec<_>>()[..] {
            [x, y] => Some((pct(x)?, pct(y)?)),
            _ => None,
        }
    };
    Some(Gradient::Radial {
        radii: pair(size)?,
        at: pair(at)?,
        stops: stops(&parts[1..])?,
    })
}

/// A `background` value: comma-separated layers, the last of which may be
/// a colour. A gradient of one colour (`linear-gradient(c, c)`, the
/// islands' "flat material" idiom) is that colour.
pub fn background(value: &str, dark: bool) -> Option<Background> {
    let layers = theme_css::args(value);
    let mut out = Background::solid(Rgba(0, 0, 0, 0));
    let mut flat: Vec<Rgba> = Vec::new();
    for (i, layer) in layers.iter().enumerate() {
        let last = i + 1 == layers.len();
        if let Some(c) = theme_css::color(layer, &|_| None, dark) {
            if last {
                out.color = c;
            } else {
                return None; // a colour before the last layer is invalid CSS
            }
            continue;
        }
        let g = gradient(layer, dark)?;
        match &g {
            Gradient::Linear { stops, .. }
                if stops.windows(2).all(|w| w[0].0 == w[1].0) && out.layers.is_empty() =>
            {
                flat.push(stops.first()?.0)
            }
            _ => out.layers.push(g),
        }
    }
    // Flat layers paint over the colour, topmost first.
    for c in flat.into_iter().rev() {
        out.color = over_any(c, out.color);
    }
    Some(out)
}

/// `top` over `bottom`, both possibly translucent (premultiplied over).
pub fn over_any(top: Rgba, bottom: Rgba) -> Rgba {
    let (at, ab) = (top.3 as f32 / 255.0, bottom.3 as f32 / 255.0);
    let a = at + ab * (1.0 - at);
    if a <= 0.0 {
        return Rgba(0, 0, 0, 0);
    }
    let ch = |t: u8, b: u8| ((t as f32 * at + b as f32 * ab * (1.0 - at)) / a).round() as u8;
    Rgba(
        ch(top.0, bottom.0),
        ch(top.1, bottom.1),
        ch(top.2, bottom.2),
        (a * 255.0).round() as u8,
    )
}

/// A background reduced to one colour: its flat colour, or a gradient's
/// average stop colour over it (only for surfaces drawn flat).
fn flatten(bg: &Background) -> Rgba {
    bg.layers.iter().rev().fold(bg.color, |acc, g| {
        let stops = match g {
            Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => stops,
        };
        stops.first().map(|s| over_any(s.0, acc)).unwrap_or(acc)
    })
}

impl LayoutTokens {
    /// Resolves layout `requested` (Default when it is missing or broken)
    /// against `theme` for `ctx` and the window's backdrop settings.
    pub fn resolve(
        catalog: &LayoutCatalog,
        requested: &str,
        theme: &ThemeVars<'_>,
        ctx: Context,
        inputs: BackdropInputs,
    ) -> LayoutTokens {
        let def = catalog.resolve(requested);
        let mut env = Env::new(ctx.dppx)
            .with("data-layout-base", def.base.id())
            .with("data-layout", &def.id)
            .with("data-theme", theme.id)
            .with_reduced_transparency(ctx.reduced_transparency);
        if theme.premium {
            env = env.with("data-premium", "true");
        }
        if ctx.compact {
            env = env.with("data-density", "compact");
        }
        let mut inline_vars = HashMap::new();
        let opaque_env = env.clone();
        if let Some(mat) = ctx.material {
            let mat_attr = match mat {
                Material::Vibrancy => "vibrancy",
                Material::Acrylic => "acrylic",
                Material::Mica => "mica",
            };
            env = env
                .with("data-material", mat_attr)
                .with("data-native-backdrop", "");
            inline_vars =
                vibrancy_opacity::vibrancy_coverage_variables(ctx.translucency_opacity as f64);
            if ctx.reduced_transparency {
                inline_vars.insert("material-surface-coverage".into(), "1".into());
            }
        }
        // `+page.svelte` sets `--bg-opacity` inline on the root.
        inline_vars.insert("bg-opacity".into(), inputs.bg_opacity.to_string());
        let r = Resolver {
            cascade: catalog.cascade(def, ctx.compact),
            component: Cascade::new([&*COMPONENT_RULES]),
            env,
            theme,
            inline_vars,
        };
        const APP: &str = region!("app");
        const MAIN: &str = region!("main");
        const PANE: &str = region!("pane");
        const PANE_IDLE: &str = region!("pane" ":not([data-active])");
        const SPLIT: &str = region!("panes" "[data-split] [data-region=\"pane\"]");
        let owns_window = matches!(def.base, Base::Default | Base::FloatingIslands);
        let islands = def.base == Base::FloatingIslands;
        let base_color = r
            .var_color("background-solid")
            .unwrap_or(Rgba(255, 255, 255, 255));
        // A layout rule written for the material (`:root[data-native-backdrop]
        // [data-region="app"]`) ties `+page.svelte`'s
        // `[data-material] .explorer` and comes later, so it wins.
        let material_app = r
            .cascade
            .get(&r.env, APP, "background")
            .filter(|v| r.cascade.get(&opaque_env, APP, "background") != Some(*v))
            .and_then(|v| r.expand(&[APP], v))
            .and_then(|v| background(&v, r.theme.dark));
        let mut app = if ctx.material.is_none() {
            let mut bg = r.background(&[APP]).unwrap_or(Background::solid(CLEAR));
            bg.color = over_any(bg.color, r.fill(&["body"]));
            bg
        } else if ctx.reduced_transparency {
            Background::solid(base_color)
        } else if let Some(bg) = material_app {
            bg
        } else if def.base == Base::Default && r.var("layout-app-surface").is_none() {
            // `+page.svelte`: flat layout under material leaves the body
            // transparent because every surface paints its own coverage.
            Background::solid(CLEAR)
        } else {
            // `+page.svelte`: `--material-window-fill`.
            let fill_expr = "var(--layout-app-surface, var(--vibrancy-tint, light-dark(color-mix(in srgb, var(--background-solid) calc(var(--material-window-coverage, 0.15) * 100%), transparent), color-mix(in srgb, var(--background-solid) calc(var(--material-window-coverage-dark, 0.55) * 100%), transparent))))";
            let fill = r.expand(&[""], fill_expr).and_then(|v| r.color_of(&v));
            Background::solid(fill.unwrap_or(CLEAR))
        };
        let backdrop = {
            // A native material's window clears the app root's filter
            // (`[data-native-backdrop] .explorer`).
            let filter = (ctx.material.is_none())
                .then(|| r.value(&[APP], "backdrop-filter"))
                .flatten()
                .unwrap_or_default();
            let argument = |name: &str| {
                let (_, rest) = filter.split_once(name)?;
                Some(rest.split(')').next()?.trim())
            };
            let app_blur = argument("blur(").and_then(px).unwrap_or(0.0);
            let app_saturate = argument("saturate(")
                .and_then(|v| match v.strip_suffix('%') {
                    Some(pct) => pct.trim().parse::<f32>().ok().map(|v| v / 100.0),
                    None => v.parse().ok(),
                })
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(1.0);
            let colors = || {
                Some(bg_animation::Colors {
                    primary: r.var_color("text-primary")?,
                    accent: r.var_color("accent")?,
                })
            };
            // Both layers lie under `body` and the app root: where those
            // are opaque (Floating Islands' and the card layouts' `body`
            // and app fills) nothing under them is ever seen.
            let seen = app.color.3 < 255;
            Backdrop {
                // The theme's opaque colour; a material's window has none.
                base: ctx.material.map_or(base_color, |_| CLEAR),
                wallpaper: inputs.wallpaper && seen && !r.hidden(region!("backdrop")),
                opacity: inputs.bg_opacity.clamp(0.0, 1.0),
                app_blur,
                app_saturate,
                // The canvas sits under the app root: its backdrop blur
                // (60px in Default) dissolves 1px stars to nothing, so
                // nothing is drawn (or stepped) there. Kept across
                // reduced-motion switches so a running canvas can freeze
                // its last frame instead of vanishing (`AUD-1b`).
                animation: (seen && app_blur == 0.0)
                    .then(|| r.var("theme-bg-animation"))
                    .flatten()
                    .and_then(|v| bg_animation::Kind::parse(&v))
                    .and_then(|k| Some((k, colors()?))),
                motion: inputs.motion,
            }
        };
        // With nothing behind it the window body is opaque: the base under
        // it. With a wallpaper or animation, that sits between the two.
        if ctx.material.is_none() && !backdrop.shown() {
            app.color = app.color.over(base_color);
        }
        let mut inset = r.edges(&[MAIN], "padding").unwrap_or([0.0; 4]);
        if ctx.status_bar {
            let with_status =
                region!("app" ":has(>[data-region=\"status-bar\"]) [data-region=\"main\"]");
            inset[2] = r.px(&[with_status], "padding-bottom").unwrap_or(inset[2]);
        }
        // The sidebar: its container's box, painted by its body.
        const SIDEBAR_BODY: &str = region!("sidebar-body");
        let mut sidebar = r.card(region!("sidebar"), &[SIDEBAR_BODY]);
        let sidebar_rule = r
            .shadows(&[SIDEBAR_BODY])
            .into_iter()
            .find(|s| s.blur == 0.0 && s.spread == 0.0 && s.x.abs() > 0.0);
        // A lone pane: the container's box, painted by the pane (whose own
        // box a layout may clear, as Floating Islands does).
        let lone = region!("panes" ":not([data-split]) [data-region=\"pane\"]");
        let mut panes = r.card(region!("panes"), &[PANE, lone]);
        let mut split_pane = r.panel(&[PANE, PANE_IDLE, SPLIT]);
        let mut split_active = r.panel(&[
            PANE,
            region!("pane" "[data-active]"),
            SPLIT,
            region!("panes" "[data-split] [data-region=\"pane\"][data-active]"),
        ]);
        let split_hover = r.panel(&[
            PANE,
            PANE_IDLE,
            SPLIT,
            region!("pane" ":not([data-active]):hover"),
        ]);
        let preview_body = &[
            region!("preview-body"),
            region!("preview-body" ":not([data-fullscreen])"),
        ];
        let mut preview = r.card(region!("preview"), preview_body);
        let mut miller = r.panel(&[region!("miller-island")]);
        // Flat layout under material (`window-surfaces.css` § @supports): the
        // pane's surface moves to `--pane-frame-surface` while `--pane-surface`
        // turns transparent.
        if ctx.material.is_some() && def.base == Base::Default {
            if let Some(frame) = r.var_color("pane-frame-surface") {
                for pane in [&mut panes, &mut split_pane, &mut split_active] {
                    pane.fill = over_any(pane.fill, frame);
                }
            }
        }
        // Windows 11 acrylic grey-floor compensation (#1966): dark themes only.
        if ctx.material == Some(Material::Acrylic) && theme.dark && !ctx.reduced_transparency {
            let (c_app, c_island) = material_compensation::compensate_acrylic(
                true,
                app.color,
                islands.then_some(panes.fill),
            );
            app.color = c_app;
            if let Some(fill) = c_island {
                for island in [
                    &mut panes,
                    &mut split_pane,
                    &mut split_active,
                    &mut preview,
                    &mut miller,
                ] {
                    island.fill = fill;
                }
            }
        }
        const SCM: &str = region!("scm");
        const TERMINAL: &str = region!("terminal");
        // The component's `border-top`, unless a layout's `border`
        // shorthand wins it.
        let terminal_rule = match r.winner(&[TERMINAL], &["border-top", "border"]) {
            Some(("border-top", _)) => r.edge(&[TERMINAL], "border-top").map(|b| b.color),
            _ => None,
        };
        let chrome_mono = r.is_mono(&["body"]);
        let text_mono = chrome_mono && r.value(&[region!("entry-name")], "font-family").is_none();
        let var_stroke = |name: &str| border(&r.expand(&[""], &r.var(name)?)?, theme.dark);
        let bevel = || {
            let c = |name: &str| r.var_color(name);
            let accent = c("accent")?;
            Some(Bevel {
                face: c("layout-bevel-face")?,
                light: c("layout-bevel-light")?,
                soft: c("layout-bevel-soft")?,
                shade: c("layout-bevel-shade")?,
                dark: c("layout-bevel-dark")?,
                well: c("layout-bevel-well")?,
                caption: (accent, c("layout-caption-end").unwrap_or(accent)),
                caption_ink: c("text-on-accent")?,
                idle: c("layout-caption-idle")?,
                idle_ink: c("layout-caption-idle-ink")?,
            })
        };
        let frame = var_stroke("layout-frame").map(|line| Frame {
            line: line.color,
            active: var_stroke("layout-frame-active").map_or(line.color, |s| s.color),
            title: r.var_color("layout-frame-title").unwrap_or(line.color),
            bevel: bevel(),
        });
        // The frames stand in for the regions' borders and the terminal's
        // and toolbar's rules.
        let terminal_rule = terminal_rule.filter(|_| frame.is_none());
        let mut terminal = r.panel(&[TERMINAL]);
        if frame.is_some() {
            for panel in [&mut sidebar, &mut preview, &mut terminal] {
                panel.border = None;
            }
        }
        // Read from the layout's own sheets: a colour theme's suggestion is
        // already in its tokens.
        let icons = r
            .cascade
            .get(&r.env, "", "--theme-icon-pack")
            .and_then(|v| IconPack::parse(v.trim()))
            .map(|pack| LayoutIcons {
                pack,
                ink: r.var_color("icon-file-tint"),
            });
        let mono_stack = ["body", region!("status-bar")]
            .iter()
            .filter(|t| r.is_mono(&[t]))
            .find_map(|t| r.value(&[t], "font-family"))
            .map(|v| font_stack(&v))
            .unwrap_or_default();
        let status_bar = {
            let t = &[region!("status-bar")];
            StatusBar {
                height: r.px(t, "height").unwrap_or(28.0),
                pad_x: r.padding(t, [0.0, 16.0, 0.0, 16.0])[1],
                font_size: r.px(t, "font-size").unwrap_or(11.0),
                mono: chrome_mono || r.is_mono(t),
                fill: r.fill(t),
                rule: r
                    .shadows(t)
                    .into_iter()
                    .find(|s| !s.inset && s.y < 0.0 && s.blur == 0.0)
                    .map(|s| s.color),
                hints: r.var("layout-status-hints").as_deref().map(str::trim) == Some("on"),
            }
        };
        let sidebar_style = {
            let item = &[region!("sidebar-item")];
            let section = &[region!("sidebar-section-header")];
            let item_pad = r.padding(item, [7.0, 12.0, 7.0, 12.0]);
            let section_pad = r.padding(section, [6.0, 8.0, 6.0, 8.0]);
            SidebarStyle {
                item_min_height: r.px(item, "min-height").unwrap_or(34.0),
                item_pad_x: item_pad[1],
                item_pad_y: item_pad[0],
                item_radius: r.radius(item),
                item_font_size: r.px(item, "font-size").unwrap_or(13.0),
                section_pad_top: section_pad[0],
                section_pad_bottom: section_pad[2],
                section_pad_x: section_pad[1],
                section_radius: r.radius(section),
                section_font_size: r.px(section, "font-size").unwrap_or(11.0),
                section_bold: r.semibold(section),
                section_color: r.color(section, "color"),
                section_caps: r.caps(section),
                dividers: r.var("layout-sidebar-dividers").as_deref().map(str::trim)
                    != Some("none"),
                current: {
                    let row = &[region!("sidebar-item" "[aria-current=\"page\"]")];
                    r.color(row, "background").zip(r.color(row, "color"))
                },
                square_markers: r.hidden(region!("sidebar-icon" ">*")),
                mono: chrome_mono || r.is_mono(section),
            }
        };
        const TOOLBAR_BUTTON: &str = region!("toolbar" " button");
        let toolbar = {
            let t = &[region!("toolbar")];
            let nav_btn = &[region!("toolbar" ">div:not([data-region])>button")];
            let pad = r.padding(t, [4.0, 10.0, 4.0, 10.0]);
            Toolbar {
                fill: r.fill(t),
                rule: r
                    .color(t, "border-bottom-color")
                    .filter(|_| frame.is_none()),
                height: r.px(t, "height").unwrap_or(40.0),
                pad_x: pad[1],
                pad_y: pad[0],
                button_size: r.px(nav_btn, "width").unwrap_or(30.0),
                button_radius: r.radius(&[TOOLBAR_BUTTON]),
                button_border: r.border(nav_btn),
            }
        };
        let address_bar = {
            let bar = &[region!("address-bar")];
            let btn = region!("address-bar" " button");
            let first_set = |expr: &str| {
                let color = r.expand(bar, expr).and_then(|v| r.color_of(&v));
                color.filter(visible)
            };
            // A crumb is a `<button>` in the toolbar: a layout's `[data-region=
            // "address-bar"] button` or `[data-region="toolbar"] button` radius
            // (0,2,1) outranks `.crumb`'s `--breadcrumb-radius` (0,2,0). Only layout sheets count: the nav buttons'
            // component radius is not a crumb's.
            let crumb_radius = [btn, TOOLBAR_BUTTON]
                .iter()
                .find_map(|t| r.cascade.get(&r.env, t, "border-radius"))
                .into_iter()
                .chain(["var(--breadcrumb-radius, 8px)"])
                .find_map(|v| px(&r.expand(bar, v)?))
                .unwrap_or(8.0);
            AddressBar {
                height: r.px(bar, "height").unwrap_or(30.0),
                radius: r.radius(bar),
                pad_x: r.padding(bar, [0.0, 10.0, 0.0, 10.0])[1],
                fill: r.color(bar, "background"),
                border: r.edge(bar, "border"),
                crumb_bg: first_set(
                    "var(--breadcrumb-bg, var(--breadcrumb-segment-bg, transparent))",
                ),
                crumb_hover_bg: first_set(
                    "var(--breadcrumb-hover-bg, var(--breadcrumb-segment-bg-hover, transparent))",
                ),
                crumb_active_bg: first_set(
                    "var(--breadcrumb-active-bg, var(--breadcrumb-bg, transparent))",
                ),
                crumb_text: r.var_color("breadcrumb-text").filter(visible),
                crumb_separator: r.var_color("breadcrumb-separator-color").filter(visible),
                crumb_radius,
                crumb_gap: r.var_px("breadcrumb-gap").unwrap_or(0.0),
                crumb_font_size: r.px(&[btn], "font-size").unwrap_or(13.0),
                chevron: !r
                    .var("breadcrumb-chevron-display")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("none")),
                mono: chrome_mono || r.is_mono(bar),
                highlight: match r.shadows(bar).as_slice() {
                    [s] if s.inset && (s.x, s.y, s.blur, s.spread) == (0.0, 1.0, 0.0, 0.0) => {
                        Some(s.color).filter(visible)
                    }
                    _ => None,
                },
                active_crumb_pill: r
                    .var("layout-crumb-active-pill")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("focused")),
            }
        };
        let column_header = {
            let hdr = &[region!("column-header")];
            let btn = &[region!("column-header" " button")];
            ColumnHeader {
                min_height: r.px(hdr, "min-height").unwrap_or(0.0),
                pad_y: r.padding(hdr, [6.0, 16.0, 6.0, 16.0])[0],
                button_pad_y: r.padding(btn, [4.0, 8.0, 4.0, 8.0])[0],
                button_radius: r.radius(btn),
                bold: r.semibold(btn),
                caps: r.caps(btn),
                mono: chrome_mono || r.is_mono(btn),
                // Transparent is a value: under a material the header is
                // the pane's surface (`--column-header-surface`).
                fill: r.background(hdr).as_ref().map(flatten),
                rule: r.color(hdr, "border-bottom-color"),
            }
        };
        let row_style = {
            const ROW: &str = region!("row");
            const ROW_LIST: &str = region!("file-list" " [data-region=\"row\"]");
            const NON_TILES: &str = region!("file-list" ":not([data-view=\"tiles\"])");
            const ROW_NON_TILES: &str =
                region!("file-list" ":not([data-view=\"tiles\"]) [data-region=\"row\"]");
            const CELL_NON_TILES: &str = region!("file-list" ":not([data-view=\"tiles\"]) [data-region=\"row\"] [data-cell]");
            const DATE_CELL: &str = region!("row" " [data-cell=\"date\"]");
            // The selected rows of any view, then of the views `list` names (#2261).
            let selected = |list: &str| {
                let row = " [data-region=\"row\"][aria-selected=\"true\"]";
                let any = format!("{}{row}", region!("file-list"));
                let these = format!("{}{list}{row}", region!("file-list"));
                let (any_focus, these_focus) = (
                    format!("{any}:focus-visible"),
                    format!("{these}:focus-visible"),
                );
                let chain = &[any.as_str(), these.as_str()][..];
                let focus_chain = &[any_focus.as_str(), these_focus.as_str()][..];
                let bg = r.color(chain, "background").filter(visible);
                let default_fill = r.var_color("accent").map(|a| a.mix_transparent(17.0));
                let default_focus = r.var_color("accent").map(|a| a.mix_transparent(24.0));
                // Layouts whose background resolves to the shared `--selected-fill`
                // raise to `--selected-focus-fill` under the keyboard cursor; fixed
                // backgrounds (Terminal's solid accent) stay put.
                let focus_bg = match bg {
                    None => default_focus,
                    Some(c) if Some(c) == default_fill => default_focus,
                    Some(c) => Some(c),
                };
                let ring = r.color(chain, "border-color").filter(visible).or_else(|| {
                    r.shadows(chain)
                        .into_iter()
                        .find(|s| s.inset && s.blur == 0.0 && s.spread > 0.0 && visible(&s.color))
                        .map(|s| s.color)
                });
                let focus_edge = r
                    .color(focus_chain, "outline-color")
                    .filter(visible)
                    .map(|c| {
                        let offset = r.px(focus_chain, "outline-offset").unwrap_or(-1.0);
                        (c, (-offset - 1.0).max(0.0))
                    });
                RowSelection {
                    bg,
                    focus_bg,
                    fg: r.color(chain, "color").filter(visible),
                    ring,
                    focus_edge,
                }
            };
            RowStyle {
                inset: r.var_px("layout-row-inset").unwrap_or(0.0),
                radius: r.radius(&[ROW, ROW_LIST]),
                rule: r
                    .shadows(&[ROW_NON_TILES])
                    .into_iter()
                    .find(|s| s.inset && s.y < 0.0 && s.blur == 0.0 && visible(&s.color))
                    .map(|s| s.color),
                details_font_size: r.px(&[NON_TILES], "font-size").unwrap_or(13.0),
                cell_font_size: r
                    .px(&[DATE_CELL, CELL_NON_TILES], "font-size")
                    .unwrap_or(11.0),
                cell_mono: r.is_mono(&[DATE_CELL]),
                details_selected: selected("[data-view=\"details\"]"),
                other_selected: selected(":not([data-view=\"details\"])"),
            }
        };
        let tab = {
            const BAR: &[&str] = &[region!("titlebar")];
            const STRIP: &[&str] = &[region!("tab-strip")];
            const TAB: &[&str] = &[region!("tab")];
            const SELECTED: &str = region!("tab" "[aria-selected=\"true\"]");
            const INACTIVE: &str = region!("tab" ":not([aria-selected=\"true\"])");
            let active_sel = &[
                SELECTED,
                region!("tab" "[aria-selected=\"true\"]:not(.drop-target, .file-drop-target)"),
            ];
            let active_box = &[TAB[0], SELECTED];
            let shadows_shown = !r.hidden(region!("tab-key-shadow" " .tab-shadows"));
            let shadow = |target: &str| {
                let color = r.color(&[target], "fill").filter(visible);
                color.filter(|_| shadows_shown)
            };
            // Top left, top right, bottom right, bottom left. A tab's radius
            // never exceeds half its width; the seam narrows it, so read it
            // at a tab wide enough not to.
            let corners = r
                .edges(TAB, "border-radius")
                .unwrap_or([8.0, 8.0, 0.0, 0.0]);
            let active_border = r.border(active_box).filter(|b| visible(&b.color));
            let right_rule = r.edge(TAB, "border-right").map(|b| b.color);
            let pad = r.padding(TAB, [0.0, 5.0, 0.0, 12.0]);
            TabSeam {
                titlebar_height: r.px(BAR, "height").unwrap_or(38.0),
                // A layout can scope its height through the strip and list so
                // it outranks the compact sheet's tab height.
                tab_height: r
                    .px(
                        &[
                            TAB[0],
                            region!("tab-strip" " [data-region=\"tab-list\"] [data-region=\"tab\"]"),
                        ],
                        "height",
                    )
                    .unwrap_or(30.0),
                tab_margin_bottom: r.px(TAB, "margin-bottom").unwrap_or(0.0),
                control_height: r.px(&[CONTROL], "height").unwrap_or(30.0),
                strip_padding_left: r.px(STRIP, "padding-left"),
                strip_gap: r.px(STRIP, "gap").unwrap_or(1.0),
                list_gap: r
                    .px(
                        &[
                            region!("tab-list"),
                            region!("tab-strip" " [role=\"tablist\"]"),
                        ],
                        "gap",
                    )
                    .unwrap_or(1.0),
                shade: r
                    .color(&[region!("tab-key-shadow" " .strip-shade")], "fill")
                    .unwrap_or(CLEAR),
                titlebar: r
                    .background(BAR)
                    .filter(|b| !b.is_flat() || visible(&b.color))
                    .as_ref()
                    .map(flatten),
                edge: r
                    .color(&[region!("tab-edge" " .tab-edge-stroke")], "stroke")
                    .unwrap_or(CLEAR),
                // Registered with a 14px initial value (`floating-islands.css`
                // `@property`), which only a seam reads.
                surface_radius: r
                    .var_px("islands-surface-radius")
                    .filter(|_| owns_window)
                    .unwrap_or(0.0),
                owns_window,
                lift: shadow(region!("tab-key-shadow" " .tab-lift")),
                key: shadow(region!("tab-key-shadow" " .tab-key")),
                tab_radius: corners[0],
                hover_pill: !r.hidden(region!("tab" "::before")),
                pill_radius: r.var_px("radius-sm").unwrap_or(8.0),
                bottom_radius: corners[2],
                active_fill: Some(r.fill(active_sel)).filter(visible),
                active_border,
                border: r.border(TAB).filter(|b| visible(&b.color)),
                active_shadows: r.shadows(active_sel),
                // The 2px accent top bar draws unless the layout replaces
                // `[data-region="tab"]`'s border or clears
                // `[aria-selected="true"]`'s `border-top` (Terminal).
                active_accent_bar: match r.winner(active_box, &["border", "border-top"]) {
                    Some(("border-top", v)) => v.trim() != "none",
                    Some(_) => false,
                    None => true,
                },
                right_rule,
                show_separator: !r.hidden(region!("tab" "::after")) && right_rule.is_none(),
                fillets: !r.hidden(region!("tab-fillet")),
                active_text: r.color(active_sel, "color"),
                inactive_text: r.color(&[INACTIVE], "color"),
                base_row: r.px(BAR, "padding-bottom").unwrap_or(0.0),
                pad: [pad[3], pad[1]],
                active_semibold: r.semibold(active_sel),
            }
        };
        let line_color = |chain: &[&str]| r.color(chain, "background").unwrap_or(CLEAR);
        let rest_width = r.var_px("resize-line-width").unwrap_or(1.0);
        let active_width = r.var_px("resize-active-width").unwrap_or(3.0);
        let resize = ResizeHandle {
            outward: r.px(&[RESIZE], "--resize-outward").unwrap_or(3.0),
            end_inset: r.px(&[RESIZE_SIDE], "top").unwrap_or(0.0),
            rest: line_color(&[RESIZE_LINE]),
            hot: line_color(&[RESIZE_HOT]),
            dragging: line_color(&[RESIZE_DRAG]),
            rest_width,
            active_width,
            grip: r.px(&[RESIZE_LINE], "--len").map(|len| Grip {
                girth: r.px(&[RESIZE], "--girth").unwrap_or(3.0),
                len,
                drag_len: r.px(&[RESIZE_LINE, RESIZE_DRAG], "--len").unwrap_or(len),
                at: r.px(&[RESIZE], "--grip-at").unwrap_or(0.0),
            }),
        };
        let split_divider = {
            // A state's colour at that state's opacity.
            let grip_in = |chain: &[&str]| {
                let Rgba(red, g, b, a) = line_color(chain);
                let opacity = r.opacity(chain).clamp(0.0, 1.0);
                Rgba(red, g, b, (f32::from(a) * opacity).round() as u8)
            };
            let (girth, len, drag_len) = SPLIT_GRIP_SIZE;
            let held = [
                SPLIT_GRIP,
                SPLIT_GRIP_HOT,
                SPLIT_GRIP_HOT_ALL,
                SPLIT_GRIP_DRAG,
            ];
            SplitDivider {
                line: (!r.hidden(SPLIT_LINE)).then(|| line_color(&[SPLIT_LINE])),
                hot: line_color(&[SPLIT_LINE, SPLIT_LINE_HOT]),
                rest_width,
                active_width,
                grip: (!r.hidden(SPLIT_GRIP)).then(|| SplitGrip {
                    rest: grip_in(&held[..1]),
                    hot: grip_in(&held[..3]),
                    dragging: grip_in(&held),
                    girth,
                    len,
                    drag_len,
                    dots: r
                        .var("layout-split-grip-style")
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("dots")),
                }),
            }
        };
        let cutout = r
            .var_color("layout-cutout-frame")
            .map(|frame_color| Cutout {
                frame: frame_color,
                fill_focused: r
                    .var_color("layout-cutout-fill-focused")
                    .unwrap_or(base_color),
                fill_unfocused: r
                    .var_color("layout-cutout-fill-unfocused")
                    .unwrap_or(base_color),
                edge: r.var_color("layout-cutout-edge").unwrap_or(CLEAR),
                edge_width: r.var_px("layout-cutout-edge-width").unwrap_or(1.5),
                shadow: r.var_color("layout-cutout-shadow").unwrap_or(CLEAR),
                shadow_blur: r.var_px("layout-cutout-shadow-blur").unwrap_or(14.0),
                shadow_dy: r.var_px("layout-cutout-shadow-dy").unwrap_or(2.0),
                window_radius: r.var_px("layout-cutout-window-radius").unwrap_or(22.0),
                surface_radius: r.var_px("layout-cutout-surface-radius").unwrap_or(16.0),
                opening_radius: r.var_px("layout-cutout-opening-radius").unwrap_or(16.0),
                notch_outer_radius: r.var_px("layout-cutout-notch-outer-radius").unwrap_or(12.0),
                notch_inner_radius: r.var_px("layout-cutout-notch-inner-radius").unwrap_or(15.0),
                notch_height: r.var_px("layout-cutout-notch-height").unwrap_or(38.0),
                status_notch_height: r
                    .var_px("layout-cutout-status-notch-height")
                    .unwrap_or(32.0),
                tab_raise: r.var_px("layout-cutout-tab-raise").unwrap_or(5.0),
                tab_radius: r.var_px("layout-cutout-tab-radius").unwrap_or(14.0),
                tab_fillet: r.var_px("layout-cutout-tab-fillet").unwrap_or(16.0),
                strip_fill: r
                    .var_color("layout-cutout-strip-fill")
                    .unwrap_or(frame_color),
                grip_rise: r.var_px("layout-cutout-grip-rise").unwrap_or(0.0),
                grip_length: r.var_px("layout-cutout-grip-length").unwrap_or(0.0),
            });
        let var_eq = |name: &str, want: &str| {
            r.var(name)
                .is_some_and(|v| v.trim().eq_ignore_ascii_case(want))
        };
        let placement = Placement {
            address_bar: if var_eq("layout-place-address-bar", "notch") {
                AddressBarPlace::TopLeftNotch
            } else {
                AddressBarPlace::TopRow
            },
            pane_title: if var_eq("layout-place-pane-title", "notch") {
                PaneTitlePlace::TopLeftNotch
            } else {
                PaneTitlePlace::Edge
            },
            preview_header: if var_eq("layout-place-preview-header", "notch") {
                PreviewHeaderPlace::TopLeftNotch
            } else {
                PreviewHeaderPlace::Inside
            },
            status_bar: if var_eq("layout-place-status-bar", "notch") {
                StatusBarPlace::FocusedPaneBottomRightNotch
            } else {
                StatusBarPlace::BottomRow
            },
            single_tab_controls: if var_eq("layout-place-single-tab-controls", "notch") {
                SingleTabControlsPlace::TopRightNotch
            } else {
                SingleTabControlsPlace::HoldTitleRow
            },
            tab_strip_extent: if var_eq("layout-tab-strip-extent", "tight") {
                TabStripExtent::TightWhenNoControls
            } else {
                TabStripExtent::FullWidth
            },
        };
        let title_raise = r.var_px("layout-title-raise").unwrap_or(0.0);
        let title_raise = title_raise.clamp(0.0, 24.0);
        // A raised title stands on its pane's box.
        let flat_split = frame.is_none()
            && cutout.is_none()
            && title_raise <= 0.0
            && [&split_pane, &split_active, &split_hover]
                .iter()
                .all(|p| p.is_flat());
        LayoutTokens {
            id: def.id.clone(),
            base: def.base,
            gap: r.px(&[MAIN], "gap").unwrap_or(0.0),
            pane_divider: if cutout.is_some() {
                r.var_px("pane-divider-size").unwrap_or(16.0)
            } else {
                match (islands, flat_split) {
                    (true, _) => 8.0,
                    (false, true) => 0.0,
                    (false, false) => 6.0,
                }
            },
            flat_split,
            inset,
            radius: r.var_px("layout-radius").unwrap_or(0.0),
            app,
            sidebar,
            sidebar_rule,
            sidebar_style,
            panes,
            split_pane,
            split_active,
            split_hover,
            preview,
            miller,
            miller_fill: r.fill(&[region!("miller")]),
            miller_caps: r.caps(&[region!("miller-header")]),
            hoists_miller: islands,
            title_raise,
            scm: r.panel(&[SCM]),
            scm_margin: r.edges(&[SCM], "margin").unwrap_or([0.0; 4]),
            terminal,
            terminal_margin: r.edges(&[TERMINAL], "margin").unwrap_or([0.0; 4]),
            terminal_rule,
            status_bar,
            toolbar,
            address_bar,
            column_header,
            row_style,
            tab,
            preview_rule: r.edge(preview_body, "border-left").map(|b| b.color),
            resize,
            split_divider,
            row_height: (ctx.compact)
                .then(|| r.var_px("layout-compact-row-height"))
                .flatten()
                .or_else(|| r.var_px("layout-row-height"))
                .unwrap_or(32.0)
                .clamp(20.0, 64.0),
            frame,
            cutout,
            placement,
            icons,
            chrome_mono,
            text_mono,
            mono_stack,
            backdrop,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_panel_mixes_toward_another_as_a_css_transition_does() {
        let edge = |c: Rgba| {
            Some(Stroke {
                width: 1.0,
                color: c,
            })
        };
        let glow = Shadow {
            inset: false,
            x: 0.0,
            y: 0.0,
            blur: 6.0,
            spread: -2.0,
            color: Rgba(0, 120, 212, 255),
        };
        let pane = Panel {
            fill: Rgba(255, 255, 255, 255),
            radius: 0.0,
            border: edge(Rgba(0, 0, 0, 40)),
            shadows: vec![],
            opacity: 0.7,
        };
        let active = Panel {
            border: edge(Rgba(0, 120, 212, 255)),
            shadows: vec![glow],
            opacity: 1.0,
            ..pane.clone()
        };
        assert_eq!(
            pane.mix(&active, 0.0),
            Panel {
                shadows: vec![Shadow {
                    color: Rgba(0, 0, 0, 0),
                    blur: 0.0,
                    spread: 0.0,
                    ..glow
                }],
                ..pane.clone()
            }
        );
        assert_eq!(pane.mix(&active, 1.0), active);
        let half = pane.mix(&active, 0.5);
        assert!((half.opacity - 0.85).abs() < 1e-6);
        assert_eq!(half.shadows[0].blur, 3.0);
        assert_eq!(half.shadows[0].color, Rgba(0, 120, 212, 128));
        // Premultiplied: the translucent black edge does not grey the accent.
        let b = half.border.unwrap().color;
        assert_eq!(b.3, 148);
        assert!(b.2 > 170, "{b:?}");
        // Out of range or malformed progress settles at an end.
        assert_eq!(pane.mix(&active, 7.0), active);
        assert_eq!(pane.mix(&active, f32::NAN), active);
        // Two lone panes (no border either side) stay borderless.
        let lone = Panel {
            border: None,
            ..pane.clone()
        };
        assert_eq!(lone.mix(&lone, 0.5).border, None);
        // A border or highlight only one side has fades in and out.
        let lit = Panel { ..pane.clone() };
        for faded in [lone.mix(&lit, 0.5), lit.mix(&lone, 0.5)] {
            assert_eq!(faded.border, edge(Rgba(0, 0, 0, 20)));
        }
        assert_eq!(
            mix_premultiplied(Rgba(0, 0, 0, 0), Rgba(10, 20, 30, 0), 0.5),
            Rgba(0, 0, 0, 0)
        );
    }

    use super::*;
    use crate::domain::theme::ThemeCatalog;

    fn tokens(layout: &str, theme: &str, ctx: Context) -> LayoutTokens {
        let themes = ThemeCatalog::default();
        let def = themes.resolve(theme, false);
        let lookup = |n: &str| themes.lookup(def, n);
        let vars = ThemeVars {
            id: &def.id,
            dark: def.dark,
            premium: false,
            lookup: &lookup,
        };
        LayoutTokens::resolve(&LayoutCatalog::default(), layout, &vars, ctx, NO_BACKDROP)
    }

    const CTX: Context = Context::opaque(false, 1.0, true);

    /// No wallpaper, no motion, full Background Opacity.
    const NO_BACKDROP: BackdropInputs = BackdropInputs {
        bg_opacity: 1.0,
        wallpaper: false,
        motion: false,
    };

    /// A user layout extending Default without the app root's backdrop
    /// blur: its translucent body shows what is under it sharp.
    const SHARP: &str = "sharp.css";

    fn backdrop_tokens(
        layout: &str,
        theme: &str,
        ctx: Context,
        inputs: BackdropInputs,
    ) -> LayoutTokens {
        let themes = ThemeCatalog::default();
        let def = themes.resolve(theme, false);
        let lookup = |n: &str| themes.lookup(def, n);
        let vars = ThemeVars {
            id: &def.id,
            dark: def.dark,
            premium: false,
            lookup: &lookup,
        };
        let catalog = LayoutCatalog::new(&[(
            SHARP.to_string(),
            "/*\n * @extends default\n */\n:root[data-layout=\"sharp.css\"] [data-region=\"app\"] { backdrop-filter: none; }\n"
                .to_string(),
        )]);
        LayoutTokens::resolve(&catalog, layout, &vars, ctx, inputs)
    }

    const WALLPAPER: BackdropInputs = BackdropInputs {
        bg_opacity: 1.0,
        wallpaper: true,
        motion: true,
    };

    /// AUD-1: Default shows the wallpaper under a translucent body and
    /// blurs it with the app root's 60px backdrop filter; the base under it
    /// is the theme's opaque background.
    #[test]
    fn default_shows_the_wallpaper_under_a_translucent_body() {
        let t = backdrop_tokens(DEFAULT_ID, "aurora", CTX, WALLPAPER);
        assert!(t.backdrop.wallpaper && t.backdrop.shown());
        assert_eq!(t.backdrop.app_blur, 60.0);
        assert_eq!(t.backdrop.app_saturate, 1.25);
        assert_eq!(t.backdrop.base, Rgba(0x0d, 0x11, 0x17, 255));
        assert!(t.app.color.3 < 255, "the body lets the wallpaper through");
        assert_eq!(t.backdrop.opacity, 1.0);
        // Nothing set: the body is the opaque colour it always was.
        let plain = tokens(DEFAULT_ID, "aurora", CTX);
        assert!(!plain.backdrop.shown());
        assert_eq!(plain.app.color.3, 255);
        assert_eq!(t.app.color.over(t.backdrop.base), plain.app.color);
    }

    /// Background Opacity thins the body (`--bg-opacity` in `body` and
    /// `.explorer`) and is the wallpaper's own opacity.
    #[test]
    fn background_opacity_thins_the_body_and_the_wallpaper() {
        let half = backdrop_tokens(
            DEFAULT_ID,
            "aurora",
            CTX,
            BackdropInputs {
                bg_opacity: 0.3,
                ..WALLPAPER
            },
        );
        let full = backdrop_tokens(DEFAULT_ID, "aurora", CTX, WALLPAPER);
        assert!(half.app.color.3 < full.app.color.3, "{:?}", half.app.color);
        assert_eq!(half.backdrop.opacity, 0.3);
    }

    /// Floating Islands paints an opaque body over both layers, so neither
    /// shows (nor runs). In Default and Terminal the 60px backdrop blur dissolves the canvas. A layout with a
    /// translucent body and no blur shows the theme's animation.
    #[test]
    fn the_layout_decides_which_backdrop_layers_show() {
        for theme in ["aurora", "hacker"] {
            let t = backdrop_tokens(FLOATING_ISLANDS_ID, theme, CTX, WALLPAPER);
            assert!(!t.backdrop.shown(), "{theme}: {:?}", t.backdrop);
            assert_eq!(t.app, tokens(FLOATING_ISLANDS_ID, theme, CTX).app);
        }
        let default = backdrop_tokens(DEFAULT_ID, "aurora", CTX, WALLPAPER);
        assert_eq!(default.backdrop.animation, None);
        // Terminal's panels have no fill of their own: the image shows evenly
        // through the one translucent body.
        let terminal = backdrop_tokens(TERMINAL_ID, "aurora", CTX, WALLPAPER);
        assert!(terminal.backdrop.wallpaper && terminal.app.color.3 < 255);
        for fill in [
            terminal.sidebar.fill,
            terminal.panes.fill,
            terminal.terminal.fill,
        ] {
            assert_eq!(fill.3, 0);
        }
        let sharp = backdrop_tokens(SHARP, "aurora", CTX, WALLPAPER);
        assert_eq!(sharp.backdrop.app_blur, 0.0);
        assert_eq!(
            sharp.backdrop.animation,
            Some((
                bg_animation::Kind::Starfield,
                bg_animation::Colors {
                    primary: Rgba(0xe2, 0xe8, 0xf0, 255),
                    accent: Rgba(0x5d, 0xe5, 0xd5, 255),
                }
            ))
        );
        // Hacker's 0.98 mica hides its canvas at full Background Opacity
        // (two layers leave 0.04%); at half it shows.
        let hacker = |bg_opacity| {
            backdrop_tokens(
                SHARP,
                "hacker",
                CTX,
                BackdropInputs {
                    bg_opacity,
                    ..WALLPAPER
                },
            )
            .backdrop
            .animation
            .map(|a| a.0)
        };
        assert_eq!(hacker(1.0), None);
        assert_eq!(hacker(0.5), Some(bg_animation::Kind::Particles));
        // A theme without one draws none; reduced motion stops stepping
        // while keeping the animation slot so a running canvas can freeze.
        let none = BackdropInputs {
            wallpaper: false,
            ..WALLPAPER
        };
        assert!(!backdrop_tokens(SHARP, "dark", CTX, none).backdrop.shown());
        let still = backdrop_tokens(
            SHARP,
            "aurora",
            CTX,
            BackdropInputs {
                motion: false,
                ..none
            },
        );
        assert!(!still.backdrop.motion);
        assert!(still.backdrop.animation.is_some());
        assert_eq!(still.backdrop.app_saturate, 1.0);
        assert_eq!(
            still.app,
            backdrop_tokens(SHARP, "aurora", CTX, NO_BACKDROP).app,
            "same translucent body so a frozen canvas stays visible"
        );
        assert_eq!(
            still.app.color.over(still.backdrop.base),
            Rgba(0x0d, 0x11, 0x17, 255),
        );
    }

    /// The body was `--background-solid` before AUD-1; now it is
    /// `--background-mica` over it. A theme whose mica is its solid
    /// colour, opaque (Everforest dark/light medium and Flexoki Light, the
    /// user's themes, declare exactly these), keeps the body it had.
    #[test]
    fn a_theme_with_opaque_mica_keeps_its_body_without_a_wallpaper() {
        for (id, solid) in [
            ("everforest-dark-medium", 0x1e2326),
            ("everforest-light-medium", 0xfdf6e3),
            ("flexoki-light", 0xfffcf0),
        ] {
            let css = format!(
                "[data-theme=\"{id}\"] {{ --theme-name: \"{id}\"; --background-solid: #{solid:06x}; --background-mica: #{solid:06x}; }}"
            );
            let themes = ThemeCatalog::new(&[(format!("{id}.css"), css)]);
            let def = themes.resolve(id, false);
            assert_eq!(def.id, id);
            let lookup = |n: &str| themes.lookup(def, n);
            let vars = ThemeVars {
                id: &def.id,
                dark: def.dark,
                premium: false,
                lookup: &lookup,
            };
            let t = LayoutTokens::resolve(
                &LayoutCatalog::default(),
                DEFAULT_ID,
                &vars,
                CTX,
                NO_BACKDROP,
            );
            assert_eq!(t.app.color, Rgba::hex(solid), "{id}");
        }
    }

    /// Over a native material the window has no base colour of its own
    /// and the app root no backdrop blur (`[data-native-backdrop]`).
    #[test]
    fn a_material_window_has_no_base_and_no_backdrop_blur() {
        let ctx = Context {
            material: Some(Material::Mica),
            ..CTX
        };
        let t = backdrop_tokens(DEFAULT_ID, "aurora", ctx, WALLPAPER);
        assert_eq!(t.backdrop.base.3, 0);
        assert_eq!(t.backdrop.app_blur, 0.0);
        assert_eq!(t.backdrop.app_saturate, 1.0);
        assert!(t.backdrop.animation.is_some());
    }

    fn shadow(inset: bool, x: f32, y: f32, blur: f32, color: Rgba) -> Shadow {
        Shadow {
            inset,
            x,
            y,
            blur,
            spread: 0.0,
            color,
        }
    }

    /// The values `floating-islands.css` gives, read off the stylesheet
    /// (line references are to `src/lib/layouts/floating-islands.css`).
    #[test]
    fn floating_islands_resolves_its_stylesheet_values() {
        let t = tokens(FLOATING_ISLANDS_ID, "light", CTX);
        assert_eq!(t.base, Base::FloatingIslands);
        // --layout-gap 8px; --layout-inset: gap 6px 6px 6px, with the
        // status bar the main area's bottom padding is 4px.
        assert_eq!(t.gap, 8.0);
        assert_eq!(t.inset, [8.0, 6.0, 4.0, 6.0]);
        let without = tokens(
            FLOATING_ISLANDS_ID,
            "light",
            Context {
                status_bar: false,
                ..CTX
            },
        );
        assert_eq!(without.inset, [8.0, 6.0, 6.0, 6.0]);
        assert_eq!(t.radius, 14.0);
        // --layout-border: 1px solid var(--surface-stroke).
        let border = t.panes.border.expect("islands have a border");
        assert_eq!(border.width, 1.0);
        assert_eq!(t.panes.radius, 14.0);
        // --layout-shadow at 1dppx: the top highlight, the 1px contact line
        // (the `max-resolution: 1.99dppx` override) and three drop shadows.
        assert_eq!(
            t.panes.shadows,
            vec![
                shadow(true, 0.0, 0.5, 0.0, Rgba(255, 255, 255, 23)),
                shadow(true, 0.0, -1.0, 0.0, Rgba(0, 0, 0, 26)),
                shadow(false, 0.5, 1.0, 3.0, Rgba(0, 0, 0, 38)),
                shadow(false, 2.0, 4.0, 12.0, Rgba(0, 0, 0, 51)),
                shadow(false, 5.0, 12.0, 32.0, Rgba(0, 0, 0, 38)),
            ]
        );
        // On a 2x display the contact line is half a pixel at 20%.
        let hidpi = tokens(FLOATING_ISLANDS_ID, "light", Context { dppx: 2.0, ..CTX });
        assert_eq!(
            hidpi.panes.shadows[1],
            shadow(true, 0.0, -0.5, 0.0, Rgba(0, 0, 0, 51))
        );
        // The status bar: transparent, 18px, no rule.
        assert_eq!(t.status_bar.height, 18.0);
        assert_eq!(t.status_bar.fill.3, 0);
        assert_eq!(t.status_bar.rule, None);
        // The terminal island: 2px 6px 6px margins, the island's box.
        assert_eq!(t.terminal_margin, [2.0, 6.0, 6.0, 6.0]);
        assert_eq!(t.terminal.radius, 14.0);
        assert_eq!(t.terminal.shadows, t.panes.shadows);
        // The tab seam: the surface's corners, `--rt` = min(14px, 220px / 2),
        // fillets, and the strip ending at the bar's bottom.
        assert_eq!(t.tab.surface_radius, 14.0);
        assert_eq!(t.tab.tab_radius, 14.0);
        assert!(t.tab.fillets);
        assert_eq!(t.tab.base_row, 0.0);
        // --islands-tab-lift / -key: light-dark(0.2, 0.55) / (0.3, 0.65).
        assert_eq!(t.tab.lift, Some(Rgba(0, 0, 0, 51)));
        assert_eq!(t.tab.key, Some(Rgba(0, 0, 0, 77)));
        let dark = tokens(FLOATING_ISLANDS_ID, "dark", CTX);
        assert_eq!(dark.tab.lift, Some(Rgba(0, 0, 0, 140)));
        assert_eq!(dark.tab.key, Some(Rgba(0, 0, 0, 166)));
        // The sidebar lies on the window body (#2634).
        assert_eq!(t.sidebar.fill, CLEAR);
        assert_eq!((t.sidebar.radius, t.sidebar.border), (0.0, None));
        assert!(t.sidebar.shadows.is_empty());
        // The preview body draws no divider of its own (`border-left: none`).
        assert_eq!(t.preview_rule, None);
        // Resize handles are the gutters (#1925): the strip reaches across
        // the 8px gap and stops the radius short of the ends; no rest line,
        // a 3x24 capsule centred in the gap (48 while dragging), in
        // --text-tertiary hot and the accent while dragging.
        let theme = ThemeCatalog::default().tokens("light", false);
        let r = &t.resize;
        assert_eq!((r.outward, r.end_inset), (8.0, 14.0));
        assert_eq!(r.rest.3, 0, "no line at rest");
        assert_eq!(r.hot, theme.text_tertiary);
        assert_eq!(r.dragging, theme.accent);
        assert_eq!(
            r.grip,
            Some(Grip {
                girth: 3.0,
                len: 24.0,
                drag_len: 48.0,
                at: 2.5,
            })
        );
        // The island's outline replaces the terminal's own top rule
        // (`border` wins `border-top`), and the split divider draws no line,
        // only a grip, invisible at rest.
        assert_eq!(t.terminal_rule, None);
        assert_eq!(t.terminal.fill.3, 255, "the panel's opaque fill");
        let d = &t.split_divider;
        assert_eq!(d.line, None);
        assert_eq!(
            d.grip,
            Some(SplitGrip {
                rest: Rgba(
                    theme.text_tertiary.0,
                    theme.text_tertiary.1,
                    theme.text_tertiary.2,
                    0
                ),
                hot: theme.text_tertiary,
                dragging: theme.accent,
                girth: 3.0,
                len: 24.0,
                drag_len: 48.0,
                dots: false,
            })
        );
        // The terminal counter-zooms (#419): its outline and shadows stay
        // their CSS size, its radius keeps the zoom.
        let z = t.terminal.counter_zoomed(1.4);
        assert!((z.border.unwrap().width * 1.4 - 1.0).abs() < 1e-5);
        assert!((z.shadows[1].blur * 1.4 - t.terminal.shadows[1].blur).abs() < 1e-5);
        assert_eq!(z.radius, 14.0);
    }

    /// Default's split panes are flat and meet at the divider's line (#2425).
    /// A layout that draws them as cards keeps a gutter, a user's too.
    #[test]
    fn only_a_split_with_nothing_drawn_round_its_panes_is_flat() {
        for (id, flat, gutter) in [
            (DEFAULT_ID, true, 0.0),
            (TERMINAL_ID, false, 6.0),
            (BEVEL_ID, false, 6.0),
            (FLOATING_ISLANDS_ID, false, 8.0),
        ] {
            let t = tokens(id, "dark", CTX);
            assert_eq!((t.flat_split, t.pane_divider), (flat, gutter), "{id}");
        }
        let css = include_str!("../../../../../docs/examples/layouts/roomy-cards.css");
        let cards = user_tokens(css, CTX);
        assert_eq!((cards.flat_split, cards.pane_divider), (false, 6.0));
        let raised = user_tokens(":root { --layout-title-raise: 9px; }", CTX);
        assert_eq!((raised.flat_split, raised.title_raise), (false, 9.0));
    }

    #[test]
    fn default_layout_keeps_one_flush_surface() {
        let themes = ThemeCatalog::default();
        let theme = themes.tokens("light", false);
        let t = tokens(DEFAULT_ID, "light", CTX);
        assert_eq!(t.base, Base::Default);
        assert_eq!((t.gap, t.radius), (0.0, 0.0));
        assert_eq!(t.inset, [0.0; 4]);
        assert!(t.panes.border.is_none() && t.panes.shadows.is_empty());
        // The sidebar's rule: the theme's ink at 18%, inside its edge (#1879).
        let rule = t.sidebar_rule.expect("default rules the sidebar");
        assert!(rule.inset);
        assert_eq!(rule.color, theme.text_primary.mix_transparent(18.0));
        // The flat seam: no surface corners, a 1px base row.
        assert_eq!(t.tab.surface_radius, 0.0);
        assert_eq!(t.tab.base_row, 1.0);
        assert_eq!(t.tab.lift, None);
        assert_eq!(t.status_bar.height, 28.0);
        // The preview's divider and the resize handle's rest line: the
        // divider, a 1px line growing to a 3px accent bar, 3px outward.
        assert_eq!(t.preview_rule, Some(theme.divider));
        let r = &t.resize;
        assert_eq!((r.outward, r.end_inset), (3.0, 0.0));
        assert_eq!((r.rest, r.hot), (theme.divider, theme.accent));
        assert_eq!((r.rest_width, r.active_width), (1.0, 3.0));
        assert_eq!(r.grip, None);
        // The terminal's own top rule, and the split divider's line.
        assert_eq!(t.terminal_rule, Some(theme.divider));
        assert!(!t.terminal.is_island());
        let d = &t.split_divider;
        assert_eq!((d.line, d.hot), (Some(theme.divider), theme.accent));
        assert_eq!((d.rest_width, d.active_width), (1.0, 3.0));
        assert_eq!(d.grip, None);
        // Terminal's frame stands in for the rule.
        let framed = tokens(TERMINAL_ID, "light", CTX);
        assert_eq!((framed.terminal_rule, framed.terminal.border), (None, None));
    }

    #[test]
    fn a_user_layout_builds_on_its_base() {
        // Floating Islands scopes its variables to `:root[data-layout-base=
        // "floating-islands"]`, so a plain `:root` rule loses to them on
        // specificity, as in the browser; an equally specific one wins on
        // order (`docs/layout-themes.md` § Precedence).
        let css = "/*\n * @name Wide Gaps\n * @extends floating-islands\n */\n\
                   :root { --layout-radius: 30px; }\n\
                   :root[data-layout=\"wide-gaps\"] { --layout-gap: 20px; }\n";
        let css = css.replace("\"wide-gaps\"", "\"wide-gaps.css\"");
        let catalog = LayoutCatalog::new(&[("wide-gaps.css".into(), css)]);
        // The id is the file name, as the WebView's (`data-layout` too).
        let def = catalog.resolve("wide-gaps.css");
        assert_eq!(
            (def.id.as_str(), def.name.as_str()),
            ("wide-gaps.css", "Wide Gaps")
        );
        assert_eq!(def.base, Base::FloatingIslands);
        let themes = ThemeCatalog::default();
        let theme = themes.resolve("light", false);
        let lookup = |n: &str| themes.lookup(theme, n);
        let vars = ThemeVars {
            id: &theme.id,
            dark: false,
            premium: false,
            lookup: &lookup,
        };
        let t = LayoutTokens::resolve(&catalog, "wide-gaps.css", &vars, CTX, NO_BACKDROP);
        assert_eq!(t.gap, 20.0, "the user's gap");
        assert_eq!(t.inset, [20.0, 6.0, 4.0, 6.0], "its base's insets use it");
        assert_eq!(t.radius, 14.0, "a plain :root rule loses to the base's");
    }

    /// `css` as the user layout `x.css`, over the light theme.
    fn user_tokens(css: &str, ctx: Context) -> LayoutTokens {
        let themes = ThemeCatalog::default();
        let theme = themes.resolve("light", false);
        let vars = ThemeVars {
            id: &theme.id,
            dark: theme.dark,
            premium: false,
            lookup: &|n| themes.lookup(theme, n),
        };
        let catalog = LayoutCatalog::new(&[("x.css".into(), css.into())]);
        assert_eq!(catalog.fallback_reason("x.css"), None);
        LayoutTokens::resolve(&catalog, "x.css", &vars, ctx, NO_BACKDROP)
    }

    /// The example the docs tell users to copy: variables, `color-mix`,
    /// region rules, split panes and the native-material branch.
    #[test]
    fn the_example_layout_resolves_as_its_comments_say() {
        let css = include_str!("../../../../../docs/examples/layouts/roomy-cards.css");
        let t = user_tokens(css, CTX);
        assert_eq!((t.gap, t.radius, t.row_height), (10.0, 12.0, 34.0));
        assert_eq!(t.inset, [0.0, 10.0, 10.0, 10.0]);
        for card in [&t.sidebar, &t.panes, &t.preview] {
            assert_eq!(card.radius, 12.0);
            assert_eq!(card.border.map(|b| b.width), Some(1.0));
            assert_eq!(card.shadows[0].blur, 10.0);
            assert_eq!(card.shadows[0].color, Rgba(0, 0, 0, 31));
        }
        assert_eq!((t.tab.tab_radius, t.tab.bottom_radius), (10.0, 0.0));
        assert_eq!(t.split_pane.radius, 12.0);
        let accent = user_tokens(":root { --resize-active: var(--accent); }", CTX);
        assert_eq!(
            t.split_active.border.map(|b| b.color),
            Some(accent.resize.hot),
            "the active card is outlined in the accent"
        );
        assert_eq!(t.app.color.3, 255, "opaque without a material");
        let material = Context {
            material: Some(Material::Mica),
            ..CTX
        };
        assert_eq!(user_tokens(css, material).app.color.3, 0);
    }

    /// What `docs/layout-themes.md` lets a user file use beyond variables:
    /// selector lists and `:is()`, state and pseudo-element hooks, element-
    /// local variables, shorthands and longhands, `calc()`/`min()`, media
    /// queries and the compact density's specificity rule.
    #[test]
    fn a_user_layout_may_use_the_whole_contract() {
        let css = r#"
            :root { --layout-gap: calc(2px * 3); --layout-radius: min(12px, 10px); }
            :root :is([data-region="sidebar-item"], [data-region="row"]) { border-radius: 4px; }
            :root [data-region="toolbar"] { height: 44px; padding: 6px 12px; padding-top: 3px; }
            :root[data-density="compact"][data-layout] [data-region="toolbar"] { height: 28px; }
            :root [data-region="scm"], :root [data-region="terminal"] {
              margin: 4px 5px; border: 2px solid red; border-color: #00f;
            }
            :root [data-region="resize-handle"]::before { --len: 30px; background: #0a0; }
            :root [data-region="split-grip"] { display: block; opacity: 0.4; background: #f00; }
            :root [data-region="file-list"][data-view="details"] [data-region="row"][aria-selected="true"] {
              background: #111; color: white; border-color: transparent; box-shadow: inset 0 0 0 1px #222;
            }
            @media (min-resolution: 1.5dppx) { :root [data-region="status-bar"] { height: 21px; } }
        "#;
        let t = user_tokens(css, CTX);
        assert_eq!((t.gap, t.radius), (6.0, 10.0));
        assert_eq!(
            (t.sidebar_style.item_radius, t.row_style.radius),
            (4.0, 4.0)
        );
        let bar = &t.toolbar;
        assert_eq!((bar.height, bar.pad_x, bar.pad_y), (44.0, 12.0, 3.0));
        for (panel, margin) in [(&t.scm, t.scm_margin), (&t.terminal, t.terminal_margin)] {
            assert_eq!(margin, [4.0, 5.0, 4.0, 5.0]);
            let blue = Stroke {
                width: 2.0,
                color: Rgba(0, 0, 255, 255),
            };
            assert_eq!(panel.border, Some(blue), "border-color follows border");
        }
        assert_eq!(t.resize.rest, Rgba(0, 170, 0, 255));
        assert_eq!(t.resize.grip.map(|g| g.len), Some(30.0));
        let grip = t.split_divider.grip.expect("shown by the layout");
        assert_eq!(grip.rest, Rgba(255, 0, 0, 102), "its colour at its opacity");
        let (details, other) = (&t.row_style.details_selected, &t.row_style.other_selected);
        assert_eq!(details.bg, Some(Rgba(17, 17, 17, 255)));
        assert_eq!(details.fg, Some(Rgba(255, 255, 255, 255)));
        assert_eq!(details.ring, Some(Rgba(34, 34, 34, 255)));
        assert!(other.bg.is_none(), "List and Tiles keep theirs");
        assert_eq!(t.status_bar.height, 28.0);
        let dense = user_tokens(css, Context::opaque(true, 2.0, true));
        assert_eq!(dense.toolbar.height, 28.0, "one attribute more wins");
        let sharp = user_tokens(css, Context::opaque(false, 2.0, true));
        assert_eq!(sharp.status_bar.height, 21.0, "at 2x only");
    }

    #[test]
    fn user_layout_ids_are_the_webviews_file_names() {
        assert_eq!(user_layout_id("dense-grid.css"), Some("dense-grid.css"));
        // A file named like a built-in is its own layout, not the built-in.
        assert_eq!(user_layout_id("default.css"), Some("default.css"));
        for bad in [".hidden.css", "a/b.css", ".css", "notes.txt", "x.CSS"] {
            assert_eq!(user_layout_id(bad), None, "{bad}");
        }
        assert_eq!(user_layout_id(&format!("{}.css", "a".repeat(252))), None);
        assert_eq!(title_case("dense_grid.v2.css"), "Dense Grid V2");
        let catalog =
            LayoutCatalog::new(&[("default.css".into(), ":root { --layout-gap: 3px; }".into())]);
        assert_eq!(catalog.resolve("default.css").id, "default.css");
        assert_eq!(catalog.resolve(DEFAULT_ID).user, None, "the built-in stays");
    }

    #[test]
    fn unknown_and_legacy_layouts_fall_back_to_default() {
        let catalog = LayoutCatalog::default();
        assert_eq!(catalog.resolve("nope").id, DEFAULT_ID);
        assert!(catalog.fallback_reason("nope").is_some());
        assert_eq!(catalog.resolve("compact").id, DEFAULT_ID);
        assert_eq!(catalog.fallback_reason("compact"), None);
        assert_eq!(tokens("nope", "light", CTX).base, Base::Default);
    }

    /// `e2e/translucency-opacity.spec.ts`: translucency coverage under macOS
    /// vibrancy and Windows acrylic, dark & light themes, 100% solid, reduced
    /// transparency, and acrylic dark compensation.
    #[test]
    fn material_windows_follow_the_layouts_material_rules() {
        let vib = Context {
            material: Some(Material::Vibrancy),
            ..CTX
        };
        // `flat-layout-translucency.spec.ts` (#2224, #2225): under a
        // material the flat layouts' panes and sidebar hide the material's
        // surface coverage (0.82), counting the window body under them;
        // on an opaque window every surface stays opaque.
        let a = |c: Rgba| c.3 as f32 / 255.0;
        let hide = |app: Rgba, surface: Rgba| 1.0 - (1.0 - a(app)) * (1.0 - a(surface));
        for theme in ["dark", "light"] {
            {
                let id = TERMINAL_ID;
                let t = tokens(id, theme, vib);
                for (part, fill) in [("pane", t.panes.fill), ("sidebar", t.sidebar.fill)] {
                    let shown = hide(t.app.color, fill);
                    assert!(
                        (0.79..0.85).contains(&shown),
                        "{id} {theme} {part}: {shown} ({:?} over {:?})",
                        fill,
                        t.app.color
                    );
                }
                assert_eq!(t.panes.fill.3, 0, "Terminal's body is its one surface");
                let opaque = tokens(id, theme, CTX);
                for fill in [opaque.panes.fill, opaque.sidebar.fill] {
                    assert_eq!(hide(opaque.app.color, fill), 1.0, "{id} {theme} opaque");
                }
            }
        }
        // `window-surfaces.css`: under a material the column header is the
        // pane's surface (`--column-header-surface: transparent`).
        // `ScmPanel.svelte:58`: `background: var(--scm-panel-surface,
        // var(--background-card))`, and `window-surfaces.css:90` makes the
        // surface transparent under a material (`DLGPOS-R1`): the panel is
        // the pane's card, not the sidebar's card-secondary.
        let themes = ThemeCatalog::default();
        let card = themes.tokens(&themes.resolve("dark", false).id, false).card;
        assert_eq!(tokens(DEFAULT_ID, "dark", CTX).scm.fill, card);
        assert_eq!(tokens(DEFAULT_ID, "dark", vib).scm.fill.3, 0);
        for id in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
            let fill = tokens(id, "dark", vib).column_header.fill;
            assert_eq!(fill.map(|c| c.3), Some(0), "{id} under vibrancy");
            let opaque = tokens(id, "dark", CTX).column_header.fill;
            assert_eq!(opaque.map(|c| c.3), Some(255), "{id} opaque");
        }
    }

    #[test]
    fn translucency_opacity_drives_material_coverage_and_acrylic_compensation() {
        let total_alpha = |t: &LayoutTokens, p: Rgba| {
            let a_body = t.app.color.3 as f64 / 255.0;
            let a_panel = p.3 as f64 / 255.0;
            1.0 - (1.0 - a_body) * (1.0 - a_panel)
        };
        for (pct, want_island) in [(20, 0.20), (55, 0.545), (81, 0.808), (100, 1.0)] {
            let t = tokens(
                FLOATING_ISLANDS_ID,
                "dark",
                Context {
                    material: Some(Material::Vibrancy),
                    translucency_opacity: pct,
                    ..CTX
                },
            );
            let got_island = total_alpha(&t, t.panes.fill);
            assert!(
                (got_island - want_island).abs() <= 0.015,
                "dark {pct}% island alpha {got_island:.3} vs {want_island}"
            );
            assert_eq!(t.sidebar.fill, CLEAR, "dark {pct}%");
        }

        let light_55 = tokens(
            FLOATING_ISLANDS_ID,
            "light",
            Context {
                material: Some(Material::Vibrancy),
                translucency_opacity: 55,
                ..CTX
            },
        );
        let light_20 = tokens(
            FLOATING_ISLANDS_ID,
            "light",
            Context {
                material: Some(Material::Vibrancy),
                translucency_opacity: 20,
                ..CTX
            },
        );
        let light_100 = tokens(
            FLOATING_ISLANDS_ID,
            "light",
            Context {
                material: Some(Material::Vibrancy),
                translucency_opacity: 100,
                ..CTX
            },
        );
        assert!((total_alpha(&light_55, light_55.panes.fill) - 0.396).abs() <= 0.02);
        assert!(
            total_alpha(&light_20, light_20.panes.fill)
                < total_alpha(&light_55, light_55.panes.fill)
        );
        assert!(total_alpha(&light_100, light_100.app.color) >= 0.99);

        let vib_dark = tokens(
            FLOATING_ISLANDS_ID,
            "dark",
            Context {
                material: Some(Material::Vibrancy),
                translucency_opacity: 80,
                ..CTX
            },
        );
        let acr_dark = tokens(
            FLOATING_ISLANDS_ID,
            "dark",
            Context {
                material: Some(Material::Acrylic),
                translucency_opacity: 80,
                ..CTX
            },
        );
        assert!(acr_dark.app.color.0 < vib_dark.app.color.0);
        assert_ne!(acr_dark.panes.fill, vib_dark.panes.fill);
        let acr_light = tokens(
            FLOATING_ISLANDS_ID,
            "light",
            Context {
                material: Some(Material::Acrylic),
                translucency_opacity: 80,
                ..CTX
            },
        );
        let vib_light = tokens(
            FLOATING_ISLANDS_ID,
            "light",
            Context {
                material: Some(Material::Vibrancy),
                translucency_opacity: 80,
                ..CTX
            },
        );
        assert_eq!(acr_light.app.color, vib_light.app.color);
        assert_eq!(acr_light.panes.fill, vib_light.panes.fill);

        let reduced = tokens(
            FLOATING_ISLANDS_ID,
            "dark",
            Context {
                material: Some(Material::Acrylic),
                translucency_opacity: 55,
                reduced_transparency: true,
                ..CTX
            },
        );
        assert_eq!(reduced.app.color.3, 255);
        assert_eq!(reduced.panes.fill.3, 255);

        let flat = tokens(
            DEFAULT_ID,
            "dark",
            Context {
                material: Some(Material::Vibrancy),
                translucency_opacity: 55,
                ..CTX
            },
        );
        assert!((flat.panes.fill.3 as f64 / 255.0 - 0.82).abs() <= 0.02);
        assert!((flat.sidebar.fill.3 as f64 / 255.0 - 0.82).abs() <= 0.02);
    }

    /// #2321: 99% looked half see-through on light Floating Islands while
    /// 100% was solid. Near the solid end every step stays small, and 99% is
    /// opaque to the eye.
    #[test]
    fn the_top_of_the_translucency_slider_fades_into_solid_without_a_jump() {
        let shares = |theme: &str, material: Material, pct: u32| {
            let ctx = Context {
                material: Some(material),
                translucency_opacity: pct,
                ..CTX
            };
            let t = tokens(FLOATING_ISLANDS_ID, theme, ctx);
            let over_body = |fill: Rgba| {
                let clear = |c: Rgba| 1.0 - c.3 as f64 / 255.0;
                1.0 - clear(t.app.color) * clear(fill)
            };
            [
                ("body", over_body(CLEAR)),
                ("island", over_body(t.panes.fill)),
            ]
        };
        for theme in ["light", "tahoe", "solarized-light", "dark"] {
            for material in [Material::Vibrancy, Material::Acrylic, Material::Mica] {
                for (name, share) in shares(theme, material, 99) {
                    assert!(
                        share >= 0.98,
                        "{theme} {material:?} {name} at 99%: {share:.3}"
                    );
                }
                for pct in 80..100 {
                    let steps = shares(theme, material, pct).into_iter().zip(shares(
                        theme,
                        material,
                        pct + 1,
                    ));
                    for ((name, below), (_, above)) in steps {
                        assert!(
                            (-0.005..0.1).contains(&(above - below)),
                            "{theme} {material:?} {name} {pct}% to {}%: {below:.3} to {above:.3}",
                            pct + 1
                        );
                    }
                }
            }
        }
    }

    fn tokens_premium(layout: &str, theme: &str, premium: bool) -> LayoutTokens {
        let themes = ThemeCatalog::default();
        let def = themes.resolve(theme, false);
        let lookup = |n: &str| themes.lookup_for(def, n, premium);
        let vars = ThemeVars {
            id: &def.id,
            dark: def.dark,
            premium,
            lookup: &lookup,
        };
        LayoutTokens::resolve(&LayoutCatalog::default(), layout, &vars, CTX, NO_BACKDROP)
    }

    /// `compact-density.css` (#1878): only the vertical dimension changes,
    /// for whichever layout is applied.
    #[test]
    fn compact_density_tightens_every_chrome_height() {
        let roomy = tokens(DEFAULT_ID, "light", CTX);
        assert_eq!(
            (roomy.tab.titlebar_height, roomy.tab.tab_height),
            (38.0, 30.0)
        );
        assert_eq!(
            (
                roomy.toolbar.height,
                roomy.toolbar.pad_y,
                roomy.toolbar.button_size
            ),
            (40.0, 4.0, 28.0)
        );
        assert_eq!(
            (roomy.address_bar.height, roomy.address_bar.crumb_font_size),
            (30.0, 13.0)
        );
        assert_eq!(roomy.address_bar.pad_x, 10.0);
        let side = &roomy.sidebar_style;
        assert_eq!(
            (side.item_min_height, side.item_pad_y, side.item_font_size),
            (34.0, 7.0, 13.0)
        );
        assert_eq!(roomy.column_header.pad_y, 6.0);
        assert_eq!(roomy.row_style.details_font_size, 13.0);
        assert_eq!((roomy.status_bar.height, roomy.row_height), (28.0, 32.0));

        let c = tokens(DEFAULT_ID, "light", Context::opaque(true, 1.0, true));
        assert_eq!((c.tab.titlebar_height, c.tab.tab_height), (30.0, 26.0));
        assert_eq!(
            (c.toolbar.height, c.toolbar.pad_y, c.toolbar.button_size),
            (32.0, 2.0, 24.0)
        );
        // Horizontal padding stays the layout's own.
        assert_eq!(c.toolbar.pad_x, 10.0);
        assert_eq!(
            (c.address_bar.height, c.address_bar.crumb_font_size),
            (24.0, 12.0)
        );
        let side = &c.sidebar_style;
        assert_eq!(
            (side.item_min_height, side.item_pad_y, side.item_font_size),
            (22.0, 0.0, 12.0)
        );
        assert_eq!(
            (
                side.section_pad_top,
                side.section_pad_bottom,
                side.section_font_size
            ),
            (8.0, 2.0, 10.5)
        );
        let h = &c.column_header;
        assert_eq!((h.min_height, h.pad_y, h.button_pad_y), (22.0, 0.0, 2.0));
        assert_eq!(c.row_style.details_font_size, 12.0);
        assert_eq!(c.row_style.cell_font_size, 12.0);
        assert_eq!((c.status_bar.height, c.row_height), (20.0, 22.0));
        // The window controls take the compact tab height (`compact-density.css`).
        assert_eq!(c.tab.control_height, 26.0);
    }

    /// `terminal.css`: one surface divided by titled frames, all of it in
    /// the system's monospace, with solid accent bars for what is selected.
    #[test]
    fn terminal_frames_its_panels_and_sets_everything_in_monospace() {
        let themes = ThemeCatalog::default();
        for name in ["light", "dark"] {
            let theme = themes.tokens(name, false);
            let t = tokens(TERMINAL_ID, name, CTX);
            let bar = (theme.accent, theme.text_on_accent);
            // The focused pane's frame is the accent.
            assert_eq!(
                t.frame,
                Some(Frame {
                    line: theme.text_primary.mix_transparent(32.0),
                    active: theme.accent,
                    title: theme.text_secondary,
                    bevel: None,
                })
            );
            // File names too, and no family named: the system's own.
            assert!(t.text_mono && t.chrome_mono && t.status_bar.mono);
            assert_eq!(t.mono_stack, Vec::<String>::new());
            assert_eq!(
                t.icons,
                Some(LayoutIcons {
                    pack: IconPack::Minimal,
                    ink: Some(theme.text_primary)
                })
            );
            // Tabs are framed as the panels are, the active one in the accent.
            let edge = |b: Option<Stroke>| b.map(|b| (b.width, b.color));
            assert_eq!(edge(t.tab.border), t.frame.map(|f| (1.0, f.line)));
            assert_eq!(edge(t.tab.active_border), Some((1.0, theme.accent)));
            assert_eq!(
                (t.tab.active_text, t.tab.active_fill),
                (Some(theme.accent), None)
            );
            assert!(!t.tab.active_accent_bar && !t.tab.fillets && !t.tab.hover_pill);
            // Sidebar headings and the current folder.
            let side = &t.sidebar_style;
            assert_eq!(side.section_color, Some(theme.accent));
            assert_eq!(side.current, Some(bar));
            assert!(!side.section_caps && !side.dividers && !t.column_header.caps);
            // A selected entry is a solid bar in every view.
            for sel in [&t.row_style.details_selected, &t.row_style.other_selected] {
                assert_eq!((sel.bg, sel.fg), (Some(bar.0), Some(bar.1)));
                assert_eq!(sel.ring, None);
            }
            assert_eq!((t.row_height, t.row_style.radius), (26.0, 0.0));
            assert!(t.status_bar.hints);
        }
        for other in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
            let t = tokens(other, "dark", CTX);
            assert_eq!((t.frame, t.icons), (None, None), "{other}");
            assert_eq!(t.tab.border, None, "{other}");
            assert!(!t.text_mono && !t.status_bar.hints, "{other}");
            assert_eq!(t.sidebar_style.current, None, "{other}");
            assert!(
                t.sidebar_style.section_caps && t.sidebar_style.dividers,
                "{other}"
            );
        }
    }

    /// `bevel.css` (#2388): raised panels round sunken wells, every shade
    /// from the colour theme unless the theme sets its own (Classic).
    #[test]
    fn bevel_derives_its_edges_from_the_theme_and_classic_sets_its_own() {
        let themes = ThemeCatalog::default();
        let light = |c: Rgba| u32::from(c.0) + u32::from(c.1) + u32::from(c.2);
        for def in themes.themes() {
            let theme = themes.tokens(&def.id, false);
            let t = tokens(BEVEL_ID, &def.id, CTX);
            let b = t.frame.and_then(|f| f.bevel).expect("bevelled");
            let id = &def.id;
            // Lit from the top left, in every theme.
            assert!(light(b.light) >= light(b.soft), "{id}: {b:?}");
            assert!(light(b.soft) > light(b.face), "{id}: {b:?}");
            assert!(light(b.face) > light(b.shade), "{id}: {b:?}");
            assert!(light(b.shade) > light(b.dark), "{id}: {b:?}");
            // Chrome is the opaque face, content the theme's background.
            assert_eq!(t.app.color, b.face, "{id}");
            assert_eq!((b.face.3, b.well), (255, theme.background), "{id}");
            assert_eq!(
                (b.caption.0, b.caption_ink),
                (theme.accent, theme.text_on_accent)
            );
            assert_eq!(
                t.sidebar_style.current,
                Some((theme.accent, theme.text_on_accent))
            );
            for sel in [&t.row_style.details_selected, &t.row_style.other_selected] {
                assert_eq!(
                    (sel.bg, sel.fg),
                    (Some(theme.accent), Some(theme.text_on_accent))
                );
            }
            // Pixel icons in the theme's colours, and its typeface.
            assert_eq!(
                t.icons,
                Some(LayoutIcons {
                    pack: IconPack::Pixel,
                    ink: theme.icons.file_tint
                })
            );
            assert!(!t.text_mono && t.status_bar.hints);
            assert_eq!(t.split_pane.opacity, 1.0, "{id}: title bars mark the focus");
            assert_eq!(t.sidebar.border, None);
        }
        let classic = tokens(BEVEL_ID, "classic", CTX)
            .frame
            .unwrap()
            .bevel
            .unwrap();
        assert_eq!(classic.face, Rgba::hex(0xc0c0c0));
        assert_eq!(classic.caption, (Rgba::hex(0x000080), Rgba::hex(0x1084d0)));
    }

    /// A retired layout's id, saved or named by a user layout's `@extends`,
    /// is its replacement's, without a notice (#2362, #2629).
    #[test]
    fn a_retired_layout_is_its_replacement() {
        for (retired, base) in [
            ("hairline-ledger", Base::Terminal),
            ("soft-cards", Base::FloatingIslands),
        ] {
            let css = format!(
                "/*\n * @name Mine\n * @extends {retired}\n */\n:root {{ --layout-gap: 4px; }}\n"
            );
            let catalog = LayoutCatalog::new(&[("mine.css".into(), css)]);
            assert_eq!(catalog.resolve(retired).id, base.id());
            assert_eq!(catalog.fallback_reason(retired), None);
            assert_eq!(catalog.resolve("mine.css").base, base);
        }
    }

    /// What the built-in layouts leave of the tabs, rows and panels to a layout
    /// of the user's own.
    #[test]
    fn the_base_layouts_set_their_tabs_and_islands() {
        for (id, margin, pill) in [
            (DEFAULT_ID, 0.0, true),
            (FLOATING_ISLANDS_ID, 0.0, true),
            (TERMINAL_ID, 6.0, false),
        ] {
            // Terminal's boxed tabs stand clear of the frames below them.
            let tab = tokens(id, "dark", CTX).tab;
            assert_eq!(
                (tab.tab_margin_bottom, tab.control_height, tab.hover_pill),
                (margin, 30.0, pill),
                "{id}"
            );
        }
        let fi = tokens(FLOATING_ISLANDS_ID, "dark", CTX);
        assert!(fi.hoists_miller);
        assert!(fi.miller.is_island(), "{:?}", fi.miller);
        assert_eq!((fi.miller.radius, fi.miller.border), (14.0, None));
        assert!(!fi.miller.shadows.is_empty());
        assert_eq!(fi.miller_fill.3, 0);
        let d = tokens(DEFAULT_ID, "dark", CTX);
        assert!(d.miller_fill.3 > 0, "--miller-bg");
        assert!(d.tab.active_accent_bar && !d.hoists_miller);
        assert_eq!(d.row_style.details_selected.bg, None);
        assert_eq!((d.row_style.radius, d.row_style.inset), (8.0, 0.0));
        assert!(!d.scm.is_island());
        let own = user_tokens(":root { --layout-row-inset: 3px; }", CTX);
        assert_eq!(own.row_style.inset, 3.0);
    }

    /// Premium Theme Effects turns the crumbs into 12px accent-tinted pills
    /// (`light.css` `--breadcrumb-*`); flat themes reset them (`initial`)
    /// and the crumbs fall back to transparent 8px ones.
    #[test]
    fn premium_breadcrumbs_are_accent_pills() {
        let premium = tokens_premium(DEFAULT_ID, "light", true).address_bar;
        assert_eq!(premium.crumb_bg, Some(Rgba(0, 102, 204, 13)));
        assert_eq!(premium.crumb_hover_bg, Some(Rgba(0, 102, 204, 26)));
        assert_eq!(premium.crumb_active_bg, Some(Rgba(0, 102, 204, 38)));
        assert_eq!((premium.crumb_radius, premium.crumb_gap), (12.0, 3.0));
        let flat = tokens_premium(DEFAULT_ID, "light", false).address_bar;
        assert_eq!(
            (flat.crumb_bg, flat.crumb_hover_bg, flat.crumb_active_bg),
            (None, None, None)
        );
        assert_eq!((flat.crumb_radius, flat.crumb_gap), (8.0, 0.0));
        // A layout's button radius still wins over the pill's.
        let terminal = tokens_premium(TERMINAL_ID, "light", true).address_bar;
        assert_eq!(terminal.crumb_radius, 0.0);
        assert_eq!(terminal.crumb_bg, Some(Rgba(0, 102, 204, 13)));
    }

    /// ST-R3: hacker's `--breadcrumb-chevron-display: none` replaces the
    /// chevrons with its powerline segments; every other theme keeps them.
    #[test]
    fn the_hacker_theme_drops_the_breadcrumb_chevron() {
        assert!(
            !tokens_premium(DEFAULT_ID, "hacker", true)
                .address_bar
                .chevron
        );
        assert!(
            tokens_premium(DEFAULT_ID, "light", true)
                .address_bar
                .chevron
        );
        assert!(
            tokens_premium(DEFAULT_ID, "dark", false)
                .address_bar
                .chevron
        );
    }

    /// KIT-A-R4: `.breadcrumbs-container`'s `box-shadow: inset 0 1px 0
    /// var(--address-bar-highlight, rgba(255, 255, 255, 0.04))` takes each
    /// theme's colour (`light.css:62` .5 white, `dark.css:67` .04 white);
    /// Terminal's `box-shadow: none` removes it.
    #[test]
    fn the_address_bar_keeps_its_inset_highlight_unless_a_layout_drops_it() {
        let light = tokens_premium(DEFAULT_ID, "light", true).address_bar;
        assert_eq!(light.highlight, Some(Rgba(255, 255, 255, 128)));
        let dark = tokens_premium(DEFAULT_ID, "dark", true).address_bar;
        assert_eq!(dark.highlight, Some(Rgba(255, 255, 255, 10)));
        let terminal = tokens_premium(TERMINAL_ID, "light", true).address_bar;
        assert_eq!(terminal.highlight, None);
    }

    #[test]
    fn frame_resolves_cutout_tokens_placement_compact_and_user_extends() {
        let light = tokens(FRAME_ID, "light", CTX);
        assert_eq!(light.base, Base::Frame);
        assert!(!light.flat_split);
        assert_eq!(light.gap, 14.0);
        assert_eq!(light.pane_divider, 16.0);
        assert_eq!(light.inset, [14.0; 4]);
        assert!(light.address_bar.active_crumb_pill);
        assert!(light.split_divider.grip.as_ref().is_some_and(|g| g.dots));
        assert_eq!(light.placement.address_bar, AddressBarPlace::TopLeftNotch);
        assert_eq!(light.placement.pane_title, PaneTitlePlace::TopLeftNotch);
        assert_eq!(
            light.placement.preview_header,
            PreviewHeaderPlace::TopLeftNotch
        );
        assert_eq!(
            light.placement.status_bar,
            StatusBarPlace::FocusedPaneBottomRightNotch
        );
        assert_eq!(
            light.placement.single_tab_controls,
            SingleTabControlsPlace::TopRightNotch
        );
        assert_eq!(
            light.placement.tab_strip_extent,
            TabStripExtent::TightWhenNoControls
        );
        let c = light.cutout.expect("frame sets cutout tokens");
        assert_eq!(c.frame.3, 255, "frame surface is solid");
        assert_eq!(c.opening_radius, 16.0);
        assert_eq!(c.notch_outer_radius, 12.0);
        assert_eq!(c.notch_inner_radius, 15.0);
        assert_eq!(c.notch_height, 38.0);
        assert_eq!(c.status_notch_height, 32.0);
        assert_eq!(c.edge_width, 1.5);
        assert!(c.edge.3 > 0);
        assert!(c.shadow.3 > 0);

        // Dark theme derives dark solid frame and distinct focused/unfocused fills.
        let dark = tokens(FRAME_ID, "dark", CTX);
        let dc = dark.cutout.expect("dark cutout");
        assert_eq!(dc.frame.3, 255);
        assert!(dc.frame.0 < 80, "dark frame should be dark: {:?}", dc.frame);
        assert_ne!(dc.fill_focused, dc.fill_unfocused);

        // Compact density tightens notches and radii.
        let compact_ctx = Context::opaque(true, 1.0, true);
        let compact = tokens(FRAME_ID, "light", compact_ctx);
        let cc = compact.cutout.expect("compact cutout");
        assert_eq!(cc.notch_height, 32.0);
        assert_eq!(cc.status_notch_height, 26.0);
        assert_eq!(cc.opening_radius, 12.0);

        // Translucent material makes openings see-through while frame stays solid.
        let mat_ctx = Context {
            material: Some(Material::Vibrancy),
            ..CTX
        };
        let mat = tokens(FRAME_ID, "light", mat_ctx);
        let mc = mat.cutout.expect("material cutout");
        assert_eq!(mc.frame.3, 255, "frame stays solid under material");
        assert!(mc.fill_focused.3 < 255, "focused glass is translucent");
        assert!(
            mc.fill_unfocused.3 < mc.fill_focused.3,
            "focused glass is more solid than unfocused"
        );
        assert!(mc.strip_fill.3 < 255, "tab strip is translucent glass");

        // User layout with @extends frame inherits Frame's cutout and placement.
        let user_css =
            "/*\n * @name Wide Frame\n * @extends frame\n */\n:root { --layout-gap: 20px; }\n";
        let cat = LayoutCatalog::new(&[("wide-frame.css".into(), user_css.into())]);
        let themes = crate::domain::theme::ThemeCatalog::new(&[]);
        let def = themes.resolve("light", false);
        let lookup = |n: &str| themes.lookup_for(def, n, true);
        let vars = ThemeVars {
            id: &def.id,
            dark: def.dark,
            premium: true,
            lookup: &lookup,
        };
        let user = LayoutTokens::resolve(&cat, "wide-frame.css", &vars, CTX, NO_BACKDROP);
        assert_eq!(user.base, Base::Frame);
        assert_eq!(user.gap, 20.0);
        assert!(user.cutout.is_some());
        assert_eq!(
            user.placement.status_bar,
            StatusBarPlace::FocusedPaneBottomRightNotch
        );
    }
}
