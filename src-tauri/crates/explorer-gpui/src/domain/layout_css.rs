//! Layout themes read from the WebView's own layout CSS
//! (`src/lib/layouts/*.css`, user layouts in `<config>/layouts/*.css`), not
//! transcribed: the stylesheets are parsed into rules and queried as a
//! cascade, so the two shells cannot drift (#2022).
//!
//! The WebView applies a layout with root attributes (`data-layout-base`,
//! `data-layout`, `data-density`, `data-theme`, `data-material`, …,
//! `docs/layout-themes.md`) and `[data-region]` hooks. A rule here keeps
//! that shape: the conditions its root compound puts on the root element
//! ([`When`]), the descendant selector it styles (its `target`, empty for
//! the root itself) and its declarations. [`Cascade`] answers "what does
//! property P of target T compute to in this window" the way the browser
//! would: matching rules ordered by specificity, then source order.
//!
//! What is deliberately not modelled (each documented where it matters):
//! - `@supports` blocks match only when they test CSS relative colour
//!   (`rgb(from …)`), which the WebView's engines support and only the
//!   native-material rules use; every other `@supports` is false.
//! - `@media` matches `max-resolution`/`min-resolution` against the
//!   window's device pixel ratio and `prefers-reduced-transparency: reduce`
//!   against the OS preference; every other query is false.
//! - Selectors are matched by their exact normalised text, not by a DOM:
//!   the shell asks for the targets it draws (`domain::layout`).

use std::collections::HashMap;

use crate::domain::theme_css::{args, block_end, declarations, function, strip_comments};

/// One condition of a rule's root compound: an attribute present (with a
/// value or any), or absent (`:not([attr])`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrTest {
    pub name: String,
    pub value: Option<String>,
    pub negated: bool,
}

/// What a rule asks of the window: root attributes and an `@media` query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct When {
    pub attrs: Vec<AttrTest>,
    /// The enclosing at-rule's prelude (`@media (…)` / `@supports (…)`).
    pub at_rule: Option<String>,
}

/// One style rule, one selector of its list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub when: When,
    /// The descendant selector, whitespace-normalised; empty for the root.
    pub target: String,
    /// `(a, b, c)` packed as `a*10000 + b*100 + c`.
    pub specificity: u32,
    pub decls: Vec<(String, String)>,
}

/// The window a cascade is evaluated in: its root attributes, pixel ratio,
/// and reduced-transparency preference.
#[derive(Debug, Clone, PartialEq)]
pub struct Env {
    pub attrs: HashMap<String, String>,
    pub dppx: f32,
    pub reduced_transparency: bool,
}

impl Env {
    pub fn new(dppx: f32) -> Self {
        Self {
            attrs: HashMap::new(),
            dppx,
            reduced_transparency: false,
        }
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.attrs.insert(name.to_string(), value.to_string());
        self
    }

    pub fn with_reduced_transparency(mut self, reduced: bool) -> Self {
        self.reduced_transparency = reduced;
        self
    }

    fn matches(&self, when: &When) -> bool {
        let attrs = when.attrs.iter().all(|t| {
            let hit = match (self.attrs.get(&t.name), &t.value) {
                (Some(_), None) => true,
                (Some(v), Some(want)) => v == want,
                (None, _) => false,
            };
            hit != t.negated
        });
        attrs && when.at_rule.as_deref().is_none_or(|q| self.media(q))
    }

    /// `@media` and `@supports` queries this shell can answer; anything else is false.
    fn media(&self, prelude: &str) -> bool {
        if let Some(supports) = prelude.strip_prefix("@supports") {
            return supports.contains("rgb(from ");
        }
        let Some(query) = prelude.strip_prefix("@media") else {
            return false;
        };
        let query = query.trim();
        let part_matches = |s: &str| -> bool {
            let Some(inner) = s.trim().strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
                return false;
            };
            let Some((name, value)) = inner.split_once(':') else {
                return false;
            };
            match name.trim() {
                "prefers-reduced-transparency" => {
                    value.trim() == "reduce" && self.reduced_transparency
                }
                "max-resolution" => value
                    .trim()
                    .strip_suffix("dppx")
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .is_some_and(|v| self.dppx <= v),
                "min-resolution" => value
                    .trim()
                    .strip_suffix("dppx")
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .is_some_and(|v| self.dppx >= v),
                _ => false,
            }
        };
        query.split(" and ").all(part_matches)
    }
}

