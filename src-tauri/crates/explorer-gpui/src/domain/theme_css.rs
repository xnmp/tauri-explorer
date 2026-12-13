//! Colour themes read from the WebView's own CSS (`src/lib/themes/*.css`,
//! user themes in `<config>/themes/*.css`), not transcribed: each
//! `[data-theme="id"]` rule carrying `--theme-name` is a theme, and its
//! custom properties are resolved to colours the way the cascade would.
//!
//! Rules this follows from the WebView (`state/theme.svelte.ts`,
//! `domain/theme-list.ts`):
//! - a theme is a rule whose selector is exactly `[data-theme="id"]` and that
//!   sets `--theme-name`; `--theme-description` and `--theme-order` (999 when
//!   missing) are its metadata;
//! - this shell draws with Premium Theme Effects off, so a
//!   `[data-theme="id"]:not([data-premium="true"])` block overrides the base
//!   block (it is more specific); premium-on blocks are ignored. With
//!   Premium Theme Effects on, [`ThemeDef::premium`] holds the base blocks
//!   alone (#2022: the layouts and the shell read whichever the setting
//!   picks);
//! - several rules for one id merge as the cascade does (later wins), and the
//!   id is listed once with the last definition's metadata (#585);
//! - themes sort by order; an unknown requested id resolves to the first.

use std::collections::HashMap;

use crate::domain::theme::Rgba;

/// One theme: metadata and its custom properties (without the `--`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub order: i64,
    /// `color-scheme: dark`.
    pub dark: bool,
    /// This definition set `color-scheme` itself; one that does not keeps
    /// the scheme an earlier rule for the id gave (the cascade).
    pub scheme_declared: bool,
    pub vars: HashMap<String, String>,
    /// The custom properties with Premium Theme Effects on: the base
    /// blocks without the `:not([data-premium="true"])` overrides.
    pub premium: HashMap<String, String>,
}

impl ThemeDef {
    /// The variables drawn with Premium Theme Effects `on` or off.
    pub fn vars_for(&self, premium: bool) -> &HashMap<String, String> {
        if premium {
            &self.premium
        } else {
            &self.vars
        }
    }
}

/// A parsed stylesheet: its themes and its `:root` defaults.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub themes: Vec<ThemeDef>,
    pub root: HashMap<String, String>,
}

