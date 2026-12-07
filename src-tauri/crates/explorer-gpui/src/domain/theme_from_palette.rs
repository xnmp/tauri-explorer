//! Theme generation from an extracted image palette (#203, #791).
//!
//! Pure port of `src/lib/domain/theme-from-palette.ts`: dominant palette hex
//! colours in, complete WCAG AA theme CSS out (`--theme-name`,
//! `--background-solid`, `--divider`, `--accent`, contrast-solved `--text-*`
//! and `-text` companion tokens).

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

/// OKLCH colour: perceptual lightness 0..=1, chroma >= 0, hue in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedTheme {
    pub id: String,
    pub name: String,
    pub css: String,
    pub dark: bool,
}

/// Contrast every generated text token must reach against its worst surface.
/// Above WCAG AA's 4.5:1 so 8-bit hex rounding cannot drop a token below it (#791).
const TEXT_CONTRAST_TARGET: f64 = 4.6;
/// Accent tint behind selected rows and active items (components use <= 20%).
const SELECTED_ACCENT_ALPHA: f64 = 0.2;
/// Minimum worst-case ratio between secondary and tertiary text.
const TIER_STEP: f64 = 1.2;
/// White/black text must reach this so three AA tiers fit (4.6 * 1.4).
const MIN_HEADROOM: f64 = 6.5;

const SYSTEM_FILLS: [(&str, &str); 3] = [
    ("system-critical", "#ef5350"),
    ("system-success", "#66bb6a"),
    ("system-caution", "#ffa726"),
];

const BLACK: Rgb = Rgb {
    r: 8.0,
    g: 9.0,
    b: 12.0,
};
const WHITE: Rgb = Rgb {
    r: 248.0,
    g: 249.0,
    b: 252.0,
};

/// JavaScript `Math.round` (rounds half toward +∞, matching TS `Math.round`).
fn js_round(v: f64) -> i64 {
    (v + 0.5).floor() as i64
}

pub fn hex_to_rgb(hex: &str) -> Option<Rgb> {
    let trimmed = hex.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    Some(Rgb {
        r: ((n >> 16) & 0xff) as f64,
        g: ((n >> 8) & 0xff) as f64,
        b: (n & 0xff) as f64,
    })
}

pub fn rgb_to_hex(c: Rgb) -> String {
    let ch = |v: f64| js_round(v.clamp(0.0, 255.0)).clamp(0, 255) as u8;
    format!("#{:02x}{:02x}{:02x}", ch(c.r), ch(c.g), ch(c.b))
}

