//! Translucency Opacity (#1735, #1757): maps the single 20–100% slider to
//! the CSS coverage variables of the window material contract
//! (`src/lib/domain/vibrancy-opacity.ts`).
//!
//! Pure, GPUI-free domain math.

use std::collections::HashMap;

pub const TRANSLUCENCY_OPACITY_MIN: u32 = 20;
pub const TRANSLUCENCY_OPACITY_MAX: u32 = 100;
pub const TRANSLUCENCY_OPACITY_DEFAULT: u32 = 55;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VibrancyCoverage {
    pub island: f64,
    pub structural: f64,
    pub body: f64,
}

type Anchors = [f64; 3];

const LIGHT_ISLAND: Anchors = [0.8, 0.983, 1.0];
const LIGHT_STRUCTURAL: Anchors = [0.45, 0.762, 1.0];
const LIGHT_BODY: Anchors = [0.05, 0.15, 0.275];

const DARK_ISLAND: Anchors = [0.2, 0.545, 1.0];
const DARK_STRUCTURAL_RATIO: f64 = 0.48 / 0.545;
const DARK_BODY_RATIO: f64 = 0.3 / 0.545;

const STRIP_TRANSLUCENT: (f64, f64) = (0.35, 0.5);
const STRIP_OPAQUE: (f64, f64) = (0.62, 0.9);

const WINDOW_LIGHT: Anchors = [0.05, 0.15, 0.4];
const WINDOW_DARK: Anchors = [0.2, 0.55, 1.0];

const SURFACE: Anchors = [0.74, 0.82, 1.0];

pub fn clamp_translucency_opacity(percent: f64) -> f64 {
    if !percent.is_finite() {
        return TRANSLUCENCY_OPACITY_DEFAULT as f64;
    }
    percent.clamp(
        TRANSLUCENCY_OPACITY_MIN as f64,
        TRANSLUCENCY_OPACITY_MAX as f64,
    )
}

pub fn clamp_opacity_u32(percent: u32) -> u32 {
    percent.clamp(TRANSLUCENCY_OPACITY_MIN, TRANSLUCENCY_OPACITY_MAX)
}

fn through([lo, mid, hi]: Anchors, percent: f64) -> f64 {
    let min = TRANSLUCENCY_OPACITY_MIN as f64;
    let max = TRANSLUCENCY_OPACITY_MAX as f64;
    let def = TRANSLUCENCY_OPACITY_DEFAULT as f64;
    if percent <= def {
        lo + ((mid - lo) * (percent - min)) / (def - min)
    } else {
        mid + ((hi - mid) * (percent - def)) / (max - def)
    }
}

fn tidy(n: f64) -> f64 {
    ((n * 1e6).round() / 1e6).clamp(0.0, 1.0)
}

pub fn light_coverage(percent: f64) -> VibrancyCoverage {
    let p = clamp_translucency_opacity(percent);
    VibrancyCoverage {
        island: tidy(through(LIGHT_ISLAND, p)),
        structural: tidy(through(LIGHT_STRUCTURAL, p)),
        body: tidy(through(LIGHT_BODY, p)),
    }
}

pub fn dark_coverage(percent: f64) -> VibrancyCoverage {
    let island = through(DARK_ISLAND, clamp_translucency_opacity(percent));
    VibrancyCoverage {
        island: tidy(island),
        structural: tidy(island * DARK_STRUCTURAL_RATIO),
        body: tidy(island * DARK_BODY_RATIO),
    }
}

/// `1` at the slider's solid end (100%), `0` below it.
pub fn material_opaque(percent: f64) -> u8 {
    if clamp_translucency_opacity(percent) >= TRANSLUCENCY_OPACITY_MAX as f64 {
        1
    } else {
        0
    }
}

/// Share of the strip shade colour Floating Islands paints, `(light, dark)`.
pub fn strip_shade_share(percent: f64) -> (f64, f64) {
    if material_opaque(percent) != 0 {
        STRIP_OPAQUE
    } else {
        STRIP_TRANSLUCENT
    }
}

/// Coverage of the window tint for layouts without islands, `(light, dark)`.
pub fn window_coverage(percent: f64) -> (f64, f64) {
    let p = clamp_translucency_opacity(percent);
    (
        tidy(through(WINDOW_LIGHT, p)),
        tidy(through(WINDOW_DARK, p)),
    )
}

/// Share of the material every surface of a flat layout hides (#1789).
pub fn surface_coverage(percent: f64) -> f64 {
    tidy(through(SURFACE, clamp_translucency_opacity(percent)))
}