/// The leading comment's metadata (`@name`, `@description`, `@extends`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub name: Option<String>,
    pub description: Option<String>,
    pub extends: Option<String>,
}

/// Why a stylesheet cannot be a layout (`docs/layout-themes.md` § Fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    Empty,
    UnclosedComment,
    NoRules,
}

/// Reads the leading comment, which must be the first thing in the file
/// and closed (an unclosed one rejects the file rather than half-apply it).
pub fn meta(css: &str) -> Result<Meta, Invalid> {
    let text = css.trim_start_matches('\u{feff}').trim_start();
    if text.is_empty() {
        return Err(Invalid::Empty);
    }
    let Some(rest) = text.strip_prefix("/*") else {
        return Ok(Meta::default());
    };
    let Some(end) = rest.find("*/") else {
        return Err(Invalid::UnclosedComment);
    };
    let mut meta = Meta::default();
    for line in rest[..end].lines() {
        let line = line.trim().trim_start_matches('*').trim();
        let Some(tagged) = line.strip_prefix('@') else {
            continue;
        };
        let (key, value) = tagged
            .split_once(char::is_whitespace)
            .unwrap_or((tagged, ""));
        let value = value.trim().to_string();
        if value.is_empty() {
            continue;
        }
        match key {
            "name" => meta.name = Some(value),
            "description" => meta.description = Some(value),
            "extends" => meta.extends = Some(value),
            _ => {}
        }
    }
    Ok(meta)
}

/// `(a, b, c)` of a selector, packed.
fn specificity(selector: &str) -> u32 {
    let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
    let bytes: Vec<char> = selector.chars().collect();
    let mut i = 0;
    let mut prev_boundary = true;
    while i < bytes.len() {
        let ch = bytes[i];
        match ch {
            '#' => {
                a += 1;
                prev_boundary = false;
            }
            '.' => {
                b += 1;
                prev_boundary = false;
            }
            '[' => {
                b += 1;
                // Skip to the matching `]` (values may hold anything).
                while i < bytes.len() && bytes[i] != ']' {
                    i += 1;
                }
                prev_boundary = false;
            }
            ':' => {
                if bytes.get(i + 1) == Some(&':') {
                    c += 1; // pseudo-element
                    i += 1;
                } else {
                    let name: String = bytes[i + 1..]
                        .iter()
                        .take_while(|c| c.is_ascii_alphanumeric() || **c == '-')
                        .collect();
                    // `:not()`, `:is()`, `:has()` count their argument
                    // (counted as the scan walks into it); `:where()` is 0.
                    if !matches!(name.as_str(), "not" | "is" | "has" | "where") {
                        b += 1;
                    }
                    if name == "where" {
                        // Skip the whole `:where(…)`.
                        let mut depth = 0;
                        while i < bytes.len() {
                            match bytes[i] {
                                '(' => depth += 1,
                                ')' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            i += 1;
                        }
                    }
                }
                prev_boundary = false;
            }
            c2 if c2.is_ascii_alphabetic() && prev_boundary => {
                c += 1; // a type selector
                while i + 1 < bytes.len()
                    && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == '-')
                {
                    i += 1;
                }
                prev_boundary = false;
            }
            ' ' | '>' | '+' | '~' | '(' | ',' => prev_boundary = true,
            _ => prev_boundary = false,
        }
        i += 1;
    }
    a * 10000 + b * 100 + c
}