/// Removes `/* … */` comments.
pub(crate) fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The index just past the `}` matching the `{` at `open`.
pub(crate) fn block_end(s: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, c) in s[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return open + i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// `(selector, body)` for every top-level style rule; at-rules are skipped.
pub(crate) fn rules(css: &str) -> Vec<(String, String)> {
    let css = strip_comments(css);
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < css.len() {
        let rest = &css[pos..];
        let Some(brace) = rest.find('{') else { break };
        // An `@import …;` before the next block.
        // Only the text before the block is searched: scanning the whole
        // rest for every rule made a large file quadratic.
        if let Some(semi) = rest[..brace].find(';') {
            if rest[..semi].trim_start().starts_with('@') {
                pos += semi + 1;
                continue;
            }
        }
        let selector = rest[..brace].trim().to_string();
        let end = block_end(&css, pos + brace);
        let closed = css[..end].ends_with('}');
        let body_end = if closed { end - 1 } else { end };
        let body = css[pos + brace + 1..body_end.max(pos + brace + 1)].to_string();
        // An unterminated block is dropped, as a browser drops it.
        if closed && !selector.starts_with('@') && !body.contains('{') {
            out.push((selector, body));
        }
        pos = end;
    }
    out
}

/// `name: value` declarations in source order.
pub(crate) fn declarations(body: &str) -> Vec<(String, String)> {
    body.split(';')
        .filter_map(|decl| {
            let (name, value) = decl.split_once(':')?;
            let value = value.trim().trim_end_matches("!important").trim();
            Some((name.trim().to_string(), value.to_string()))
        })
        .filter(|(n, v)| !n.is_empty() && !v.is_empty())
        .collect()
}

enum Target {
    Base(String),
    PremiumOff(String),
    Root,
}

fn target(selector: &str) -> Option<Target> {
    let selector = selector.trim();
    if selector == ":root" || selector == ":where(:root)" || selector == "html" {
        return Some(Target::Root);
    }
    let rest = selector.strip_prefix("[data-theme=")?;
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[1..];
    let close = rest.find(quote)?;
    let id = rest[..close].to_string();
    let after = rest[close + 1..].strip_prefix(']')?.trim();
    match after.replace(' ', "").as_str() {
        "" => Some(Target::Base(id)),
        ":not([data-premium=\"true\"])" | ":not([data-premium='true'])" => {
            Some(Target::PremiumOff(id))
        }
        _ => None,
    }
}

/// A CSS string token's text: quotes removed, backslash escapes decoded.
fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(s);
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parses one stylesheet.
pub fn parse(css: &str) -> Sheet {
    let mut sheet = Sheet::default();
    // Per id: base vars, premium-off vars, metadata seen, scheme.
    struct Acc {
        base: HashMap<String, String>,
        off: HashMap<String, String>,
        named: bool,
        dark: Option<bool>,
    }
    let mut order: Vec<String> = Vec::new();
    let mut acc: HashMap<String, Acc> = HashMap::new();
    for (selectors, body) in rules(css) {
        let decls = declarations(&body);
        for selector in selectors.split(',') {
            let Some(t) = target(selector) else { continue };
            let (id, premium_off) = match t {
                Target::Root => {
                    for (n, v) in &decls {
                        if let Some(var) = n.strip_prefix("--") {
                            sheet.root.insert(var.to_string(), v.clone());
                        }
                    }
                    continue;
                }
                Target::Base(id) => (id, false),
                Target::PremiumOff(id) => (id, true),
            };
            let entry = acc.entry(id.clone()).or_insert_with(|| {
                order.push(id.clone());
                Acc {
                    base: HashMap::new(),
                    off: HashMap::new(),
                    named: false,
                    dark: None,
                }
            });
            for (n, v) in &decls {
                if n == "color-scheme" && !premium_off {
                    entry.dark = Some(v.split_whitespace().next() == Some("dark"));
                } else if let Some(var) = n.strip_prefix("--") {
                    let map = if premium_off {
                        &mut entry.off
                    } else {
                        &mut entry.base
                    };
                    map.insert(var.to_string(), v.clone());
                    if var == "theme-name" && !premium_off {
                        entry.named = true;
                    }
                }
            }
        }
    }
    for id in order {
        let Some(a) = acc.remove(&id) else { continue };
        if !a.named {
            continue;
        }
        let premium = a.base.clone();
        let mut vars = a.base;
        vars.extend(a.off);
        let mut def = theme_def(id, vars, a.dark.unwrap_or(false));
        def.premium = premium;
        def.scheme_declared = a.dark.is_some();
        sheet.themes.push(def);
    }
    sheet
}

fn theme_def(id: String, vars: HashMap<String, String>, dark: bool) -> ThemeDef {
    let name = vars
        .get("theme-name")
        .map(|n| unquote(n))
        .unwrap_or_default();
    let description = vars
        .get("theme-description")
        .map(|d| unquote(d))
        .unwrap_or_default();
    let order = vars
        .get("theme-order")
        .and_then(|o| o.trim().parse::<i64>().ok())
        .unwrap_or(999);
    ThemeDef {
        id,
        name,
        description,
        order,
        dark,
        scheme_declared: false,
        premium: vars.clone(),
        vars,
    }
}

/// Every theme of `sheets` (built-ins first, then user files in name order),
/// one per id: later rules for an id merge over earlier ones as the cascade
/// does, the last metadata wins, and the list sorts by order (stable).
pub fn merge(sheets: &[Sheet]) -> (Vec<ThemeDef>, HashMap<String, String>) {
    let mut root = HashMap::new();
    let mut themes: Vec<ThemeDef> = Vec::new();
    for sheet in sheets {
        root.extend(sheet.root.clone());
        for t in &sheet.themes {
            match themes.iter().position(|e| e.id == t.id) {
                Some(i) => {
                    let mut vars = std::mem::take(&mut themes[i].vars);
                    vars.extend(t.vars.clone());
                    let mut premium = std::mem::take(&mut themes[i].premium);
                    premium.extend(t.premium.clone());
                    // The id moves to where its last definition stands.
                    let earlier = themes.remove(i);
                    let (dark, declared) = if t.scheme_declared {
                        (t.dark, true)
                    } else {
                        (earlier.dark, earlier.scheme_declared)
                    };
                    let mut merged = theme_def(t.id.clone(), vars, dark);
                    merged.scheme_declared = declared;
                    merged.premium = premium;
                    merged.name = t.name.clone();
                    themes.push(merged);
                }
                None => themes.push(t.clone()),
            }
        }
    }
    themes.sort_by_key(|t| t.order);
    (themes, root)
}

/// Splits function arguments at top-level commas.
pub(crate) fn args(inner: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in inner.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(inner[start..].trim());
    out
}

pub(crate) fn function<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    let rest = value.strip_prefix(name)?.trim_start().strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn channel(v: &str) -> Option<f32> {
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|p| p / 100.0 * 255.0);
    }
    v.parse::<f32>().ok()
}

