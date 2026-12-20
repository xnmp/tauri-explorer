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
//! loaded base sheet (Hairline Ledger, Soft Cards: plain `:root` rules), then
//! the user's file, then `compact-density.css` while Compact is on. The root
//! carries `data-layout-base`, `data-layout`, `data-theme`, `data-premium`
//! and `data-density`, plus `data-material`/`data-native-backdrop` when the
//! window has a native material (`Context::material`: macOS vibrancy,
//! Windows acrylic or mica; never on Linux) and the reduced-transparency
//! media query when the system asks for it (`Context::reduced_transparency`).
//!
//! The native rules (component CSS the layouts override, cited per field)
//! are the only hand-written values: [`Component`].

use std::collections::HashMap;

use explorer_platform::translucency::Material;

use crate::domain::bg_animation;
use crate::domain::layout_css::{self, Cascade, Env, Invalid, Num};
use crate::domain::material_compensation;
use crate::domain::theme::Rgba;
use crate::domain::theme_css;
use crate::domain::vibrancy_opacity::{self, TRANSLUCENCY_OPACITY_DEFAULT};

/// The built-in layout every unknown or broken id falls back to.
pub const DEFAULT_ID: &str = "default";
pub const FLOATING_ISLANDS_ID: &str = "floating-islands";

/// A built-in base: the stylesheet and arrangement a layout starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Base {
    Default,
    FloatingIslands,
    HairlineLedger,
    SoftCards,
}

impl Base {
    pub const ALL: [Base; 4] = [
        Base::Default,
        Base::FloatingIslands,
        Base::HairlineLedger,
        Base::SoftCards,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Base::Default => DEFAULT_ID,
            Base::FloatingIslands => FLOATING_ISLANDS_ID,
            Base::HairlineLedger => "hairline-ledger",
            Base::SoftCards => "soft-cards",
        }
    }

    /// `@extends` value: an unknown one, and `compact` (the former Compact
    /// layout, #1878), mean Default.
    pub fn from_id(id: &str) -> Base {
        Base::ALL
            .into_iter()
            .find(|b| b.id() == id.trim())
            .unwrap_or(Base::Default)
    }

    fn name(self) -> &'static str {
        match self {
            Base::Default => "Default",
            Base::FloatingIslands => "Floating Islands",
            Base::HairlineLedger => "Hairline Ledger",
            Base::SoftCards => "Soft Cards",
        }
    }

    /// Its stylesheet. Default and Floating Islands ship in the startup
    /// CSS (scoped by their base attribute, so always loaded); the others
    /// load on demand and use plain `:root` rules.
    fn css(self) -> &'static str {
        match self {
            Base::Default => DEFAULT_CSS,
            Base::FloatingIslands => FLOATING_ISLANDS_CSS,
            Base::HairlineLedger => HAIRLINE_LEDGER_CSS,
            Base::SoftCards => SOFT_CARDS_CSS,
        }
    }

    fn startup(self) -> bool {
        matches!(self, Base::Default | Base::FloatingIslands)
    }
}

const WINDOW_SURFACES_CSS: &str =
    include_str!("../../../../../src/lib/layouts/window-surfaces.css");
const DEFAULT_CSS: &str = include_str!("../../../../../src/lib/layouts/default.css");
const FLOATING_ISLANDS_CSS: &str =
    include_str!("../../../../../src/lib/layouts/floating-islands.css");
const HAIRLINE_LEDGER_CSS: &str =
    include_str!("../../../../../src/lib/layouts/hairline-ledger.css");
const SOFT_CARDS_CSS: &str = include_str!("../../../../../src/lib/layouts/soft-cards.css");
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
    user: Option<Vec<layout_css::Rule>>,
    /// Why the file cannot apply; the layout then draws as Default.
    pub invalid: Option<Invalid>,
}