/// Splits `selector` into its root compound's conditions and the rest.
/// `None` for a selector whose root compound tests something this model
/// cannot (a pseudo-class on the root other than `:not([attr])`).
fn split_root(selector: &str) -> Option<(Vec<AttrTest>, String)> {
    let s = selector.trim();
    let rest = if let Some(r) = s.strip_prefix(":root") {
        r
    } else if let Some(r) = s.strip_prefix(":where(:root)") {
        r
    } else if let Some(r) = s.strip_prefix("html") {
        if r.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-') {
            return Some((Vec::new(), normalise(s)));
        }
        r
    } else {
        // A rule without a root compound styles its target anywhere.
        return Some((Vec::new(), normalise(s)));
    };
    let mut attrs = Vec::new();
    let mut r = rest;
    loop {
        if let Some(inner) = r.strip_prefix('[') {
            let close = inner.find(']')?;
            attrs.push(attr_test(&inner[..close], false)?);
            r = &inner[close + 1..];
        } else if let Some(inner) = r.strip_prefix(":not([") {
            let close = inner.find("])")?;
            attrs.push(attr_test(&inner[..close], true)?);
            r = &inner[close + 2..];
        } else if r.is_empty() || r.starts_with(char::is_whitespace) || r.starts_with('>') {
            break;
        } else {
            return None;
        }
    }
    Some((attrs, normalise(r)))
}

fn attr_test(inner: &str, negated: bool) -> Option<AttrTest> {
    let (name, value) = match inner.split_once('=') {
        Some((n, v)) => {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(v);
            (n.trim(), Some(v.to_string()))
        }
        None => (inner.trim(), None),
    };
    (!name.is_empty()).then(|| AttrTest {
        name: name.to_string(),
        value,
        negated,
    })
}

/// Collapses whitespace runs to one space and trims; `>` loses its spaces.
pub fn normalise(selector: &str) -> String {
    let joined = selector.split_whitespace().collect::<Vec<_>>().join(" ");
    joined
        .replace(" > ", ">")
        .replace("> ", ">")
        .replace(" >", ">")
}

/// Splits a selector list at top-level commas (not inside `:is(a, b)`),
/// each standalone `:is()` expanded (`expand_is`).
fn selector_list(list: &str) -> Vec<String> {
    args(list).into_iter().flat_map(expand_is).collect()
}

/// `X :is(a, b) Y` is `X a Y, X b Y`: an `:is()` that is a whole compound
/// becomes one selector per alternative, so each reaches its own target
/// at its own specificity. One attached to a compound (`.tab:is(.a, .b)`)
/// stays as written.
fn expand_is(selector: &str) -> Vec<String> {
    let whole = |s: &str| vec![s.to_string()];
    let Some(at) = selector.find(":is(") else {
        return whole(selector);
    };
    let boundary = |c: char| c.is_whitespace() || c == '>';
    if !selector[..at].chars().last().is_none_or(boundary) {
        return whole(selector);
    }
    let open = at + ":is".len();
    let mut depth = 0;
    let close = selector[open..].char_indices().find_map(|(i, c)| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(open + i)
    });
    let Some(close) = close else {
        return whole(selector);
    };
    let (head, tail) = (&selector[..at], &selector[close + 1..]);
    if !tail.chars().next().is_none_or(boundary) {
        return whole(selector);
    }
    args(&selector[open + 1..close])
        .into_iter()
        .flat_map(|alt| expand_is(&format!("{head}{alt}{tail}")))
        .collect()
}

/// Parses one stylesheet's rules, `@media` and `@supports` blocks included
/// (their rules carry the prelude), and `@property` initial values (as root
/// rules of zero specificity, so any declaration outranks them).
pub fn parse(css: &str) -> Vec<Rule> {
    let mut out = Vec::new();
    parse_into(&strip_comments(css), None, 0, &mut out);
    out
}

/// Nested at-rules deeper than this are dropped (no real sheet nests more
/// than two; a hostile one must not exhaust the stack).
const MAX_NESTING: usize = 8;

