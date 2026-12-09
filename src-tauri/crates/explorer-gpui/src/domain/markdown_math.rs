//! TeX math in the Markdown preview (#1393, `domain/markdown-math.ts`).
//!
//! The WebView finds math with Marked tokenizers: inline `$…$` and `\(…\)`,
//! display `$$…$$` and `\[…\]`, and a display block where a line opens with
//! `$$` or `\[`. Code spans, code blocks, raw HTML and link destinations are
//! never scanned, `\$` stays an escaped dollar, and currency such as `$5 and
//! $10` is not math: an opening `$` is not followed by whitespace, and a
//! closing `$` neither follows whitespace nor precedes a digit. A formula
//! that is empty, or longer than [`MAX_TEX_LENGTH`], stays literal.
//!
//! The shell's `TextView` parses Markdown with mdast's own math constructs,
//! which find other spans (`$5 and $` is math to mdast). [`prepare`] makes
//! the WebView's choice instead: it rewrites the source so every formula the
//! WebView finds becomes a placeholder mdast parses as math (`$i0$`, `$d1$`
//! inline, a `$$` fence around `b2` for a block), and every other dollar is
//! escaped, so mdast finds exactly those. The preview's plugins
//! (`ui::preview::math`) draw the placeholders from [`Prepared::formulas`].
//!
//! [`FormulaCache`] is the per-expression cache of typeset formulas (#1418):
//! bounded by entries and by weight (pixels), least recently used first.

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::sync::Arc;

/// Formulas longer than this stay literal text (`markdown-math.ts`). Counted
/// in UTF-16 units as the WebView counts, and in bytes for the helper's
/// wire (`model::math_raster`).
pub const MAX_TEX_LENGTH: usize = crate::model::math_raster::MAX_TEX_LENGTH;

/// One formula the WebView would typeset.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Found {
    /// The TeX, trimmed.
    pub tex: Arc<str>,
    /// Display style (`$$…$$`, `\[…\]`, a block).
    pub display: bool,
    /// A display block (`<div class="md-math-block">`), not inline.
    pub block: bool,
    /// The source as written, delimiters included.
    pub raw: String,
}

/// A Markdown source rewritten for the `TextView`, and its formulas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub source: String,
    pub formulas: Vec<Found>,
}

/// What a math placeholder in [`Prepared::source`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placeholder {
    /// `$iN$` or `$dN$`: inline math (text or display style).
    Inline(usize),
    /// A `$$` fence around `bN`: a display block.
    Block(usize),
}

/// Reads an mdast math node's value as a placeholder: `inline` for
/// `InlineMath`, else a fenced `Math` block.
pub fn placeholder(value: &str, inline: bool) -> Option<Placeholder> {
    let value = value.trim();
    let (tag, digits) = value.split_at_checked(1)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index = digits.parse().ok()?;
    match (tag, inline) {
        ("i" | "d", true) => Some(Placeholder::Inline(index)),
        ("b", false) => Some(Placeholder::Block(index)),
        _ => None,
    }
}

/// Cheap pre-check (`mayContainMath`): a document without a dollar or `\(`,
/// `\[` is left as it is.
pub fn may_contain_math(source: &str) -> bool {
    source.contains('$') || source.contains("\\(") || source.contains("\\[")
}

