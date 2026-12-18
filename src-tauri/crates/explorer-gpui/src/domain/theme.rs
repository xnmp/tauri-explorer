//! Typed theme tokens (Stage C decision 1: `ThemeTokens` replace CSS
//! variables), resolved from the WebView's own theme stylesheets
//! (`domain::theme_css`): the bundled `src/lib/themes/*.css`, embedded at
//! build time and parsed at load time, plus user themes. [`LIGHT`] and
//! [`DARK`] are the "light" and "dark" themes with Premium off; a theme that
//! leaves a variable unset takes it from the one matching its scheme.

/// RGBA colour, 0..=255 per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

use std::collections::HashMap;

use crate::domain::theme_css::{self, Sheet, ThemeDef};

impl Rgba {
    pub const fn hex(rgb: u32) -> Self {
        Rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
    }

    pub const fn with_alpha(rgb: u32, alpha: f32) -> Self {
        let a = (alpha * 255.0 + 0.5) as u8;
        Rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, a)
    }

    /// `#rrggbb` parser; `None` for malformed input.
    pub fn parse(hex: &str) -> Option<Self> {
        let digits = hex.strip_prefix('#')?;
        (digits.len() == 6).then_some(())?;
        u32::from_str_radix(digits, 16).ok().map(Self::hex)
    }

    /// `color-mix(in srgb, self p%, transparent)`.
    pub fn mix_transparent(self, percent: f32) -> Self {
        Rgba(
            self.0,
            self.1,
            self.2,
            ((self.3 as f32) * percent / 100.0).round() as u8,
        )
    }

    /// `color-mix(in srgb, self p%, other)` for opaque colours.
    pub fn mix(self, other: Rgba, percent: f32) -> Rgba {
        let w = (percent / 100.0).clamp(0.0, 1.0);
        let ch = |a: u8, b: u8| (a as f32 * w + b as f32 * (1.0 - w)).round() as u8;
        Rgba(
            ch(self.0, other.0),
            ch(self.1, other.1),
            ch(self.2, other.2),
            ch(self.3, other.3),
        )
    }

    /// Composites `self` over an opaque `base`.
    pub fn over(self, base: Rgba) -> Rgba {
        let a = self.3 as f32 / 255.0;
        let ch = |f: u8, b: u8| (f as f32 * a + b as f32 * (1.0 - a)).round() as u8;
        Rgba(
            ch(self.0, base.0),
            ch(self.1, base.1),
            ch(self.2, base.2),
            255,
        )
    }

    /// WCAG 2.1 relative luminance.
    pub fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = c as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }

    /// WCAG contrast ratio between two opaque colours.
    pub fn contrast(self, other: Rgba) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

/// One layer of a CSS `box-shadow`, in whole CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowLayer {
    pub x: i32,
    pub y: i32,
    pub blur: i32,
    pub spread: i32,
    pub color: Rgba,
    pub inset: bool,
}

impl ShadowLayer {
    /// `0 <y>px <blur>px <color>`.
    pub const fn drop(y: i32, blur: i32, color: Rgba) -> ShadowLayer {
        ShadowLayer {
            x: 0,
            y,
            blur,
            spread: 0,
            color,
            inset: false,
        }
    }
}

/// A `box-shadow` of up to two layers (every bundled theme's
/// `--shadow-dialog` has one or two); `none` has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shadows(pub [Option<ShadowLayer>; 2]);

impl Shadows {
    pub const fn pair(a: ShadowLayer, b: ShadowLayer) -> Shadows {
        Shadows([Some(a), Some(b)])
    }

    pub fn layers(&self) -> impl Iterator<Item = &ShadowLayer> {
        self.0.iter().flatten()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeTokens {
    pub dark: bool,
    pub accent: Rgba,
    /// `--accent-light`: Markdown preview headings.
    pub accent_light: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub text_on_accent: Rgba,
    pub background: Rgba,
    /// Panes and title bar.
    pub card: Rgba,
    /// Sidebar, status bar, navigation bar.
    pub card_secondary: Rgba,
    /// Menus and dialogs.
    pub acrylic: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub divider: Rgba,
    pub control_stroke: Rgba,
    /// `--control-stroke-secondary`: the 2px bottom edge of a dialog's
    /// text field at rest (`modal.css` `.form-field input`).
    pub control_stroke_secondary: Rgba,
    /// `--control-fill`: inputs, selects, buttons and switches at rest.
    pub control_fill: Rgba,
    /// `--control-fill-secondary`: the same controls hovered.
    pub control_fill_secondary: Rgba,
    /// `--surface-stroke`: the outline of dialogs and cards.
    pub surface_stroke: Rgba,
    /// `--surface-stroke-flyout`: the outline of a `.modal-card` dialog
    /// (`modal.css`) and of menus.
    pub surface_stroke_flyout: Rgba,
    /// `--control-fill-tertiary`: a secondary dialog button pressed.
    pub control_fill_tertiary: Rgba,
    /// `--accent-dark`: a primary dialog button hovered.
    pub accent_dark: Rgba,
    /// `--shadow-dialog`: a dialog card's shadow.
    pub shadow_dialog: Shadows,
    pub critical: Rgba,
    pub success: Rgba,
    pub caution: Rgba,
    pub folder: Rgba,
    /// `--icon-git-badge`: a repository folder's colour. The bundled
    /// themes set it to their accent; a theme that leaves it unset gets
    /// `FolderIcon.svelte`'s fallback, Git red `#f05033`.
    pub git_badge: Rgba,
    /// `--icon-git-badge-glyph`: the branch glyph knocked out of a
    /// repository folder (`FolderDecoration.svelte`'s filled ink). No
    /// bundled theme sets it, so it is `--background-solid` unless a theme
    /// overrides it.
    pub git_badge_glyph: Rgba,
    /// `--system-*-text` and `--accent-text`: a status colour's text shade
    /// where a theme sets one, else the status colour itself.
    pub status_text: StatusText,
    /// `--address-bar-bg` / `-stroke` and their hover values: the address
    /// field's pill.
    pub address_bar: Rgba,
    pub address_bar_stroke: Rgba,
    pub address_bar_hover: Rgba,
    pub address_bar_stroke_hover: Rgba,
    /// `--focus-stroke-outer`: the keyboard focus ring (a file row's 2px
    /// outline, #797).
    pub focus_stroke: Rgba,
    /// File-list Git status colours (`--git-*`, `themes/git-status.css`).
    pub git: GitColors,
    /// The icon packs' paint and the theme's suggested pack.
    pub icons: crate::domain::file_icons::IconColors,
}

/// The text shades of the status colours (`var(--system-caution-text,
/// var(--system-caution))` and friends), which the SCM panel's letters
/// mix with the text colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusText {
    pub critical: Rgba,
    pub success: Rgba,
    pub caution: Rgba,
    pub accent: Rgba,
}

/// Tinted names and status chips (#1852). Ignored entries use
/// `text_secondary`; copies share the rename colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitColors {
    pub modified: Rgba,
    pub added: Rgba,
    pub untracked: Rgba,
    pub deleted: Rgba,
    pub conflicted: Rgba,
    pub renamed: Rgba,
    pub typechange: Rgba,
}