fn parse_into(css: &str, at_rule: Option<&str>, depth: usize, out: &mut Vec<Rule>) {
    if depth > MAX_NESTING {
        return;
    }
    let mut pos = 0;
    while pos < css.len() {
        let rest = &css[pos..];
        let Some(brace) = rest.find('{') else { break };
        if let Some(semi) = rest[..brace].find(';') {
            // A statement at-rule (`@import …;`) or a stray declaration.
            pos += semi + 1;
            continue;
        }
        let prelude = rest[..brace].trim();
        let end = block_end(css, pos + brace);
        let closed = css[..end].ends_with('}');
        if !closed {
            break; // an unterminated block is dropped, as a browser drops it
        }
        let body = &css[pos + brace + 1..end - 1];
        if let Some(name) = prelude.strip_prefix("@property") {
            let initial = declarations(body)
                .into_iter()
                .find(|(n, _)| n == "initial-value");
            if let Some((_, v)) = initial {
                out.push(Rule {
                    when: When::default(),
                    target: String::new(),
                    specificity: 0,
                    decls: vec![(name.trim().to_string(), v)],
                });
            }
        } else if prelude.starts_with("@media") || prelude.starts_with("@supports") {
            let nested = match at_rule {
                // Nested conditions: both must hold; an unanswerable one
                // makes the whole block false, which `Env::media` gives.
                Some(outer) if outer != prelude => format!("{outer} and {prelude}"),
                _ => prelude.to_string(),
            };
            parse_into(body, Some(&nested), depth + 1, out);
        } else if prelude.starts_with('@') {
            // `@font-face`, `@keyframes`, …: nothing a layout token reads.
        } else if !body.contains('{') {
            let decls = declarations(body);
            for selector in selector_list(prelude) {
                let Some((attrs, target)) = split_root(&selector) else {
                    continue;
                };
                out.push(Rule {
                    when: When {
                        attrs,
                        at_rule: at_rule.map(str::to_string),
                    },
                    target,
                    specificity: specificity(&selector),
                    decls: decls.clone(),
                });
            }
        }
        pos = end;
    }
}

/// Rules of several stylesheets in cascade order (earlier sheets first).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cascade {
    rules: Vec<Rule>,
}

impl Cascade {
    pub fn new(sheets: impl IntoIterator<Item = Vec<Rule>>) -> Self {
        Self {
            rules: sheets.into_iter().flatten().collect(),
        }
    }

    /// The winning value of `prop` on `target` (`""` for the root) in
    /// `env`: the matching declaration with the highest specificity, the
    /// later one on a tie.
    pub fn get(&self, env: &Env, target: &str, prop: &str) -> Option<&str> {
        let target = normalise(target);
        let mut best: Option<(u32, usize, &str)> = None;
        for (i, rule) in self.rules.iter().enumerate() {
            if rule.target != target || !env.matches(&rule.when) {
                continue;
            }
            // The last declaration of a property in one block wins.
            let Some((_, v)) = rule.decls.iter().rev().find(|(n, _)| n == prop) else {
                continue;
            };
            if best.is_none_or(|(s, j, _)| (rule.specificity, i) >= (s, j)) {
                best = Some((rule.specificity, i, v.as_str()));
            }
        }
        best.map(|(_, _, v)| v)
    }

