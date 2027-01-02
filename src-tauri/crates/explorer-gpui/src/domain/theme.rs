//! Typed theme tokens (Stage C decision 1: `ThemeTokens` replace CSS
//! variables), resolved from the WebView's own theme stylesheets
//! (`domain::theme_css`): the bundled `src/lib/themes/*.css`, embedded at
//! build time and parsed at load time, plus user themes. [`LIGHT`] and
//! [`DARK`] are the "light" and "dark" themes with Premium off; a theme that
//! leaves a variable unset takes it from the one matching its scheme.

use std::collections::HashMap;

use crate::domain::file_icons::{suggested_pack, IconColors, TINTED};
use crate::domain::theme_css::{self, Sheet, ThemeDef};

/// RGBA colour, 0..=255 per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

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

    /// The colour in linear light, each channel 0 to 1.
    fn linear(self) -> [f64; 3] {
        [self.0, self.1, self.2].map(|c| {
            let c = c as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    }

    /// WCAG 2.1 relative luminance.
    pub fn luminance(self) -> f64 {
        let [r, g, b] = self.linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// The colour in OKLab: lightness, a and b.
    fn oklab(self) -> [f64; 3] {
        let [r, g, b] = self.linear();
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        [
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        ]
    }

    /// The opaque colour at OKLab `lightness`, `a` and `b`. What sRGB cannot
    /// show gives up chroma.
    fn from_oklab([lightness, a, b]: [f64; 3]) -> Rgba {
        let lightness = lightness.clamp(0.0, 1.0);
        let linear = |chroma: f64| {
            let (a, b) = (a * chroma, b * chroma);
            let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
            let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
            let s = (lightness - 0.0894841775 * a - 1.2914855480 * b).powi(3);
            [
                4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
                -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
                -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
            ]
        };
        let shown = |c: &[f64; 3]| c.iter().all(|c| (-1e-4..=1.0001).contains(c));
        // Halving the interval 12 times is finer than 8 bits can tell.
        let (mut fits, mut past) = (0.0, 1.0);
        if shown(&linear(1.0)) {
            fits = 1.0;
        } else {
            for _ in 0..12 {
                let half = (fits + past) / 2.0;
                match shown(&linear(half)) {
                    true => fits = half,
                    false => past = half,
                }
            }
        }
        let [r, g, b] = linear(fits).map(|c| {
            let c = c.clamp(0.0, 1.0);
            let c = match c <= 0.0031308 {
                true => 12.92 * c,
                false => 1.055 * c.powf(1.0 / 2.4) - 0.055,
            };
            (c * 255.0).round() as u8
        });
        Rgba(r, g, b, 255)
    }

    /// The colour `lighter` (or darker, below zero) in OKLCH, its chroma
    /// scaled by `chroma`: the hue stays, where a mix with black turns yellow
    /// muddy.
    pub fn shade(self, lighter: f64, chroma: f64) -> Rgba {
        let [l, a, b] = self.oklab();
        let Rgba(r, g, b, _) = Rgba::from_oklab([l + lighter, a * chroma, b * chroma]);
        Rgba(r, g, b, self.3)
    }

    /// The colour at its own lightness in the hue of `palette` nearest its
    /// own, and no more vivid than that one is. Grey stays grey, and a
    /// palette of greys makes it grey.
    pub fn in_palette(self, palette: &[Rgba]) -> Rgba {
        /// Below this a colour reads as a grey, of no hue.
        const GREY: f64 = 0.02;
        let [lightness, a, b] = self.oklab();
        let chroma = a.hypot(b);
        if chroma < GREY {
            return self;
        }
        let nearest = (palette.iter())
            .map(|c| {
                let [_, pa, pb] = c.oklab();
                let most = pa.hypot(pb);
                (most, pa / most, pb / most)
            })
            .filter(|(most, ..)| *most >= GREY)
            // The cosine of the angle between the two hues.
            .max_by(|(_, xa, xb), (_, ya, yb)| (a * xa + b * xb).total_cmp(&(a * ya + b * yb)));
        let (chroma, a, b) = match nearest {
            Some((most, a, b)) => (chroma.min(most), a, b),
            None => (0.0, 0.0, 0.0),
        };
        Rgba::from_oklab([lightness, a * chroma, b * chroma])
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

/// Declares every colour token once: its field, its CSS variable, and its value
/// in the bundled light and dark themes (`0xrrggbb`, or `0xrrggbb / alpha`),
/// which a theme that leaves the variable unset draws with.
/// `the_bundled_light_and_dark_css_resolve_to_the_reference_tokens` holds the
/// values to the stylesheets.
macro_rules! color_tokens {
    (
        ThemeTokens {
            $($(#[$doc:meta])* $field:ident: $var:literal,
                $light:literal $(/ $light_alpha:literal)?, $dark:literal $(/ $dark_alpha:literal)?;)*
        }
        $($(#[$group_doc:meta])* $group:ident: $Group:ident {
            $($member:ident: $member_var:literal, $member_light:literal, $member_dark:literal;)*
        })*
    ) => {
        $(
            $(#[$group_doc])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $Group {
                $(pub $member: Rgba,)*
            }
        )*

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct ThemeTokens {
            pub dark: bool,
            $($(#[$doc])* pub $field: Rgba,)*
            $($(#[$group_doc])* pub $group: $Group,)*
            /// `--shadow-dialog`: a dialog card's shadow.
            pub shadow_dialog: Shadows,
            /// The icon packs' paint and the theme's suggested pack.
            pub icons: IconColors,
        }

        /// The bundled light or dark token set.
        pub const fn tokens(dark: bool) -> ThemeTokens {
            ThemeTokens {
                dark,
                $($field: if dark {
                    Rgba::with_alpha($dark, 1.0 $(* $dark_alpha)?)
                } else {
                    Rgba::with_alpha($light, 1.0 $(* $light_alpha)?)
                },)*
                $($group: $Group {
                    $($member: Rgba::hex(if dark { $member_dark } else { $member_light }),)*
                },)*
                shadow_dialog: Shadows::pair(
                    ShadowLayer::drop(32, 64, Rgba::with_alpha(0, if dark { 0.6 } else { 0.18 })),
                    ShadowLayer::drop(4, 24, Rgba::with_alpha(0, if dark { 0.35 } else { 0.1 })),
                ),
                icons: IconColors::UNSET,
            }
        }

        impl ThemeTokens {
            /// Every colour replaced by `color` of its variable and itself.
            fn map_colors(self, color: impl Fn(&str, Rgba) -> Rgba) -> Self {
                ThemeTokens {
                    $($field: color($var, self.$field),)*
                    $($group: $Group {
                        $($member: color($member_var, self.$group.$member),)*
                    },)*
                    ..self
                }
            }
        }
    };
}

color_tokens! {
    ThemeTokens {
        accent: "accent", 0x0066cc, 0x4cc2f4;
        /// `--accent-light`: Markdown preview headings.
        accent_light: "accent-light", 0x60cdff, 0x98ecff;
        text_primary: "text-primary", 0x1d1d1f, 0xe8e8ed;
        text_secondary: "text-secondary", 0x5d5d5d, 0xafafb4;
        text_tertiary: "text-tertiary", 0x6b6b6f, 0x9f9fa2;
        text_on_accent: "text-on-accent", 0xffffff, 0x000000;
        background: "background-solid", 0xf5f5f7, 0x1c1c1e;
        /// Panes and title bar.
        card: "background-card", 0xffffff / 0.72, 0x2c2c2e / 0.6;
        /// Sidebar, status bar, navigation bar.
        card_secondary: "background-card-secondary", 0xf9f9fb / 0.55, 0x262628 / 0.5;
        /// Menus and dialogs.
        acrylic: "background-acrylic", 0xffffff / 0.72, 0x262628 / 0.92;
        hover: "subtle-fill-secondary", 0x000000 / 0.035, 0xffffff / 0.07;
        pressed: "subtle-fill-tertiary", 0x000000 / 0.022, 0xffffff / 0.04;
        divider: "divider", 0x000000 / 0.06, 0xffffff / 0.06;
        control_stroke: "control-stroke", 0x000000 / 0.05, 0xffffff / 0.10;
        /// `--control-stroke-secondary`: the 2px bottom edge of a dialog's
        /// text field at rest (`modal.css` `.form-field input`).
        control_stroke_secondary: "control-stroke-secondary", 0x000000 / 0.14, 0xffffff / 0.08;
        /// `--control-fill`: inputs, selects, buttons and switches at rest.
        control_fill: "control-fill", 0xffffff / 0.7, 0xffffff / 0.07;
        /// `--control-fill-secondary`: the same controls hovered.
        control_fill_secondary: "control-fill-secondary", 0xf9f9f9 / 0.5, 0xffffff / 0.09;
        /// `--surface-stroke`: the outline of dialogs and cards.
        surface_stroke: "surface-stroke", 0x000000 / 0.05, 0xffffff / 0.08;
        /// `--surface-stroke-flyout`: the outline of a `.modal-card` dialog
        /// (`modal.css`) and of menus.
        surface_stroke_flyout: "surface-stroke-flyout", 0x000000 / 0.03, 0xffffff / 0.1;
        /// `--control-fill-tertiary`: a secondary dialog button pressed.
        control_fill_tertiary: "control-fill-tertiary", 0xf9f9f9 / 0.3, 0xffffff / 0.04;
        /// `--accent-dark`: a primary dialog button hovered.
        accent_dark: "accent-dark", 0x004a94, 0x0078d4;
        critical: "system-critical", 0xc42b1c, 0xff6b6b;
        success: "system-success", 0x0f7b0f, 0x69db7c;
        caution: "system-caution", 0x9d5d00, 0xffd43b;
        folder: "icon-folder", 0xe8a800, 0xffc83d;
        /// `--icon-git-badge`: a repository folder's colour. The bundled
        /// themes set it to their accent; a theme that leaves it unset gets
        /// its own folder colour, and the glyph marks the repository (#2624).
        git_badge: "icon-git-badge", 0x0066cc, 0x4cc2f4;
        /// `--icon-git-badge-glyph`: the branch glyph knocked out of a
        /// repository folder (`FolderDecoration.svelte`'s filled ink). No
        /// bundled theme sets it, so it is `--background-solid`, or black or
        /// white where that is too close to the folder's colour.
        git_badge_glyph: "icon-git-badge-glyph", 0xf5f5f7, 0x1c1c1e;
        /// `--address-bar-bg` / `-stroke` and their hover values: the address
        /// field's pill.
        address_bar: "address-bar-bg", 0x000000 / 0.04, 0xffffff / 0.12;
        address_bar_stroke: "address-bar-stroke", 0x000000 / 0.12, 0xffffff / 0.18;
        address_bar_hover: "address-bar-bg-hover", 0x000000 / 0.06, 0xffffff / 0.16;
        address_bar_stroke_hover: "address-bar-stroke-hover", 0x000000 / 0.18, 0xffffff / 0.24;
        /// `--focus-stroke-outer`: the keyboard focus ring (a file row's 2px
        /// outline, #797).
        focus_stroke: "focus-stroke-outer", 0x000000, 0xffffff;
        /// `--tree-line`, `--tree-line-active`: the Miller tree's depth
        /// lines, and the one of the group the pane is in (#2625). Unset,
        /// they are the text colour let through.
        tree_line: "tree-line", 0x1d1d1f / 0.16, 0xe8e8ed / 0.16;
        tree_line_active: "tree-line-active", 0x1d1d1f / 0.5, 0xe8e8ed / 0.5;
    }
    /// `--system-*-text` and `--accent-text`: a status colour's text shade
    /// where a theme sets one, else the status colour itself.
    /// The SCM panel's letters mix these with the text colour.
    status_text: StatusText {
        critical: "system-critical-text", 0xc42b1c, 0xff6b6b;
        success: "system-success-text", 0x0f7b0f, 0x69db7c;
        caution: "system-caution-text", 0x9d5d00, 0xffd43b;
        accent: "accent-text", 0x0066cc, 0x4cc2f4;
    }
    /// File-list Git status colours (`--git-*`, `themes/git-status.css`).
    /// They tint names and status chips (#1852). Ignored entries use
    /// `text_secondary`; copies share the rename colour.
    git: GitColors {
        modified: "git-modified", 0x985405, 0xe5b54a;
        added: "git-added", 0x13773a, 0x4ade80;
        untracked: "git-untracked", 0x13773a, 0x4ade80;
        deleted: "git-deleted", 0xb91c1c, 0xf87171;
        conflicted: "git-conflicted", 0xb91c1c, 0xf87171;
        renamed: "git-renamed", 0x1d4ed8, 0x60a5fa;
        typechange: "git-typechange", 0x7e22ce, 0xc084fc;
    }
}

pub const LIGHT: ThemeTokens = tokens(false);
pub const DARK: ThemeTokens = tokens(true);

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
            let Rgba(r, g, b, _) = self.text_primary.mix(self.accent, 75.0);
            let tint = Rgba(r, g, b, 26);
            tint.over(pane)
        }
    }

    /// `--default-tab-edge` (`default.css`): the tab outline and the strip's
    /// base line, the theme's ink at 10%.
    pub fn default_tab_edge(&self) -> Rgba {
        self.text_primary.mix_transparent(10.0)
    }

    /// Selected entry fill (`--selected-fill: 17%`, `selection.css`, #2261).
    pub fn selection(&self) -> Rgba {
        self.accent.mix_transparent(17.0)
    }

    /// Keyboard-focused selected entry fill (`--selected-focus-fill: 24%`,
    /// `selection.css`, #2261).
    pub fn selection_focus(&self) -> Rgba {
        self.accent.mix_transparent(24.0)
    }

    /// Secondary/tertiary text on a selected entry (`--selected-muted`,
    /// `selection.css`, #2261): ink at 85%.
    pub fn selected_muted(&self) -> Rgba {
        self.text_primary.mix_transparent(85.0)
    }

    /// Git status tint on a selected entry (`--selected-git-ink: 60%`,
    /// `selection.css`, #2261): 40% git colour mixed with 60% `selected_ink`.
    pub fn selected_git_color(&self, tone: crate::domain::git::Tone, selected_ink: Rgba) -> Rgba {
        self.git_color(tone).mix(selected_ink, 40.0)
    }

    /// Keyboard focus edge on file-list entries (`--entry-focus-edge`,
    /// `selection.css`, #2261): 70% accent mixed with 30% ink.
    pub fn entry_focus_edge(&self) -> Rgba {
        self.accent.mix(self.text_primary, 70.0)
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

macro_rules! embedded_themes {
    ($($file:literal),* $(,)?) => {
        &[$(($file, include_str!(concat!("../../../../../src/lib/themes/", $file)))),*]
    };
}

/// The bundled theme stylesheets (`src/lib/themes/index.css` order),
/// embedded at build time. `git-status.css` holds `:root` defaults.
/// `bundled_stylesheets_are_all_embedded` fails when a theme is added there
/// and not here.
pub const BUILTIN_CSS: &[(&str, &str)] = embedded_themes![
    "git-status.css",
    "selection.css",
    "light.css",
    "dark.css",
    "solarized-light.css",
    "ocean-blue.css",
    "hacker.css",
    "desert.css",
    "aurora.css",
    "horizon.css",
    "tahoe.css",
    "catppuccin.css",
    "nord.css",
    "gruvbox.css",
    "classic.css",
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

/// `ink`, or where it does not stand out on `fill`, black or white.
fn legible_on(fill: Rgba, ink: Rgba) -> Rgba {
    if ink.contrast(fill) >= 3.0 {
        return ink;
    }
    let (black, white) = (Rgba::hex(0x000000), Rgba::hex(0xffffff));
    if white.contrast(fill) >= 3.0 {
        white
    } else {
        black
    }
}

impl ThemeTokens {
    /// The theme's hues, which file artwork takes the nearest of
    /// ([`Rgba::in_palette`], #2711). A selected row's tokens keep the
    /// status colours, so its icon does not change.
    pub fn icon_palette(&self) -> [Rgba; 5] {
        let s = self.status_text;
        [s.accent, self.folder, s.critical, s.success, s.caution]
    }

    /// Resolves one of a theme's variable sets ([`ThemeDef::vars_for`]); any
    /// it leaves unset or unparseable (a gradient) come from [`LIGHT`] or
    /// [`DARK`] by its scheme, or from the token they stand in for.
    fn from_vars(
        def: &ThemeDef,
        vars: &HashMap<String, String>,
        root: &HashMap<String, String>,
    ) -> ThemeTokens {
        let lookup = |n: &str| vars.get(n).or_else(|| root.get(n)).cloned();
        let own = |name: &str| theme_css::color(&lookup(name)?, &lookup, def.dark);
        let color = |name: &str, fallback: Rgba| own(name).unwrap_or(fallback);
        let base = tokens(def.dark);
        let folder = color("icon-folder", base.folder);
        let text = color("text-primary", base.text_primary);
        ThemeTokens {
            tree_line: text.mix_transparent(16.0),
            tree_line_active: text.mix_transparent(50.0),
            git_badge: folder,
            git_badge_glyph: legible_on(
                own("icon-git-badge").unwrap_or(folder),
                color("background-solid", base.background),
            ),
            status_text: StatusText {
                critical: color("system-critical", base.critical),
                success: color("system-success", base.success),
                caution: color("system-caution", base.caution),
                accent: color("accent", base.accent),
            },
            shadow_dialog: lookup("shadow-dialog")
                .and_then(|raw| theme_css::shadows(&raw, &lookup, def.dark))
                .unwrap_or(base.shadow_dialog),
            icons: IconColors {
                file_tint: own("icon-file-tint"),
                categories: TINTED.map(|(_, name)| own(name)),
                link_arrow: own("icon-link-arrow"),
                suggestion: suggested_pack(&lookup("theme-icon-pack").unwrap_or_default()),
            },
            ..base
        }
        .map_colors(color)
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

    /// A user theme in the spellings a stylesheet may use: relative colours,
    /// `color-mix()`, `light-dark()`, chained `var()`s, percentages, short
    /// hex, `!important`, single quotes, a selector list, `:root` defaults
    /// and a Premium-off block, beside values that fall back.
    const SPELLINGS: &str = r##"
        @import url("other.css");
        :root { --git-added: light-dark(#010101, #020202); --shared: #0a0b0c }
        [data-theme="spellings"], [data-theme='twin'] {
          color-scheme: dark only; --theme-name: 'Spellings';
          --accent: var(--shared); --accent-text: var(--nope, var(--accent));
          --background-solid: rgb(20 30 40);
          --background-card: rgb(from var(--background-solid) r g b / calc(alpha * 0.45));
          --background-card-secondary: rgb(from #fff r g b / min(80%, max(0.1, 1 - 0.7)));
          --divider: color-mix(in srgb, var(--accent) 12.5%, transparent) !important;
          --text-primary: light-dark(#111, #eee);
          --control-fill: rgba(100%, 50%, 0%, 25%);
          --shadow-dialog: var(--sh);
          --sh: inset 0 1px 2px 3px rgb(1 2 3 / 40%), 0 0 9.6px #fff8, 0 1px #000;
          --background-acrylic: linear-gradient(#fff, #000);
          --text-secondary: var(--text-secondary); --surface-stroke: initial;
          --icon-file-tint: #abcdef; --theme-icon-pack: "catppuccin"
        }
        [data-theme="spellings"]:not([data-premium="true"]) { --accent: #ff0 }
        [data-theme="spellings"][data-premium="true"] { --accent: #f0f }
        [data-theme="twin"] { --theme-name: "Cut"; --accent: #f00;
    "##;

    /// Golden: every token of every theme, by variable, Premium Theme
    /// Effects off and then on. Run with `UPDATE_GOLDEN=1` after a deliberate
    /// change to a bundled stylesheet, and review the diff.
    #[test]
    fn every_token_of_every_theme_matches_the_golden() {
        use std::fmt::Write;
        let catalog = ThemeCatalog::new(&[("spellings.css".into(), SPELLINGS.into())]);
        let mut got = String::new();
        for def in catalog.themes() {
            let [off, on] = [false, true].map(|premium| {
                let t = catalog.tokens_for(&def.id, false, premium);
                let lines = std::cell::RefCell::new(vec![
                    format!("shadow-dialog {:?}", t.shadow_dialog.0),
                    format!("icons {:?}", t.icons),
                ]);
                t.map_colors(|name, Rgba(r, g, b, a)| {
                    let line = format!("{name} #{r:02x}{g:02x}{b:02x}{a:02x}");
                    lines.borrow_mut().push(line);
                    Rgba(r, g, b, a)
                });
                lines.into_inner()
            });
            writeln!(got, "{} dark={}", def.id, def.dark).unwrap();
            for (off, on) in off.iter().zip(&on) {
                writeln!(got, "  {off}").unwrap();
                if on != off {
                    writeln!(got, "    premium: {on}").unwrap();
                }
            }
        }
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/domain/testdata/theme_tokens_golden.txt"
        );
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(path, &got).unwrap();
        }
        let want = std::fs::read_to_string(path).unwrap();
        for (n, (got, want)) in got.lines().zip(want.lines()).enumerate() {
            assert_eq!(got, want, "line {}", n + 1);
        }
        assert_eq!(got.lines().count(), want.lines().count());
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
                "gruvbox",
                "classic"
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

    /// #2625: the Miller tree's depth lines show in every theme without
    /// standing out, and the group the pane is in stands out from the rest.
    #[test]
    fn the_tree_lines_are_faint_and_the_groups_own_is_not() {
        let catalog = ThemeCatalog::new(&[]);
        for def in catalog.themes() {
            let t = catalog.tokens(&def.id, false);
            let ground = t.card.over(t.background);
            let shown = |line: Rgba| line.over(ground).contrast(ground);
            let (line, active) = (shown(t.tree_line), shown(t.tree_line_active));
            assert!((1.15..2.0).contains(&line), "{}: {line:.2}", def.id);
            assert!(active > line * 1.5, "{}: {active:.2}", def.id);
        }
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
    fn repository_folders_take_the_git_badge_or_the_folder_colour() {
        let user = vec![(
            "everforest.css".to_string(),
            r#"[data-theme="everforest"] { color-scheme: dark; --theme-name: "Everforest"; --accent: #a7c080; --icon-folder: #a7c080; }"#
                .to_string(),
        )];
        let catalog = ThemeCatalog::new(&user);
        let ever = catalog.tokens("everforest", false);
        assert_eq!(ever.git_badge, Rgba::hex(0xa7c080));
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

    /// #2624: on a light theme's own folder colour the background is too
    /// faint for the glyph (Everforest Light, Rosé Pine Dawn).
    #[test]
    fn the_repository_glyph_is_readable_on_any_folder_colour() {
        for (background, folder) in [
            ("#fdf6e3", "#8da101"),
            ("#faf4ed", "#ea9d34"),
            ("#ffffff", "#ffe08a"),
            ("#1e1e2e", "#2a2a40"),
        ] {
            let css = format!(
                r#"[data-theme="u"] {{ color-scheme: light; --theme-name: "U"; --background-solid: {background}; --icon-folder: {folder}; }}"#
            );
            let t = ThemeCatalog::new(&[("u.css".to_string(), css)]).tokens("u", false);
            assert_eq!(Some(t.git_badge), Rgba::parse(folder));
            let contrast = t.git_badge_glyph.contrast(t.git_badge);
            assert!(contrast >= 3.0, "{folder} on {background}: {contrast:.2}");
        }
    }

    /// The folder's shades of `#0072d4` as designed (#2623), and shades of
    /// colours at the edge of what sRGB shows, which keep their hue.
    #[test]
    fn a_shade_keeps_the_hue() {
        let near = |a: Rgba, b: u32| {
            let b = Rgba::hex(b);
            let off = |a: u8, b: u8| a.abs_diff(b) <= 3;
            assert!(
                off(a.0, b.0) && off(a.1, b.1) && off(a.2, b.2),
                "{a:?} {b:?}"
            );
        };
        let blue = Rgba::hex(0x0072d4);
        near(blue.shade(-0.115, 1.0), 0x03529a);
        near(blue.shade(0.17, 0.8), 0x63a9fa);
        near(blue.shade(0.07, 1.0), 0x2888ec);
        near(blue.shade(0.035, 1.0), 0x187de0);
        near(blue.shade(0.0, 1.0), 0x0072d4);
        let yellow = Rgba::hex(0xffc83d).shade(-0.115, 1.0);
        assert!(yellow.0 > yellow.1 && yellow.1 > yellow.2, "{yellow:?}");
        assert_eq!(Rgba::hex(0xffffff).shade(0.17, 0.8), Rgba::hex(0xffffff));
        near(Rgba::hex(0x000000).shade(-0.2, 1.0), 0x000000);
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
        assert_eq!(catalog.themes().len(), 13);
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
                // Soft-fill selection (#2261): primary text and `--selected-muted`
                // keep 4.5:1 on both `--selected-fill` and `--selected-focus-fill`,
                // and `--entry-focus-edge` keeps 3:1.
                for (surface_name, fill) in [
                    ("selection on card", t.selection()),
                    ("selection focus on card", t.selection_focus()),
                ] {
                    let bg = fill.over(card);
                    for (label, fg) in [
                        ("primary", t.text_primary),
                        ("selected_muted", t.selected_muted().over(bg)),
                    ] {
                        let ratio = fg.contrast(bg);
                        assert!(
                            ratio >= 4.5,
                            "{} (premium={premium}) {label} text on {surface_name}: {ratio:.2}",
                            def.id,
                        );
                    }
                    let edge_ratio = t.entry_focus_edge().contrast(bg);
                    assert!(
                        edge_ratio >= 3.0,
                        "{} (premium={premium}) entry-focus-edge on {surface_name}: {edge_ratio:.2}",
                        def.id,
                    );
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

    /// #2711: an icon's own colour takes the nearest hue a theme has.
    #[test]
    fn a_colour_moves_to_the_nearest_hue_of_a_palette() {
        let blue = Rgba::hex(0x2384e8);
        let (red, green, navy) = (
            Rgba::hex(0xda7a6f),
            Rgba::hex(0x43a047),
            Rgba::hex(0x3050a0),
        );
        let reds = blue.in_palette(&[red]);
        assert!(reds.0 > reds.1 && reds.0 > reds.2, "{reds:?}");
        assert!(
            (reds.oklab()[0] - blue.oklab()[0]).abs() < 0.01,
            "as light as it was: {reds:?}"
        );
        let mixed = blue.in_palette(&[red, green, navy]);
        assert!(mixed.2 > mixed.0 && mixed.2 > mixed.1, "{mixed:?}");
        let (white, slate) = (Rgba::hex(0xffffff), Rgba::hex(0x808080));
        assert_eq!(white.in_palette(&[red]), white, "a grey has no hue to move");
        let grey = blue.in_palette(&[white, slate]);
        assert!(grey.0 == grey.1 && grey.1 == grey.2, "{grey:?}");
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
            let card = t.card.over(t.background);
            for tone in tones {
                let ratio = t.git_color(tone).contrast(card);
                assert!(ratio >= 4.5, "dark {} {tone:?} on card: {ratio:.2}", t.dark);
                assert_ne!(t.git_color(tone), t.text_primary);
                for (name, fill) in [
                    ("selection", t.selection()),
                    ("selection_focus", t.selection_focus()),
                ] {
                    let bg = fill.over(card);
                    let sel_ratio = t.selected_git_color(tone, t.text_primary).contrast(bg);
                    assert!(
                        sel_ratio >= 4.5,
                        "dark {} {tone:?} on {name}: {sel_ratio:.2}",
                        t.dark
                    );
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