impl ThemeTokens {
    /// The colour of a Git status tone.
    pub fn git_color(&self, tone: crate::domain::git::Tone) -> Rgba {
        use crate::domain::git::Tone;
        match tone {
            Tone::Modified => self.git.modified,
            Tone::Added => self.git.added,
            Tone::Untracked => self.git.untracked,
            Tone::Deleted => self.git.deleted,
            Tone::Conflicted => self.git.conflicted,
            Tone::Renamed | Tone::Copied => self.git.renamed,
            Tone::TypeChange => self.git.typechange,
            Tone::Ignored => self.text_secondary,
        }
    }

    /// The title row's strip shade (`--default-strip-shade`, `default.css`)
    /// composited over the pane colour, which the active tab is cut out of.
    /// Light: `text-primary` 75% mixed with the accent, at 10%; dark: black
    /// at 40%.
    pub fn tab_strip_shade(&self) -> Rgba {
        let pane = self.card.over(self.background);
        if self.dark {
            Rgba(0, 0, 0, 102).over(pane)
        } else {
            let mix = |p: u8, a: u8| ((p as f32) * 0.75 + (a as f32) * 0.25).round() as u8;
            let tint = Rgba(
                mix(self.text_primary.0, self.accent.0),
                mix(self.text_primary.1, self.accent.1),
                mix(self.text_primary.2, self.accent.2),
                26,
            );
            tint.over(pane)
        }
    }

    /// `--default-tab-edge` (`default.css`): the tab outline and the strip's
    /// base line, the theme's ink at 10%.
    pub fn default_tab_edge(&self) -> Rgba {
        self.text_primary.mix_transparent(10.0)
    }

    /// Selected row fill: accent at 8%.
    pub fn selection(&self) -> Rgba {
        self.accent.mix_transparent(8.0)
    }
}

/// The thin pill scrollbar (`+page.svelte`'s `::-webkit-scrollbar*`, spec
/// § 12): an 8px gutter whose thumb is a pill inside a transparent border.
/// At rest the border is 3px (a 2px thumb) in `--text-tertiary` at 55%; on
/// the thumb, 1px (6px) in the accent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollbarSpec {
    pub gutter: f32,
    pub rest_width: f32,
    pub rest_color: Rgba,
    /// `:hover::-webkit-scrollbar-thumb` (the pointer anywhere over the
    /// scroller, `+page.svelte`): a 2px border (a 4px thumb) in the accent
    /// at 60%.
    pub scroller_width: f32,
    pub scroller_color: Rgba,
    pub hover_width: f32,
    pub hover_color: Rgba,
}

impl ThemeTokens {
    pub fn scrollbar(&self) -> ScrollbarSpec {
        ScrollbarSpec {
            gutter: 8.0,
            rest_width: 8.0 - 2.0 * 3.0,
            rest_color: self.text_tertiary.mix_transparent(55.0),
            scroller_width: 8.0 - 2.0 * 2.0,
            scroller_color: self.accent.mix_transparent(60.0),
            hover_width: 8.0 - 2.0 * 1.0,
            hover_color: self.accent,
        }
    }
}

