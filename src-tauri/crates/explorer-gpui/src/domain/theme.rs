//! Typed theme tokens (Stage C decision 1: `ThemeTokens` replace CSS
//! variables). Values are the WebView shell's default "light" and "dark"
//! themes with Premium off (`src/lib/themes/{light,dark}.css`).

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

    /// WCAG 2.1 relative luminance.
    pub fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = c as f64 / 255.0;
            if c <= 0.03928 {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeTokens {
    pub name: &'static str,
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
    /// `--control-fill`: inputs, selects, buttons and switches at rest.
    pub control_fill: Rgba,
    /// `--control-fill-secondary`: the same controls hovered.
    pub control_fill_secondary: Rgba,
    /// `--surface-stroke`: the outline of dialogs and cards.
    pub surface_stroke: Rgba,
    pub critical: Rgba,
    pub success: Rgba,
    pub caution: Rgba,
    pub folder: Rgba,
    /// `--address-bar-bg` / `-stroke` and their hover values: the address
    /// field's pill.
    pub address_bar: Rgba,
    pub address_bar_stroke: Rgba,
    pub address_bar_hover: Rgba,
    pub address_bar_stroke_hover: Rgba,
    /// File-list Git status colours (`--git-*`, `themes/git-status.css`).
    pub git: GitColors,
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
    pub hover_width: f32,
    pub hover_color: Rgba,
}

impl ThemeTokens {
    pub fn scrollbar(&self) -> ScrollbarSpec {
        ScrollbarSpec {
            gutter: 8.0,
            rest_width: 8.0 - 2.0 * 3.0,
            rest_color: self.text_tertiary.mix_transparent(55.0),
            hover_width: 8.0 - 2.0 * 1.0,
            hover_color: self.accent,
        }
    }
}

pub const LIGHT: ThemeTokens = ThemeTokens {
    name: "light",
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
    control_fill: Rgba::with_alpha(0xffffff, 0.7),
    control_fill_secondary: Rgba::with_alpha(0xf9f9f9, 0.5),
    surface_stroke: Rgba::with_alpha(0x000000, 0.05),
    critical: Rgba::hex(0xc42b1c),
    success: Rgba::hex(0x0f7b0f),
    caution: Rgba::hex(0x9d5d00),
    folder: Rgba::hex(0xe8a800),
    address_bar: Rgba::with_alpha(0x000000, 0.04),
    address_bar_stroke: Rgba::with_alpha(0x000000, 0.12),
    address_bar_hover: Rgba::with_alpha(0x000000, 0.06),
    address_bar_stroke_hover: Rgba::with_alpha(0x000000, 0.18),
    git: GitColors {
        modified: Rgba::hex(0x985405),
        added: Rgba::hex(0x13773a),
        untracked: Rgba::hex(0x13773a),
        deleted: Rgba::hex(0xb91c1c),
        conflicted: Rgba::hex(0xb91c1c),
        renamed: Rgba::hex(0x1d4ed8),
        typechange: Rgba::hex(0x7e22ce),
    },
};

pub const DARK: ThemeTokens = ThemeTokens {
    name: "dark",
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
    control_fill: Rgba::with_alpha(0xffffff, 0.07),
    control_fill_secondary: Rgba::with_alpha(0xffffff, 0.09),
    surface_stroke: Rgba::with_alpha(0xffffff, 0.08),
    critical: Rgba::hex(0xff6b6b),
    success: Rgba::hex(0x69db7c),
    caution: Rgba::hex(0xffd43b),
    folder: Rgba::hex(0xffc83d),
    address_bar: Rgba::with_alpha(0xffffff, 0.12),
    address_bar_stroke: Rgba::with_alpha(0xffffff, 0.18),
    address_bar_hover: Rgba::with_alpha(0xffffff, 0.16),
    address_bar_stroke_hover: Rgba::with_alpha(0xffffff, 0.24),
    git: GitColors {
        modified: Rgba::hex(0xe5b54a),
        added: Rgba::hex(0x4ade80),
        untracked: Rgba::hex(0x4ade80),
        deleted: Rgba::hex(0xf87171),
        conflicted: Rgba::hex(0xf87171),
        renamed: Rgba::hex(0x60a5fa),
        typechange: Rgba::hex(0xc084fc),
    },
};

/// WebView theme ids whose stylesheet declares `color-scheme: dark`
/// (`src/lib/themes/*.css`). This shell draws only its light and dark token
/// sets, so a WebView theme shows as the one matching its scheme.
pub const DARK_THEME_IDS: &[&str] = &[
    "dark",
    "aurora",
    "catppuccin",
    "desert",
    "gruvbox",
    "hacker",
    "horizon",
    "nord",
    "ocean-blue",
];

/// Whether the `theme` setting draws dark: `system` follows the OS
/// appearance, a known dark WebView theme is dark, anything else (including
/// unknown ids) is light, as the WebView falls back to its first theme.
pub fn theme_is_dark(id: &str, system_dark: bool) -> bool {
    match id {
        "system" => system_dark,
        id => DARK_THEME_IDS.contains(&id),
    }
}

/// The token set for a resolved darkness.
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
            assert_eq!(bar.gutter, 8.0, "{}", t.name);
            assert_eq!(bar.rest_width, 2.0, "a 3px transparent border each side");
            assert_eq!(bar.hover_width, 6.0, "1px border on the hovered thumb");
            assert_eq!(bar.rest_color, t.text_tertiary.mix_transparent(55.0));
            assert_eq!(bar.hover_color, t.accent);
            assert!(bar.rest_color.3 > 0 && bar.rest_color.3 < 255);
        }
    }

    use super::*;

    #[test]
    fn theme_ids_resolve_to_light_or_dark() {
        assert!(!theme_is_dark("light", true));
        assert!(theme_is_dark("dark", false));
        assert!(theme_is_dark("nord", false));
        assert!(!theme_is_dark("solarized-light", true));
        assert!(
            !theme_is_dark("no-such-theme", true),
            "unknown ids fall back to light"
        );
        assert!(theme_is_dark("system", true));
        assert!(!theme_is_dark("system", false));
        assert!(tokens(true).dark && !tokens(false).dark);
    }

    #[test]
    fn parse_and_mix() {
        assert_eq!(Rgba::parse("#0066cc"), Some(Rgba(0, 0x66, 0xcc, 255)));
        assert_eq!(Rgba::parse("0066cc"), None);
        assert_eq!(Rgba::parse("#06c"), None);
        assert_eq!(Rgba::parse("#zzzzzz"), None);
        assert_eq!(Rgba::hex(0x0066cc).mix_transparent(8.0).3, 20);
    }

    /// WCAG 2.1 AA (4.5:1) for body text on every surface it is drawn on,
    /// composited over the window background (plan D1 contrast gate).
    #[test]
    fn text_meets_wcag_aa_on_every_surface() {
        for t in [LIGHT, DARK] {
            for surface in [t.card, t.card_secondary, t.acrylic, t.hover, t.selection()] {
                let bg = surface.over(t.background);
                for (label, fg) in [("primary", t.text_primary), ("secondary", t.text_secondary)] {
                    let ratio = fg.contrast(bg);
                    assert!(
                        ratio >= 4.5,
                        "{} {label} text on {surface:?}: {ratio:.2}",
                        t.name
                    );
                }
            }
            assert!(
                t.text_on_accent.contrast(t.accent) >= 4.5,
                "{} on-accent",
                t.name
            );
        }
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
                        "{} {tone:?} on {surface:?}: {ratio:.2}",
                        t.name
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