/// The built-ins, then valid-or-not user layouts in file-name order.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutCatalog {
    layouts: Vec<LayoutDef>,
    window_surfaces: Vec<layout_css::Rule>,
    startup: Vec<Vec<layout_css::Rule>>,
    lazy: HashMap<Base, Vec<layout_css::Rule>>,
    compact: Vec<layout_css::Rule>,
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
                    name: b.name().to_string(),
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
            window_surfaces: layout_css::parse(WINDOW_SURFACES_CSS),
            startup: Base::ALL
                .iter()
                .filter(|b| b.startup())
                .map(|b| layout_css::parse(b.css()))
                .collect(),
            lazy: Base::ALL
                .iter()
                .filter(|b| !b.startup())
                .map(|&b| (b, layout_css::parse(b.css())))
                .collect(),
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
            requested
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
        match self.layouts.iter().find(|l| l.id == requested) {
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

    fn cascade(&self, def: &LayoutDef, compact: bool) -> Cascade {
        let mut sheets = vec![self.window_surfaces.clone()];
        sheets.extend(self.startup.iter().cloned());
        if let Some(lazy) = self.lazy.get(&def.base) {
            sheets.push(lazy.clone());
        }
        if let Some(user) = &def.user {
            sheets.push(user.clone());
        }
        if compact {
            sheets.push(self.compact.clone());
        }
        Cascade::new(sheets)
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
    /// A 1px top inset catch-light overlay painted above the panel's children
    /// (Soft Cards' `::after { box-shadow: inset 0 1px 0 var(--soft-cards-highlight) }`).
    pub top_highlight: Option<Rgba>,
    /// The container's own fill, which its border composites over, when a
    /// child paints `fill` inside the border (Soft Cards' cards: the
    /// region has no background of its own and `sidebar-body` or the pane
    /// paints the card, so the 1px edge lies over the window body, not over
    /// the card). `None`: `fill` is the container's own.
    pub edge_fill: Option<Rgba>,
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
    /// A child paints `body` inside the border, over the container's own
    /// fill: the card shows both, the border only the container's.
    fn paint_body(&mut self, body: Rgba) {
        if body.3 > 0 {
            self.edge_fill = Some(self.fill);
            self.fill = over_any(body, self.fill);
        }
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
        let clear = |c: Rgba| Rgba(c.0, c.1, c.2, 0);
        let opt = |a: Option<Rgba>, b: Option<Rgba>| match (a, b) {
            (None, None) => None,
            (a, b) => {
                let (a, b) = (
                    a.unwrap_or(clear(b.unwrap())),
                    b.unwrap_or(clear(a.unwrap())),
                );
                Some(mix_premultiplied(a, b, t))
            }
        };
        let border = match (self.border, to.border) {
            (None, None) => None,
            (a, b) => {
                let a = a.unwrap_or(Stroke {
                    width: b.unwrap().width,
                    color: clear(b.unwrap().color),
                });
                let b = b.unwrap_or(Stroke {
                    width: a.width,
                    color: clear(a.color),
                });
                Some(Stroke {
                    width: f(a.width, b.width),
                    color: mix_premultiplied(a.color, b.color, t),
                })
            }
        };
        let n = self.shadows.len().max(to.shadows.len());
        let none = |like: &Shadow| Shadow {
            inset: like.inset,
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: clear(like.color),
        };
        let shadows = (0..n)
            .map(|i| {
                let (a, b) = match (self.shadows.get(i), to.shadows.get(i)) {
                    (Some(a), Some(b)) => (*a, *b),
                    (Some(a), None) => (*a, none(a)),
                    (None, Some(b)) => (none(b), *b),
                    (None, None) => unreachable!("i < n"),
                };
                Shadow {
                    inset: b.inset,
                    x: f(a.x, b.x),
                    y: f(a.y, b.y),
                    blur: f(a.blur, b.blur),
                    spread: f(a.spread, b.spread),
                    color: mix_premultiplied(a.color, b.color, t),
                }
            })
            .collect();
        Panel {
            fill: mix_premultiplied(self.fill, to.fill, t),
            radius: f(self.radius, to.radius),
            border,
            shadows,
            top_highlight: opt(self.top_highlight, to.top_highlight),
            edge_fill: opt(self.edge_fill, to.edge_fill),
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

/// `[data-region="tab-list"]::before`: a box behind the tabs, bottom-aligned
/// in the list and overhanging it by `overhang` (left, right; Soft Cards'
/// segmented-control track, #2137).
#[derive(Debug, Clone, PartialEq)]
pub struct TabTrack {
    pub overhang: [f32; 2],
    pub height: f32,
    pub radius: f32,
    pub border: Option<Stroke>,
    pub fill: Rgba,
}

/// The title row's tab seam (the active tab owns the window, #1785).
#[derive(Debug, Clone, PartialEq)]
pub struct TabSeam {
    /// The title bar's height (`[data-region="titlebar"]`, 38 / Soft Cards 34 / Compact 30).
    pub titlebar_height: f32,
    /// One tab's height (`[data-region="tab"]`, or Soft Cards' rule through
    /// the strip and list: 30 / HL 34 / SC 22 / Compact 26 / SC+Compact 18).
    pub tab_height: f32,
    /// A tab's `margin-bottom` above the strip's base (Soft Cards: the 3px
    /// track padding; 0 elsewhere).
    pub tab_margin_bottom: f32,
    /// The window controls' height (`.control-btn`, 30; compact: the
    /// layout's `--layout-compact-tab-height`, 26 / SC 24).
    pub control_height: f32,
    /// Explicit leading padding on `[data-region="tab-strip"]` when a layout sets it
    /// (Soft Cards: 9px; Hairline Ledger: 0px; None: default lead / surface-radius clearance).
    pub strip_padding_left: Option<f32>,
    /// The gaps the strip draws (`window-tab-bar.css`: 1px each, the
    /// ledger's 0): `.tab-area`'s, before New tab and the search button,
    /// and `.tab-list`'s, between tabs.
    pub strip_gap: f32,
    pub list_gap: f32,
    /// The tab list's `::before` box drawn behind the tabs (Soft Cards'
    /// segmented-control track); `None` where no layout gives it content.
    pub track: Option<TabTrack>,
    /// An inactive tab's own hover fill (Soft Cards' 6% wash), beside the
    /// pill.
    pub hover_fill: Option<Rgba>,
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
    /// (`tabOwnsWindow`: Default, Floating Islands and Hairline Ledger; a
    /// base fact, not CSS). Soft Cards' tabs are cards on the backdrop.
    pub owns_window: bool,
    /// The active tab's even lift and right-falling key shadow.
    pub lift: Option<Rgba>,
    pub key: Option<Rgba>,
    /// The tab's top corners before narrowing to half its width.
    pub tab_radius: f32,
    /// An inactive tab's hover pill (`.tab:hover:not(.active)::before`),
    /// unless a layout hides `[data-region="tab"]::before` (Hairline Ledger).
    pub hover_pill: bool,
    /// The pill's corners: `var(--radius-sm)` whatever the tab's own.
    pub pill_radius: f32,
    /// The tab's bottom corners (0 for attached tabs; 6px for Soft Cards' floating card tabs).
    pub bottom_radius: f32,
    /// The active tab's own background fill when it draws as a standalone card (Soft Cards).
    pub active_fill: Option<Rgba>,
    /// The active tab's border when it draws as a standalone card (Soft Cards).
    pub active_border: Option<Stroke>,
    /// The active card tab's top border width, where `window-tab-bar.css`'s
    /// `.tab-area .tab.active { border-top: 2px … }` (0,3,0) outranks a
    /// layout's `[data-region="tab"] { border }` (0,2,0) and only an
    /// `[aria-selected]` rule's colour wins (Soft Cards: a 2px top in the
    /// card's edge colour). `None`: the top is `active_border`'s width.
    pub active_top_width: Option<f32>,
    /// The active tab's shadows (Soft Cards' inset top highlight).
    pub active_shadows: Vec<Shadow>,
    /// Whether the active tab draws the 2px `--accent` top bar (Default / Floating Islands).
    pub active_accent_bar: bool,
    /// Full-height right hairline between inactive tabs (Hairline Ledger).
    pub right_rule: Option<Rgba>,
    /// Whether inactive tabs draw the half-height `::after` separator.
    pub show_separator: bool,
    /// The concave feet flare the tab into its surface.
    pub fillets: bool,
    /// Inactive tab titles, when the layout dims them.
    pub inactive_text: Option<Rgba>,
    /// The title bar's row under the strip where the outline's base runs
    /// (`default.css`: `padding-bottom: 1px`; 0 where the strip ends at the
    /// bar's bottom).
    pub base_row: f32,
    /// An inactive tab's left and right padding (`--tab-pad-l`/`-r`, 12 and
    /// 5; Hairline Ledger 16 and 8). The active tab keeps 12 and 5:
    /// `.tab-area .tab.active` (0,3,0) outranks a layout's tab rule.
    pub pad: [f32; 2],
    /// The active title's weight is semibold (`.tab.active`); Hairline
    /// Ledger's `[aria-selected]` rule sets medium.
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
    /// (Floating Islands), 6px everywhere else; it is not `--layout-gap`,
    /// which is 0 in Default (`pane-viewport.ts` `paneDividerSize`).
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
    pub preview: Panel,
    pub miller: Panel,
    /// The Miller columns' own fill (`[data-region="miller"]`:
    /// `--miller-bg`, card-secondary; transparent in Floating Islands, where
    /// the island or pane shows through).
    pub miller_fill: Rgba,
    /// The islands arrangement (`layout-theme.ts`: the base, not the CSS,
    /// owns it): a single-pane tab without the sidebar hoists its Miller
    /// columns into their own left island (`millerHoistedToIsland`, #434).
    pub hoists_miller: bool,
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
    /// Whether `body` uses a monospace typeface (Hairline Ledger chrome).
    pub chrome_mono: bool,
    /// The named families of the chrome's monospace stack, in order
    /// (Hairline Ledger's `--ledger-mono`; generic names dropped), which a
    /// shell walks as WebKit does; empty without one.
    pub mono_stack: Vec<String>,
    /// What shows under the window body: the wallpaper and the theme's
    /// animation (AUD-1).
    pub backdrop: Backdrop,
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
    /// `.section-header`'s side padding (8px; Hairline Ledger 14px).
    pub section_pad_x: f32,
    pub section_radius: f32,
    pub section_font_size: f32,
    pub section_bold: bool,
    /// Hairline Ledger replaces sidebar icons with 8×8 colour squares (#1871).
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
    /// `None` where a layout sets another shadow or none (Hairline Ledger).
    pub highlight: Option<Rgba>,
}

/// Details column header styling (`[data-region="column-header"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnHeader {
    pub min_height: f32,
    pub pad_y: f32,
    pub button_pad_y: f32,
    pub button_radius: f32,
    pub bold: bool,
    pub mono: bool,
    pub fill: Option<Rgba>,
    pub rule: Option<Rgba>,
}

/// Selected row presentation in Details vs List/Tiles.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSelection {
    /// Custom selected background (`None` uses the theme's `selection()`).
    pub bg: Option<Rgba>,
    /// Custom selected-row hover background (`None` uses `bg` or `pressed`).
    pub hover_bg: Option<Rgba>,
    /// Custom foreground text colour (Hairline Ledger Details inverts to `--background-solid`).
    pub fg: Option<Rgba>,
    /// 1px inset ring colour (Soft Cards: accent 55%; Hairline Ledger List/Tiles: accent).
    pub ring: Option<Rgba>,
    /// Whether the 3px accent side/bottom bar draws (`false` when the layout clears border-color).
    pub bar: bool,
}

/// File list row geometry and decoration (`--layout-row-inset`, `[data-region="row"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct RowStyle {
    pub inset: f32,
    pub radius: f32,
    /// Bottom hairline rule between rows in Details and List (Hairline Ledger).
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

/// The component stylesheets the layouts override (the native rules).
/// Each is the declaration the component itself makes, with its file.
struct Component {
    target: &'static str,
    prop: &'static str,
    value: &'static str,
}

/// `+page.svelte`'s `body` and `.explorer` fill: the theme's mica at
/// Background Opacity.
const MICA_FILL: &str =
    "color-mix(in srgb, var(--background-mica) calc(var(--bg-opacity, 1) * 100%), transparent)";

const COMPONENT: &[Component] = &[
    // routes/+page.svelte: body, .explorer (the app root) and .main-content
    c("body", "background", MICA_FILL),
    c("[data-region=\"app\"]", "background", MICA_FILL),
    c(
        "[data-region=\"app\"]",
        "backdrop-filter",
        "blur(60px) saturate(125%)",
    ),
    c(
        "[data-region=\"main\"]",
        "padding",
        "var(--layout-inset, 0px)",
    ),
    c("[data-region=\"main\"]", "gap", "var(--layout-gap, 0px)"),
    // Sidebar.svelte: .sidebar-container, .sidebar
    c(
        "[data-region=\"sidebar\"]",
        "border-radius",
        "var(--layout-radius, 0px)",
    ),
    c(
        "[data-region=\"sidebar\"]",
        "border",
        "var(--layout-border, none)",
    ),
    c(
        "[data-region=\"sidebar\"]",
        "box-shadow",
        "var(--layout-shadow, none)",
    ),
    c("[data-region=\"sidebar\"]", "background", "transparent"),
    c(
        "[data-region=\"sidebar-body\"]",
        "background",
        "var(--layout-chrome-surface, var(--sidebar-surface))",
    ),
    c(
        "[data-region=\"sidebar-body\"]",
        "box-shadow",
        "1px 0 0 var(--layout-hairline, var(--divider))",
    ),
    // PaneContainer.svelte: .pane-container; ExplorerPane.svelte: .explorer-pane
    c(
        "[data-region=\"panes\"]",
        "border-radius",
        "var(--layout-radius, 0px)",
    ),
    c(
        "[data-region=\"panes\"]",
        "border",
        "var(--layout-border, none)",
    ),
    c(
        "[data-region=\"panes\"]",
        "box-shadow",
        "var(--layout-shadow, none)",
    ),
    c("[data-region=\"panes\"]", "background", "transparent"),
    c(
        "[data-region=\"pane\"]",
        "background",
        "var(--layout-surface, var(--pane-surface))",
    ),
    c("[data-region=\"pane\"]", "border-radius", "0"),
    c("[data-region=\"pane\"]", "border", "1px solid transparent"),
    c("[data-region=\"pane\"]", "box-shadow", "none"),
    // ExplorerPane.svelte: `.explorer-pane.active` / `.inactive`, in a split:
    // a soft accent ring round the active pane (the maintainer's pick,
    // 2026-12-20), both panes rounded.
    c(
        "[data-region=\"pane\"][data-active]",
        "border-color",
        "color-mix(in srgb, var(--accent) 45%, transparent)",
    ),
    c(
        "[data-region=\"pane\"][data-active]",
        "box-shadow",
        "var(--shadow-card, 0 1px 3px rgba(0, 0, 0, 0.06)), 0 0 0 3px color-mix(in srgb, var(--accent) 8%, transparent)",
    ),
    c("[data-region=\"pane\"][data-active]", "border-radius", "8px"),
    c("[data-region=\"pane\"]:not([data-active])", "border-radius", "8px"),
    c(
        "[data-region=\"pane\"]:not([data-active])",
        "border-color",
        "var(--divider)",
    ),
    c(
        "[data-region=\"pane\"]:not([data-active])",
        "opacity",
        "0.7",
    ),
    c(
        "[data-region=\"pane\"]:not([data-active]):hover",
        "opacity",
        "0.9",
    ),
    c(
        "[data-region=\"pane\"]:not([data-active]):hover",
        "border-color",
        "var(--text-tertiary)",
    ),
    // +page.svelte: .preview-island; PreviewPane.svelte's body
    c(
        "[data-region=\"preview\"]",
        "border-radius",
        "var(--layout-radius, 0px)",
    ),
    c(
        "[data-region=\"preview\"]",
        "border",
        "var(--layout-border, none)",
    ),
    c(
        "[data-region=\"preview\"]",
        "box-shadow",
        "var(--layout-shadow, none)",
    ),
    c("[data-region=\"preview\"]", "background", "transparent"),
    c(
        "[data-region=\"preview-body\"]",
        "background",
        "var(--layout-surface, var(--preview-surface))",
    ),
    c(
        "[data-region=\"preview-body\"]",
        "border-left",
        "1px solid var(--layout-hairline, var(--divider))",
    ),
    // ResizeHandle.svelte: the strip and its line (`::before`)
    c(RESIZE, "--resize-outward", "3px"),
    c(RESIZE_SIDE, "top", "0"),
    c(
        RESIZE_LINE,
        "background",
        "var(--resize-line, var(--layout-hairline, var(--divider)))",
    ),
    c(
        RESIZE_HOT,
        "background",
        "var(--resize-active, var(--accent))",
    ),
    c(
        RESIZE_DRAG,
        "background",
        "var(--resize-active, var(--accent))",
    ),
    // MillerColumns.svelte
    c("[data-region=\"miller-island\"]", "border-radius", "0"),
    c(
        "[data-region=\"miller-island\"]",
        "background",
        "transparent",
    ),
    c("[data-region=\"miller-island\"]", "box-shadow", "none"),
    c(
        "[data-region=\"miller\"]",
        "background",
        "var(--miller-bg, var(--background-card-secondary))",
    ),
    // TerminalPanel.svelte (`.terminal-panel`)
    c("[data-region=\"terminal\"]", "margin", "0"),
    c(
        "[data-region=\"terminal\"]",
        "background",
        "var(--background-solid)",
    ),
    c(
        "[data-region=\"terminal\"]",
        "border-top",
        "1px solid var(--divider)",
    ),
    c("[data-region=\"terminal\"]", "border-radius", "0"),
    c("[data-region=\"terminal\"]", "box-shadow", "none"),
    // PaneLayoutView.svelte: the split divider's line (`::before`) and grip
    c(
        SPLIT_LINE,
        "background",
        "var(--resize-line, var(--layout-hairline, var(--divider)))",
    ),
    c(
        SPLIT_LINE_HOT,
        "background",
        "var(--resize-active, var(--accent))",
    ),
    c(SPLIT_GRIP, "display", "none"),
    c(SPLIT_GRIP, "background", "var(--text-tertiary)"),
    // StatusBar.svelte
    c("[data-region=\"status-bar\"]", "height", "28px"),
    c("[data-region=\"status-bar\"]", "padding", "0 16px"),
    c("[data-region=\"status-bar\"]", "font-size", "11px"),
    c(
        "[data-region=\"status-bar\"]",
        "background",
        "var(--layout-chrome-surface, var(--statusbar-surface))",
    ),
    c(
        "[data-region=\"status-bar\"]",
        "box-shadow",
        "0 -1px 0 var(--layout-hairline, var(--divider))",
    ),
    // Sidebar.svelte: section headers & items
    c(
        "[data-region=\"sidebar-section-header\"]",
        "padding",
        "6px 8px",
    ),
    c(
        "[data-region=\"sidebar-section-header\"]",
        "border-radius",
        "4px",
    ),
    c(
        "[data-region=\"sidebar-section-header\"]",
        "font-size",
        "11px",
    ),
    c(
        "[data-region=\"sidebar-section-header\"]",
        "font-weight",
        "600",
    ),
    c("[data-region=\"sidebar-item\"]", "min-height", "34px"),
    c("[data-region=\"sidebar-item\"]", "padding", "7px 12px"),
    c("[data-region=\"sidebar-item\"]", "border-radius", "8px"),
    c("[data-region=\"sidebar-item\"]", "font-size", "13px"),
    // NavigationBar.svelte
    c("[data-region=\"toolbar\"]", "height", "40px"),
    c("[data-region=\"toolbar\"]", "padding", "4px 10px"),
    c(
        "[data-region=\"toolbar\"]",
        "background",
        "var(--layout-chrome-surface, var(--navbar-surface))",
    ),
    c(
        "[data-region=\"toolbar\"]",
        "border-bottom-color",
        "var(--layout-hairline, var(--divider))",
    ),
    c("[data-region=\"toolbar\"] button", "border-radius", "8px"),
    c(
        "[data-region=\"toolbar\"]>div:not([data-region])>button",
        "width",
        "28px",
    ),
    c("[data-region=\"address-bar\"]", "height", "30px"),
    c("[data-region=\"address-bar\"]", "padding", "0 10px"),
    c("[data-region=\"address-bar\"]", "border-radius", "9999px"),
    c("[data-region=\"address-bar\"] button", "font-size", "13px"),
    // NavigationBar.svelte: .breadcrumbs-container's inset top highlight
    c(
        "[data-region=\"address-bar\"]",
        "box-shadow",
        "inset 0 1px 0 var(--address-bar-highlight, rgba(255, 255, 255, 0.04))",
    ),
    // DetailsView.svelte & FileItem.svelte
    c("[data-region=\"column-header\"]", "min-height", "0px"),
    c("[data-region=\"column-header\"]", "padding", "6px 16px"),
    c(
        "[data-region=\"column-header\"]",
        "background",
        "var(--layout-chrome-surface, var(--column-header-surface))",
    ),
    c(
        "[data-region=\"column-header\"]",
        "border-bottom-color",
        "var(--layout-hairline, var(--divider))",
    ),
    c(
        "[data-region=\"column-header\"] button",
        "padding",
        "4px 8px",
    ),
    c(
        "[data-region=\"column-header\"] button",
        "border-radius",
        "3px",
    ),
    c(
        "[data-region=\"column-header\"] button",
        "font-weight",
        "600",
    ),
    c("[data-region=\"row\"]", "border-radius", "8px"),
    c(
        "[data-region=\"file-list\"]:not([data-view=\"tiles\"])",
        "font-size",
        "13px",
    ),
    // ScmPanel.svelte (`.scm-panel`, `data-region="scm"`): `background:
    // var(--scm-panel-surface, var(--background-card))` (`:58`), the
    // surface transparent under a window material (`window-surfaces.css:90`,
    // `DLGPOS-R1`).
    c("[data-region=\"scm\"]", "margin", "0"),
    c("[data-region=\"scm\"]", "border", "none"),
    c("[data-region=\"scm\"]", "border-radius", "0"),
    c(
        "[data-region=\"scm\"]",
        "background",
        "var(--scm-panel-surface, var(--background-card))",
    ),
    c("[data-region=\"scm\"]", "box-shadow", "none"),
    // TitleBar.svelte: .titlebar, .tab; tab seam marks (no layout: no seam)
    c("[data-region=\"titlebar\"]", "height", "38px"),
    c(
        "[data-region=\"titlebar\"]",
        "background",
        "var(--layout-chrome-surface, var(--titlebar-surface))",
    ),
    c("[data-region=\"tab\"]", "height", "30px"),
    // TitleBar.svelte `.control-btn`; `compact-density.css` sizes the
    // buttons by aria-label.
    c(CONTROL, "height", "30px"),
    c("[data-region=\"tab\"]", "border-radius", "8px 8px 0 0"),
    c(
        "[data-region=\"tab\"][aria-selected=\"true\"]",
        "border-top",
        "2px solid var(--accent)",
    ),
];

/// A window control, as the compact sheet selects it.
const CONTROL: &str = "[data-region=\"titlebar\"] button[aria-label=\"Close\"]";
const RESIZE: &str = "[data-region=\"resize-handle\"]";
const SPLIT_LINE: &str = "[data-region=\"split-divider\"]::before";
const SPLIT_LINE_HOT: &str = "[data-region=\"split-divider\"]:is(:hover, :focus-visible)::before";
const SPLIT_GRIP: &str = "[data-region=\"split-grip\"]";
const SPLIT_GRIP_HOT: &str =
    "[data-region=\"split-divider\"]:is(:hover, :focus-visible) [data-region=\"split-grip\"]";
const SPLIT_GRIP_HOT_ALL: &str = "[data-region=\"split-divider\"]:is(:hover, :focus-visible, [data-dragging]) [data-region=\"split-grip\"]";
const SPLIT_GRIP_DRAG: &str =
    "[data-region=\"split-divider\"][data-dragging] [data-region=\"split-grip\"]";
/// `.divider-handle` in a row split (`PaneLayoutView.svelte`): 3 × 24px,
/// 48px long while resizing. No layout restyles its size.
const SPLIT_GRIP_SIZE: (f32, f32, f32) = (3.0, 24.0, 48.0);
const RESIZE_SIDE: &str =
    "[data-region=\"resize-handle\"]:is([data-edge=\"left\"], [data-edge=\"right\"])";
const RESIZE_LINE: &str = "[data-region=\"resize-handle\"]::before";
const RESIZE_HOT: &str = "[data-region=\"resize-handle\"]:is(:hover, :focus-visible)::before";
const RESIZE_DRAG: &str = "[data-region=\"resize-handle\"][data-dragging]::before";

const fn c(target: &'static str, prop: &'static str, value: &'static str) -> Component {
    Component {
        target,
        prop,
        value,
    }
}

/// Resolution state: the cascade, the window and the theme.
struct Resolver<'a> {
    cascade: Cascade,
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
    fn winner(&self, chain: &[&str], props: &[&str]) -> Option<(String, String)> {
        for t in chain.iter().rev() {
            for p in props.iter().rev() {
                if let Some(v) = self.cascade.get(&self.env, t, p) {
                    return Some((p.to_string(), v.to_string()));
                }
            }
        }
        for t in chain.iter().rev() {
            for p in props.iter().rev() {
                if let Some(d) = COMPONENT.iter().find(|d| d.target == *t && d.prop == *p) {
                    return Some((p.to_string(), d.value.to_string()));
                }
            }
        }
        None
    }

    fn raw(&self, chain: &[&str], prop: &str) -> Option<String> {
        self.winner(chain, &[prop]).map(|(_, v)| v)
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
        let v = self.expand(&[""], &format!("var(--{name})"))?;
        self.color_of(&v)
    }

    fn var_px(&self, name: &str) -> Option<f32> {
        let v = self.expand(&[""], &format!("var(--{name})"))?;
        px(&v)
    }

    fn value(&self, chain: &[&str], prop: &str) -> Option<String> {
        self.expand(chain, &self.raw(chain, prop)?)
    }

    fn background(&self, chain: &[&str]) -> Background {
        self.value(chain, "background")
            .and_then(|v| background(&v, self.theme.dark))
            .unwrap_or(Background::solid(Rgba(0, 0, 0, 0)))
    }

    fn fill(&self, chain: &[&str]) -> Rgba {
        flatten(&self.background(chain))
    }

    fn radius(&self, chain: &[&str]) -> f32 {
        self.value(chain, "border-radius")
            .and_then(|v| words(&v).first().and_then(|w| px(w)))
            .unwrap_or(0.0)
    }

    fn border(&self, chain: &[&str]) -> Option<Stroke> {
        let stroke = border(&self.value(chain, "border")?, self.theme.dark)?;
        // The colour is the shorthand's unless a `border-color` wins it.
        let color = match self.winner(chain, &["border", "border-color"]) {
            Some((p, v)) if p == "border-color" => {
                self.expand(chain, &v).and_then(|v| self.color_of(&v))
            }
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

    fn panel(&self, chain: &[&str]) -> Panel {
        Panel {
            fill: self.fill(chain),
            radius: self.radius(chain),
            border: self.border(chain),
            shadows: self.shadows(chain),
            top_highlight: None,
            edge_fill: None,
            opacity: self
                .value(chain, "opacity")
                .and_then(|v| layout_css::number(&v))
                .map(|n| n.value())
                .unwrap_or(1.0),
        }
    }

    fn top_highlight(&self, after_targets: &[&str]) -> Option<Rgba> {
        self.shadows(after_targets)
            .into_iter()
            .find(|s| s.inset && s.y > 0.0 && s.blur == 0.0 && s.color.3 > 0)
            .map(|s| s.color)
    }

    /// Whether the winning `font-weight` is semibold or heavier. The
    /// `--font-weight-*` scale is the app root's (`+page.svelte`), not a
    /// theme's, so it is read here; no weight at all means the component's
    /// own semibold.
    fn semibold(&self, chain: &[&str]) -> bool {
        let Some(raw) = self.raw(chain, "font-weight") else {
            return true;
        };
        let raw = raw.trim();
        let weight = match raw {
            "normal" => 400.0,
            "bold" => 700.0,
            _ if raw.starts_with("var(--font-weight-normal") => 400.0,
            _ if raw.starts_with("var(--font-weight-medium") => 500.0,
            _ if raw.starts_with("var(--font-weight-semibold") => 600.0,
            _ if raw.starts_with("var(--font-weight-bold") => 700.0,
            _ => raw.parse().unwrap_or(600.0),
        };
        weight >= 600.0
    }

    fn is_mono(&self, chain: &[&str]) -> bool {
        self.value(chain, "font-family")
            .is_some_and(|v| v.to_ascii_lowercase().contains("mono"))
    }

    fn padding(&self, chain: &[&str], default: [f32; 4]) -> [f32; 4] {
        let mut out = self
            .value(chain, "padding")
            .and_then(|v| edges(&v))
            .unwrap_or(default);
        if let Some(v) = self.value(chain, "padding-top").and_then(|v| px(&v)) {
            out[0] = v;
        }
        if let Some(v) = self.value(chain, "padding-right").and_then(|v| px(&v)) {
            out[1] = v;
        }
        if let Some(v) = self.value(chain, "padding-bottom").and_then(|v| px(&v)) {
            out[2] = v;
        }
        if let Some(v) = self.value(chain, "padding-left").and_then(|v| px(&v)) {
            out[3] = v;
        }
        out
    }

    /// Reads the `i`th px corner of a 1–4 value `border-radius` (top-left,
    /// top-right, bottom-right, bottom-left).
    fn radius_corner(&self, chain: &[&str], index: usize) -> Option<f32> {
        let raw = self.value(chain, "border-radius")?;
        let vals: Option<Vec<f32>> = words(&raw).into_iter().map(px).collect();
        let vals = vals?;
        let corners = match vals.as_slice() {
            [a] => [*a, *a, *a, *a],
            [a, b] => [*a, *b, *a, *b],
            [a, b, c2] => [*a, *b, *c2, *b],
            [a, b, c2, d] => [*a, *b, *c2, *d],
            _ => return None,
        };
        Some(corners[index])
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

/// Splits at top-level whitespace (not inside parentheses).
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
    let mut pos: Vec<Option<f32>> = raw.iter().map(|(_, p)| *p).collect();
    if n == 0 {
        return Vec::new();
    }
    pos[0].get_or_insert(0.0);
    pos[n - 1].get_or_insert(1.0);
    let mut i = 0;
    while i < n {
        if pos[i].is_none() {
            let prev = i - 1;
            let next = (i..n).find(|&j| pos[j].is_some()).unwrap_or(n - 1);
            let (a, b) = (pos[prev].unwrap_or(0.0), pos[next].unwrap_or(1.0));
            for (k, p) in pos.iter_mut().enumerate().take(next).skip(i) {
                *p = Some(a + (b - a) * (k - prev) as f32 / (next - prev) as f32);
            }
            i = next;
        }
        i += 1;
    }
    // Positions never go backwards (CSS clamps each to the largest before).
    let mut last = f32::MIN;
    raw.into_iter()
        .zip(pos)
        .map(|((c, _), p)| {
            let p = p.unwrap_or(0.0).max(last);
            last = p;
            (c, p)
        })
        .collect()
}

fn gradient(value: &str, dark: bool) -> Option<Gradient> {
    let v = value.trim();
    if let Some(inner) = theme_css::function(v, "linear-gradient") {
        let parts = theme_css::args(inner);
        let (angle, colours) = match parts.first()?.trim() {
            a if a.ends_with("deg") => {
                (a.trim_end_matches("deg").trim().parse().ok()?, &parts[1..])
            }
            "to bottom" => (180.0, &parts[1..]),
            "to top" => (0.0, &parts[1..]),
            "to right" => (90.0, &parts[1..]),
            "to left" => (270.0, &parts[1..]),
            _ => (180.0, &parts[..]),
        };
        let stops: Option<Vec<_>> = colours.iter().map(|s| stop(s, dark)).collect();
        return Some(Gradient::Linear {
            angle,
            stops: positions(stops?),
        });
    }
    if let Some(inner) = theme_css::function(v, "radial-gradient") {
        let parts = theme_css::args(inner);
        let shape = parts.first()?;
        let (size, at) = shape.split_once(" at ")?;
        let pct = |s: &str| match layout_css::number(s) {
            Some(Num::Percent(v)) => Some(v / 100.0),
            _ => None,
        };
        let size: Vec<&str> = size.split_whitespace().collect();
        let at: Vec<&str> = at.split_whitespace().collect();
        let (rx, ry) = match size.as_slice() {
            [x, y] => (pct(x)?, pct(y)?),
            _ => return None,
        };
        let (ax, ay) = match at.as_slice() {
            [x, y] => (pct(x)?, pct(y)?),
            _ => return None,
        };
        let stops: Option<Vec<_>> = parts[1..].iter().map(|s| stop(s, dark)).collect();
        return Some(Gradient::Radial {
            radii: (rx, ry),
            at: (ax, ay),
            stops: positions(stops?),
        });
    }
    None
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
            env,
            theme,
            inline_vars,
        };
        const APP: &str = "[data-region=\"app\"]";
        const MAIN: &str = "[data-region=\"main\"]";
        const PANE: &str = "[data-region=\"pane\"]";
        const SPLIT: &str = "[data-region=\"panes\"][data-split] [data-region=\"pane\"]";
        let base_color = r
            .var_color("background-solid")
            .unwrap_or(Rgba(255, 255, 255, 255));
        // A layout rule written for the material (`:root[data-native-backdrop]
        // [data-region="app"]`, Soft Cards) ties `+page.svelte`'s
        // `[data-material] .explorer` and comes later, so it wins.
        let material_app = r
            .cascade
            .get(&r.env, APP, "background")
            .filter(|v| r.cascade.get(&opaque_env, APP, "background") != Some(*v))
            .and_then(|v| r.expand(&[APP], v))
            .and_then(|v| background(&v, r.theme.dark));
        let mut app = if ctx.material.is_some() {
            if ctx.reduced_transparency {
                Background::solid(base_color)
            } else if let Some(bg) = material_app {
                bg
            } else if def.base == Base::Default && r.var("layout-app-surface").is_none() {
                // `+page.svelte`: flat layout under material leaves the body
                // transparent because every surface paints its own coverage.
                Background::solid(Rgba(0, 0, 0, 0))
            } else {
                // `+page.svelte`: `--material-window-fill`.
                let fill_expr = "var(--layout-app-surface, var(--vibrancy-tint, light-dark(color-mix(in srgb, var(--background-solid) calc(var(--material-window-coverage, 0.15) * 100%), transparent), color-mix(in srgb, var(--background-solid) calc(var(--material-window-coverage-dark, 0.55) * 100%), transparent))))";
                let fill = r
                    .expand(&[""], fill_expr)
                    .and_then(|v| r.color_of(&v))
                    .unwrap_or(Rgba(0, 0, 0, 0));
                Background::solid(fill)
            }
        } else {
            let mut bg = r.background(&[APP]);
            let body = flatten(&r.background(&["body"]));
            bg.color = over_any(bg.color, body);
            bg
        };
        let backdrop = {
            let blur = |v: &str| {
                let at = v.find("blur(")? + 5;
                px(v[at..].split(')').next()?.trim())
            };
            let saturate = |v: &str| {
                let at = v.find("saturate(")? + 9;
                let arg = v[at..].split(')').next()?.trim();
                let val = if let Some(pct) = arg.strip_suffix('%') {
                    pct.trim().parse::<f32>().ok()? / 100.0
                } else {
                    arg.parse::<f32>().ok()?
                };
                (val.is_finite() && val >= 0.0).then_some(val)
            };
            // A native material's window clears the app root's filter
            // (`[data-native-backdrop] .explorer`).
            let filter = (ctx.material.is_none())
                .then(|| r.value(&[APP], "backdrop-filter"))
                .flatten();
            let app_blur = filter.as_deref().and_then(blur).unwrap_or(0.0);
            let app_saturate = filter.as_deref().and_then(saturate).unwrap_or(1.0);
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
                base: if ctx.material.is_some() {
                    Rgba(0, 0, 0, 0)
                } else {
                    base_color
                },
                wallpaper: inputs.wallpaper
                    && seen
                    && r.cascade
                        .get(&r.env, "[data-region=\"backdrop\"]", "display")
                        != Some("none"),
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
        let gap = r.value(&[MAIN], "gap").and_then(|v| px(&v)).unwrap_or(0.0);
        let mut inset = r
            .value(&[MAIN], "padding")
            .and_then(|v| edges(&v))
            .unwrap_or([0.0; 4]);
        if ctx.status_bar {
            // `[data-region="app"]:has(> [data-region="status-bar"]) [data-region="main"]`
            let with_status =
                "[data-region=\"app\"]:has(>[data-region=\"status-bar\"]) [data-region=\"main\"]";
            if let Some(b) = r
                .value(&[with_status], "padding-bottom")
                .and_then(|v| px(&v))
            {
                inset[2] = b;
            }
        }
        // The sidebar: its container's box, painted by its body.
        let mut sidebar = {
            let mut p = r.panel(&["[data-region=\"sidebar\"]"]);
            p.paint_body(r.fill(&["[data-region=\"sidebar-body\"]"]));
            p.top_highlight = r.top_highlight(&["[data-region=\"sidebar\"]::after"]);
            p
        };
        let sidebar_rule = r
            .shadows(&["[data-region=\"sidebar-body\"]"])
            .into_iter()
            .find(|s| s.blur == 0.0 && s.spread == 0.0 && s.x.abs() > 0.0);
        // A lone pane: the container's box, painted by the pane (whose own
        // box a layout may clear, as Floating Islands does).
        let mut panes = {
            let mut p = r.panel(&["[data-region=\"panes\"]"]);
            let lone = "[data-region=\"panes\"]:not([data-split]) [data-region=\"pane\"]";
            p.paint_body(r.fill(&[PANE, lone]));
            p.top_highlight =
                r.top_highlight(&["[data-region=\"panes\"]:not([data-split])::after"]);
            p
        };
        let mut split_pane = r.panel(&[PANE, "[data-region=\"pane\"]:not([data-active])", SPLIT]);
        split_pane.top_highlight =
            r.top_highlight(&["[data-region=\"panes\"][data-split] [data-region=\"pane\"]::after"]);
        let mut split_active = r.panel(&[
            PANE,
            "[data-region=\"pane\"][data-active]",
            SPLIT,
            "[data-region=\"panes\"][data-split] [data-region=\"pane\"][data-active]",
        ]);
        split_active.top_highlight = split_pane.top_highlight;
        let split_hover = r.panel(&[
            PANE,
            "[data-region=\"pane\"]:not([data-active])",
            SPLIT,
            "[data-region=\"pane\"]:not([data-active]):hover",
        ]);
        let mut preview = {
            let mut p = r.panel(&["[data-region=\"preview\"]"]);
            let body = r.fill(&[
                "[data-region=\"preview-body\"]",
                "[data-region=\"preview-body\"]:not([data-fullscreen])",
            ]);
            p.paint_body(body);
            p.top_highlight = r.top_highlight(&["[data-region=\"preview\"]::after"]);
            p
        };
        let mut miller = r.panel(&["[data-region=\"miller-island\"]"]);
        let miller_fill = r.fill(&["[data-region=\"miller\"]"]);
        let mut scm = r.panel(&["[data-region=\"scm\"]"]);
        scm.top_highlight = r.top_highlight(&["[data-region=\"scm\"]::after"]);
        let scm_margin = r
            .value(&["[data-region=\"scm\"]"], "margin")
            .and_then(|v| edges(&v))
            .unwrap_or([0.0; 4]);
        // Flat layout under material (`window-surfaces.css` § @supports): the
        // pane's surface moves to `--pane-frame-surface` while `--pane-surface`
        // turns transparent.
        if ctx.material.is_some() && def.base == Base::Default {
            if let Some(frame) = r.var_color("pane-frame-surface") {
                panes.fill = over_any(panes.fill, frame);
                split_pane.fill = over_any(split_pane.fill, frame);
                split_active.fill = over_any(split_active.fill, frame);
            }
        }
        // Windows 11 acrylic grey-floor compensation (#1966): dark themes only.
        if ctx.material == Some(Material::Acrylic) && theme.dark && !ctx.reduced_transparency {
            let island_fill = (def.base == Base::FloatingIslands).then_some(panes.fill);
            let structural_fill = (def.base == Base::FloatingIslands).then_some(sidebar.fill);
            let (c_app, c_island, c_struct) = material_compensation::compensate_acrylic(
                true,
                app.color,
                island_fill,
                structural_fill,
            );
            app.color = c_app;
            if let Some(ci) = c_island {
                panes.fill = ci;
                split_pane.fill = ci;
                split_active.fill = ci;
                preview.fill = ci;
                miller.fill = ci;
            }
            if let Some(cs) = c_struct {
                sidebar.fill = cs;
            }
        }
        let mut terminal = r.panel(&["[data-region=\"terminal\"]"]);
        terminal.top_highlight = r.top_highlight(&["[data-region=\"terminal\"]::after"]);
        let terminal_margin = r
            .value(&["[data-region=\"terminal\"]"], "margin")
            .and_then(|v| edges(&v))
            .unwrap_or([0.0; 4]);
        // The component's `border-top`, unless a layout's `border`
        // shorthand wins it.
        let terminal_rule =
            match r.winner(&["[data-region=\"terminal\"]"], &["border-top", "border"]) {
                Some((p, v)) if p == "border-top" => r
                    .expand(&["[data-region=\"terminal\"]"], &v)
                    .and_then(|v| border(&v, r.theme.dark))
                    .map(|b| b.color),
                _ => None,
            };
        let chrome_mono = r.is_mono(&["body"]);
        let mono_stack = ["body", "[data-region=\"status-bar\"]"]
            .iter()
            .filter(|t| r.is_mono(&[t]))
            .find_map(|t| r.value(&[t], "font-family"))
            .map(|v| font_stack(&v))
            .unwrap_or_default();
        let status_bar = {
            let t = &["[data-region=\"status-bar\"]"][..];
            let rule = r
                .shadows(t)
                .into_iter()
                .find(|s| !s.inset && s.y < 0.0 && s.blur == 0.0)
                .map(|s| s.color);
            let pad = r.padding(t, [0.0, 16.0, 0.0, 16.0]);
            StatusBar {
                height: r.value(t, "height").and_then(|v| px(&v)).unwrap_or(28.0),
                pad_x: pad[1],
                font_size: r.value(t, "font-size").and_then(|v| px(&v)).unwrap_or(11.0),
                mono: chrome_mono || r.is_mono(t),
                fill: r.fill(t),
                rule,
            }
        };
        let sidebar_style = {
            let item = &["[data-region=\"sidebar-item\"]"][..];
            let section = &["[data-region=\"sidebar-section-header\"]"][..];
            let item_pad = r.padding(item, [7.0, 12.0, 7.0, 12.0]);
            let sec_pad = r.padding(section, [6.0, 8.0, 6.0, 8.0]);
            let section_bold = r.semibold(section);
            let square_markers = r
                .value(&["[data-region=\"sidebar-icon\"]>*"], "display")
                .as_deref()
                == Some("none");
            SidebarStyle {
                item_min_height: r
                    .value(item, "min-height")
                    .and_then(|v| px(&v))
                    .unwrap_or(34.0),
                item_pad_x: item_pad[1],
                item_pad_y: item_pad[0],
                item_radius: r.radius(item),
                item_font_size: r
                    .value(item, "font-size")
                    .and_then(|v| px(&v))
                    .unwrap_or(13.0),
                section_pad_top: sec_pad[0],
                section_pad_bottom: sec_pad[2],
                section_pad_x: sec_pad[1],
                section_radius: r.radius(section),
                section_font_size: r
                    .value(section, "font-size")
                    .and_then(|v| px(&v))
                    .unwrap_or(11.0),
                section_bold,
                square_markers,
                mono: chrome_mono || r.is_mono(section),
            }
        };
        let toolbar = {
            let t = &["[data-region=\"toolbar\"]"][..];
            let btn = &["[data-region=\"toolbar\"] button"][..];
            let nav_btn = &["[data-region=\"toolbar\"]>div:not([data-region])>button"][..];
            let pad = r.padding(t, [4.0, 10.0, 4.0, 10.0]);
            Toolbar {
                fill: r.fill(t),
                rule: r
                    .value(t, "border-bottom-color")
                    .and_then(|v| r.color_of(&v)),
                height: r.value(t, "height").and_then(|v| px(&v)).unwrap_or(40.0),
                pad_x: pad[1],
                pad_y: pad[0],
                button_size: r
                    .value(nav_btn, "width")
                    .and_then(|v| px(&v))
                    .unwrap_or(30.0),
                button_radius: r.radius(btn),
                button_border: r.border(nav_btn),
            }
        };
        let address_bar = {
            let bar = &["[data-region=\"address-bar\"]"][..];
            let btn = &["[data-region=\"address-bar\"] button"][..];
            let pad = r.padding(bar, [0.0, 10.0, 0.0, 10.0]);
            let fill = r
                .cascade
                .get(&r.env, bar[0], "background")
                .and_then(|v| r.expand(bar, v))
                .and_then(|v| r.color_of(&v));
            let border = r
                .cascade
                .get(&r.env, bar[0], "border")
                .and_then(|v| r.expand(bar, v))
                .and_then(|v| border(&v, r.theme.dark));
            let var_color_or = |expr: &str| {
                r.expand(bar, expr)
                    .and_then(|v| r.color_of(&v))
                    .filter(|c| c.3 > 0)
            };
            let crumb_bg =
                var_color_or("var(--breadcrumb-bg, var(--breadcrumb-segment-bg, transparent))");
            let crumb_hover_bg = var_color_or(
                "var(--breadcrumb-hover-bg, var(--breadcrumb-segment-bg-hover, transparent))",
            );
            let crumb_active_bg =
                var_color_or("var(--breadcrumb-active-bg, var(--breadcrumb-bg, transparent))");
            let crumb_text = r.var_color("breadcrumb-text").filter(|c| c.3 > 0);
            let crumb_separator = r
                .var_color("breadcrumb-separator-color")
                .filter(|c| c.3 > 0);
            // A crumb is a `<button>` in the toolbar: a layout's `[data-region=
            // "address-bar"] button` or `[data-region="toolbar"] button` radius
            // (0,2,1) outranks `.crumb`'s `--breadcrumb-radius` (0,2,0), so
            // Soft Cards' crumbs are 5px, not its 4px variable, and the
            // ledger's square. Only layout sheets count: the nav buttons'
            // component radius is not a crumb's.
            let crumb_radius = r
                .cascade
                .get(&r.env, btn[0], "border-radius")
                .or_else(|| {
                    r.cascade
                        .get(&r.env, "[data-region=\"toolbar\"] button", "border-radius")
                })
                .and_then(|v| r.expand(bar, v))
                .and_then(|v| px(&v))
                .or_else(|| {
                    r.expand(bar, "var(--breadcrumb-radius, 8px)")
                        .and_then(|v| px(&v))
                })
                .unwrap_or(8.0);
            let crumb_gap = r.var_px("breadcrumb-gap").unwrap_or(0.0);
            AddressBar {
                height: r.value(bar, "height").and_then(|v| px(&v)).unwrap_or(30.0),
                radius: r.radius(bar),
                pad_x: pad[1],
                fill,
                border,
                crumb_bg,
                crumb_hover_bg,
                crumb_active_bg,
                crumb_text,
                crumb_separator,
                crumb_radius,
                crumb_gap,
                crumb_font_size: r
                    .value(btn, "font-size")
                    .and_then(|v| px(&v))
                    .unwrap_or(13.0),
                chevron: !r
                    .var("breadcrumb-chevron-display")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("none")),
                mono: chrome_mono || r.is_mono(bar),
                highlight: match r.shadows(bar).as_slice() {
                    [s] if s.inset && (s.x, s.y, s.blur, s.spread) == (0.0, 1.0, 0.0, 0.0) => {
                        Some(s.color).filter(|c| c.3 > 0)
                    }
                    _ => None,
                },
            }
        };
        let column_header = {
            let hdr = &["[data-region=\"column-header\"]"][..];
            let btn = &["[data-region=\"column-header\"] button"][..];
            let pad = r.padding(hdr, [6.0, 16.0, 6.0, 16.0]);
            let btn_pad = r.padding(btn, [4.0, 8.0, 4.0, 8.0]);
            let bold = r.semibold(btn);
            let fill = r
                .value(hdr, "background")
                .and_then(|v| background(&v, r.theme.dark))
                // Transparent is a value: under a material the header is
                // the pane's surface (`--column-header-surface`).
                .map(|b| flatten(&b));
            let rule = r
                .value(hdr, "border-bottom-color")
                .and_then(|v| r.color_of(&v));
            ColumnHeader {
                min_height: r
                    .value(hdr, "min-height")
                    .and_then(|v| px(&v))
                    .unwrap_or(0.0),
                pad_y: pad[0],
                button_pad_y: btn_pad[0],
                button_radius: r.radius(btn),
                bold,
                mono: chrome_mono || r.is_mono(btn),
                fill,
                rule,
            }
        };
        let row_style = {
            const ROW: &str = "[data-region=\"row\"]";
            const ROW_LIST: &str = "[data-region=\"file-list\"] [data-region=\"row\"]";
            const ROW_NON_TILES: &str =
                "[data-region=\"file-list\"]:not([data-view=\"tiles\"]) [data-region=\"row\"]";
            const SEL_ANY: &str =
                "[data-region=\"file-list\"] [data-region=\"row\"][aria-selected=\"true\"]";
            const SEL_ANY_HOVER: &str =
                "[data-region=\"file-list\"] [data-region=\"row\"][aria-selected=\"true\"]:hover";
            const SEL_DETAILS: &str = "[data-region=\"file-list\"][data-view=\"details\"] [data-region=\"row\"][aria-selected=\"true\"]";
            const SEL_DETAILS_HOVER: &str = "[data-region=\"file-list\"][data-view=\"details\"] [data-region=\"row\"][aria-selected=\"true\"]:hover";
            const SEL_OTHER: &str = "[data-region=\"file-list\"]:not([data-view=\"details\"]) [data-region=\"row\"][aria-selected=\"true\"]";
            const SEL_OTHER_HOVER: &str = "[data-region=\"file-list\"]:not([data-view=\"details\"]) [data-region=\"row\"][aria-selected=\"true\"]:hover";
            let sel = |chain: &[&str], hover_chain: &[&str]| {
                let bg = r
                    .value(chain, "background")
                    .and_then(|v| r.color_of(&v))
                    .filter(|c| c.3 > 0);
                let hover_bg = r
                    .value(hover_chain, "background")
                    .and_then(|v| r.color_of(&v))
                    .filter(|c| c.3 > 0)
                    .or(bg);
                let fg = r
                    .value(chain, "color")
                    .and_then(|v| r.color_of(&v))
                    .filter(|c| c.3 > 0);
                let ring = r
                    .shadows(chain)
                    .into_iter()
                    .find(|s| s.inset && s.blur == 0.0 && s.spread > 0.0 && s.color.3 > 0)
                    .map(|s| s.color);
                // If the layout clears `border-color: transparent` on selected rows,
                // it replaces the 3px accent side/bottom bar with its own highlight.
                let cleared_border = r
                    .value(chain, "border-color")
                    .and_then(|v| r.color_of(&v))
                    .is_some_and(|c| c.3 == 0);
                RowSelection {
                    bg,
                    hover_bg,
                    fg,
                    ring,
                    bar: !cleared_border,
                }
            };
            let rule = r
                .shadows(&[ROW_NON_TILES])
                .into_iter()
                .find(|s| s.inset && s.y < 0.0 && s.blur == 0.0 && s.color.3 > 0)
                .map(|s| s.color);
            let details_font_size = r
                .value(
                    &["[data-region=\"file-list\"]:not([data-view=\"tiles\"])"],
                    "font-size",
                )
                .and_then(|v| px(&v))
                .unwrap_or(13.0);
            let cell_chain = &[
                "[data-region=\"row\"] [data-cell=\"date\"]",
                "[data-region=\"file-list\"]:not([data-view=\"tiles\"]) [data-region=\"row\"] [data-cell]",
            ];
            let cell_font_size = r
                .value(cell_chain, "font-size")
                .and_then(|v| px(&v))
                .unwrap_or(11.0);
            RowStyle {
                inset: r.var_px("layout-row-inset").unwrap_or(0.0),
                radius: r.radius(&[ROW, ROW_LIST]),
                rule,
                details_font_size,
                cell_font_size,
                cell_mono: r.is_mono(&["[data-region=\"row\"] [data-cell=\"date\"]"]),
                details_selected: sel(
                    &[SEL_ANY, SEL_DETAILS],
                    &[SEL_ANY, SEL_ANY_HOVER, SEL_DETAILS, SEL_DETAILS_HOVER],
                ),
                other_selected: sel(
                    &[SEL_ANY, SEL_OTHER],
                    &[SEL_ANY, SEL_ANY_HOVER, SEL_OTHER, SEL_OTHER_HOVER],
                ),
            }
        };
        let owns_window = def.base != Base::SoftCards;
        let tab = {
            const SHADE: &str = "[data-region=\"tab-key-shadow\"]";
            let shade = r
                .value(
                    &[
                        "[data-region=\"tab-key-shadow\"] :is(.strip-shade, .surface-pockets)",
                        "[data-region=\"tab-key-shadow\"] .strip-shade",
                    ],
                    "fill",
                )
                .and_then(|v| r.color_of(&v))
                .unwrap_or(Rgba(0, 0, 0, 0));
            let edge = r
                .value(
                    &["[data-region=\"tab-edge\"] :is(.tab-edge-stroke, .surface-edge-stroke)"],
                    "stroke",
                )
                .and_then(|v| r.color_of(&v))
                .unwrap_or(Rgba(0, 0, 0, 0));
            let hidden = |t: &str| r.value(&[t], "display").as_deref() == Some("none");
            let shadow_colour = |class: &str| {
                if hidden("[data-region=\"tab-key-shadow\"] .tab-shadows") {
                    return None;
                }
                r.value(&[&format!("{SHADE} .{class}")], "fill")
                    .and_then(|v| r.color_of(&v))
                    .filter(|c| c.3 > 0)
            };
            let titlebar = r.background(&["[data-region=\"titlebar\"]"]);
            let titlebar =
                (!(titlebar.is_flat() && titlebar.color.3 == 0)).then(|| flatten(&titlebar));
            let tab_sel = &["[data-region=\"tab\"]"][..];
            let active_sel = &[
                "[data-region=\"tab\"][aria-selected=\"true\"]",
                "[data-region=\"tab\"][aria-selected=\"true\"]:not(.drop-target, .file-drop-target)",
            ];
            let active_box_chain = &[
                "[data-region=\"tab\"]",
                "[data-region=\"tab\"][aria-selected=\"true\"]",
            ];
            // A tab's radius never exceeds half its width; the seam narrows
            // it, so read it at a tab wide enough not to.
            let tab_radius = r.radius_corner(tab_sel, 0).unwrap_or(8.0);
            let bottom_radius = r.radius_corner(tab_sel, 2).unwrap_or(0.0);
            let fillets = !hidden("[data-region=\"tab-fillet\"]");
            let inactive = "[data-region=\"tab\"]:not([aria-selected=\"true\"])";
            let active_fill = {
                let c = r.fill(active_sel);
                (c.3 > 0).then_some(c)
            };
            let active_border = r.border(active_box_chain).filter(|b| b.color.3 > 0);
            let active_shadows = r.shadows(active_sel);
            // Only a layout rule as specific as `.tab.active` replaces its
            // 2px top: one on `[aria-selected="true"]`, not on every tab.
            // (The COMPONENT row stands for `.tab.active`'s own `border-top`.)
            let active_top_width = match r.winner(active_sel, &["border", "border-top"]) {
                Some((p, v)) if p == "border-top" && active_border.is_some() => {
                    border(&v, r.theme.dark).map(|b| b.width)
                }
                _ => None,
            };
            // The 2px accent top bar draws unless the layout replaces `[data-region="tab"]`'s
            // border (Soft Cards) or clears `[aria-selected="true"]`'s `border-top` (Hairline Ledger).
            let active_accent_bar = match r.winner(active_box_chain, &["border", "border-top"]) {
                Some((prop, val)) if prop == "border-top" => val.trim() != "none",
                Some((prop, _)) if prop == "border" => false,
                _ => true,
            };
            let right_rule = r
                .value(tab_sel, "border-right")
                .and_then(|v| border(&v, r.theme.dark))
                .map(|b| b.color);
            let show_separator = !hidden("[data-region=\"tab\"]::after") && right_rule.is_none();
            let hover_pill = !hidden("[data-region=\"tab\"]::before");
            const TRACK: &str = "[data-region=\"tab-list\"]::before";
            let length = |chain: &[&str], prop: &str| r.value(chain, prop).and_then(|v| px(&v));
            let track = r
                .value(&[TRACK], "content")
                .filter(|c| c != "none")
                .map(|_| TabTrack {
                    overhang: ["left", "right"].map(|side| -length(&[TRACK], side).unwrap_or(0.0)),
                    height: length(&[TRACK], "height").unwrap_or(0.0),
                    radius: r.radius(&[TRACK]),
                    border: r.border(&[TRACK]),
                    fill: r.fill(&[TRACK]),
                });
            let pill_radius = r.var_px("radius-sm").unwrap_or(8.0);
            TabSeam {
                titlebar_height: r
                    .value(&["[data-region=\"titlebar\"]"], "height")
                    .and_then(|v| px(&v))
                    .unwrap_or(38.0),
                // Soft Cards scopes its height through the strip and list so
                // it outranks the compact sheet's tab height.
                tab_height: length(
                    &[tab_sel[0], "[data-region=\"tab-strip\"] [data-region=\"tab-list\"] [data-region=\"tab\"]"],
                    "height",
                )
                .unwrap_or(30.0),
                tab_margin_bottom: length(tab_sel, "margin-bottom").unwrap_or(0.0),
                control_height: length(&[CONTROL], "height").unwrap_or(30.0),
                track,
                hover_fill: r
                    .value(&[&format!("{inactive}:hover")], "background")
                    .and_then(|v| background(&v, r.theme.dark))
                    .map(|b| flatten(&b))
                    .filter(|c| c.3 > 0),
                strip_padding_left: r
                    .cascade
                    .get(&r.env, "[data-region=\"tab-strip\"]", "padding-left")
                    .and_then(|v| r.expand(&["[data-region=\"tab-strip\"]"], v))
                    .and_then(|v| px(&v)),
                strip_gap: length(&["[data-region=\"tab-strip\"]"], "gap").unwrap_or(1.0),
                list_gap: length(
                    &[
                        "[data-region=\"tab-list\"]",
                        "[data-region=\"tab-strip\"] [role=\"tablist\"]",
                    ],
                    "gap",
                )
                .unwrap_or(1.0),
                shade,
                titlebar,
                edge,
                // Registered with a 14px initial value (`floating-islands.css`
                // `@property`), which only a seam reads.
                surface_radius: if owns_window {
                    r.var_px("islands-surface-radius").unwrap_or(0.0)
                } else {
                    0.0
                },
                owns_window,
                lift: shadow_colour("tab-lift"),
                key: shadow_colour("tab-key"),
                tab_radius,
                hover_pill,
                pill_radius,
                bottom_radius,
                active_fill,
                active_border,
                active_top_width,
                active_shadows,
                active_accent_bar,
                right_rule,
                show_separator,
                fillets,
                inactive_text: r.value(&[inactive], "color").and_then(|v| r.color_of(&v)),
                base_row: r
                    .value(&["[data-region=\"titlebar\"]"], "padding-bottom")
                    .and_then(|v| px(&v))
                    .unwrap_or(0.0),
                pad: {
                    let p = r.padding(tab_sel, [0.0, 5.0, 0.0, 12.0]);
                    [p[3], p[1]]
                },
                active_semibold: r.semibold(active_sel),
            }
        };
        let preview_rule = r
            .value(
                &[
                    "[data-region=\"preview-body\"]",
                    "[data-region=\"preview-body\"]:not([data-fullscreen])",
                ],
                "border-left",
            )
            .and_then(|v| border(&v, r.theme.dark))
            .map(|b| b.color);
        let resize = {
            let len = |chain: &[&str]| r.value(chain, "--len").and_then(|v| px(&v));
            let colour = |t: &str| {
                r.value(&[t], "background")
                    .and_then(|v| r.color_of(&v))
                    .unwrap_or(Rgba(0, 0, 0, 0))
            };
            let grip = len(&[RESIZE_LINE]).map(|hot| Grip {
                girth: r
                    .value(&[RESIZE], "--girth")
                    .and_then(|v| px(&v))
                    .unwrap_or(3.0),
                len: hot,
                drag_len: len(&[RESIZE_LINE, RESIZE_DRAG]).unwrap_or(hot),
                at: r
                    .value(&[RESIZE], "--grip-at")
                    .and_then(|v| px(&v))
                    .unwrap_or(0.0),
            });
            ResizeHandle {
                outward: r
                    .value(&[RESIZE], "--resize-outward")
                    .and_then(|v| px(&v))
                    .unwrap_or(3.0),
                end_inset: r
                    .value(&[RESIZE_SIDE], "top")
                    .and_then(|v| px(&v))
                    .unwrap_or(0.0),
                rest: colour(RESIZE_LINE),
                hot: colour(RESIZE_HOT),
                dragging: colour(RESIZE_DRAG),
                rest_width: r.var_px("resize-line-width").unwrap_or(1.0),
                active_width: r.var_px("resize-active-width").unwrap_or(3.0),
                grip,
            }
        };
        let split_divider = {
            let colour = |chain: &[&str]| {
                r.value(chain, "background")
                    .and_then(|v| r.color_of(&v))
                    .unwrap_or(Rgba(0, 0, 0, 0))
            };
            let shown = |chain: &[&str]| r.value(chain, "display").as_deref() != Some("none");
            // A state's colour at that state's opacity.
            let grip_in = |chain: &[&str]| {
                let Rgba(red, g, b, a) = colour(chain);
                let opacity = r
                    .value(chain, "opacity")
                    .and_then(|v| layout_css::number(&v))
                    .map(|n| n.value())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                Rgba(red, g, b, (f32::from(a) * opacity).round() as u8)
            };
            let (girth, len, drag_len) = SPLIT_GRIP_SIZE;
            SplitDivider {
                line: shown(&[SPLIT_LINE]).then(|| colour(&[SPLIT_LINE])),
                hot: colour(&[SPLIT_LINE, SPLIT_LINE_HOT]),
                rest_width: r.var_px("resize-line-width").unwrap_or(1.0),
                active_width: r.var_px("resize-active-width").unwrap_or(3.0),
                grip: shown(&[SPLIT_GRIP]).then(|| SplitGrip {
                    rest: grip_in(&[SPLIT_GRIP]),
                    hot: grip_in(&[SPLIT_GRIP, SPLIT_GRIP_HOT, SPLIT_GRIP_HOT_ALL]),
                    dragging: grip_in(&[
                        SPLIT_GRIP,
                        SPLIT_GRIP_HOT,
                        SPLIT_GRIP_HOT_ALL,
                        SPLIT_GRIP_DRAG,
                    ]),
                    girth,
                    len,
                    drag_len,
                }),
            }
        };
        let row_height = if ctx.compact {
            r.var_px("layout-compact-row-height")
                .or_else(|| r.var_px("layout-row-height"))
        } else {
            r.var_px("layout-row-height")
        }
        .unwrap_or(32.0)
        .clamp(20.0, 64.0);
        let hoists_miller = def.base == Base::FloatingIslands;
        LayoutTokens {
            id: def.id.clone(),
            base: def.base,
            gap,
            pane_divider: if def.base == Base::FloatingIslands {
                8.0
            } else {
                6.0
            },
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
            miller_fill,
            hoists_miller,
            scm,
            scm_margin,
            terminal,
            terminal_margin,
            terminal_rule,
            status_bar,
            toolbar,
            address_bar,
            column_header,
            row_style,
            tab,
            preview_rule,
            resize,
            split_divider,
            row_height,
            chrome_mono,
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
            top_highlight: None,
            edge_fill: None,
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

    /// Floating Islands, Soft Cards and Hairline Ledger paint an opaque body
    /// or app root over both layers, so neither shows (nor runs). In
    /// Default the 60px backdrop blur dissolves the canvas. A layout with a
    /// translucent body and no blur shows the theme's animation.
    #[test]
    fn the_layout_decides_which_backdrop_layers_show() {
        for layout in [FLOATING_ISLANDS_ID, "soft-cards", "hairline-ledger"] {
            for theme in ["aurora", "hacker"] {
                let t = backdrop_tokens(layout, theme, CTX, WALLPAPER);
                assert!(!t.backdrop.shown(), "{layout} {theme}: {:?}", t.backdrop);
                assert_eq!(t.app, tokens(layout, theme, CTX).app, "{layout}: as before");
            }
        }
        let default = backdrop_tokens(DEFAULT_ID, "aurora", CTX, WALLPAPER);
        assert_eq!(default.backdrop.animation, None);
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
        // The structural sidebar is a heavier, different material from the
        // content islands.
        assert_ne!(t.sidebar.fill, t.panes.fill);
        assert_eq!(t.sidebar.radius, 14.0);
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
            })
        );
        // The terminal counter-zooms (#419): its outline and shadows stay
        // their CSS size, its radius keeps the zoom.
        let z = t.terminal.counter_zoomed(1.4);
        assert!((z.border.unwrap().width * 1.4 - 1.0).abs() < 1e-5);
        assert!((z.shadows[1].blur * 1.4 - t.terminal.shadows[1].blur).abs() < 1e-5);
        assert_eq!(z.radius, 14.0);
    }

    /// The maintainer's pick 2026-12-20 (option A of the mocks): in a split
    /// the active pane wears a soft ring, a 45% accent edge with a faint 3px
    /// accent halo outside it, and both panes round their corners by 8px,
    /// instead of a hard full-accent rectangle.
    #[test]
    fn a_split_pane_is_lit_by_a_soft_ring() {
        let themes = ThemeCatalog::default();
        let theme = themes.tokens("dark", false);
        let t = tokens(DEFAULT_ID, "dark", CTX);
        let (lit, rest) = (&t.split_active, &t.split_pane);
        assert_eq!((lit.radius, rest.radius), (8.0, 8.0));
        let edge = lit.border.expect("an active edge").color;
        assert_eq!(edge, theme.accent.mix_transparent(45.0));
        let halo = lit
            .shadows
            .iter()
            .find(|s| s.spread == 3.0 && s.blur == 0.0 && !s.inset)
            .expect("a 3px halo");
        assert_eq!(halo.color, theme.accent.mix_transparent(8.0));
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
        // Hairline Ledger keeps the terminal's top rule, in its hairline.
        let ledger = tokens("hairline-ledger", "light", CTX);
        assert!(ledger.terminal_rule.is_some());
        assert_eq!(ledger.terminal.border, None);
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
        // Soft Cards' gap is the window tint, less than its cards; on an
        // opaque window every surface stays opaque.
        let a = |c: Rgba| c.3 as f32 / 255.0;
        let hide = |app: Rgba, surface: Rgba| 1.0 - (1.0 - a(app)) * (1.0 - a(surface));
        for id in ["soft-cards", "hairline-ledger"] {
            for theme in ["dark", "light"] {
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
                if id == "soft-cards" {
                    let gap = a(t.app.color);
                    assert!(
                        gap > 0.1 && gap < hide(t.app.color, t.panes.fill) - 0.05,
                        "{theme} gap {gap}"
                    );
                } else {
                    assert_eq!(
                        t.app.color.3, 0,
                        "the Ledger's body paints nothing ({theme})"
                    );
                }
                let opaque = tokens(id, theme, CTX);
                assert_eq!(
                    (opaque.panes.fill.3, opaque.sidebar.fill.3),
                    (255, 255),
                    "{id} {theme} opaque"
                );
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
        for (pct, want_island, want_sidebar) in [
            (20, 0.20, 0.176),
            (55, 0.545, 0.48),
            (81, 0.808, 0.712),
            (100, 1.0, 1.0),
        ] {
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
            let got_sidebar = total_alpha(&t, t.sidebar.fill);
            assert!(
                (got_island - want_island).abs() <= 0.015,
                "dark {pct}% island alpha {got_island:.3} vs {want_island}"
            );
            assert!(
                (got_sidebar - want_sidebar).abs() <= 0.015,
                "dark {pct}% sidebar alpha {got_sidebar:.3} vs {want_sidebar}"
            );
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
        // A layout tunes its compact sizes: Soft Cards' 24px track keeps it
        // 6px below the 30px bar's top, its tabs 3px inside it (headless
        // WebKit, DEVSYNC-7: bar 30, track y6 h24, tabs y9 h18).
        let soft = tokens("soft-cards", "light", Context::opaque(true, 1.0, true));
        assert_eq!(
            (soft.tab.titlebar_height, soft.tab.tab_height),
            (30.0, 18.0)
        );
        assert_eq!(soft.tab.track.map(|t| t.height), Some(24.0));
        assert_eq!(soft.tab.control_height, 24.0);
    }

    /// `hairline-ledger.css`: square, ruled, monospaced chrome; a selected
    /// Details row inverts, List and Tiles entries are ruled instead.
    #[test]
    fn hairline_ledger_restyles_its_components() {
        let themes = ThemeCatalog::default();
        let theme = themes.tokens("light", false);
        let t = tokens("hairline-ledger", "light", CTX);
        let hairline = theme.text_primary.mix_transparent(16.0);
        assert!(t.chrome_mono && t.status_bar.mono && t.address_bar.mono);
        assert!(t.sidebar_style.mono && t.column_header.mono);
        // PIX-3(l): `--ledger-mono`'s families, walked as WebKit does
        // (GPUI's own mono stood in: Liberation Mono's Bold for semibold).
        assert_eq!(
            t.mono_stack,
            [
                "IBM Plex Mono",
                "JetBrains Mono",
                "SF Mono",
                "Menlo",
                "Consolas"
            ]
        );
        // The strip and its tablist close their 1px gaps (headless WebKit:
        // tabs at 0/220/440, New tab at 664, `tabfade-notes.md`).
        assert_eq!((t.tab.strip_gap, t.tab.list_gap), (0.0, 0.0));
        for other in [DEFAULT_ID, FLOATING_ISLANDS_ID, "soft-cards"] {
            let o = tokens(other, "light", CTX).tab;
            assert_eq!((o.strip_gap, o.list_gap), (1.0, 1.0), "{other}");
        }
        // Inactive tabs pad 16/8; the active title is medium, not semibold.
        assert_eq!(t.tab.pad, [16.0, 8.0]);
        assert!(!t.tab.active_semibold);
        // Tabs: 34px, square, flat, ruled on the right, no accent bar.
        assert_eq!(
            (t.tab.tab_height, t.tab.tab_radius, t.tab.bottom_radius),
            (34.0, 0.0, 0.0)
        );
        assert!(!t.tab.active_accent_bar && !t.tab.fillets && !t.tab.show_separator);
        assert_eq!(t.tab.right_rule, Some(hairline));
        assert_eq!(t.tab.strip_padding_left, Some(0.0));
        // Sidebar: dense square items with colour markers.
        let side = &t.sidebar_style;
        assert!(side.square_markers && !side.section_bold);
        assert_eq!(
            (
                side.item_min_height,
                side.item_pad_x,
                side.item_pad_y,
                side.item_radius
            ),
            (26.0, 14.0, 0.0, 0.0)
        );
        assert_eq!(
            (
                side.section_pad_top,
                side.section_pad_bottom,
                side.section_pad_x
            ),
            (12.0, 4.0, 14.0)
        );
        // Toolbar and address bar: one ruled line.
        assert_eq!(
            (t.toolbar.height, t.toolbar.pad_x, t.toolbar.pad_y),
            (36.0, 14.0, 0.0)
        );
        assert_eq!(
            (t.toolbar.button_size, t.toolbar.button_radius),
            (24.0, 0.0)
        );
        assert_eq!(t.toolbar.button_border.map(|b| b.color), Some(hairline));
        let ab = &t.address_bar;
        assert_eq!(
            (ab.height, ab.radius, ab.pad_x, ab.crumb_radius),
            (24.0, 0.0, 4.0, 0.0)
        );
        assert_eq!(ab.border.map(|b| b.color), Some(hairline));
        assert_eq!(ab.fill, Some(theme.background));
        // Column header and rows.
        let h = &t.column_header;
        assert_eq!((h.min_height, h.pad_y, h.bold), (28.0, 0.0, false));
        let rows = &t.row_style;
        assert_eq!(rows.radius, 0.0);
        assert_eq!(rows.rule, Some(theme.text_primary.mix_transparent(6.0)));
        assert!(rows.cell_mono);
        assert_eq!(rows.cell_font_size, 12.0);
        assert_eq!(t.row_height, 28.0);
        let d = &rows.details_selected;
        assert_eq!(
            (d.bg, d.fg, d.bar),
            (Some(theme.text_primary), Some(theme.background), false)
        );
        let o = &rows.other_selected;
        assert_eq!(o.ring, Some(theme.accent));
        assert_eq!(o.bg, Some(theme.accent.mix_transparent(14.0)));
        assert!(!o.bar);
        // Status bar: one ruled monospaced line.
        assert_eq!((t.status_bar.height, t.status_bar.pad_x), (24.0, 14.0));
    }

    /// `soft-cards.css`: quiet rounded cards; the tabs are one segmented
    /// control on the backdrop (#2137); selection is an accent wash with a
    /// thin ring.
    #[test]
    fn soft_cards_restyles_its_components() {
        let themes = ThemeCatalog::default();
        let theme = themes.tokens("dark", false);
        let t = tokens("soft-cards", "dark", CTX);
        assert!(!t.chrome_mono && t.mono_stack.is_empty());
        assert_eq!(t.tab.pad, [12.0, 5.0]);
        assert!(t.tab.active_semibold);
        // The cards are painted by children inside their borders.
        assert!(t.sidebar.edge_fill.is_some() && t.panes.edge_fill.is_some());
        let fi = tokens(FLOATING_ISLANDS_ID, "dark", CTX);
        assert_eq!((fi.sidebar.edge_fill, fi.panes.edge_fill), (None, None));
        // The segmented control (headless WebKit, DEVSYNC-7, at 100%: bar
        // 34; track x6 y6, 28 tall, 8px corners, 1px border, 3px past the
        // tabs at each end; tabs y9, 22 tall, 5px corners, the first at x9).
        assert_eq!((t.tab.titlebar_height, t.tab.tab_height), (34.0, 22.0));
        assert_eq!(t.tab.tab_margin_bottom, 3.0);
        assert_eq!((t.tab.tab_radius, t.tab.bottom_radius), (5.0, 5.0));
        let track = t.tab.track.clone().expect("the tab list's ::before track");
        assert_eq!(
            (track.overhang, track.height, track.radius),
            ([3.0, 3.0], 28.0, 8.0)
        );
        let edge = theme.text_primary.mix_transparent(10.0);
        assert_eq!(
            track.border,
            Some(Stroke {
                width: 1.0,
                color: edge
            })
        );
        // `--soft-cards-track`: 5% of the text colour on dark themes, and an
        // inactive tab's hover wash 6%.
        assert_eq!(track.fill, theme.text_primary.mix_transparent(5.0));
        assert_eq!(
            t.tab.hover_fill,
            Some(theme.text_primary.mix_transparent(6.0))
        );
        // `.control-btn` keeps 30px whatever the tab's height.
        assert_eq!(t.tab.control_height, 30.0);
        for other in [DEFAULT_ID, FLOATING_ISLANDS_ID, "hairline-ledger"] {
            let o = tokens(other, "dark", CTX).tab;
            assert_eq!(
                (o.track, o.hover_fill, o.tab_margin_bottom, o.control_height),
                (None, None, 0.0, 30.0),
                "{other}"
            );
        }
        assert_eq!(t.tab.active_top_width, Some(2.0), ".tab.active's 2px top");
        assert_eq!((t.tab.hover_pill, t.tab.pill_radius), (true, 8.0));
        let ledger = tokens("hairline-ledger", "dark", CTX);
        assert!(!ledger.tab.hover_pill, "the ledger hides ::before");
        for other in [DEFAULT_ID, FLOATING_ISLANDS_ID, "hairline-ledger"] {
            assert_eq!(
                tokens(other, "dark", CTX).tab.active_top_width,
                None,
                "{other}"
            );
        }
        assert!(!t.tab.active_accent_bar && !t.tab.fillets);
        assert!(t.tab.active_fill.is_some());
        assert_eq!(t.tab.active_border.map(|b| b.color), Some(edge));
        // The gap plus the track's padding: the track, not the first tab,
        // lines up with the sidebar card.
        assert_eq!(t.tab.strip_padding_left, Some(9.0));
        assert_eq!(t.tab.surface_radius, 0.0);
        // The cards' top catch-light (dark themes only).
        let catch = Some(Rgba(255, 255, 255, 13));
        assert_eq!(t.sidebar.top_highlight, catch);
        assert_eq!(t.panes.top_highlight, catch);
        assert_eq!(t.split_pane.top_highlight, catch);
        assert_eq!(
            tokens("soft-cards", "light", CTX).sidebar.top_highlight,
            None
        );
        // Controls: 4px rows and sidebar items, a 5px field, and 5px
        // crumbs (the toolbar's button rule outranks `--breadcrumb-radius`).
        assert_eq!(t.sidebar_style.item_radius, 4.0);
        assert_eq!(
            (t.address_bar.radius, t.address_bar.crumb_radius),
            (5.0, 5.0)
        );
        assert_eq!(t.toolbar.button_radius, 5.0);
        let rows = &t.row_style;
        assert_eq!((rows.radius, rows.inset), (4.0, 3.0));
        for sel in [&rows.details_selected, &rows.other_selected] {
            assert_eq!(sel.bg, Some(theme.accent.mix_transparent(16.0)));
            assert_eq!(sel.hover_bg, Some(theme.accent.mix_transparent(22.0)));
            assert_eq!(sel.ring, Some(theme.accent.mix_transparent(55.0)));
            assert!(!sel.bar);
        }
        // The source control card, inset in the pane.
        assert!(t.scm.is_island());
        assert_eq!(t.scm_margin, [6.0, 0.0, 6.0, 6.0]);
        // Default keeps the accent bar, Default rows and its plain panel.
        assert!(!t.hoists_miller, "Soft Cards' arrangement is flat");
        let fi = tokens(FLOATING_ISLANDS_ID, "dark", CTX);
        assert!(fi.hoists_miller);
        assert!(fi.miller.is_island(), "{:?}", fi.miller);
        assert_eq!((fi.miller.radius, fi.miller.border), (14.0, None));
        assert!(!fi.miller.shadows.is_empty());
        assert_eq!(tokens(FLOATING_ISLANDS_ID, "dark", CTX).miller_fill.3, 0);
        assert!(
            tokens(DEFAULT_ID, "dark", CTX).miller_fill.3 > 0,
            "--miller-bg"
        );
        let d = tokens(DEFAULT_ID, "dark", CTX);
        assert!(d.tab.active_accent_bar && d.row_style.details_selected.bar);
        assert_eq!((d.row_style.radius, d.row_style.inset), (8.0, 0.0));
        assert!(!d.scm.is_island() && d.sidebar.top_highlight.is_none());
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
        let ledger = tokens_premium("hairline-ledger", "light", true).address_bar;
        assert_eq!(ledger.crumb_radius, 0.0);
        assert_eq!(ledger.crumb_bg, Some(Rgba(0, 102, 204, 13)));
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
    /// Hairline Ledger's `box-shadow: none` removes it.
    #[test]
    fn the_address_bar_keeps_its_inset_highlight_unless_a_layout_drops_it() {
        let light = tokens_premium(DEFAULT_ID, "light", true).address_bar;
        assert_eq!(light.highlight, Some(Rgba(255, 255, 255, 128)));
        let dark = tokens_premium(DEFAULT_ID, "dark", true).address_bar;
        assert_eq!(dark.highlight, Some(Rgba(255, 255, 255, 10)));
        let ledger = tokens_premium("hairline-ledger", "light", true).address_bar;
        assert_eq!(ledger.highlight, None);
    }
}