/// Rewrites `source` (see the module doc); `None` when it may hold no math,
/// so it is shown as it is.
pub fn prepare(source: &str) -> Option<Prepared> {
    if !may_contain_math(source) {
        return None;
    }
    let verbatim = verbatim_ranges(source);
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len() + 16);
    let mut formulas = Vec::new();
    let mut at = 0;
    // Index into `verbatim` of the first range not wholly before `at`.
    let mut next = 0;
    while at < bytes.len() {
        while next < verbatim.len() && verbatim[next].end <= at {
            next += 1;
        }
        if let Some(range) = verbatim.get(next).filter(|r| r.start <= at) {
            out.push_str(&source[at..range.end]);
            at = range.end;
            continue;
        }
        let limit = verbatim.get(next).map_or(bytes.len(), |r| r.start);
        let line_start = at == 0 || bytes[at - 1] == b'\n';
        if line_start {
            if let Some((end, body)) = block_math(source, at) {
                let indent = &source[at..at + leading_spaces(&source[at..])];
                if let Some(found) = formula(body, true, true, &source[at..end]) {
                    let index = formulas.len();
                    formulas.push(found);
                    out.push_str(&format!("{indent}$$\n{indent}b{index}\n{indent}$$\n"));
                    at = end;
                    continue;
                }
            }
        }
        match bytes[at] {
            b'$' | b'\\' => {
                if let Some((end, body, display)) =
                    inline_math(source, at).filter(|(end, ..)| *end <= limit)
                {
                    if let Some(found) = formula(body, display, false, &source[at..end]) {
                        let index = formulas.len();
                        formulas.push(found);
                        out.push_str(&format!("${}{index}$", if display { 'd' } else { 'i' }));
                        at = end;
                        continue;
                    }
                }
                if bytes[at] == b'\\' {
                    // A backslash escape (`\$` stays a dollar) or a lone
                    // backslash, as written.
                    let escaped = bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation);
                    let end = if escaped { at + 2 } else { at + 1 };
                    out.push_str(&source[at..end]);
                    at = end;
                } else {
                    out.push_str("\\$");
                    at += 1;
                }
            }
            _ => {
                let ch = source[at..].chars().next().expect("in bounds");
                out.push(ch);
                at += ch.len_utf8();
            }
        }
    }
    Some(Prepared {
        source: out,
        formulas,
    })
}

/// `mathToken`: the trimmed body, unless it is empty or too long.
fn formula(body: &str, display: bool, block: bool, raw: &str) -> Option<Found> {
    let tex = body.trim();
    let long = tex.len() > MAX_TEX_LENGTH || tex.encode_utf16().count() > MAX_TEX_LENGTH;
    (!tex.is_empty() && !long).then(|| Found {
        tex: tex.into(),
        display,
        block,
        raw: raw.to_string(),
    })
}

fn leading_spaces(s: &str) -> usize {
    s.bytes().take_while(|&b| b == b' ').count()
}

/// Whether `s[at..]` starts a blank line's worth of break: a paragraph ends
/// there, so inline math cannot run across it.
fn blank_line_at(s: &str, at: usize) -> bool {
    let rest = &s.as_bytes()[at..];
    rest.first() == Some(&b'\n')
        && rest[1..]
            .iter()
            .take_while(|&&b| b != b'\n')
            .all(|b| *b == b' ' || *b == b'\t')
        && rest[1..].contains(&b'\n')
}

/// `BLOCK_DOLLAR` and `BLOCK_BRACKET` at a line start: the end of the match
/// and the body.
fn block_math(s: &str, at: usize) -> Option<(usize, &str)> {
    let indent = leading_spaces(&s[at..]);
    if indent > 3 {
        return None;
    }
    let open = at + indent;
    let (close, after_open) = if s[open..].starts_with("$$") {
        ("$$", open + 2)
    } else if s[open..].starts_with("\\[") {
        ("\\]", open + 2)
    } else {
        return None;
    };
    let bytes = s.as_bytes();
    let mut body_start = after_open;
    while matches!(bytes.get(body_start), Some(b' ' | b'\t')) {
        body_start += 1;
    }
    if bytes.get(body_start) == Some(&b'\n') {
        body_start += 1;
    }
    // `([\s\S]*?)\n?[ \t]*CLOSE[ \t]*(?:\n|$)`: the shortest body.
    let mut p = body_start;
    loop {
        let mut q = p;
        if bytes.get(q) == Some(&b'\n') {
            q += 1;
        }
        while matches!(bytes.get(q), Some(b' ' | b'\t')) {
            q += 1;
        }
        if s[q..].starts_with(close) {
            let mut r = q + close.len();
            while matches!(bytes.get(r), Some(b' ' | b'\t')) {
                r += 1;
            }
            if r == bytes.len() || bytes[r] == b'\n' {
                let end = (r + 1).min(bytes.len());
                return Some((end, &s[body_start..p]));
            }
        }
        if p >= bytes.len() {
            return None;
        }
        p += s[p..].chars().next().map_or(1, char::len_utf8);
    }
}