fn alpha(v: &str) -> Option<f32> {
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|p| p / 100.0);
    }
    v.parse::<f32>().ok()
}

fn hex(digits: &str) -> Option<Rgba> {
    // ASCII hex digits only: `from_str_radix` takes a leading `+`, and a
    // byte slice through a multi-byte character would panic.
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = |s: &str| u8::from_str_radix(s, 16).ok();
    let d = |c: &str| n(&c.repeat(2));
    match digits.len() {
        3 => Some(Rgba(
            d(&digits[0..1])?,
            d(&digits[1..2])?,
            d(&digits[2..3])?,
            255,
        )),
        4 => Some(Rgba(
            d(&digits[0..1])?,
            d(&digits[1..2])?,
            d(&digits[2..3])?,
            d(&digits[3..4])?,
        )),
        6 => Some(Rgba(
            n(&digits[0..2])?,
            n(&digits[2..4])?,
            n(&digits[4..6])?,
            255,
        )),
        8 => Some(Rgba(
            n(&digits[0..2])?,
            n(&digits[2..4])?,
            n(&digits[4..6])?,
            n(&digits[6..8])?,
        )),
        _ => None,
    }
}

fn clamp_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Resolves CSS colour `value` under `lookup` (a custom property's raw
/// value) and the colour scheme: hex, `rgb()`/`rgba()` (comma, space or
/// relative `rgb(from <color> r g b / <alpha>)` syntax),
/// `transparent`/`black`/`white`, `var()` with fallback, `light-dark()` and
/// `color-mix(in srgb, …)`. Gradients, images and anything else are `None`.
pub fn color(value: &str, lookup: &dyn Fn(&str) -> Option<String>, dark: bool) -> Option<Rgba> {
    let [r, g, b, a] = resolve_f32(value, lookup, dark, 0)?;
    Some(Rgba(
        clamp_u8(r),
        clamp_u8(g),
        clamp_u8(b),
        clamp_u8(a.clamp(0.0, 1.0) * 255.0),
    ))
}

/// Resolves a CSS `box-shadow` (`--shadow-dialog`): `none`, or up to two
/// comma-separated layers of `[inset] <x> <y> [<blur> [<spread>]] <color>`
/// with pixel lengths, through `var()` and with colours as [`color`] reads
/// them. Lengths round to whole pixels; layers past the second are left out.
/// `None` when a layer does not parse.
pub fn shadows(
    value: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    dark: bool,
) -> Option<crate::domain::theme::Shadows> {
    shadows_at(value, lookup, dark, 0)
}

fn shadows_at(
    value: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    dark: bool,
    depth: u8,
) -> Option<crate::domain::theme::Shadows> {
    use crate::domain::theme::{ShadowLayer, Shadows};
    let value = value.trim();
    if depth > 8 {
        return None;
    }
    if let Some(inner) = function(value, "var") {
        let parts = args(inner);
        let name = parts.first()?.trim().trim_start_matches("--");
        return match lookup(name) {
            Some(raw) => shadows_at(&raw, lookup, dark, depth + 1),
            None => shadows_at(parts.get(1)?, lookup, dark, depth + 1),
        };
    }
    if value.eq_ignore_ascii_case("none") {
        return Some(Shadows::default());
    }
    let mut out = Shadows::default();
    for (slot, layer) in args(value).into_iter().enumerate() {
        let mut lengths = Vec::new();
        let mut color = None;
        let mut inset = false;
        for token in words(layer) {
            if token.eq_ignore_ascii_case("inset") {
                inset = true;
            } else if let Some(len) = length(token) {
                lengths.push(len);
            } else {
                color = Some(self::color(token, lookup, dark)?);
            }
        }
        if !(2..=4).contains(&lengths.len()) {
            return None;
        }
        let layer = ShadowLayer {
            x: lengths[0],
            y: lengths[1],
            blur: lengths.get(2).copied().unwrap_or(0),
            spread: lengths.get(3).copied().unwrap_or(0),
            // CSS: a shadow without a colour takes `currentcolor`; every
            // theme names one, so black stands in.
            color: color.unwrap_or(Rgba(0, 0, 0, 255)),
            inset,
        };
        if let Some(cell) = out.0.get_mut(slot) {
            *cell = Some(layer);
        }
    }
    Some(out)
}

/// Splits at top-level whitespace (not inside parentheses).
fn words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if let Some(st) = start.take() {
                    out.push(&s[st..i]);
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(i);
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}

/// A `px` length or a bare `0`, rounded to whole pixels.
fn length(token: &str) -> Option<i32> {
    let n = match token.strip_suffix("px") {
        Some(n) => n.parse::<f32>().ok()?,
        None if token.parse::<f32>().ok()? == 0.0 => 0.0,
        None => return None,
    };
    Some(n.round() as i32)
}

fn eval_alpha_expr(expr: &str, origin_alpha: f32) -> Option<f32> {
    let mut s = expr.trim();
    while s.starts_with('(') && s.ends_with(')') {
        // Only strip outer parens if they match each other.
        let mut depth = 0i32;
        let mut wraps_all = true;
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 && i + 1 < s.len() {
                        wraps_all = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if wraps_all {
            s = s[1..s.len() - 1].trim();
        } else {
            break;
        }
    }
    if let Some(inner) = function(s, "calc") {
        return eval_alpha_expr(inner, origin_alpha);
    }
    if let Some(inner) = function(s, "min") {
        let vals: Option<Vec<f32>> = args(inner)
            .into_iter()
            .map(|a| eval_alpha_expr(a, origin_alpha))
            .collect();
        return vals?.into_iter().reduce(f32::min);
    }
    if let Some(inner) = function(s, "max") {
        let vals: Option<Vec<f32>> = args(inner)
            .into_iter()
            .map(|a| eval_alpha_expr(a, origin_alpha))
            .collect();
        return vals?.into_iter().reduce(f32::max);
    }
    // Split on lowest-precedence `+` / `-` at depth 0 (rightmost binary op).
    let find_op = |ops: &[u8]| -> Option<(usize, u8)> {
        let bytes = s.as_bytes();
        let mut depth = 0i32;
        for i in (0..bytes.len()).rev() {
            match bytes[i] {
                b')' => depth += 1,
                b'(' => depth -= 1,
                b if depth == 0 && ops.contains(&b) => {
                    // Ensure binary operator (not unary sign after operator/start).
                    let prev = s[..i].trim_end();
                    if prev.is_empty()
                        || prev.ends_with('+')
                        || prev.ends_with('-')
                        || prev.ends_with('*')
                        || prev.ends_with('/')
                        || prev.ends_with('e')
                        || prev.ends_with('E')
                    {
                        continue;
                    }
                    return Some((i, b));
                }
                _ => {}
            }
        }
        None
    };
    if let Some((i, op)) = find_op(b"+-") {
        let lhs = eval_alpha_expr(&s[..i], origin_alpha)?;
        let rhs = eval_alpha_expr(&s[i + 1..], origin_alpha)?;
        return Some(if op == b'+' { lhs + rhs } else { lhs - rhs });
    }
    if let Some((i, op)) = find_op(b"*/") {
        let lhs = eval_alpha_expr(&s[..i], origin_alpha)?;
        let rhs = eval_alpha_expr(&s[i + 1..], origin_alpha)?;
        return if op == b'*' {
            Some(lhs * rhs)
        } else if rhs == 0.0 {
            None
        } else {
            Some(lhs / rhs)
        };
    }
    if s == "alpha" {
        return Some(origin_alpha);
    }
    alpha(s)
}

/// Splits `from <origin> r g b [/ <alpha>]` at top-level depth 0.
fn parse_relative_rgb(inner: &str) -> Option<(&str, Option<&str>)> {
    let rest = inner.trim().strip_prefix("from")?.trim_start();
    // Walk top-level tokens to find `r g b` outside parentheses.
    let mut depth = 0i32;
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => {
                depth += 1;
                start.get_or_insert(i);
            }
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    tokens.push((s, i));
                }
            }
            '/' if depth == 0 => {
                if let Some(s) = start.take() {
                    tokens.push((s, i));
                }
                tokens.push((i, i + 1));
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(s) = start {
        tokens.push((s, rest.len()));
    }
    for i in 0..tokens.len().saturating_sub(2) {
        if &rest[tokens[i].0..tokens[i].1] == "r"
            && &rest[tokens[i + 1].0..tokens[i + 1].1] == "g"
            && &rest[tokens[i + 2].0..tokens[i + 2].1] == "b"
        {
            let origin = rest[..tokens[i].0].trim();
            let after = rest[tokens[i + 2].1..].trim();
            let alpha_expr = after.strip_prefix('/').map(str::trim);
            return (!origin.is_empty()).then_some((origin, alpha_expr));
        }
    }
    None
}

fn resolve_f32(
    value: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    dark: bool,
    depth: u8,
) -> Option<[f32; 4]> {
    if depth > 16 {
        return None; // a var() cycle
    }
    let v = value.trim();
    let lower = v.to_ascii_lowercase();
    match lower.as_str() {
        "transparent" => return Some([0.0, 0.0, 0.0, 0.0]),
        "black" => return Some([0.0, 0.0, 0.0, 1.0]),
        "white" => return Some([255.0, 255.0, 255.0, 1.0]),
        _ => {}
    }
    if let Some(digits) = v.strip_prefix('#') {
        let c = hex(digits)?;
        return Some([c.0 as f32, c.1 as f32, c.2 as f32, c.3 as f32 / 255.0]);
    }
    if let Some(inner) = function(&lower, "var") {
        let parts = args(inner);
        let name = parts.first()?.strip_prefix("--")?;
        let fallback = (parts.len() > 1).then(|| parts[1..].join(","));
        return match lookup(name) {
            Some(raw) => resolve_f32(&raw, lookup, dark, depth + 1),
            None => resolve_f32(&fallback?, lookup, dark, depth + 1),
        };
    }
    if let Some(inner) = function(&lower, "light-dark") {
        let parts = args(inner);
        let pick = if dark { parts.get(1)? } else { parts.first()? };
        return resolve_f32(pick, lookup, dark, depth + 1);
    }
    if let Some(inner) = function(&lower, "color-mix") {
        let parts = args(inner);
        if parts.len() != 3 || parts[0].replace(' ', "") != "insrgb" {
            return None;
        }
        let side = |s: &str| -> Option<([f32; 4], Option<f32>)> {
            let s = s.trim();
            match s.rsplit_once(' ') {
                Some((c, p)) if p.ends_with('%') => {
                    Some((resolve_f32(c, lookup, dark, depth + 1)?, alpha(p)))
                }
                _ => Some((resolve_f32(s, lookup, dark, depth + 1)?, None)),
            }
        };
        let (a, pa) = side(parts[1])?;
        let (b, pb) = side(parts[2])?;
        let wa = pa.or(pb.map(|p| 1.0 - p)).unwrap_or(0.5).clamp(0.0, 1.0);
        let wb = 1.0 - wa;
        // Premultiplied interpolation, as CSS mixes colours with alpha.
        let alpha_out = a[3] * wa + b[3] * wb;
        if alpha_out <= 0.0 {
            return Some([0.0, 0.0, 0.0, 0.0]);
        }
        let ch = |i: usize| (a[i] * a[3] * wa + b[i] * b[3] * wb) / alpha_out;
        return Some([ch(0), ch(1), ch(2), alpha_out.clamp(0.0, 1.0)]);
    }
    let inner = function(&lower, "rgba").or_else(|| function(&lower, "rgb"))?;
    if let Some((origin, alpha_expr)) = parse_relative_rgb(inner) {
        let base = resolve_f32(origin, lookup, dark, depth + 1)?;
        let out_a = match alpha_expr {
            Some(expr) => eval_alpha_expr(expr, base[3])?.clamp(0.0, 1.0),
            None => base[3],
        };
        return Some([base[0], base[1], base[2], out_a]);
    }
    let (rgb, a) = match inner.split_once('/') {
        Some((rgb, a)) => (rgb.to_string(), Some(a.to_string())),
        None => (inner.to_string(), None),
    };
    let parts: Vec<&str> = if rgb.contains(',') {
        rgb.split(',').map(str::trim).collect()
    } else {
        rgb.split_whitespace().collect()
    };
    let (r, g, b, a) = match (parts.as_slice(), a) {
        ([r, g, b], None) => (*r, *g, *b, "1".to_string()),
        ([r, g, b], Some(a)) => (*r, *g, *b, a),
        ([r, g, b, a], None) => (*r, *g, *b, a.to_string()),
        _ => return None,
    };
    Some([
        channel(r)?,
        channel(g)?,
        channel(b)?,
        alpha(&a)?.clamp(0.0, 1.0),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_vars(_: &str) -> Option<String> {
        None
    }

    /// `--shadow-dialog` as the bundled themes spell it (`dark.css`,
    /// `hacker.css`, generated themes), through `var()`, and the spellings
    /// that must be refused or bounded rather than guessed.
    #[test]
    fn dialog_shadows_parse_as_the_themes_spell_them() {
        use crate::domain::theme::{ShadowLayer, Shadows};
        let s = |v: &str| shadows(v, &no_vars, true);
        assert_eq!(
            s("0 32px 64px rgba(0, 0, 0, 0.6), 0 4px 24px rgba(0, 0, 0, 0.35)"),
            Some(Shadows::pair(
                ShadowLayer::drop(32, 64, Rgba(0, 0, 0, 153)),
                ShadowLayer::drop(4, 24, Rgba(0, 0, 0, 89)),
            ))
        );
        // One layer; a glow with no offset.
        let glow = s("0 32px 64px rgba(0, 0, 0, 0.7), 0 0 16px rgba(0, 255, 65, 0.08)").unwrap();
        assert_eq!(glow.0[1].unwrap().blur, 16);
        assert_eq!(glow.0[1].unwrap().y, 0);
        let one = s("0 32px 64px rgba(8, 9, 12, 0.6)").unwrap();
        assert!(one.0[1].is_none());
        // Spread, inset, colour first, `none`.
        let full = s("inset rgba(0,0,0,.5) 1px 2px 3px -4px").unwrap().0[0].unwrap();
        assert_eq!(
            (full.x, full.y, full.blur, full.spread, full.inset),
            (1, 2, 3, -4, true)
        );
        assert_eq!(s("none"), Some(Shadows::default()));
        // Through a custom property.
        let vars = |n: &str| (n == "shadow").then(|| "0 8px 16px #000".to_string());
        assert_eq!(
            shadows("var(--shadow)", &vars, false).unwrap().0[0]
                .unwrap()
                .blur,
            16
        );
        // Not a shadow, or one length short: refused, never guessed.
        assert_eq!(s("12px"), None);
        assert_eq!(s("0 4px 8px notacolour"), None);
        assert_eq!(s("0 4em 8px #000"), None);
        // More than two layers keep the first two; a var() cycle ends.
        let three = s("0 1px #000, 0 2px #000, 0 3px #000").unwrap();
        assert_eq!(three.layers().count(), 2);
        let cycle = |_: &str| Some("var(--x)".to_string());
        assert_eq!(shadows("var(--x)", &cycle, false), None);
    }

    #[test]
    fn colours_parse_in_every_css_spelling_the_themes_use() {
        let c = |v: &str| color(v, &no_vars, false);
        assert_eq!(c("#0066cc"), Some(Rgba(0, 0x66, 0xcc, 255)));
        assert_eq!(c("#06c"), Some(Rgba(0, 0x66, 0xcc, 255)));
        assert_eq!(c("#0066cc80"), Some(Rgba(0, 0x66, 0xcc, 0x80)));
        assert_eq!(c("rgba(0, 102, 204, 0.10)"), Some(Rgba(0, 102, 204, 26)));
        assert_eq!(c("rgb(0 102 204 / 50%)"), Some(Rgba(0, 102, 204, 128)));
        assert_eq!(c("rgb(255,255,255)"), Some(Rgba(255, 255, 255, 255)));
        assert_eq!(c("transparent"), Some(Rgba(0, 0, 0, 0)));
        assert_eq!(
            c("radial-gradient(ellipse, #000 0%, transparent 60%)"),
            None
        );
        assert_eq!(c("#zzz"), None);
        // Hostile spellings are not colours, and never panic.
        assert_eq!(c("#\u{e9}1"), None);
        assert_eq!(c("#\u{e9}12"), None);
        assert_eq!(c("#\u{ff11}\u{ff12}\u{ff13}"), None, "full-width digits");
        assert_eq!(c("#+f+f+f"), None);
        assert_eq!(c("rgb(1, 2)"), None, "malformed");
        assert_eq!(c(""), None);
    }

    #[test]
    fn var_light_dark_and_color_mix_resolve() {
        let vars = |n: &str| match n {
            "accent" => Some("#ff0000".to_string()),
            "loop" => Some("var(--loop)".to_string()),
            _ => None,
        };
        assert_eq!(
            color("var(--accent)", &vars, false),
            Some(Rgba(255, 0, 0, 255))
        );
        assert_eq!(
            color("var(--missing, #00ff00)", &vars, false),
            Some(Rgba(0, 255, 0, 255))
        );
        assert_eq!(color("var(--loop)", &vars, false), None, "cycles end");
        assert_eq!(
            color("light-dark(#111111, #eeeeee)", &vars, true),
            Some(Rgba(0xee, 0xee, 0xee, 255))
        );
        assert_eq!(
            color(
                "color-mix(in srgb, var(--accent) 8%, transparent)",
                &vars,
                false
            ),
            Some(Rgba(255, 0, 0, 20))
        );
        assert_eq!(
            color("color-mix(in srgb, #ffffff 50%, #000000)", &vars, false),
            Some(Rgba(128, 128, 128, 255))
        );
    }

    const SHEET: &str = r#"
        /* a comment { with braces } */
        @import "./other.css";
        :where(:root) { --git-modified: light-dark(#985405, #e5b54a); }
        [data-theme="sea"] {
          color-scheme: dark;
          --theme-name: "Sea \"Blue\"";
          --theme-description: 'Deep';
          --theme-order: 7;
          --accent: #123456;
          --divider: rgba(255, 255, 255, 0.1);
        }
        [data-theme="sea"]:not([data-premium="true"]) { --divider: #000000; }
        [data-theme="sea"][data-premium="true"] { --divider: #ffffff; }
        [data-theme="sea"] .file-row { --accent: #ffffff; }
        @media (prefers-reduced-motion) { [data-theme="sea"] { --accent: #ff00ff; } }
        [data-theme="partial"] { --accent: #00ff00; }
    "#;

    #[test]
    fn theme_rules_metadata_premium_off_overrides_and_skipped_rules() {
        let sheet = parse(SHEET);
        assert_eq!(
            sheet.themes.len(),
            1,
            "a rule without --theme-name is no theme"
        );
        let t = &sheet.themes[0];
        assert_eq!(t.id, "sea");
        assert_eq!(t.name, "Sea \"Blue\"");
        assert_eq!(t.description, "Deep");
        assert_eq!(t.order, 7);
        assert!(t.dark);
        assert_eq!(
            t.vars["accent"], "#123456",
            "descendant and @media rules skipped"
        );
        assert_eq!(
            t.vars["divider"], "#000000",
            "premium off wins; premium on ignored"
        );
        assert_eq!(
            t.premium["divider"], "rgba(255, 255, 255, 0.1)",
            "premium on: the base block alone"
        );
        assert_eq!(sheet.root["git-modified"], "light-dark(#985405, #e5b54a)");
    }

    #[test]
    fn duplicate_ids_list_once_with_the_last_definition_winning() {
        let first = parse(
            r#"[data-theme="dup-test"] { --theme-name: "Dup First"; --accent: #333333; --divider: #222222; }"#,
        );
        let second = parse(
            r#"[data-theme="dup-test"] { --theme-name: "Dup Override"; --accent: #444444; }"#,
        );
        let other = parse(r#"[data-theme="a"] { --theme-name: "A"; --theme-order: 1; }"#);
        let (themes, _) = merge(&[first, other, second]);
        let dups: Vec<&ThemeDef> = themes.iter().filter(|t| t.id == "dup-test").collect();
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].name, "Dup Override");
        assert_eq!(dups[0].vars["accent"], "#444444", "the later rule wins");
        assert_eq!(
            dups[0].vars["divider"], "#222222",
            "and merges, as the cascade does"
        );
        assert_eq!(themes[0].id, "a", "sorted by order; missing order is 999");
        // An override that does not restate its scheme keeps the earlier
        // rule's (the cascaded `color-scheme`).
        let base = parse(r#"[data-theme="d"] { color-scheme: dark; --theme-name: "D"; }"#);
        let user = parse(r#"[data-theme="d"] { --theme-name: "My D"; --accent: #f00; }"#);
        let (themes, _) = merge(&[base.clone(), user]);
        assert!(themes[0].dark, "still dark");
        let light = parse(r#"[data-theme="d"] { color-scheme: light; --theme-name: "L"; }"#);
        let (themes, _) = merge(&[base, light]);
        assert!(!themes[0].dark, "a declared scheme wins");
        // Two rules for one id in one sheet behave the same.
        let one = parse(
            r#"[data-theme="d"] { --theme-name: "One"; } [data-theme="d"] { --theme-name: "Two"; }"#,
        );
        assert_eq!(one.themes.len(), 1);
        assert_eq!(one.themes[0].name, "Two");
    }

    #[test]
    fn a_large_file_parses_in_linear_time() {
        let css = "a{}".repeat(200_000);
        let start = std::time::Instant::now();
        let _ = parse(&css);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn malformed_css_never_panics() {
        for css in [
            "[data-theme=\"x\"] { --theme-name: \"X\"",
            "}}}{{{",
            "[data-theme=\"x\" { --theme-name: x; }",
            "/* unterminated",
            "@media {",
            "[data-theme=x] { --theme-name: \"X\"; }",
            &"{".repeat(10_000),
        ] {
            let _ = parse(css);
        }
        assert!(
            parse("[data-theme=\"x\"] { --theme-name: \"X\"")
                .themes
                .len()
                <= 1
        );
    }
}