    /// Whether any rule matches at all (a layout whose file parses to no
    /// rules falls back to Default).
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

/// Substitutes every `var(--name, fallback)` in `value` through `lookup`
/// (recursively, a cycle or an unset variable without fallback giving
/// `None`, as a browser makes the declaration invalid).
pub fn expand(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    expand_depth(value, lookup, 0)
}

fn expand_depth(value: &str, lookup: &dyn Fn(&str) -> Option<String>, depth: u8) -> Option<String> {
    if depth > 24 {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("var(") {
        // `var(` inside an identifier (`--myvar(`) is not a function.
        let boundary = rest[..at]
            .chars()
            .last()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        out.push_str(&rest[..at]);
        if !boundary {
            out.push_str("var(");
            rest = &rest[at + 4..];
            continue;
        }
        let open = at + 3;
        let close = block_end_paren(rest, open)?;
        let inner = &rest[open + 1..close];
        let parts = args(inner);
        let name = parts.first()?.trim().strip_prefix("--")?;
        let fallback = (parts.len() > 1)
            .then(|| inner.find(','))
            .flatten()
            .map(|comma| inner[comma + 1..].trim().to_string());
        let resolved = match lookup(name) {
            Some(raw) => expand_depth(&raw, lookup, depth + 1),
            None => None,
        };
        let resolved = match resolved {
            Some(v) => v,
            None => expand_depth(&fallback?, lookup, depth + 1)?,
        };
        out.push_str(&resolved);
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Index of the `)` matching the `(` at `open`.
fn block_end_paren(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, c) in s[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// A number with its unit, as `calc()` arithmetic sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Px(f32),
    Percent(f32),
    Plain(f32),
}

impl Num {
    pub fn value(self) -> f32 {
        match self {
            Num::Px(v) | Num::Percent(v) | Num::Plain(v) => v,
        }
    }
}

/// Evaluates a length-ish term: `8px`, `0`, `50%`, `1.5`, `calc(…)`,
/// `min(…)`, `max(…)`, `clamp(…)`, with `+ - * /`. `None` for anything
/// else (an `em`, a keyword).
pub fn number(value: &str) -> Option<Num> {
    // Real values nest a few levels; a hostile one must not exhaust the stack.
    let mut depth = 0usize;
    let mut deepest = 0usize;
    for c in value.chars() {
        match c {
            '(' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    if deepest > 32 {
        return None;
    }
    term(value)
}

fn term(value: &str) -> Option<Num> {
    let v = value.trim();
    if let Some(inner) = function(v, "calc") {
        return sum(inner);
    }
    for (name, pick) in [("min", true), ("max", false)] {
        if let Some(inner) = function(v, name) {
            let values: Option<Vec<Num>> = args(inner).into_iter().map(term).collect();
            let values = values?;
            let first = *values.first()?;
            return Some(values.into_iter().fold(first, |acc, n| {
                let better = if pick {
                    n.value() < acc.value()
                } else {
                    n.value() > acc.value()
                };
                if better {
                    n
                } else {
                    acc
                }
            }));
        }
    }
    if let Some(inner) = function(v, "clamp") {
        let parts = args(inner);
        let [lo, mid, hi] = parts.as_slice() else {
            return None;
        };
        let (lo, mid, hi) = (term(lo)?, term(mid)?, term(hi)?);
        let x = mid.value().clamp(lo.value(), hi.value().max(lo.value()));
        return Some(match mid {
            Num::Px(_) => Num::Px(x),
            Num::Percent(_) => Num::Percent(x),
            Num::Plain(_) => Num::Plain(x),
        });
    }
    if let Some(inner) = v.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return sum(inner);
    }
    if let Some(n) = v.strip_suffix("px") {
        return n.trim().parse().ok().map(Num::Px);
    }
    if let Some(n) = v.strip_suffix('%') {
        return n.trim().parse().ok().map(Num::Percent);
    }
    v.parse().ok().map(Num::Plain)
}

/// Top-level `a + b - c` of a calc body.
fn sum(expr: &str) -> Option<Num> {
    let terms = split_top(expr, &['+', '-']);
    let mut acc: Option<Num> = None;
    for (op, term) in terms {
        let t = product(term.trim())?;
        acc = Some(match (acc, op) {
            (None, '-') => scale(t, -1.0),
            (None, _) => t,
            (Some(a), '+') => combine(a, t, 1.0)?,
            (Some(a), _) => combine(a, t, -1.0)?,
        });
    }
    acc
}

fn product(expr: &str) -> Option<Num> {
    let factors = split_top(expr, &['*', '/']);
    let mut acc: Option<Num> = None;
    for (op, f) in factors {
        let n = term(f.trim())?;
        acc = Some(match (acc, op) {
            (None, _) => n,
            (Some(a), '*') => match (a, n) {
                (Num::Plain(x), other) | (other, Num::Plain(x)) => scale(other, x),
                _ => return None,
            },
            (Some(a), _) => match n {
                Num::Plain(x) if x != 0.0 => scale(a, 1.0 / x),
                _ => return None,
            },
        });
    }
    acc
}

fn scale(n: Num, k: f32) -> Num {
    match n {
        Num::Px(v) => Num::Px(v * k),
        Num::Percent(v) => Num::Percent(v * k),
        Num::Plain(v) => Num::Plain(v * k),
    }
}

fn combine(a: Num, b: Num, sign: f32) -> Option<Num> {
    Some(match (a, b) {
        (Num::Px(x), Num::Px(y)) => Num::Px(x + sign * y),
        (Num::Percent(x), Num::Percent(y)) => Num::Percent(x + sign * y),
        (Num::Plain(x), Num::Plain(y)) => Num::Plain(x + sign * y),
        // `0` beside a length is that length.
        (Num::Plain(z), other) | (other, Num::Plain(z)) if z == 0.0 => other,
        _ => return None,
    })
}

/// Splits at top-level operators. `+`/`-` are operators only between
/// spaces (CSS requires them there), so `-0.5px` stays one term.
fn split_top<'a>(expr: &'a str, ops: &[char]) -> Vec<(char, &'a str)> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut op = ' ';
    let chars: Vec<(usize, char)> = expr.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth == 0 && ops.contains(&c) => {
                let spaced = matches!(c, '*' | '/')
                    || (k > 0
                        && chars[k - 1].1.is_whitespace()
                        && chars.get(k + 1).is_some_and(|(_, n)| n.is_whitespace()));
                if spaced {
                    out.push((op, &expr[start..i]));
                    op = c;
                    start = i + c.len_utf8();
                }
            }
            _ => {}
        }
    }
    out.push((op, &expr[start..]));
    out
}

/// Replaces every `calc(…)` in `value` with its result (`62%`, `3px`, `0.5`),
/// so colour functions can read percentages a variable computed.
pub fn eval_calcs(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("calc(") {
        out.push_str(&rest[..at]);
        let open = at + 4;
        let Some(close) = block_end_paren(rest, open) else {
            out.push_str(&rest[at..]);
            return out;
        };
        match number(&rest[at..=close]) {
            Some(Num::Px(v)) => out.push_str(&format!("{}px", trim_float(v))),
            Some(Num::Percent(v)) => out.push_str(&format!("{}%", trim_float(v))),
            Some(Num::Plain(v)) => out.push_str(&trim_float(v)),
            None => out.push_str(&rest[at..=close]),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

fn trim_float(v: f32) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: &str = r#"
        /*
         * @name Roomy
         * @description Big gaps.
         * @extends floating-islands
         */
        @property --r { syntax: "<length>"; inherits: true; initial-value: 14px; }
        :root[data-layout-base="islands"] { --gap: 8px; --fill: red; --r: 10px; }
        :root[data-layout-base="islands"]:not([data-native-backdrop]) { --fill: blue; }
        :root[data-layout-base="islands"][data-material] { --fill: green; }
        @media (max-resolution: 1.99dppx) {
          :root[data-layout-base="islands"] { --contact: 1px; }
        }
        @media (prefers-reduced-transparency: reduce) {
          :root[data-layout-base="islands"] { --gap: 0px; }
        }
        @supports (display: grid-lanes) {
          :root[data-layout-base="islands"] { --gap: 1px; }
        }
        @supports (color: rgb(from red r g b)) {
          :root[data-layout-base="islands"] { --relative: yes; }
        }
        :root[data-layout-base="islands"] [data-region="sidebar"],
        :root[data-layout-base="islands"]   [data-region="panes"]  [data-region="pane"] { border-radius: var(--r); }
        :root [data-region="row"] { height: 20px; }
        [data-region="tab"]:is(.a, .b) { color: red; }
    "#;

    fn islands() -> Env {
        Env::new(1.0).with("data-layout-base", "islands")
    }

    #[test]
    fn metadata_reads_the_leading_comment_only() {
        let m = meta(SHEET).unwrap();
        assert_eq!(m.name.as_deref(), Some("Roomy"));
        assert_eq!(m.description.as_deref(), Some("Big gaps."));
        assert_eq!(m.extends.as_deref(), Some("floating-islands"));
        assert_eq!(meta("a{}").unwrap(), Meta::default());
        assert_eq!(meta("/* @name X"), Err(Invalid::UnclosedComment));
        assert_eq!(meta("  \n "), Err(Invalid::Empty));
    }

    #[test]
    fn the_cascade_picks_by_specificity_then_order_under_the_env() {
        let c = Cascade::new([parse(SHEET)]);
        let env = islands();
        assert_eq!(
            c.get(&env, "", "--gap"),
            Some("8px"),
            "media and supports blocks that do not match are skipped"
        );
        assert_eq!(
            c.get(&env, "", "--relative"),
            Some("yes"),
            "a relative-colour @supports block matches"
        );
        assert_eq!(
            c.get(&islands().with_reduced_transparency(true), "", "--gap"),
            Some("0px"),
            "prefers-reduced-transparency matches the OS preference"
        );
        assert_eq!(
            c.get(&env, "", "--fill"),
            Some("blue"),
            ":not() outranks the bare rule"
        );
        let material = islands()
            .with("data-material", "vibrancy")
            .with("data-native-backdrop", "");
        assert_eq!(c.get(&material, "", "--fill"), Some("green"));
        assert_eq!(
            c.get(&env, "", "--contact"),
            Some("1px"),
            "1x matches max-resolution 1.99"
        );
        assert_eq!(
            c.get(
                &Env::new(2.0).with("data-layout-base", "islands"),
                "",
                "--contact"
            ),
            None
        );
        assert_eq!(
            c.get(&env, "", "--r"),
            Some("10px"),
            "a declaration beats @property's initial value"
        );
        assert_eq!(
            c.get(&Env::new(1.0), "", "--r"),
            Some("14px"),
            "the initial value applies anywhere"
        );
        assert_eq!(
            c.get(&Env::new(1.0), "", "--gap"),
            None,
            "other bases do not match"
        );
        assert_eq!(
            c.get(
                &env,
                "[data-region=\"panes\"] [data-region=\"pane\"]",
                "border-radius"
            ),
            Some("var(--r)"),
            "each selector of a list, whitespace-normalised"
        );
        assert_eq!(
            c.get(&Env::new(1.0), "[data-region=\"row\"]", "height"),
            Some("20px")
        );
        assert_eq!(
            c.get(&Env::new(1.0), "[data-region=\"tab\"]:is(.a, .b)", "color"),
            Some("red")
        );
    }

    /// `X :is(a, b)` is `X a, X b` (Hairline Ledger's material rule,
    /// #2224): a standalone `:is()` reaches each alternative's target, at
    /// that alternative's specificity. One attached to a compound stays as
    /// written.
    #[test]
    fn a_standalone_is_reaches_each_alternative() {
        let c = Cascade::new([parse(
            ":root[data-material] :is([data-region=\"app\"], [data-region=\"toolbar\"]) { background: transparent; }
            :root [data-region=\"app\"] { background: red; }
            [data-region=\"x\"] :is(.a, .b) > [data-region=\"y\"] { color: blue; }",
        )]);
        let material = Env::new(1.0).with("data-material", "acrylic");
        for target in ["[data-region=\"app\"]", "[data-region=\"toolbar\"]"] {
            assert_eq!(
                c.get(&material, target, "background"),
                Some("transparent"),
                "{target}"
            );
        }
        assert_eq!(
            c.get(&Env::new(1.0), "[data-region=\"app\"]", "background"),
            Some("red"),
            "only under a material"
        );
        assert_eq!(
            c.get(
                &Env::new(1.0),
                "[data-region=\"x\"] .b>[data-region=\"y\"]",
                "color"
            ),
            Some("blue"),
            "inside a selector too"
        );
        assert_eq!(
            specificity(":root[data-material] [data-region=\"app\"]"),
            300,
            "each alternative's own specificity"
        );
    }

    #[test]
    fn specificity_counts_like_css() {
        assert_eq!(specificity(":root"), 100);
        assert_eq!(specificity(":root[data-x]"), 200);
        assert_eq!(specificity(":root[data-x]:not([data-y])"), 300);
        assert_eq!(specificity(":root [data-region=\"a\"]::before"), 201);
        assert_eq!(specificity(":root[data-x] body"), 201);
        assert_eq!(specificity(":where(:root) .a"), 100);
        assert_eq!(specificity("#id"), 10000);
    }

    #[test]
    fn vars_expand_with_fallbacks_and_cycles_fail() {
        let vars = |n: &str| match n {
            "a" => Some("var(--b) 6px".to_string()),
            "b" => Some("8px".to_string()),
            "loop" => Some("var(--loop)".to_string()),
            _ => None,
        };
        assert_eq!(expand("var(--a)", &vars).as_deref(), Some("8px 6px"));
        assert_eq!(expand("var(--x, var(--b))", &vars).as_deref(), Some("8px"));
        assert_eq!(
            expand("var(--x, 1px, 2px)", &vars).as_deref(),
            Some("1px, 2px")
        );
        assert_eq!(expand("var(--x)", &vars), None);
        assert_eq!(expand("var(--loop)", &vars), None);
        assert_eq!(expand("var(--loop, 3px)", &vars).as_deref(), Some("3px"));
    }

    #[test]
    fn calc_min_max_evaluate_lengths() {
        assert_eq!(number("8px"), Some(Num::Px(8.0)));
        assert_eq!(number("calc(14px * 1.4)").map(Num::value), Some(14.0 * 1.4));
        assert_eq!(number("min(14px, calc(220px / 2))"), Some(Num::Px(14.0)));
        assert_eq!(number("max(1px, 3px)"), Some(Num::Px(3.0)));
        assert_eq!(number("calc(8px / 2 * 1 - 3px / 2)"), Some(Num::Px(2.5)));
        assert_eq!(
            number("calc(1 - (1 - 0.5) / (1 - 0.5))"),
            Some(Num::Plain(0.0))
        );
        assert_eq!(number("calc(0.62 * 100%)"), Some(Num::Percent(62.0)));
        assert_eq!(number("-0.5px"), Some(Num::Px(-0.5)));
        assert_eq!(number("1em"), None);
        assert_eq!(number("calc(1px * 2px)"), None);
        assert_eq!(
            eval_calcs("color-mix(in srgb, red calc(0.5 * 100%), blue)"),
            "color-mix(in srgb, red 50%, blue)"
        );
    }

    #[test]
    fn hostile_css_never_panics() {
        for css in [
            "}}}{{{",
            "@media (max-resolution: 1.99dppx) { :root { --a: 1px; }",
            ":root[data-x { --a: 1px; }",
            ":root:hover { --a: 1px; }",
            "@property --x { initial-value }",
            &"@media x {".repeat(5000),
            "/* unterminated",
            &("@media x {".repeat(500) + &"}".repeat(500)),
        ] {
            let c = Cascade::new([parse(css)]);
            let _ = c.get(&Env::new(1.0), "", "--a");
        }
        assert!(
            parse(":root:hover { --a: 1px; }").is_empty(),
            "an unmodelled root pseudo-class drops the rule"
        );
        let deep = "calc(".repeat(2000) + &")".repeat(2000);
        let _ = number(&deep);
    }
}
