//! The Markdown preview's document (`PreviewTextDocument.svelte`,
//! `.preview-markdown`). gpui-component's `TextView` parses the source with
//! the WebView-equivalent GFM parser and lays out paragraphs, lists, tables
//! and selection, but it has no hook for heading colour, and its code
//! blocks wrap and carry a language label. Its block-parser hook hands us
//! the mdast heading and code nodes, which this module draws itself:
//! headings in `--accent-light` (h1 at 1.4167em and h2 at 1.25em over a
//! divider), and code blocks syntax-highlighted with the WebView's
//! highlight.js palette, unwrapped in a sideways scroller, without a
//! language label, at an 8px radius.

use std::ops::Range;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::text::{markdown_ast as mdast, MarkdownNode, TextView, TextViewStyle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::syntax::{self, LineTokens};
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{hsla, mono_font, Tokens};

const HEADING: &str = "md-heading";
const CODE: &str = "md-code";

/// `.preview-markdown` line height.
pub const LINE_HEIGHT: f32 = 1.65;
/// `p { margin: 6px 0 }`: the gap between blocks.
const BLOCK_GAP: f32 = 6.0;

/// A heading the preview draws itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// `h1:first-child` / `h2:first-child` drop their top margin.
    pub first: bool,
    /// Its byte offset in the document: a stable element id.
    pub offset: usize,
}

/// A fenced or indented code block, tokenised once at parse time.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlock {
    pub lines: Vec<String>,
    /// Per line, when the language is known (`highlightLanguage`).
    pub tokens: Option<Vec<LineTokens>>,
    pub offset: usize,
}

/// How a heading of `level` draws (`.preview-markdown h1..h6`), with
/// `font` the preview's body size in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadingStyle {
    pub size: f32,
    pub color: Rgba,
    /// `h1` / `h2`: a divider underneath, with this bottom padding.
    pub rule: Option<f32>,
    pub margin_top: f32,
}

pub fn heading_style(level: u8, first: bool, font: f32, t: &ThemeTokens) -> HeadingStyle {
    let em = match level {
        1 => 1.416_667,
        2 => 1.25,
        3 => 1.083_333,
        _ => 1.0,
    };
    let rule = match level {
        1 => Some(4.0),
        2 => Some(3.0),
        _ => None,
    };
    // `margin: 14px 0 6px`; the first heading's top margin is dropped.
    // `TextView` already puts `BLOCK_GAP` between blocks.
    let margin_top = if first && level <= 2 {
        0.0
    } else {
        14.0 - BLOCK_GAP
    };
    HeadingStyle {
        size: font * em,
        color: t.accent_light,
        rule,
        margin_top,
    }
}

/// A code line's colour runs in the theme's palette: `None` for an
/// unhighlighted block, which draws in the `.hljs` base colour.
pub fn line_highlights(tokens: &LineTokens, dark: bool) -> Vec<(Range<usize>, HighlightStyle)> {
    tokens
        .iter()
        .map(|(range, kind)| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(hsla(kind.color(dark))),
                    font_weight: kind.bold().then_some(FontWeight::BOLD),
                    ..Default::default()
                },
            )
        })
        .collect()
}

fn parse_block(node: &mdast::Node, source: &str) -> Option<MarkdownNode> {
    let offset = node.position()?.start.offset;
    match node {
        mdast::Node::Heading(h) => {
            let text = node.to_string();
            let first = source.get(..offset).is_some_and(|s| s.trim().is_empty());
            Some(
                MarkdownNode::new(
                    HEADING,
                    Heading {
                        level: h.depth,
                        text: text.clone(),
                        first,
                        offset,
                    },
                )
                .text(text),
            )
        }
        mdast::Node::Code(code) => {
            let lang = code.lang.as_deref();
            Some(
                MarkdownNode::new(
                    CODE,
                    CodeBlock {
                        lines: code.value.split('\n').map(str::to_string).collect(),
                        tokens: syntax::highlight(&code.value, lang),
                        offset,
                    },
                )
                .text(code.value.clone()),
            )
        }
        _ => None,
    }
}

fn render_heading(heading: &Heading, font: f32, cx: &App) -> AnyElement {
    let tk = Tokens::get(cx);
    let style = heading_style(heading.level, heading.first, font, &tk.t);
    let text = heading.text.clone();
    div()
        .id(("md-heading", heading.offset))
        .test_support()
        .w_full()
        .mt(tk.px(style.margin_top))
        .text_size(tk.px(style.size))
        .line_height(relative(1.3))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(style.color))
        .when_some(style.rule, |d, pad| {
            d.pb(tk.px(pad))
                .border_b_1()
                .border_color(tk.c(|t| t.divider))
        })
        .child(text.clone().test_text(text))
        .into_any_element()
}

fn render_code(block: &CodeBlock, font: f32, cx: &App) -> AnyElement {
    let tk = Tokens::get(cx);
    let dark = tk.t.dark;
    let base = crate::domain::syntax::TokenKind::Plain.color(dark);
    let line_h = tk.px(font * LINE_HEIGHT);
    div()
        .id(("md-code", block.offset))
        .test_support()
        .w_full()
        .my(tk.px(8.0 - BLOCK_GAP))
        .rounded(tk.px(8.))
        .bg(tk.c(|t| t.hover))
        .border_1()
        .border_color(tk.c(|t| t.divider))
        // `pre.md-code`: never wraps; a long line scrolls the block alone.
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        // A row, so the lines' column takes its max-content width and the
        // scroller has something to scroll.
        .flex()
        .child(
            div()
                .flex_none()
                .min_w_full()
                .flex()
                .flex_col()
                .px(tk.px(12.))
                .py(tk.px(10.))
                .font_family(mono_font(cx))
                .text_size(tk.px(font))
                .text_color(hsla(base))
                .children(block.lines.iter().enumerate().map(|(i, line)| {
                    let text = StyledText::new(SharedString::from(line.clone()));
                    let text = match block.tokens.as_ref().and_then(|t| t.get(i)) {
                        Some(tokens) => text.with_highlights(line_highlights(tokens, dark)),
                        None => text,
                    };
                    div()
                        .id(("md-code-line", i))
                        .test_support()
                        .h(line_h)
                        .flex_none()
                        .whitespace_nowrap()
                        .child(text.test_text(line.clone()))
                })),
        )
        .into_any_element()
}