/// Alpha a dark content island paints over the window body.
pub fn dark_island_alpha(percent: f64) -> f64 {
    let VibrancyCoverage { island, body, .. } = dark_coverage(percent);
    1.0 - (1.0 - island) / (1.0 - body)
}

/// The slider percent whose dark island alpha is closest to `alpha` (0..=1),
/// used when migrating legacy `windowsBackdropOpacity` (#1757).
pub fn opacity_for_island_alpha(alpha: f64) -> u32 {
    if !alpha.is_finite() {
        return TRANSLUCENCY_OPACITY_DEFAULT;
    }
    let mut best = TRANSLUCENCY_OPACITY_MIN;
    let mut best_diff = (dark_island_alpha(best as f64) - alpha).abs();
    for p in (TRANSLUCENCY_OPACITY_MIN + 1)..=TRANSLUCENCY_OPACITY_MAX {
        let diff = (dark_island_alpha(p as f64) - alpha).abs();
        if diff < best_diff {
            best = p;
            best_diff = diff;
        }
    }
    best
}

fn fmt(v: f64) -> String {
    // Strip trailing zeros after decimal point to match JS String(number).
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// The 12 inline custom properties for a slider percent (without leading `--`
/// as keys, matching `ThemeVars::lookup`).
pub fn vibrancy_coverage_variables(percent: f64) -> HashMap<String, String> {
    let l = light_coverage(percent);
    let d = dark_coverage(percent);
    let (wl, wd) = window_coverage(percent);
    let (sl, sd) = strip_shade_share(percent);
    let mut map = HashMap::with_capacity(12);
    map.insert("island-coverage".into(), fmt(l.island));
    map.insert("island-structural-coverage".into(), fmt(l.structural));
    map.insert("island-body-coverage".into(), fmt(l.body));
    map.insert("island-coverage-dark".into(), fmt(d.island));
    map.insert("island-structural-coverage-dark".into(), fmt(d.structural));
    map.insert("island-body-coverage-dark".into(), fmt(d.body));
    map.insert("material-window-coverage".into(), fmt(wl));
    map.insert("material-window-coverage-dark".into(), fmt(wd));
    map.insert(
        "material-surface-coverage".into(),
        fmt(surface_coverage(percent)),
    );
    map.insert("island-strip-shade".into(), fmt(sl));
    map.insert("island-strip-shade-dark".into(), fmt(sd));
    map.insert(
        "material-opaque".into(),
        material_opaque(percent).to_string(),
    );
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_percent_reproduces_css_literal_defaults() {
        let l = light_coverage(55.0);
        assert_eq!(l.island, 0.983);
        assert_eq!(l.structural, 0.762);
        assert_eq!(l.body, 0.15);

        let d = dark_coverage(55.0);
        assert_eq!(d.island, 0.545);
        assert_eq!(d.structural, 0.48);
        assert_eq!(d.body, 0.3);

        assert_eq!(window_coverage(55.0), (0.15, 0.55));
        assert_eq!(surface_coverage(55.0), 0.82);
        assert_eq!(strip_shade_share(55.0), (0.35, 0.5));
        assert_eq!(material_opaque(55.0), 0);
    }

    #[test]
    fn solid_end_sets_material_opaque_and_full_coverage() {
        assert_eq!(material_opaque(100.0), 1);
        assert_eq!(dark_coverage(100.0).island, 1.0);
        assert_eq!(light_coverage(100.0).island, 1.0);
        assert_eq!(surface_coverage(100.0), 1.0);
        assert_eq!(strip_shade_share(100.0), (0.62, 0.9));
    }

    #[test]
    fn legacy_windows_backdrop_opacity_65_maps_to_81() {
        // e2e/translucency-opacity.spec.ts: migrated 65% Windows backdrop -> slider 81.
        assert_eq!(opacity_for_island_alpha(0.65), 81);
        let d = dark_coverage(81.0);
        assert!((d.island - 0.808).abs() <= 0.005);
        assert!((d.structural - 0.712).abs() <= 0.005);
    }

    #[test]
    fn monotonic_and_bounded_across_range() {
        let mut prev_l = light_coverage(20.0);
        let mut prev_d = dark_coverage(20.0);
        for p in 21..=100 {
            let l = light_coverage(p as f64);
            let d = dark_coverage(p as f64);
            assert!(l.island >= prev_l.island && l.island <= 1.0);
            assert!(l.structural >= prev_l.structural && l.structural <= 1.0);
            assert!(l.body >= prev_l.body && l.body < 1.0);
            assert!(d.island >= prev_d.island && d.island <= 1.0);
            assert!(d.structural >= prev_d.structural && d.structural <= 1.0);
            assert!(d.body >= prev_d.body && d.body < 1.0);
            prev_l = l;
            prev_d = d;
        }
    }
}
