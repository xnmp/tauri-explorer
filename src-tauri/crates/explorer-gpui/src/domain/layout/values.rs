//! CSS values as the shell draws them: lengths, font stacks, shadows,
//! borders and backgrounds.

use super::*;

/// A `px` length (`0` included).
pub(super) fn px(value: &str) -> Option<f32> {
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
pub(super) fn words(value: &str) -> Vec<&str> {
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
pub(super) fn shadows(value: &str, dark: bool) -> Vec<Shadow> {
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
pub(super) fn border(value: &str, dark: bool) -> Option<Stroke> {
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
pub(super) fn edges(value: &str) -> Option<[f32; 4]> {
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
pub(super) fn background(value: &str, dark: bool) -> Option<Background> {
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
pub(super) fn flatten(bg: &Background) -> Rgba {
    bg.layers.iter().rev().fold(bg.color, |acc, g| {
        let stops = match g {
            Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => stops,
        };
        stops.first().map(|s| over_any(s.0, acc)).unwrap_or(acc)
    })
}