/// The Markdown document `source` as a `TextView` keyed by `id`, with the
/// preview's headings and code blocks and its inline-code fill.
pub fn view(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
    font: f32,
    cx: &App,
) -> TextView {
    let tk = Tokens::get(cx);
    let inline_code = HighlightStyle {
        background_color: Some(tk.c(|t| t.hover)),
        ..Default::default()
    };
    TextView::markdown(id, source)
        .style(
            TextViewStyle::default()
                .paragraph_gap(rems(BLOCK_GAP / 16.0))
                .inline_code(inline_code),
        )
        .markdown_block_parser(|node, ctx| parse_block(node, ctx.source()))
        .markdown_block_renderer(HEADING, move |node, _, cx| {
            node.data::<Heading>()
                .map(|h| render_heading(h, font, cx))
                .unwrap_or_else(|| div().into_any_element())
        })
        .markdown_block_renderer(CODE, move |node, _, cx| {
            node.data::<CodeBlock>()
                .map(|c| render_code(c, font, cx))
                .unwrap_or_else(|| div().into_any_element())
        })
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use gpui_kit::component::text::{markdown_ast as mdast, MarkdownNode};
    use gpui_kit::HighlightStyle;

    use super::{heading_style, line_highlights, parse_block, CodeBlock, Heading, CODE, HEADING};
    use crate::domain::syntax;
    use crate::domain::theme::{Rgba, DARK, LIGHT};
    use crate::ui::theme::hsla;

    fn parse(source: &str) -> Vec<MarkdownNode> {
        let ast = mdast_of(source);
        let mut out = Vec::new();
        collect(&ast, source, &mut out);
        out
    }

    fn mdast_of(source: &str) -> mdast::Node {
        markdown::to_mdast(source, &markdown::ParseOptions::gfm()).unwrap()
    }

    fn collect(node: &mdast::Node, source: &str, out: &mut Vec<MarkdownNode>) {
        if let Some(n) = parse_block(node, source) {
            out.push(n);
        }
        for child in node.children().into_iter().flatten() {
            collect(child, source, out);
        }
    }

    #[test]
    fn headings_and_code_blocks_are_taken_over_and_nothing_else() {
        let src = "# Title\n\ntext *em*\n\n## Sub `x`\n\n```rust\nfn a() {}\n```\n\n- item\n";
        let nodes = parse(src);
        let names: Vec<&str> = nodes.iter().map(|n| n.name()).collect();
        assert_eq!(names, [HEADING, HEADING, CODE]);
        let h1 = nodes[0].data::<Heading>().unwrap();
        assert_eq!((h1.level, h1.text.as_str(), h1.first), (1, "Title", true));
        let h2 = nodes[1].data::<Heading>().unwrap();
        assert_eq!((h2.level, h2.text.as_str(), h2.first), (2, "Sub x", false));
        let code = nodes[2].data::<CodeBlock>().unwrap();
        assert_eq!(code.lines, ["fn a() {}"]);
        assert!(code.tokens.is_some(), "rust is highlighted");
        assert_eq!(nodes[2].as_text(), "fn a() {}", "selection copies the code");
    }

    #[test]
    fn an_unknown_fence_language_is_plain() {
        let nodes = parse("```klingon\nqapla'\n```\n\n```\nplain\n```\n");
        for n in &nodes {
            assert_eq!(n.data::<CodeBlock>().unwrap().tokens, None);
        }
        assert_eq!(nodes.len(), 2);
    }

    #[test]
    fn heading_styles_follow_the_webview_in_both_themes() {
        for t in [LIGHT, DARK] {
            let h1 = heading_style(1, true, 12., &t);
            assert!((h1.size - 17.0).abs() < 0.01, "1.4167em of 12px: {h1:?}");
            assert_eq!(h1.color, t.accent_light);
            assert_eq!(h1.rule, Some(4.0));
            assert_eq!(h1.margin_top, 0.0, "a leading h1 has no top margin");
            let h2 = heading_style(2, false, 12., &t);
            assert_eq!((h2.size, h2.rule, h2.margin_top), (15.0, Some(3.0), 8.0));
            let h3 = heading_style(3, true, 12., &t);
            assert_eq!(h3.rule, None);
            assert_eq!(h3.margin_top, 8.0, "only h1/h2 drop it when first");
        }
        assert_eq!(LIGHT.accent_light, Rgba::hex(0x60cdff));
        assert_eq!(DARK.accent_light, Rgba::hex(0x98ecff));
    }

    #[test]
    fn code_runs_take_the_palette_of_the_scheme() {
        let tokens = syntax::highlight("let x = 1;", Some("rust")).unwrap();
        let light = line_highlights(&tokens[0], false);
        let dark = line_highlights(&tokens[0], true);
        let keyword = |h: &[(Range<usize>, HighlightStyle)]| {
            h.iter().find(|(r, _)| r.start == 0).unwrap().1.color
        };
        assert_eq!(keyword(&light), Some(hsla(Rgba::hex(0xd73a49))));
        assert_eq!(keyword(&dark), Some(hsla(Rgba::hex(0xff7b72))));
    }
}