pub const LIGHT: ThemeTokens = ThemeTokens {
    dark: false,
    accent: Rgba::hex(0x0066cc),
    accent_light: Rgba::hex(0x60cdff),
    text_primary: Rgba::hex(0x1d1d1f),
    text_secondary: Rgba::hex(0x5d5d5d),
    text_tertiary: Rgba::hex(0x6b6b6f),
    text_on_accent: Rgba::hex(0xffffff),
    background: Rgba::hex(0xf5f5f7),
    card: Rgba::with_alpha(0xffffff, 0.72),
    card_secondary: Rgba::with_alpha(0xf9f9fb, 0.55),
    acrylic: Rgba::with_alpha(0xffffff, 0.72),
    hover: Rgba::with_alpha(0x000000, 0.035),
    pressed: Rgba::with_alpha(0x000000, 0.022),
    divider: Rgba::with_alpha(0x000000, 0.06),
    control_stroke: Rgba::with_alpha(0x000000, 0.05),
    control_stroke_secondary: Rgba::with_alpha(0x000000, 0.14),
    control_fill: Rgba::with_alpha(0xffffff, 0.7),
    control_fill_secondary: Rgba::with_alpha(0xf9f9f9, 0.5),
    surface_stroke: Rgba::with_alpha(0x000000, 0.05),
    surface_stroke_flyout: Rgba::with_alpha(0x000000, 0.03),
    control_fill_tertiary: Rgba::with_alpha(0xf9f9f9, 0.3),
    accent_dark: Rgba::hex(0x004a94),
    shadow_dialog: Shadows::pair(
        ShadowLayer::drop(32, 64, Rgba::with_alpha(0x000000, 0.18)),
        ShadowLayer::drop(4, 24, Rgba::with_alpha(0x000000, 0.1)),
    ),
    critical: Rgba::hex(0xc42b1c),
    success: Rgba::hex(0x0f7b0f),
    caution: Rgba::hex(0x9d5d00),
    folder: Rgba::hex(0xe8a800),
    git_badge: Rgba::hex(0x0066cc),
    git_badge_glyph: Rgba::hex(0xf5f5f7),
    status_text: StatusText {
        critical: Rgba::hex(0xc42b1c),
        success: Rgba::hex(0x0f7b0f),
        caution: Rgba::hex(0x9d5d00),
        accent: Rgba::hex(0x0066cc),
    },
    address_bar: Rgba::with_alpha(0x000000, 0.04),
    address_bar_stroke: Rgba::with_alpha(0x000000, 0.12),
    address_bar_hover: Rgba::with_alpha(0x000000, 0.06),
    address_bar_stroke_hover: Rgba::with_alpha(0x000000, 0.18),
    focus_stroke: Rgba::hex(0x000000),
    git: GitColors {
        modified: Rgba::hex(0x985405),
        added: Rgba::hex(0x13773a),
        untracked: Rgba::hex(0x13773a),
        deleted: Rgba::hex(0xb91c1c),
        conflicted: Rgba::hex(0xb91c1c),
        renamed: Rgba::hex(0x1d4ed8),
        typechange: Rgba::hex(0x7e22ce),
    },
    icons: crate::domain::file_icons::IconColors::UNSET,
};

pub const DARK: ThemeTokens = ThemeTokens {
    dark: true,
    accent: Rgba::hex(0x4cc2f4),
    accent_light: Rgba::hex(0x98ecff),
    text_primary: Rgba::hex(0xe8e8ed),
    text_secondary: Rgba::hex(0xafafb4),
    text_tertiary: Rgba::hex(0x9f9fa2),
    text_on_accent: Rgba::hex(0x000000),
    background: Rgba::hex(0x1c1c1e),
    card: Rgba::with_alpha(0x2c2c2e, 0.6),
    card_secondary: Rgba::with_alpha(0x262628, 0.5),
    acrylic: Rgba::with_alpha(0x262628, 0.92),
    hover: Rgba::with_alpha(0xffffff, 0.07),
    pressed: Rgba::with_alpha(0xffffff, 0.04),
    divider: Rgba::with_alpha(0xffffff, 0.06),
    control_stroke: Rgba::with_alpha(0xffffff, 0.10),
    control_stroke_secondary: Rgba::with_alpha(0xffffff, 0.08),
    control_fill: Rgba::with_alpha(0xffffff, 0.07),
    control_fill_secondary: Rgba::with_alpha(0xffffff, 0.09),
    surface_stroke: Rgba::with_alpha(0xffffff, 0.08),
    surface_stroke_flyout: Rgba::with_alpha(0xffffff, 0.1),
    control_fill_tertiary: Rgba::with_alpha(0xffffff, 0.04),
    accent_dark: Rgba::hex(0x0078d4),
    shadow_dialog: Shadows::pair(
        ShadowLayer::drop(32, 64, Rgba::with_alpha(0x000000, 0.6)),
        ShadowLayer::drop(4, 24, Rgba::with_alpha(0x000000, 0.35)),
    ),
    critical: Rgba::hex(0xff6b6b),
    success: Rgba::hex(0x69db7c),
    caution: Rgba::hex(0xffd43b),
    folder: Rgba::hex(0xffc83d),
    git_badge: Rgba::hex(0x4cc2f4),
    git_badge_glyph: Rgba::hex(0x1c1c1e),
    status_text: StatusText {
        critical: Rgba::hex(0xff6b6b),
        success: Rgba::hex(0x69db7c),
        caution: Rgba::hex(0xffd43b),
        accent: Rgba::hex(0x4cc2f4),
    },
    address_bar: Rgba::with_alpha(0xffffff, 0.12),
    address_bar_stroke: Rgba::with_alpha(0xffffff, 0.18),
    address_bar_hover: Rgba::with_alpha(0xffffff, 0.16),
    address_bar_stroke_hover: Rgba::with_alpha(0xffffff, 0.24),
    focus_stroke: Rgba::hex(0xffffff),
    git: GitColors {
        modified: Rgba::hex(0xe5b54a),
        added: Rgba::hex(0x4ade80),
        untracked: Rgba::hex(0x4ade80),
        deleted: Rgba::hex(0xf87171),
        conflicted: Rgba::hex(0xf87171),
        renamed: Rgba::hex(0x60a5fa),
        typechange: Rgba::hex(0xc084fc),
    },
    icons: crate::domain::file_icons::IconColors::UNSET,
};

