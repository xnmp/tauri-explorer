//! The terminal's colours from the active theme (`domain/terminal-theme.ts`,
//! #139, #1651): the pane card composited over the solid base as the
//! background, so the terminal reads as the same surface as the panes; the
//! accent for the cursor and selection; status colours and the accent for
//! red, green, yellow and blue; the text ramp for black and white on light
//! backgrounds; xterm's defaults for the rest. A theme pins any colour with
//! `--terminal-<name>` / `--terminal-bright-<name>`.

use crate::domain::theme::{Rgba, ThemeTokens};

pub const ANSI_NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

/// xterm.js's default 16-colour palette.
const XTERM_DEFAULTS: [u32; 16] = [
    0x2e3436, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf, 0x555753,
    0xef2929, 0x8ae234, 0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalPalette {
    pub background: Rgba,
    pub foreground: Rgba,
    pub cursor: Rgba,
    pub selection: Rgba,
    /// ANSI 0-7, then the bright 8-15.
    pub ansi: [Rgba; 16],
}

/// `buildTerminalTheme`. `var(name)` resolves a theme's own `--terminal-*`
/// variables (without the dashes), `None` when the theme does not set one.
pub fn palette(t: &ThemeTokens, var: impl Fn(&str) -> Option<Rgba>) -> TerminalPalette {
    let background = var("terminal-background").unwrap_or_else(|| t.card.over(t.background));
    let foreground = var("terminal-foreground").unwrap_or(t.text_primary);
    let light = background.luminance() > 0.5;
    let semantic = |name: &str| match name {
        "red" => Some(t.critical),
        "green" => Some(t.success),
        "yellow" => Some(t.caution),
        "blue" => Some(t.accent),
        _ => None,
    };
    let on_light = |name: &str, bright: bool| match (light, name) {
        (true, "black") => Some(if bright {
            t.text_secondary
        } else {
            t.text_primary
        }),
        (true, "white") => Some(if bright {
            t.text_secondary
        } else {
            t.text_tertiary
        }),
        _ => None,
    };
    let mut ansi = XTERM_DEFAULTS.map(Rgba::hex);
    for (i, name) in ANSI_NAMES.iter().enumerate() {
        let normal = var(&format!("terminal-{name}"))
            .or_else(|| semantic(name))
            .or_else(|| on_light(name, false));
        if let Some(c) = normal {
            ansi[i] = c;
        }
        // A bright variant falls back to its normal colour, so a theme's
        // hue is kept for bold output.
        let bright = var(&format!("terminal-bright-{name}"))
            .or_else(|| semantic(name))
            .or_else(|| on_light(name, true))
            .or(normal);
        if let Some(c) = bright {
            ansi[i + 8] = c;
        }
    }
    TerminalPalette {
        background,
        foreground,
        cursor: t.accent,
        selection: Rgba(t.accent.0, t.accent.1, t.accent.2, 89),
        ansi,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::tokens;

    #[test]
    fn status_colours_and_the_accent_colour_ansi_output() {
        for dark in [false, true] {
            let t = tokens(dark);
            let p = palette(&t, |_| None);
            assert_eq!(p.ansi[1], t.critical, "red");
            assert_eq!(p.ansi[2], t.success, "green");
            assert_eq!(p.ansi[3], t.caution, "yellow");
            assert_eq!(p.ansi[4], t.accent, "blue");
            assert_eq!(p.ansi[12], t.accent, "bright blue");
            assert_eq!(p.cursor, t.accent);
            assert_eq!(p.foreground, t.text_primary);
            assert_eq!(p.ansi[5], Rgba::hex(0x75507b), "magenta: xterm's");
        }
    }

    #[test]
    fn the_background_is_the_pane_card_over_the_base_not_the_bare_base() {
        let t = tokens(true);
        let p = palette(&t, |_| None);
        assert_eq!(p.background, t.card.over(t.background));
        assert_eq!(p.background.3, 255, "opaque");
    }

    #[test]
    fn light_backgrounds_use_the_text_ramp_for_black_and_white() {
        let t = tokens(false);
        let p = palette(&t, |_| None);
        assert!(p.background.luminance() > 0.5);
        assert_eq!(p.ansi[0], t.text_primary);
        assert_eq!(p.ansi[7], t.text_tertiary);
        assert_eq!(p.ansi[15], t.text_secondary);
        let dark = palette(&tokens(true), |_| None);
        assert_eq!(dark.ansi[0], Rgba::hex(0x2e3436), "dark keeps xterm's");
    }

    #[test]
    fn a_theme_can_pin_any_terminal_colour() {
        let t = tokens(true);
        let pinned = Rgba::hex(0x123456);
        let p = palette(&t, |name| {
            matches!(name, "terminal-background" | "terminal-magenta").then_some(pinned)
        });
        assert_eq!(p.background, pinned);
        assert_eq!(p.ansi[5], pinned);
        assert_eq!(p.ansi[13], pinned, "bright falls back to normal");
    }
}