/// WCAG relative luminance, 0 (black) ..= 1 (white).
pub fn luminance(c: Rgb) -> f64 {
    let lin = |v: f64| {
        let s = v / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// Saturation in [0, 1] (HSL definition).
fn saturation(c: Rgb) -> f64 {
    let max = c.r.max(c.g).max(c.b) / 255.0;
    let min = c.r.min(c.g).min(c.b) / 255.0;
    if max == min {
        return 0.0;
    }
    let l = (max + min) / 2.0;
    let d = max - min;
    if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    }
}

/// WCAG contrast ratio, 1 (identical) ..= 21 (black on white).
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn to_linear(v: f64) -> f64 {
    let s = v / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(v: f64) -> f64 {
    255.0
        * if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
}

pub fn rgb_to_oklch(c: Rgb) -> Oklch {
    let (lr, lg, lb) = (to_linear(c.r), to_linear(c.g), to_linear(c.b));
    let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
    let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
    let big_l = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    let b = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    Oklch {
        l: big_l,
        c: a.hypot(b),
        h: ((b.atan2(a) * 180.0) / std::f64::consts::PI + 360.0) % 360.0,
    }
}

fn oklch_to_linear(color: Oklch) -> [f64; 3] {
    let rad = (color.h * std::f64::consts::PI) / 180.0;
    let a = color.c * rad.cos();
    let b = color.c * rad.sin();
    let l = (color.l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (color.l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (color.l - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ]
}

fn oklch_to_rgb(color: Oklch) -> Rgb {
    let in_gamut = |c: f64| {
        oklch_to_linear(Oklch { c, ..color })
            .into_iter()
            .all(|v| (-1e-6..=1.0 + 1e-6).contains(&v))
    };
    let mut c = color.c;
    if !in_gamut(c) {
        let mut lo = 0.0;
        for _ in 0..24 {
            let mid = (lo + c) / 2.0;
            if in_gamut(mid) {
                lo = mid;
            } else {
                c = mid;
            }
        }
        c = lo;
    }
    let lin = oklch_to_linear(Oklch {
        l: color.l.clamp(0.0, 1.0),
        c,
        h: color.h,
    });
    let ch = |v: f64| js_round(from_linear(v.clamp(0.0, 1.0)).clamp(0.0, 255.0)) as f64;
    Rgb {
        r: ch(lin[0]),
        g: ch(lin[1]),
        b: ch(lin[2]),
    }
}

fn worst_contrast(text: Rgb, surfaces: &[Rgb]) -> f64 {
    surfaces
        .iter()
        .map(|&s| contrast_ratio(text, s))
        .fold(f64::INFINITY, f64::min)
}

fn solve_text_lightness(seed: Rgb, target: f64, surfaces: &[Rgb], lighter: bool) -> Rgb {
    let Oklch { c, h, .. } = rgb_to_oklch(seed);
    let at = |l: f64| oklch_to_rgb(Oklch { l, c, h });
    let mut pass = if lighter { 1.0 } else { 0.0 };
    let mut fail = if lighter { 0.0 } else { 1.0 };
    for _ in 0..30 {
        let mid = (pass + fail) / 2.0;
        if worst_contrast(at(mid), surfaces) >= target {
            pass = mid;
        } else {
            fail = mid;
        }
    }
    let solved = at(pass);
    if worst_contrast(solved, surfaces) >= target {
        return solved;
    }
    if lighter {
        Rgb {
            r: 255.0,
            g: 255.0,
            b: 255.0,
        }
    } else {
        Rgb {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        }
    }
}

fn over(top: Rgb, alpha: f64, under: Rgb) -> Rgb {
    let ch = |t: f64, u: f64| {
        js_round(js_round(t) as f64 * alpha + js_round(u) as f64 * (1.0 - alpha)) as f64
    };
    Rgb {
        r: ch(top.r, under.r),
        g: ch(top.g, under.g),
        b: ch(top.b, under.b),
    }
}

pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    Rgb {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
    }
}

fn rgba(c: Rgb, a: f64) -> String {
    let ch = |v: f64| js_round(v);
    let a_str = if (a - a.round()).abs() < 1e-12 {
        format!("{}", a.round() as i64)
    } else {
        format!("{a}")
    };
    format!("rgba({}, {}, {}, {})", ch(c.r), ch(c.g), ch(c.b), a_str)
}

/// A filesystem- and CSS-safe theme id from an arbitrary image name.
pub fn theme_id_from_name(image_name: &str) -> String {
    // TS `replace(/\.[^.]+$/, "")`: the last dot and what follows it,
    // even a leading one (`.png` has no stem).
    let stem = match image_name.rfind('.') {
        Some(i) if i + 1 < image_name.len() => &image_name[..i],
        _ => image_name,
    };
    let mut slug = String::new();
    let mut last_dash = true;
    for ch in stem.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let clipped: String = slug.chars().take(40).collect();
    let base = if clipped.is_empty() {
        "theme"
    } else {
        &clipped
    };
    format!("img-{base}")
}

/// Build a complete theme from dominant hex colors (dominant first).
pub fn build_theme(hex_colors: &[String], id: &str, name: &str) -> Option<GeneratedTheme> {
    let colors: Vec<Rgb> = hex_colors.iter().filter_map(|h| hex_to_rgb(h)).collect();
    if colors.is_empty() {
        return None;
    }

    let dominant = colors[0];
    let dark = luminance(dominant) < 0.4;

    let mut bg = if dark {
        mix(dominant, BLACK, 0.72)
    } else {
        mix(dominant, WHITE, 0.78)
    };
    let bg_lum = luminance(bg);

    let mut by_sat = colors.clone();
    by_sat.sort_by(|a, b| saturation(*b).total_cmp(&saturation(*a)));
    let accent = by_sat
        .into_iter()
        .find(|c| (luminance(*c) - bg_lum).abs() > 0.08)
        .unwrap_or_else(|| mix(dominant, if dark { WHITE } else { BLACK }, 0.5));
    let accent_adj = if dark {
        if luminance(accent) < 0.18 {
            mix(accent, WHITE, 0.35)
        } else {
            accent
        }
    } else if luminance(accent) > 0.6 {
        mix(accent, BLACK, 0.35)
    } else {
        accent
    };

    let toward = if dark { WHITE } else { BLACK };
    let extreme = if dark {
        Rgb {
            r: 255.0,
            g: 255.0,
            b: 255.0,
        }
    } else {
        Rgb {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        }
    };
    let quantize = |c: Rgb| hex_to_rgb(&rgb_to_hex(c)).unwrap();
    let surfaces_for = |base: Rgb, ink: Rgb| -> [Rgb; 7] {
        let card = over(mix(base, toward, 0.09), 0.45, base);
        [
            quantize(base),
            quantize(card),
            quantize(over(mix(base, toward, 0.05), 0.4, base)),
            quantize(mix(base, toward, 0.03)),
            quantize(over(ink, 0.055, base)),
            quantize(over(ink, 0.055, card)),
            quantize(over(accent_adj, SELECTED_ACCENT_ALPHA, base)),
        ]
    };
    let ink_for = |base: Rgb| {
        if dark {
            mix(WHITE, base, 0.06)
        } else {
            mix(BLACK, base, 0.08)
        }
    };

    let mut surfaces = surfaces_for(bg, ink_for(bg));
    for _ in 0..24 {
        if worst_contrast(extreme, &surfaces) >= MIN_HEADROOM {
            break;
        }
        bg = mix(bg, if dark { BLACK } else { WHITE }, 0.2);
        surfaces = surfaces_for(bg, ink_for(bg));
    }
    let max_contrast = worst_contrast(extreme, &surfaces);

    let ink = ink_for(bg);
    let solve = |seed: Rgb, target: f64| solve_text_lightness(seed, target, &surfaces, dark);
    let text_faint = solve(
        mix(ink, bg, 0.68),
        worst_contrast(mix(ink, bg, 0.68), &surfaces)
            // TS `clamp`: `Math.max(lo, Math.min(hi, v))`, which gives `lo`
            // (never panics) when the surfaces leave less headroom than it.
            .min(max_contrast / 1.4)
            .max(TEXT_CONTRAST_TARGET),
    );
    let faint_ratio = worst_contrast(text_faint, &surfaces);
    let text_dim = solve(
        mix(ink, bg, 0.42),
        worst_contrast(mix(ink, bg, 0.42), &surfaces)
            .max(TIER_STEP * faint_ratio)
            .min(max_contrast / 1.1),
    );
    let text = solve(
        ink,
        worst_contrast(ink, &surfaces)
            .max(1.05 * worst_contrast(text_dim, &surfaces))
            .min(max_contrast),
    );

    let fill_text = |token: &str, fill: Rgb| -> String {
        if worst_contrast(fill, &surfaces) >= TEXT_CONTRAST_TARGET {
            String::new()
        } else {
            format!(
                "\n  --{token}-text: {};",
                rgb_to_hex(solve(fill, TEXT_CONTRAST_TARGET))
            )
        }
    };
    let mut status_text = String::new();
    for (token, hex) in SYSTEM_FILLS {
        status_text.push_str(&fill_text(token, hex_to_rgb(hex).unwrap()));
    }

    let raise = |t: f64| rgb_to_hex(mix(bg, if dark { WHITE } else { BLACK }, t));
    let on_accent = if luminance(accent_adj) > 0.45 {
        rgb_to_hex(BLACK)
    } else {
        rgb_to_hex(WHITE)
    };

    let comment_name = name.replace("*/", "* /");
    let mut css_name = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            '\\' | '"' => {
                css_name.push('\\');
                css_name.push(ch);
            }
            '\r' | '\n' | '\x0c' => css_name.push(' '),
            _ => css_name.push(ch),
        }
    }

    let scheme = if dark { "dark" } else { "light" };
    let accent_text = fill_text("accent", accent_adj);
    let css = format!(
        "/* Generated by Theme from Image — source: {comment_name} */
[data-theme=\"{id}\"] {{
  color-scheme: {scheme};

  --theme-name: \"{css_name}\";
  --theme-description: \"Generated from an image\";

  --accent: {accent};
  --accent-light: {accent_light};
  --accent-dark: {accent_dark};{accent_text}
  --text-primary: {text_primary};
  --text-secondary: {text_secondary};
  --text-tertiary: {text_tertiary};
  --text-on-accent: {on_accent};

  --background-solid: {bg_hex};
  --background-mica: {bg_mica};
  --background-acrylic: {bg_acrylic};
  --background-card: {bg_card};
  --background-card-secondary: {bg_card_sec};
  --miller-bg: {miller_bg};
  --content-bg: {content_bg};

  --surface-stroke: {surface_stroke};
  --surface-stroke-flyout: {surface_stroke_flyout};
  --divider: {divider};

  --control-fill: {control_fill};
  --control-fill-secondary: {control_fill_sec};
  --control-fill-tertiary: {control_fill_tert};
  --control-fill-disabled: {control_fill_dis};
  --subtle-fill: transparent;
  --subtle-fill-secondary: {subtle_sec};
  --subtle-fill-tertiary: {subtle_tert};
  --control-stroke: {control_stroke};
  --control-stroke-secondary: {control_stroke_sec};

  --address-bar-bg: {addr_bg};
  --address-bar-stroke: {addr_stroke};
  --address-bar-highlight: {addr_hl};
  --address-bar-bg-hover: {addr_bg_h};
  --address-bar-stroke-hover: {addr_stroke_h};

  --focus-stroke-outer: {accent};
  --focus-stroke-inner: {focus_inner};

  --system-critical: {sys_crit};
  --system-success: {sys_succ};
  --system-caution: {sys_caut};{status_text}

  --shadow-flyout: 0 8px 16px {sh_flyout};
  --shadow-dialog: 0 32px 64px {sh_dialog};
  --shadow-tooltip: 0 4px 8px {sh_tooltip};
  --shadow-card: 0 2px 4px {sh_card};
  --shadow-subtle: 0 1px 2px {sh_subtle};
  --mica-overlay: {mica_overlay};

  --sidebar-opacity: 1;
  --toolbar-opacity: 1;
  --content-opacity: 1;
  --titlebar-opacity: 1;
  --statusbar-opacity: 1;
}}
",
        accent = rgb_to_hex(accent_adj),
        accent_light = rgb_to_hex(mix(accent_adj, WHITE, 0.25)),
        accent_dark = rgb_to_hex(mix(accent_adj, BLACK, 0.25)),
        text_primary = rgb_to_hex(text),
        text_secondary = rgb_to_hex(text_dim),
        text_tertiary = rgb_to_hex(text_faint),
        bg_hex = rgb_to_hex(bg),
        bg_mica = rgba(bg, 0.86),
        bg_acrylic = rgba(mix(bg, toward, 0.04), 0.8),
        bg_card = rgba(mix(bg, toward, 0.09), 0.45),
        bg_card_sec = rgba(mix(bg, toward, 0.05), 0.4),
        miller_bg = raise(0.03),
        content_bg = rgba(bg, 0.35),
        surface_stroke = rgba(ink, 0.09),
        surface_stroke_flyout = rgba(ink, 0.14),
        divider = rgba(ink, 0.1),
        control_fill = rgba(ink, 0.055),
        control_fill_sec = rgba(ink, 0.085),
        control_fill_tert = rgba(ink, 0.03),
        control_fill_dis = rgba(ink, 0.02),
        subtle_sec = rgba(ink, 0.055),
        subtle_tert = rgba(ink, 0.03),
        control_stroke = rgba(ink, 0.14),
        control_stroke_sec = rgba(ink, 0.08),
        addr_bg = rgba(mix(bg, toward, 0.05), 0.6),
        addr_stroke = rgba(ink, 0.1),
        addr_hl = rgba(accent_adj, 0.4),
        addr_bg_h = rgba(mix(bg, toward, 0.08), 0.7),
        addr_stroke_h = rgba(ink, 0.16),
        focus_inner = rgba(bg, 1.0),
        sys_crit = SYSTEM_FILLS[0].1,
        sys_succ = SYSTEM_FILLS[1].1,
        sys_caut = SYSTEM_FILLS[2].1,
        sh_flyout = rgba(BLACK, if dark { 0.5 } else { 0.14 }),
        sh_dialog = rgba(BLACK, if dark { 0.6 } else { 0.18 }),
        sh_tooltip = rgba(BLACK, if dark { 0.4 } else { 0.12 }),
        sh_card = rgba(BLACK, if dark { 0.26 } else { 0.06 }),
        sh_subtle = rgba(BLACK, if dark { 0.2 } else { 0.05 }),
        mica_overlay = rgba(bg, 0.5),
    );
    Some(GeneratedTheme {
        id: id.to_string(),
        name: name.to_string(),
        css,
        dark,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::{Rgba, ThemeCatalog};

    /// Independent WCAG 2.1 contrast oracle (separate from production `luminance`).
    fn oracle_contrast(a: Rgba, b: Rgba) -> f64 {
        let lum = |c: Rgba| {
            let ch = |v: u8| {
                let s = v as f64 / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c.0) + 0.7152 * ch(c.1) + 0.0722 * ch(c.2)
        };
        let (la, lb) = (lum(a), lum(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    fn mulberry32(mut seed: u32) -> impl FnMut() -> f64 {
        move || {
            seed = seed.wrapping_add(0x6d2b79f5);
            let mut t = (seed ^ (seed >> 15)).wrapping_mul(1 | seed);
            t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
            ((t ^ (t >> 14)) as f64) / 4294967296.0
        }
    }

    #[test]
    fn theme_id_from_name_sanitizes_filenames() {
        assert_eq!(theme_id_from_name("photo1.jpg"), "img-photo1");
        assert_eq!(
            theme_id_from_name("Sunset Over Ocean.PNG"),
            "img-sunset-over-ocean"
        );
        assert_eq!(theme_id_from_name("!!!.png"), "img-theme");
        assert_eq!(theme_id_from_name(".png"), "img-theme");
        assert_eq!(theme_id_from_name("archive."), "img-archive");
    }

    /// Golden check against `e2e/theme-from-image.spec.ts`'s mock palette.
    #[test]
    fn mock_palette_drives_the_orange_accent_and_parses_in_theme_catalog() {
        let palette: Vec<String> = [
            "#1a2233", "#5de5d5", "#31425c", "#d98500", "#88a0c8", "#223044",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let theme = build_theme(&palette, "img-photo1", "photo1").unwrap();
        assert!(theme.dark);
        let catalog = ThemeCatalog::new(&[(format!("{}.css", theme.id), theme.css.clone())]);
        let tokens = catalog.tokens(&theme.id, false);
        assert_eq!(tokens.accent, Rgba::hex(0xd98500));
        assert_eq!(catalog.resolve(&theme.id, false).name, "photo1");
    }

    /// `#791` (`L:791-generated-theme-contrast`, `C:39435d5dc`): mirrors
    /// `tests/domain/theme-from-palette-contrast.test.ts` across all 6 palette
    /// families using an independent WCAG 2.1 contrast oracle over the emitted
    /// CSS parsed back through `ThemeCatalog`.
    #[test]
    fn generated_themes_meet_wcag_aa_on_all_composited_surfaces() {
        let mut rand = mulberry32(791);
        let mut byte = |lo: u8, hi: u8| lo + (rand() * ((hi - lo) as f64 + 1.0)).floor() as u8;
        let hex = |r: u8, g: u8, b: u8| format!("#{r:02x}{g:02x}{b:02x}");

        let mut palettes: Vec<Vec<String>> = Vec::new();
        for _ in 0..40 {
            let d = hex(byte(0, 90), byte(0, 90), byte(0, 90));
            let a1 = hex(byte(0, 255), byte(0, 255), byte(0, 255));
            let a2 = hex(byte(0, 255), byte(0, 255), byte(0, 255));
            palettes.push(vec![d, a1, a2]);

            let l = hex(byte(170, 255), byte(170, 255), byte(170, 255));
            let b1 = hex(byte(0, 255), byte(0, 255), byte(0, 255));
            let b2 = hex(byte(0, 255), byte(0, 255), byte(0, 255));
            palettes.push(vec![l, b1, b2]);

            let g1 = byte(0, 255);
            let g2 = byte(0, 255);
            palettes.push(vec![hex(g1, g1, g1), hex(g2, g2, g2)]);

            let s = hex(byte(0, 255), byte(0, 255), byte(0, 255));
            palettes.push(vec![s]);

            let mv = byte(150, 185);
            let m = hex(mv, mv, mv);
            let m2 = hex(byte(0, 255), byte(0, 255), byte(0, 255));
            palettes.push(vec![m, m2]);
        }
        for reg in [
            vec!["#aaaaaa", "#ffffff", "#ffff00"],
            vec!["#a9a9a9", "#f0f0f0"],
            vec!["#b4b4b4", "#ffe066", "#a0ffa0"],
            vec!["#f2ead9", "#ffd6e0", "#c8b89a"],
            vec!["#ffffff"],
            vec!["#000000"],
            vec!["#808080"],
            vec!["#101418", "#1a1d22", "#22262c"],
            vec!["#00ff00", "#ff00ff", "#00ffff"],
        ] {
            palettes.push(reg.into_iter().map(String::from).collect());
        }

        for (i, palette) in palettes.iter().enumerate() {
            let id = format!("img-case-{i}");
            let theme = build_theme(palette, &id, &format!("Case {i}")).unwrap();
            let catalog = ThemeCatalog::new(&[(format!("{id}.css"), theme.css.clone())]);
            let t = catalog.tokens(&id, false);
            let solid = t.background;
            let card = t.card.over(solid);
            let card_sec = t.card_secondary.over(solid);
            let hover_solid = t.hover.over(solid);
            let hover_card = t.hover.over(card);
            let selected = t.accent.mix_transparent(20.0).over(solid);
            let surfs = [solid, card, card_sec, hover_solid, hover_card, selected];

            let worst = |fg: Rgba| {
                surfs
                    .iter()
                    .map(|&s| oracle_contrast(fg, s))
                    .fold(f64::INFINITY, f64::min)
            };
            let p = worst(t.text_primary);
            let s = worst(t.text_secondary);
            let f = worst(t.text_tertiary);
            assert!(p >= 4.5, "case {i} {palette:?}: primary {p:.2}");
            assert!(s >= 4.5, "case {i} {palette:?}: secondary {s:.2}");
            assert!(f >= 4.5, "case {i} {palette:?}: tertiary {f:.2}");
            assert!(
                p > s && s > f && s >= 1.2 * f,
                "case {i} {palette:?}: hierarchy {p:.2}/{s:.2}/{f:.2}"
            );
            for (name, fg) in [
                ("accent-text", t.status_text.accent),
                ("critical-text", t.status_text.critical),
                ("success-text", t.status_text.success),
                ("caution-text", t.status_text.caution),
            ] {
                let r = worst(fg);
                assert!(r >= 4.5, "case {i} {palette:?}: {name} {r:.2}");
            }
        }
    }

    #[test]
    fn malformed_palettes_return_none_or_ignore_invalid_entries() {
        for bad in [
            vec![],
            vec![""],
            vec!["#"],
            vec!["#12"],
            vec!["#1234567"],
            vec!["red"],
            vec!["#gggggg"],
        ] {
            let input: Vec<String> = bad.into_iter().map(String::from).collect();
            assert!(build_theme(&input, "img-bad", "Bad").is_none());
        }
        let mixed: Vec<String> = ["zzz", "#a9a9a9", "#12", "#ffffff"]
            .into_iter()
            .map(String::from)
            .collect();
        let theme = build_theme(&mixed, "img-m", "M").unwrap();
        assert!(theme.css.contains("[data-theme=\"img-m\"]"));
    }

    /// Golden: the WebView's own `buildTheme` (`theme-from-palette.ts`), run
    /// under bun on six palettes (`testdata/theme_from_palette_golden.ts`),
    /// emits exactly the stylesheet this port does.
    #[test]
    fn matches_the_webviews_build_theme_byte_for_byte() {
        let golden: serde_json::Value =
            serde_json::from_str(include_str!("testdata/theme_from_palette_golden.json")).unwrap();
        let palettes: [(&str, &[&str]); 6] = [
            (
                "night",
                &[
                    "#1a2233", "#5de5d5", "#31425c", "#d98500", "#88a0c8", "#223044",
                ],
            ),
            (
                "beach",
                &[
                    "#f4e9d8", "#e0c9a6", "#3a7ca5", "#d9a05b", "#ffffff", "#81c3d7",
                ],
            ),
            (
                "forest",
                &["#0b2412", "#2e5e3a", "#86a873", "#d6e2c4", "#5b3a29"],
            ),
            ("mono-grey", &["#808080", "#7a7a7a", "#858585"]),
            ("neon", &["#ff00ff", "#00ffff", "#111111", "#ffff00"]),
            ("one", &["#334455"]),
        ];
        for (name, colors) in palettes {
            let colors: Vec<String> = colors.iter().map(|c| c.to_string()).collect();
            let theme = build_theme(&colors, &format!("img-{name}"), name).unwrap();
            let want = &golden[name];
            assert_eq!(theme.dark, want["dark"].as_bool().unwrap(), "{name}: dark");
            let want_css = want["css"].as_str().unwrap();
            if theme.css != want_css {
                let first = theme
                    .css
                    .lines()
                    .zip(want_css.lines())
                    .find(|(a, b)| a != b);
                panic!("{name}: the CSS differs from the WebView's at {first:?}");
            }
        }
    }
}