/// The bundled theme stylesheets (`src/lib/themes/index.css` order),
/// embedded at build time. `git-status.css` holds `:root` defaults.
/// `bundled_stylesheets_are_all_embedded` fails when a theme is added there
/// and not here.
pub const BUILTIN_CSS: &[(&str, &str)] = &[
    (
        "git-status.css",
        include_str!("../../../../../src/lib/themes/git-status.css"),
    ),
    (
        "light.css",
        include_str!("../../../../../src/lib/themes/light.css"),
    ),
    (
        "dark.css",
        include_str!("../../../../../src/lib/themes/dark.css"),
    ),
    (
        "solarized-light.css",
        include_str!("../../../../../src/lib/themes/solarized-light.css"),
    ),
    (
        "ocean-blue.css",
        include_str!("../../../../../src/lib/themes/ocean-blue.css"),
    ),
    (
        "hacker.css",
        include_str!("../../../../../src/lib/themes/hacker.css"),
    ),
    (
        "desert.css",
        include_str!("../../../../../src/lib/themes/desert.css"),
    ),
    (
        "aurora.css",
        include_str!("../../../../../src/lib/themes/aurora.css"),
    ),
    (
        "horizon.css",
        include_str!("../../../../../src/lib/themes/horizon.css"),
    ),
    (
        "tahoe.css",
        include_str!("../../../../../src/lib/themes/tahoe.css"),
    ),
    (
        "catppuccin.css",
        include_str!("../../../../../src/lib/themes/catppuccin.css"),
    ),
    (
        "nord.css",
        include_str!("../../../../../src/lib/themes/nord.css"),
    ),
    (
        "gruvbox.css",
        include_str!("../../../../../src/lib/themes/gruvbox.css"),
    ),
];

/// The themes the app can draw: the bundled ones, then user themes
/// (`<config>/themes/*.css`, in file-name order), deduplicated by id with
/// the last definition winning (#585) and sorted by order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeCatalog {
    themes: Vec<ThemeDef>,
    root: HashMap<String, String>,
}

impl Default for ThemeCatalog {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl ThemeCatalog {
    /// `user`: `(file name, css)` pairs as the platform lists them.
    pub fn new(user: &[(String, String)]) -> Self {
        let sheets: Vec<Sheet> = BUILTIN_CSS
            .iter()
            .map(|(_, css)| theme_css::parse(css))
            .chain(user.iter().map(|(_, css)| theme_css::parse(css)))
            .collect();
        let (themes, root) = theme_css::merge(&sheets);
        Self { themes, root }
    }

    pub fn themes(&self) -> &[ThemeDef] {
        &self.themes
    }

    /// `resolveThemeId`: the theme `requested` draws (`system` follows the
    /// OS appearance), the first theme for an unknown id.
    pub fn resolve(&self, requested: &str, system_dark: bool) -> &ThemeDef {
        let id = match requested {
            "system" if system_dark => "dark",
            "system" => "light",
            id => id,
        };
        self.themes
            .iter()
            .find(|t| t.id == id)
            .or_else(|| self.themes.first())
            .expect("the bundled themes are never empty")
    }

    /// The tokens `requested` draws with (Premium Theme Effects off).
    pub fn tokens(&self, requested: &str, system_dark: bool) -> ThemeTokens {
        self.tokens_for(requested, system_dark, false)
    }

    /// The tokens `requested` draws with, Premium Theme Effects `premium`.
    pub fn tokens_for(&self, requested: &str, system_dark: bool, premium: bool) -> ThemeTokens {
        let def = self.resolve(requested, system_dark);
        ThemeTokens::from_vars(def, def.vars_for(premium), &self.root)
    }

    /// A theme's own `--<name>` colour, if it sets one (the terminal's
    /// `--terminal-*` pins).
    pub fn var_color(&self, def: &ThemeDef, name: &str) -> Option<Rgba> {
        let raw = def.vars.get(name)?;
        theme_css::color(raw, &|n| self.lookup(def, n), def.dark)
    }

    /// A theme variable's raw value: the theme's own, else the bundled
    /// `:root` defaults (layouts resolve against it, `domain::layout`).
    pub fn lookup(&self, def: &ThemeDef, name: &str) -> Option<String> {
        self.lookup_for(def, name, false)
    }

    /// [`Self::lookup`] with Premium Theme Effects `premium`.
    pub fn lookup_for(&self, def: &ThemeDef, name: &str, premium: bool) -> Option<String> {
        let value = def
            .vars_for(premium)
            .get(name)
            .or_else(|| self.root.get(name))?;
        if value.trim().eq_ignore_ascii_case("initial") {
            return None;
        }
        Some(value.clone())
    }
}

/// The typeface a theme's `--font-family` asks the UI to draw in
/// (`hacker.css` sets a monospace stack; every other theme leaves the
/// bundled Inter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiFont {
    /// The theme sets no font, or none of its families is installed and it
    /// names no monospace fallback.
    Default,
    /// The first installed family of the stack.
    Named(String),
    /// None of the named families is installed but the stack ends in CSS's
    /// generic `monospace`.
    Monospace,
}

/// Walks a `--font-family` list as WebKit does: the first installed family,
/// else the generic `monospace` if the list names it.
pub fn ui_font(value: Option<&str>, installed: impl Fn(&str) -> bool) -> UiFont {
    let Some(value) = value else {
        return UiFont::Default;
    };
    if let Some(name) = crate::domain::layout::font_stack(value)
        .into_iter()
        .find(|f| installed(f))
    {
        return UiFont::Named(name);
    }
    if value
        .split(',')
        .any(|f| f.trim().eq_ignore_ascii_case("monospace"))
    {
        UiFont::Monospace
    } else {
        UiFont::Default
    }
}

