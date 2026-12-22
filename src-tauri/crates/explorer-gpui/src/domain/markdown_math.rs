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
//! WebView finds becomes a placeholder mdast parses as math (`$m0$` inline,
//! a `$$` fence around `m1` for a block), and every other dollar is escaped,
//! so mdast finds exactly those. The preview's plugins (`ui::preview::math`)
//! draw the placeholders from [`Prepared::formulas`].
//!
//! Filtering mdast's own math instead cannot work: it pairs `$5 and $` in
//! `$5 and $x$` and so never sees `$x$`, and it has no `\(…\)`, whose TeX it
//! would read as emphasis and escapes.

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

/// Reads an mdast math node's value as a placeholder: its formula's index in
/// [`Prepared::formulas`].
pub fn placeholder(value: &str) -> Option<usize> {
    value.trim().strip_prefix('m')?.parse().ok()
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
    let mut out = String::with_capacity(source.len() + 16);
    let mut formulas = Vec::new();
    let mut at = 0;
    let end = source.len()..source.len();
    for verbatim in verbatim_ranges(source).into_iter().chain([end]) {
        while at < verbatim.start {
            let rest = &source[at..];
            let line_start = at == 0 || source.as_bytes()[at - 1] == b'\n';
            let found = line_start
                .then(|| block_math(rest))
                .flatten()
                .or_else(|| inline_math(rest, verbatim.start - at));
            if let Some(found) = found {
                let index = formulas.len();
                if found.block {
                    let indent = &rest[..leading_spaces(rest)];
                    out.push_str(&format!("{indent}$$\n{indent}m{index}\n{indent}$$\n"));
                } else {
                    out.push_str(&format!("$m{index}$"));
                }
                at += found.raw.len();
                formulas.push(found);
                continue;
            }
            // As written: a backslash with the punctuation it escapes (`\$`
            // stays a dollar), anything else but a dollar by itself.
            let escape =
                rest.starts_with('\\') && rest[1..].starts_with(|c: char| c.is_ascii_punctuation());
            let len = unit(rest, escape).unwrap_or(1);
            if rest.starts_with('$') {
                out.push('\\');
            }
            out.push_str(&rest[..len]);
            at += len;
        }
        if at < verbatim.end {
            out.push_str(&source[at..verbatim.end]);
            at = verbatim.end;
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

fn leading_blanks(s: &str) -> usize {
    s.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count()
}

/// Whether `s` starts a blank line's worth of break: a paragraph ends
/// there, so inline math cannot run across it.
fn starts_blank_line(s: &str) -> bool {
    s.strip_prefix('\n')
        .is_some_and(|line| line[leading_blanks(line)..].starts_with('\n'))
}

/// `BLOCK_DOLLAR` and `BLOCK_BRACKET` at `s`, a line's start.
fn block_math(s: &str) -> Option<Found> {
    let open = leading_spaces(s);
    if open > 3 {
        return None;
    }
    let close = match s.get(open..open + 2)? {
        "$$" => "$$",
        "\\[" => "\\]",
        _ => return None,
    };
    let mut start = open + 2;
    start += leading_blanks(&s[start..]);
    start += usize::from(s[start..].starts_with('\n'));
    // `([\s\S]*?)\n?[ \t]*CLOSE[ \t]*(?:\n|$)`: the shortest body.
    let mut p = start;
    loop {
        let tail = &s[p..];
        let line = tail.strip_prefix('\n').unwrap_or(tail);
        if let Some(after) = line[leading_blanks(line)..].strip_prefix(close) {
            let after = &after[leading_blanks(after)..];
            if after.is_empty() || after.starts_with('\n') {
                let end = (s.len() - after.len() + 1).min(s.len());
                return formula(&s[start..p], true, true, &s[..end]);
            }
        }
        p += unit(tail, false)?;
    }
}

/// The inline tokenizer at `s`, in the WebView's order: `$$…$$`, `\[…\]`,
/// `\(…\)`, `$…$`; nothing that runs past `limit`.
fn inline_math(s: &str, limit: usize) -> Option<Found> {
    let (delimiter, end, display) = if s.starts_with("$$") {
        (2, enclosed(s, "$$", true)?, true)
    } else if s.starts_with("\\[") {
        (2, enclosed(s, "\\]", false)?, true)
    } else if s.starts_with("\\(") {
        (2, enclosed(s, "\\)", false)?, false)
    } else if s.starts_with('$') {
        (1, single_dollar(s)?, false)
    } else {
        return None;
    };
    let body = &s[delimiter..end - delimiter];
    (end <= limit).then(|| formula(body, display, false, &s[..end]))?
}

/// The end of the shortest non-empty body up to `close` after a two-byte
/// opener, within one paragraph. With `escapes`, a backslash takes the next
/// character along.
fn enclosed(s: &str, close: &str, escapes: bool) -> Option<usize> {
    let mut p = 2;
    loop {
        let rest = &s[p..];
        if p > 2 && rest.starts_with(close) {
            return Some(p + close.len());
        }
        if starts_blank_line(rest) {
            return None;
        }
        p += unit(rest, escapes)?;
    }
}

/// The end of `^\$(?!\s)((?:\\[\s\S]|[^\\$\n])*?(?:\\\S|[^\\$\s]))\$(?!\d)`.
fn single_dollar(s: &str) -> Option<usize> {
    let mut p = 1;
    // Whether the body so far ends in a unit `(?:\\\S|[^\\$\s])`.
    let mut ends_solid = false;
    while !s[p..].starts_with('$') {
        let next = &s[p..p + unit(&s[p..], true)?];
        ends_solid = !next.ends_with(char::is_whitespace);
        if next == "\n" || (p == 1 && next.starts_with(char::is_whitespace)) {
            return None;
        }
        p += next.len();
    }
    let digit_after = s[p + 1..].starts_with(|c: char| c.is_ascii_digit());
    (ends_solid && !digit_after).then_some(p + 1)
}

/// The length of the character `s` starts with, and with `escapes` of the one
/// a backslash escapes; `None` at the end, or for a trailing lone backslash.
fn unit(s: &str, escapes: bool) -> Option<usize> {
    let mut chars = s.chars();
    let mut len = chars.next()?.len_utf8();
    if escapes && s.starts_with('\\') {
        len += chars.next()?.len_utf8();
    }
    Some(len)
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
            Node::Code(_)
            | Node::InlineCode(_)
            | Node::Html(_)
            | Node::Definition(_)
            | Node::Image(_) => {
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

    #[derive(Debug, PartialEq)]
    enum Placeholder {
        Inline(usize),
        Block(usize),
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
                Node::InlineMath(m) => {
                    math.push(Placeholder::Inline(placeholder(&m.value).unwrap()))
                }
                Node::Math(m) => math.push(Placeholder::Block(placeholder(&m.value).unwrap())),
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
        assert_eq!(placeholder("m12"), Some(12));
        assert_eq!(placeholder("\nm3\n"), Some(3));
        for other in ["x", "m", "m1a", "12", ""] {
            assert_eq!(placeholder(other), None, "{other:?}");
        }
    }
}