/// The inline tokenizer at `at`, in the WebView's order: `$$…$$`, `\[…\]`,
/// `\(…\)`, `$…$`. The end of the match, the body and whether it is display
/// style.
fn inline_math(s: &str, at: usize) -> Option<(usize, &str, bool)> {
    let rest = &s[at..];
    if rest.starts_with("$$") {
        if let Some((end, body)) = double_dollar(s, at) {
            return Some((end, body, true));
        }
    }
    if rest.starts_with("\\[") {
        return delimited(s, at, "\\]").map(|(end, body)| (end, body, true));
    }
    if rest.starts_with("\\(") {
        return delimited(s, at, "\\)").map(|(end, body)| (end, body, false));
    }
    if rest.starts_with('$') {
        return single_dollar(s, at).map(|(end, body)| (end, body, false));
    }
    None
}

/// `^\$\$((?:\\[\s\S]|[^\\])+?)\$\$`, within one paragraph.
fn double_dollar(s: &str, at: usize) -> Option<(usize, &str)> {
    let bytes = s.as_bytes();
    let body_start = at + 2;
    let mut p = body_start;
    loop {
        if p > body_start && s[p..].starts_with("$$") {
            return Some((p + 2, &s[body_start..p]));
        }
        if p >= bytes.len() || blank_line_at(s, p) {
            return None;
        }
        p += unit(s, p)?;
    }
}

/// `^\\[([\s\S]+?)\\]` and `^\\(([\s\S]+?)\\)`, within one paragraph.
fn delimited<'a>(s: &'a str, at: usize, close: &str) -> Option<(usize, &'a str)> {
    let body_start = at + 2;
    let mut p = body_start;
    loop {
        if p > body_start && s[p..].starts_with(close) {
            return Some((p + close.len(), &s[body_start..p]));
        }
        if p >= s.len() || blank_line_at(s, p) {
            return None;
        }
        p += s[p..].chars().next().map_or(1, char::len_utf8);
    }
}

/// `^\$(?!\s)((?:\\[\s\S]|[^\\$\n])*?(?:\\\S|[^\\$\s]))\$(?!\d)`.
fn single_dollar(s: &str, at: usize) -> Option<(usize, &str)> {
    let bytes = s.as_bytes();
    let body_start = at + 1;
    if s[body_start..]
        .chars()
        .next()
        .is_none_or(char::is_whitespace)
    {
        return None;
    }
    let mut p = body_start;
    // Whether the body so far ends in a unit `(?:\\\S|[^\\$\s])`.
    let mut ends_solid = false;
    loop {
        match bytes.get(p)? {
            b'$' => {
                let digit_after = bytes.get(p + 1).is_some_and(u8::is_ascii_digit);
                return (p > body_start && ends_solid && !digit_after)
                    .then(|| (p + 1, &s[body_start..p]));
            }
            b'\n' => return None,
            b'\\' => {
                let next = s[p + 1..].chars().next()?;
                ends_solid = !next.is_whitespace();
                p += 1 + next.len_utf8();
            }
            _ => {
                let ch = s[p..].chars().next()?;
                ends_solid = !ch.is_whitespace();
                p += ch.len_utf8();
            }
        }
    }
}

/// One `(?:\\[\s\S]|[^\\])` unit's length at `p`; `None` for a trailing
/// lone backslash.
fn unit(s: &str, p: usize) -> Option<usize> {
    let ch = s[p..].chars().next()?;
    if ch == '\\' {
        let next = s[p + 1..].chars().next()?;
        Some(1 + next.len_utf8())
    } else {
        Some(ch.len_utf8())
    }
}