impl ThemeTokens {
    /// Resolves a theme's variables; any it leaves unset or unparseable
    /// (a gradient) come from [`LIGHT`] or [`DARK`] by its scheme.
    pub fn from_def(def: &ThemeDef, root: &HashMap<String, String>) -> ThemeTokens {
        Self::from_vars(def, &def.vars, root)
    }

    /// [`Self::from_def`] over one of the theme's variable sets
    /// ([`ThemeDef::vars_for`]).
    pub fn from_vars(
        def: &ThemeDef,
        vars: &HashMap<String, String>,
        root: &HashMap<String, String>,
    ) -> ThemeTokens {
        let base = if def.dark { DARK } else { LIGHT };
        let lookup = |n: &str| vars.get(n).or_else(|| root.get(n)).cloned();
        let c = |name: &str, fallback: Rgba| {
            lookup(name)
                .and_then(|raw| theme_css::color(&raw, &lookup, def.dark))
                .unwrap_or(fallback)
        };
        let accent = c("accent", base.accent);
        let critical = c("system-critical", base.critical);
        let success = c("system-success", base.success);
        let caution = c("system-caution", base.caution);
        let background = c("background-solid", base.background);
        ThemeTokens {
            dark: def.dark,
            accent,
            accent_light: c("accent-light", base.accent_light),
            text_primary: c("text-primary", base.text_primary),
            text_secondary: c("text-secondary", base.text_secondary),
            text_tertiary: c("text-tertiary", base.text_tertiary),
            text_on_accent: c("text-on-accent", base.text_on_accent),
            background,
            card: c("background-card", base.card),
            card_secondary: c("background-card-secondary", base.card_secondary),
            acrylic: c("background-acrylic", base.acrylic),
            hover: c("subtle-fill-secondary", base.hover),
            pressed: c("subtle-fill-tertiary", base.pressed),
            divider: c("divider", base.divider),
            control_stroke: c("control-stroke", base.control_stroke),
            control_stroke_secondary: c("control-stroke-secondary", base.control_stroke_secondary),
            control_fill: c("control-fill", base.control_fill),
            control_fill_secondary: c("control-fill-secondary", base.control_fill_secondary),
            surface_stroke: c("surface-stroke", base.surface_stroke),
            surface_stroke_flyout: c("surface-stroke-flyout", base.surface_stroke_flyout),
            control_fill_tertiary: c("control-fill-tertiary", base.control_fill_tertiary),
            accent_dark: c("accent-dark", base.accent_dark),
            shadow_dialog: lookup("shadow-dialog")
                .and_then(|raw| theme_css::shadows(&raw, &lookup, def.dark))
                .unwrap_or(base.shadow_dialog),
            critical,
            success,
            caution,
            folder: c("icon-folder", base.folder),
            git_badge: c("icon-git-badge", GIT_BADGE_FALLBACK),
            git_badge_glyph: c("icon-git-badge-glyph", background),
            status_text: StatusText {
                critical: c("system-critical-text", critical),
                success: c("system-success-text", success),
                caution: c("system-caution-text", caution),
                accent: c("accent-text", accent),
            },
            address_bar: c("address-bar-bg", base.address_bar),
            address_bar_stroke: c("address-bar-stroke", base.address_bar_stroke),
            address_bar_hover: c("address-bar-bg-hover", base.address_bar_hover),
            address_bar_stroke_hover: c("address-bar-stroke-hover", base.address_bar_stroke_hover),
            focus_stroke: c("focus-stroke-outer", base.focus_stroke),
            icons: {
                let set = |name: &str| {
                    lookup(name).and_then(|raw| theme_css::color(&raw, &lookup, def.dark))
                };
                crate::domain::file_icons::IconColors {
                    file_tint: set("icon-file-tint"),
                    categories: crate::domain::file_icons::TINTED.map(|(_, name)| set(name)),
                    link_arrow: set("icon-link-arrow"),
                    suggestion: crate::domain::file_icons::suggested_pack(
                        &lookup("theme-icon-pack").unwrap_or_default(),
                    ),
                }
            },
            git: GitColors {
                modified: c("git-modified", base.git.modified),
                added: c("git-added", base.git.added),
                untracked: c("git-untracked", base.git.untracked),
                deleted: c("git-deleted", base.git.deleted),
                conflicted: c("git-conflicted", base.git.conflicted),
                renamed: c("git-renamed", base.git.renamed),
                typechange: c("git-typechange", base.git.typechange),
            },
        }
    }
}

/// `var(--icon-git-badge, #f05033)`.
pub const GIT_BADGE_FALLBACK: Rgba = Rgba(0xf0, 0x50, 0x33, 0xff);

/// The bundled light or dark token set.
pub fn tokens(dark: bool) -> ThemeTokens {
    if dark {
        DARK
    } else {
        LIGHT
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_scrollbar_is_a_thin_pill_in_both_themes() {
        for t in [LIGHT, DARK] {
            let bar = t.scrollbar();
            assert_eq!(bar.gutter, 8.0, "dark: {}", t.dark);
            assert_eq!(bar.rest_width, 2.0, "a 3px transparent border each side");
            assert_eq!(bar.hover_width, 6.0, "1px border on the hovered thumb");
            assert_eq!(bar.rest_color, t.text_tertiary.mix_transparent(55.0));
            assert_eq!(bar.hover_color, t.accent);
            assert!(bar.rest_color.3 > 0 && bar.rest_color.3 < 255);
        }
    }

    use super::*;

    #[test]
    fn the_hacker_theme_draws_in_its_first_installed_monospace_family() {
        let c = ThemeCatalog::default();
        let hacker = c.resolve("hacker", false);
        let value = c.lookup_for(hacker, "font-family", true);
        let has = |f: &'static str| move |name: &str| name == f;
        assert_eq!(
            ui_font(value.as_deref(), has("Fira Code")),
            UiFont::Named("Fira Code".into()),
            "JetBrains Mono is missing, so the next family in the stack wins"
        );
        assert_eq!(
            ui_font(value.as_deref(), |_| false),
            UiFont::Monospace,
            "nothing installed falls to the generic monospace"
        );
        let light = c.resolve("light", false);
        assert_eq!(
            ui_font(c.lookup_for(light, "font-family", true).as_deref(), |_| {
                true
            }),
            UiFont::Default,
            "a theme that sets no font keeps the UI font"
        );
    }

    #[test]
    fn a_font_stack_without_monospace_falls_back_to_the_ui_font() {
        assert_eq!(ui_font(Some("\"Nope\", serif"), |_| false), UiFont::Default);
        assert_eq!(ui_font(Some(""), |_| true), UiFont::Default);
        assert_eq!(ui_font(None, |_| true), UiFont::Default);
    }

    #[test]
    fn theme_ids_resolve_to_light_or_dark() {
        let c = ThemeCatalog::default();
        assert!(!c.resolve("light", true).dark);
        assert!(c.resolve("dark", false).dark);
        assert!(c.resolve("nord", false).dark);
        assert!(!c.resolve("solarized-light", true).dark);
        assert!(
            !c.resolve("no-such-theme", true).dark,
            "unknown ids fall back to light"
        );
        assert!(c.resolve("system", true).dark);
        assert!(!c.resolve("system", false).dark);
        assert!(tokens(true).dark && !tokens(false).dark);
    }

    #[test]
    fn the_bundled_light_and_dark_css_resolve_to_the_reference_tokens() {
        let catalog = ThemeCatalog::default();
        assert_eq!(catalog.tokens("light", false), LIGHT);
        assert_eq!(catalog.tokens("dark", false), DARK);
    }

    #[test]
    fn bundled_stylesheets_are_all_embedded() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../src/lib/themes");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().into_string().ok()?;
                let css = std::fs::read_to_string(dir.join(&name)).ok()?;
                (name.ends_with(".css") && (css.contains("--theme-name") || css.contains(":root")))
                    .then_some(name)
            })
            .collect();
        on_disk.sort();
        let mut embedded: Vec<String> = BUILTIN_CSS.iter().map(|(n, _)| n.to_string()).collect();
        embedded.sort();
        assert_eq!(embedded, on_disk);
        for (name, css) in BUILTIN_CSS {
            assert_eq!(
                *css,
                std::fs::read_to_string(dir.join(name)).unwrap(),
                "{name} is embedded from the WebView's file"
            );
        }
    }

    #[test]
    fn the_catalog_lists_every_bundled_theme_in_order_and_resolves_ids() {
        let catalog = ThemeCatalog::default();
        let ids: Vec<&str> = catalog.themes().iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "light",
                "dark",
                "tahoe",
                "solarized-light",
                "ocean-blue",
                "hacker",
                "desert",
                "aurora",
                "horizon",
                "catppuccin",
                "nord",
                "gruvbox"
            ]
        );
        assert_eq!(catalog.resolve("nord", false).name, "Nord");
        assert!(catalog.resolve("nord", false).dark);
        assert_eq!(catalog.resolve("no-such-theme", true).id, "light", "first");
        assert_eq!(catalog.resolve("system", true).id, "dark");
        assert_eq!(catalog.resolve("system", false).id, "light");
        // Every theme draws with its own accent, not a fallback.
        let nord = catalog.tokens("nord", false);
        assert_eq!(nord.accent, Rgba::hex(0x88c0d0));
        assert_eq!(nord.background, Rgba::hex(0x2e3440));
        assert!(nord.dark);
    }

    #[test]
    fn a_user_theme_adds_overrides_and_falls_back_by_scheme() {
        let user = vec![
            (
                "mine.css".to_string(),
                r#"[data-theme="mine"] { color-scheme: dark; --theme-name: "Mine"; --accent: #ff8800; --theme-order: 1; }"#
                    .to_string(),
            ),
            (
                "nord.css".to_string(),
                r#"[data-theme="nord"] { --theme-name: "My Nord"; --accent: #010203; }"#.to_string(),
            ),
        ];
        let catalog = ThemeCatalog::new(&user);
        let mine = catalog.tokens("mine", false);
        assert_eq!(mine.accent, Rgba::hex(0xff8800));
        assert_eq!(mine.background, DARK.background, "unset: the dark theme's");
        assert_eq!(
            mine.git.added, DARK.git.added,
            "root defaults follow its scheme"
        );
        let nord = catalog.resolve("nord", false);
        assert_eq!(nord.name, "My Nord");
        assert_eq!(
            catalog.themes().iter().filter(|t| t.id == "nord").count(),
            1
        );
        assert_eq!(catalog.tokens("nord", false).accent, Rgba(1, 2, 3, 255));
        assert_eq!(
            catalog.tokens("nord", false).background,
            Rgba::hex(0x2e3440),
            "the bundled rule's other variables still apply"
        );
    }

    /// `FolderIcon.svelte`: a repository folder is `var(--icon-git-badge,
    /// #f05033)`. The bundled themes set it (mostly to their accent); a
    /// user theme such as Everforest leaves it unset, so its repository
    /// folders are Git red, not the accent (the parity report).
    /// `var(--system-caution-text, var(--system-caution))`: the text
    /// shade where a theme sets it (nord, gruvbox, ...), else the colour.
    #[test]
    fn status_text_shades_fall_back_to_their_colours() {
        let user = vec![(
            "t.css".to_string(),
            r#"[data-theme="t"] { color-scheme: dark; --theme-name: "T"; --system-caution: #aa0000; --system-success-text: #00bb00; }"#
                .to_string(),
        )];
        let catalog = ThemeCatalog::new(&user);
        let t = catalog.tokens("t", false);
        assert_eq!(t.status_text.caution, Rgba::hex(0xaa0000));
        assert_eq!(t.status_text.success, Rgba::hex(0x00bb00));
        assert_eq!(t.status_text.accent, t.accent);
    }

    #[test]
    fn repository_folders_take_the_git_badge_or_git_red() {
        let user = vec![(
            "everforest.css".to_string(),
            r#"[data-theme="everforest"] { color-scheme: dark; --theme-name: "Everforest"; --accent: #a7c080; --icon-folder: #a7c080; }"#
                .to_string(),
        )];
        let catalog = ThemeCatalog::new(&user);
        let ever = catalog.tokens("everforest", false);
        assert_eq!(ever.git_badge, Rgba::hex(0xf05033));
        assert_eq!(ever.git_badge, GIT_BADGE_FALLBACK);
        let dark = catalog.tokens("dark", true);
        assert_eq!(dark.git_badge, dark.accent, "dark.css: var(--accent)");
        assert_eq!(
            catalog.tokens("horizon", true).git_badge,
            Rgba::hex(0xb877db),
            "horizon.css sets its own"
        );
    }

    /// R:comp-10: the repository glyph's knockout is the window background
    /// unless the theme overrides `--icon-git-badge-glyph`, which travels
    /// with `--icon-git-badge`.
    #[test]
    fn the_repository_glyph_is_the_background_unless_a_theme_overrides_it() {
        let user = vec![(
            "inked.css".to_string(),
            r#"[data-theme="inked"] { color-scheme: dark; --theme-name: "Inked"; --icon-git-badge: #336699; --icon-git-badge-glyph: #ffeedd; }"#
                .to_string(),
        )];
        let catalog = ThemeCatalog::new(&user);
        for name in ["light", "dark", "aurora", "hacker", "horizon"] {
            let t = catalog.tokens(name, true);
            assert_eq!(t.git_badge_glyph, t.background, "{name}");
            assert_ne!(t.git_badge_glyph, t.git_badge, "{name}: the glyph shows");
        }
        let inked = catalog.tokens("inked", false);
        assert_eq!(inked.git_badge, Rgba::hex(0x336699));
        assert_eq!(inked.git_badge_glyph, Rgba::hex(0xffeedd));
    }

    #[test]
    fn parse_and_mix() {
        assert_eq!(Rgba::parse("#0066cc"), Some(Rgba(0, 0x66, 0xcc, 255)));
        assert_eq!(Rgba::parse("0066cc"), None);
        assert_eq!(Rgba::parse("#06c"), None);
        assert_eq!(Rgba::parse("#zzzzzz"), None);
        assert_eq!(Rgba::hex(0x0066cc).mix_transparent(8.0).3, 20);
    }

    /// WCAG 2.1 AA (4.5:1) for body text, status text, Git status tints, and
    /// focus strokes across every built-in theme with Premium Theme Effects
    /// both off and on (`e2e/theme-accessibility.spec.ts`,
    /// `tests/themes/theme-token-contrast.test.ts`).
    #[test]
    fn text_meets_wcag_aa_on_every_surface() {
        use crate::domain::git::Tone;
        let tones = [
            Tone::Modified,
            Tone::Added,
            Tone::Untracked,
            Tone::Deleted,
            Tone::Conflicted,
            Tone::Renamed,
            Tone::TypeChange,
        ];
        let catalog = ThemeCatalog::default();
        assert_eq!(catalog.themes().len(), 12);
        for def in catalog.themes() {
            for premium in [false, true] {
                let t = catalog.tokens_for(&def.id, def.dark, premium);
                let card = t.card.over(t.background);
                let card_secondary = t.card_secondary.over(t.background);
                let acrylic = t.acrylic.over(t.background);
                let surfaces = [
                    ("background", t.background),
                    ("card", card),
                    ("card_secondary", card_secondary),
                    ("acrylic", acrylic),
                    ("hover on card", t.hover.over(card)),
                    ("selection on card", t.selection().over(card)),
                    ("tile outline on card", t.pressed.over(card)),
                ];
                for (surface_name, bg) in surfaces {
                    for (label, fg) in
                        [("primary", t.text_primary), ("secondary", t.text_secondary)]
                    {
                        let ratio = fg.contrast(bg);
                        assert!(
                            ratio >= 4.5,
                            "{} (premium={premium}) {label} text on {surface_name}: {ratio:.2}",
                            def.id,
                        );
                    }
                }
                for (surface_name, bg) in [
                    ("background", t.background),
                    ("card", card),
                    ("card_secondary", card_secondary),
                ] {
                    let ratio = t.text_tertiary.contrast(bg);
                    assert!(
                        ratio >= 4.5,
                        "{} (premium={premium}) tertiary text on {surface_name}: {ratio:.2}",
                        def.id,
                    );
                }
                assert!(
                    t.text_primary.contrast(t.background) > t.text_secondary.contrast(t.background)
                        && t.text_secondary.contrast(t.background)
                            > t.text_tertiary.contrast(t.background),
                    "{} (premium={premium}) text tier hierarchy",
                    def.id,
                );
                let on_accent_min = if matches!(def.id.as_str(), "light" | "dark") {
                    4.5
                } else {
                    3.0
                };
                assert!(
                    t.text_on_accent.contrast(t.accent) >= on_accent_min,
                    "{} (premium={premium}) on-accent: {:.2}",
                    def.id,
                    t.text_on_accent.contrast(t.accent),
                );
                for (label, fg) in [
                    ("accent-text", t.status_text.accent),
                    ("success-text", t.status_text.success),
                    ("caution-text", t.status_text.caution),
                    ("critical-text", t.status_text.critical),
                ] {
                    assert!(
                        fg.contrast(t.background) >= 4.5,
                        "{} (premium={premium}) {label} on background: {:.2}",
                        def.id,
                        fg.contrast(t.background),
                    );
                }
                // Recovery error notice draws status_text.critical on the status bar.
                assert!(
                    t.status_text.critical.contrast(card_secondary) >= 4.5,
                    "{} (premium={premium}) recovery critical on status bar: {:.2}",
                    def.id,
                    t.status_text.critical.contrast(card_secondary),
                );
                assert!(
                    t.focus_stroke.contrast(t.background) >= 3.0,
                    "{} (premium={premium}) focus-stroke-outer on background: {:.2}",
                    def.id,
                    t.focus_stroke.contrast(t.background),
                );
                for tone in tones {
                    assert!(
                        t.git_color(tone).contrast(t.background) >= 4.5,
                        "{} (premium={premium}) git {tone:?} on background: {:.2}",
                        def.id,
                        t.git_color(tone).contrast(t.background),
                    );
                }
            }
        }
    }

    /// `#1552` (`tests/themes/git-repository-tint.test.ts`): every built-in
    /// theme's `--icon-git-badge` sits at least 20° of hue from
    /// `--system-critical`, differs from `--icon-folder`, and meets 3:1
    /// non-text contrast against `--background-solid`.
    #[test]
    fn repository_folder_git_tint_stays_distinct_from_critical_and_folder_in_every_builtin_theme() {
        fn hue(c: Rgba) -> f64 {
            let (r, g, b) = (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
            let max = r.max(g).max(b);
            let d = max - r.min(g).min(b);
            if d == 0.0 {
                return 0.0;
            }
            let h = if (max - r).abs() < f64::EPSILON {
                ((g - b) / d) % 6.0
            } else if (max - g).abs() < f64::EPSILON {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            };
            (h * 60.0 + 360.0) % 360.0
        }
        fn hue_distance(a: Rgba, b: Rgba) -> f64 {
            let d = (hue(a) - hue(b)).abs();
            d.min(360.0 - d)
        }
        let catalog = ThemeCatalog::default();
        assert!(catalog.themes().iter().any(|t| t.id == "horizon"));
        for def in catalog.themes() {
            for premium in [false, true] {
                let t = catalog.tokens_for(&def.id, def.dark, premium);
                assert_ne!(
                    t.git_badge, t.critical,
                    "{} (premium={premium}): git_badge equals critical",
                    def.id
                );
                assert!(
                    hue_distance(t.git_badge, t.critical) >= 20.0,
                    "{} (premium={premium}): git_badge hue too close to critical ({:.1}°)",
                    def.id,
                    hue_distance(t.git_badge, t.critical)
                );
                assert_ne!(
                    t.git_badge, t.folder,
                    "{} (premium={premium}): git_badge equals ordinary folder",
                    def.id
                );
                assert!(
                    t.git_badge.contrast(t.background) >= 3.0,
                    "{} (premium={premium}): git_badge contrast {:.2} < 3.0",
                    def.id,
                    t.git_badge.contrast(t.background)
                );
            }
        }
    }

    /// `#1996` (`C:d52cb1cd5`): each user theme file is parsed independently,
    /// so an unclosed comment or block in one file never swallows a later file.
    #[test]
    fn a_broken_user_theme_file_does_not_swallow_the_next() {
        let user = vec![
            (
                "01-broken.css".to_string(),
                r#"/* unclosed comment [data-theme="broken"] { --theme-name: "Broken";"#.to_string(),
            ),
            (
                "02-good.css".to_string(),
                r#"[data-theme="good"] { color-scheme: dark; --theme-name: "Good"; --accent: #12ab34; }"#.to_string(),
            ),
        ];
        let catalog = ThemeCatalog::new(&user);
        assert_eq!(catalog.resolve("good", false).name, "Good");
        assert_eq!(catalog.tokens("good", false).accent, Rgba::hex(0x12ab34));
    }

    /// Tinted names stay readable (themes/CLAUDE.md: >= 4.5:1 against the
    /// list and its selected rows), and every tone is distinct from body text.
    #[test]
    fn git_status_colours_are_readable_on_the_list() {
        use crate::domain::git::Tone;
        let tones = [
            Tone::Modified,
            Tone::Added,
            Tone::Untracked,
            Tone::Deleted,
            Tone::Conflicted,
            Tone::Renamed,
            Tone::Copied,
            Tone::TypeChange,
        ];
        for t in [LIGHT, DARK] {
            for surface in [t.card, t.selection()] {
                let bg = surface.over(t.background);
                for tone in tones {
                    let ratio = t.git_color(tone).contrast(bg);
                    assert!(
                        ratio >= 4.5,
                        "dark {} {tone:?} on {surface:?}: {ratio:.2}",
                        t.dark
                    );
                    assert_ne!(t.git_color(tone), t.text_primary);
                }
            }
            assert_eq!(
                t.git_color(Tone::Ignored),
                t.text_secondary,
                "ignored is dimmed"
            );
        }
        // The WebView's resolved values (git-status-chips.spec.ts).
        assert_eq!(LIGHT.git.modified, Rgba(152, 84, 5, 255));
        assert_eq!(DARK.git.untracked, Rgba(74, 222, 128, 255));
    }
}