/// Byte ranges Marked never scans for math: code, raw HTML, link and image
/// destinations, autolinks and definitions, sorted and disjoint.
pub fn verbatim_ranges(source: &str) -> Vec<Range<usize>> {
    use markdown::mdast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = false;
    options.constructs.math_flow = false;
    let Ok(tree) = markdown::to_mdast(source, &options) else {
        return Vec::new();
    };
    fn span(node: &Node) -> Option<Range<usize>> {
        node.position().map(|p| p.start.offset..p.end.offset)
    }
    fn walk(node: &Node, source: &str, out: &mut Vec<Range<usize>>) {
        match node {
            Node::Code(_) | Node::InlineCode(_) | Node::Html(_) | Node::Definition(_) => {
                out.extend(span(node));
                return;
            }
            Node::Image(_) => {
                out.extend(span(node));
                return;
            }
            Node::Link(link) => {
                let Some(whole) = span(node) else { return };
                let bracketed = source[whole.clone()].starts_with('[');
                match link.children.last().and_then(span) {
                    // `[text](destination "title")`: the text is Markdown.
                    Some(text) if bracketed => {
                        for child in &link.children {
                            walk(child, source, out);
                        }
                        out.push(text.end..whole.end);
                    }
                    // An autolink, or a link without text.
                    _ => out.push(whole),
                }
                return;
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                walk(child, source, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&tree, source, &mut out);
    out.sort_by_key(|r| r.start);
    // Disjoint: a later range inside an earlier one is dropped.
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(out.len());
    for range in out {
        match merged.last_mut() {
            Some(last) if range.start < last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

// ── The per-expression cache ──────────────────────────────────────────────

/// A cache of typeset formulas: at most `max_entries` entries and
/// `max_weight` total weight, the least recently used evicted first. The
/// newest entry stays even when it alone is over the weight bound.
pub struct FormulaCache<K, V> {
    entries: HashMap<K, (V, u64, u64)>,
    max_entries: usize,
    max_weight: u64,
    weight: u64,
    clock: u64,
}

impl<K: Hash + Eq + Clone, V> FormulaCache<K, V> {
    pub fn new(max_entries: usize, max_weight: u64) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries: max_entries.max(1),
            max_weight,
            weight: 0,
            clock: 0,
        }
    }

    /// The entry for `key`, now the most recently used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(key).map(|(value, _, used)| {
            *used = clock;
            &*value
        })
    }

    /// Whether `key` has an entry (not counted as a use).
    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Stores `value` of `weight`; returns the values it evicted (and any
    /// value it replaced), for the caller to release.
    pub fn insert(&mut self, key: K, value: V, weight: u64) -> Vec<V> {
        self.clock += 1;
        let mut evicted = Vec::new();
        if let Some((old, old_weight, _)) = self.entries.remove(&key) {
            self.weight -= old_weight;
            evicted.push(old);
        }
        self.weight += weight;
        self.entries
            .insert(key.clone(), (value, weight, self.clock));
        while self.entries.len() > self.max_entries
            || (self.weight > self.max_weight && self.entries.len() > 1)
        {
            let oldest = self
                .entries
                .iter()
                .filter(|(k, _)| **k != key)
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| k.clone());
            let Some(oldest) = oldest else { break };
            if let Some((value, weight, _)) = self.entries.remove(&oldest) {
                self.weight -= weight;
                evicted.push(value);
            }
        }
        evicted
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.keys()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn weight(&self) -> u64 {
        self.weight
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(String, bool, bool)> {
        prepare(source)
            .map(|p| {
                p.formulas
                    .into_iter()
                    .map(|f| (f.tex.to_string(), f.display, f.block))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn texts(source: &str) -> Vec<String> {
        found(source).into_iter().map(|f| f.0).collect()
    }

    /// The fixture `e2e/markdown-math.spec.ts` checks.
    const SPEC: &str = "# Math\n\nInline Euler: $e^{i\\pi} + 1 = 0$ and also \\(a^2 + b^2 = c^2\\).\n\nPrices stay text: it costs $5 and $10 in total.\n\n$$\n\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n$$\n\nCode stays literal: `$x^2$`\n\n```\n$$ not math $$\n```\n";

    #[test]
    fn the_spec_document_has_two_inline_formulas_and_one_block() {
        assert_eq!(
            found(SPEC),
            vec![
                ("e^{i\\pi} + 1 = 0".into(), false, false),
                ("a^2 + b^2 = c^2".into(), false, false),
                ("\\int_0^1 x^2 \\, dx = \\frac{1}{3}".into(), true, true),
            ]
        );
    }

    /// The math mdast finds in the rewritten source, as the `TextView`
    /// parses it, and the text around it.
    fn parsed(source: &str) -> (Vec<Placeholder>, String) {
        use markdown::mdast::Node;
        let prepared = prepare(source).unwrap();
        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        let tree = markdown::to_mdast(&prepared.source, &options).unwrap();
        fn walk(node: &Node, math: &mut Vec<Placeholder>, text: &mut String) {
            match node {
                Node::InlineMath(m) => math.push(placeholder(&m.value, true).unwrap()),
                Node::Math(m) => math.push(placeholder(&m.value, false).unwrap()),
                Node::Text(t) => text.push_str(&t.value),
                Node::InlineCode(c) => text.push_str(&format!("`{}`", c.value)),
                Node::Code(c) => text.push_str(&format!("[{}]", c.value)),
                _ => {}
            }
            for child in node.children().into_iter().flatten() {
                walk(child, math, text);
            }
        }
        let (mut math, mut text) = (Vec::new(), String::new());
        walk(&tree, &mut math, &mut text);
        (math, text)
    }

    #[test]
    fn the_rewrite_leaves_mdast_exactly_the_webviews_formulas() {
        let (math, text) = parsed(SPEC);
        assert_eq!(
            math,
            vec![
                Placeholder::Inline(0),
                Placeholder::Inline(1),
                Placeholder::Block(2)
            ]
        );
        assert!(text.contains("it costs $5 and $10 in total."), "{text}");
        assert!(text.contains("`$x^2$`"), "{text}");
        assert!(text.contains("[$$ not math $$]"), "{text}");
        // A block interrupting a paragraph, in a list item and in a table.
        let (math, text) = parsed("text $5\n$$\nx\n$$\nmore $6");
        assert_eq!(math, vec![Placeholder::Block(0)]);
        assert_eq!(text, "text $5more $6");
        let (math, _) = parsed("- item $a$\n   $$\n   b\n   $$\n");
        assert_eq!(math, vec![Placeholder::Inline(0), Placeholder::Block(1)]);
        let (math, text) = parsed("|$a$|$5|\n|-|-|\n|\\(c\\)|d|\n");
        assert_eq!(math, vec![Placeholder::Inline(0), Placeholder::Inline(1)]);
        assert!(text.contains("$5"), "{text}");
    }

    #[test]
    fn currency_and_spaced_dollars_stay_text() {
        assert!(texts("it costs $5 and $10 in total").is_empty());
        assert!(texts("$ x$ and $x $").is_empty());
        assert!(texts("$x$5 is a price").is_empty());
        assert_eq!(texts("$x$ and $y$."), vec!["x", "y"]);
        assert_eq!(texts("a $x$, b"), vec!["x"]);
        // An escaped body character may end the formula.
        assert_eq!(texts("$\\$$ dollar"), vec!["\\$"]);
    }

    #[test]
    fn escaped_dollars_and_code_are_never_math() {
        assert!(texts("\\$x\\$ and \\$y$").is_empty());
        assert!(texts("`$x$` and\n\n    $y$ indented\n").is_empty());
        assert!(texts("~~~\n$$\nx\n$$\n~~~\n").is_empty());
        assert!(texts("<span title=\"$x$\">a</span>").is_empty());
        assert!(texts("[link](https://example.com/$x$) <https://a.example/$y$>").is_empty());
        assert_eq!(texts("[$x$](https://example.com)"), vec!["x"]);
        let prepared = prepare("\\$5 costs `$1`").unwrap();
        assert_eq!(prepared.source, "\\$5 costs `$1`");
    }

    #[test]
    fn delimiters_follow_the_webview() {
        assert_eq!(
            found("\\(a\\) \\[b\\] $$c$$ $d$"),
            vec![
                ("a".into(), false, false),
                ("b".into(), true, false),
                ("c".into(), true, false),
                ("d".into(), false, false),
            ]
        );
        // A block opens at a line start, interrupting a paragraph.
        assert_eq!(
            found("text\n$$\nx\n$$\nmore"),
            vec![("x".into(), true, true)]
        );
        assert_eq!(found("\\[\ny\n\\]\n"), vec![("y".into(), true, true)]);
        // `$$x$$ is` is inline display math, not a block.
        assert_eq!(found("$$x$$ is"), vec![("x".into(), true, false)]);
        // Indented four spaces: code, not a block.
        assert!(found("    $$\n    x\n    $$\n").is_empty());
    }

    #[test]
    fn inline_math_stays_inside_its_paragraph() {
        assert!(texts("\\(a\n\nb\\)").is_empty());
        assert!(texts("$$a\n\nb$$ c").is_empty());
        assert_eq!(texts("\\(a\nb\\)"), vec!["a\nb"]);
        assert!(texts("$a\nb$").is_empty());
    }

    #[test]
    fn empty_and_overlong_formulas_stay_literal() {
        assert!(texts("$$  $$ and \\( \\)").is_empty());
        let long = format!("${}$", "x".repeat(MAX_TEX_LENGTH + 1));
        assert!(texts(&long).is_empty());
        let fits = format!("${}$", "x".repeat(MAX_TEX_LENGTH));
        assert_eq!(texts(&fits).len(), 1);
        let prepared = prepare(&long).unwrap();
        assert!(prepared.source.starts_with("\\$x"));
    }

    #[test]
    fn malformed_input_never_panics() {
        for source in [
            "$",
            "$$",
            "\\",
            "\\(",
            "$\\",
            "$$\\",
            "x$é$",
            "$é$",
            "\\[é",
            "$$\n",
            "   $$",
            "$$$$$$",
            "\u{feff}$x$",
            "|$a$|b|\n|-|-|\n|$c$|d|",
        ] {
            let _ = prepare(source);
        }
        assert_eq!(texts("x$é$"), vec!["é"]);
    }

    #[test]
    fn documents_without_math_are_left_alone() {
        assert_eq!(prepare("# Title\n\nplain"), None);
    }

    #[test]
    fn placeholders_read_back() {
        assert_eq!(placeholder("i12", true), Some(Placeholder::Inline(12)));
        assert_eq!(placeholder("d0", true), Some(Placeholder::Inline(0)));
        assert_eq!(placeholder("b3", false), Some(Placeholder::Block(3)));
        assert_eq!(placeholder("b3", true), None);
        assert_eq!(placeholder("x", true), None);
        assert_eq!(placeholder("i", true), None);
        assert_eq!(placeholder("i1a", true), None);
        assert_eq!(placeholder("", false), None);
    }

    #[test]
    fn the_cache_keeps_the_recent_within_its_bounds() {
        let mut cache = FormulaCache::new(3, 100);
        assert!(cache.insert("a", 1, 10).is_empty());
        assert!(cache.insert("b", 2, 10).is_empty());
        assert!(cache.insert("c", 3, 10).is_empty());
        assert_eq!(cache.get(&"a"), Some(&1));
        // Over the entry bound: `b` is the least recently used.
        assert_eq!(cache.insert("d", 4, 10), vec![2]);
        assert!(!cache.contains(&"b"));
        // Over the weight bound: the oldest go until it fits.
        assert_eq!(cache.insert("e", 5, 85), vec![3, 1]);
        assert_eq!(cache.weight(), 95);
        // A lone entry over the bound stays: it is the one on screen.
        assert_eq!(cache.insert("f", 6, 500), vec![4, 5]);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&"f"), Some(&6));
        // Replacing an entry hands the old value back.
        assert_eq!(cache.insert("f", 7, 1), vec![6]);
        assert_eq!(cache.weight(), 1);
    }
}
