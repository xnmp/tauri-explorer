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

use gpui_kit::base::text::ImageText;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, MarkdownExtensions, MarkdownNode, TextView, TextViewStyle,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::preview::{
    image_placeholder, link_target, mixed_line_box, EmMetrics, LinkTarget,
};
use crate::domain::syntax::{self, LineTokens};
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{css_monospace, hsla, mono_stack, MonoStack, Tokens};

const HEADING: &str = "md-heading";
const CODE: &str = "md-code";
const TABLE: &str = "md-table";
const TASKS: &str = "md-tasks";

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

/// How a run of inline text is marked up (`strong`, `em`, `del`, `code`,
/// `a`): what a table cell or a task item's first paragraph draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InlineMarks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// An image's placeholder (`.md-image-placeholder`).
    pub image: bool,
}

/// Phrasing content flattened to its text and the marks over byte ranges
/// of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub runs: Vec<(Range<usize>, InlineMarks)>,
}

impl Inline {
    fn of(nodes: &[mdast::Node]) -> Inline {
        let mut out = Inline::default();
        for node in nodes {
            out.push(node, InlineMarks::default());
        }
        out
    }

    fn push(&mut self, node: &mdast::Node, marks: InlineMarks) {
        let mut text = |s: &str, marks: InlineMarks| {
            let start = self.text.len();
            self.text.push_str(s);
            if marks != InlineMarks::default() && !s.is_empty() {
                self.runs.push((start..self.text.len(), marks));
            }
        };
        match node {
            mdast::Node::Text(t) => text(&t.value, marks),
            mdast::Node::InlineCode(c) => text(
                &c.value,
                InlineMarks {
                    code: true,
                    ..marks
                },
            ),
            mdast::Node::Break(_) => text(" ", marks),
            // Markdown never draws images (`domain/markdown.ts`): its
            // placeholder stands in.
            mdast::Node::Image(i) => {
                let placeholder = image_placeholder(&i.url, &i.alt);
                text(
                    &placeholder.text,
                    InlineMarks {
                        image: true,
                        link: marks.link || placeholder.link.is_some(),
                        ..marks
                    },
                )
            }
            mdast::Node::Strong(n) => self.children(
                &n.children,
                InlineMarks {
                    bold: true,
                    ..marks
                },
            ),
            mdast::Node::Emphasis(n) => self.children(
                &n.children,
                InlineMarks {
                    italic: true,
                    ..marks
                },
            ),
            mdast::Node::Delete(n) => self.children(
                &n.children,
                InlineMarks {
                    strike: true,
                    ..marks
                },
            ),
            mdast::Node::Link(n) => self.children(
                &n.children,
                InlineMarks {
                    link: true,
                    ..marks
                },
            ),
            other => match other.children() {
                Some(children) => self.children(children, marks),
                None => text(&other.to_string(), marks),
            },
        }
    }

    fn children(&mut self, nodes: &[mdast::Node], marks: InlineMarks) {
        for node in nodes {
            self.push(node, marks);
        }
    }

    /// The runs as GPUI highlights: links in `--accent-text`, inline code
    /// on the inline-code fill (`.preview-markdown code`), an image's
    /// placeholder as [`image_text_style`].
    fn highlights(&self, tk: &Tokens) -> Vec<(Range<usize>, HighlightStyle)> {
        self.runs
            .iter()
            .map(|(range, m)| {
                let style = HighlightStyle {
                    font_weight: m.bold.then_some(FontWeight::BOLD),
                    font_style: m.italic.then_some(FontStyle::Italic),
                    strikethrough: m.strike.then(|| StrikethroughStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    color: m.link.then(|| tk.c(|t| t.status_text.accent)),
                    background_color: m.code.then(|| tk.c(|t| t.hover)),
                    ..Default::default()
                };
                let style = match m.image {
                    true => style.highlight(image_text_style(tk)),
                    false => style,
                };
                (range.clone(), style)
            })
            .collect()
    }

    fn styled(&self, tk: &Tokens) -> StyledText {
        StyledText::new(SharedString::from(self.text.clone())).with_highlights(self.highlights(tk))
    }
}

/// A GFM table, header row first.
#[derive(Debug, Clone, PartialEq)]
pub struct TableBlock {
    pub rows: Vec<Vec<Inline>>,
    pub offset: usize,
}

impl TableBlock {
    fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }
}

/// One item of a list holding task items.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskItem {
    /// `[x]` / `[ ]`, or `None` for an ordinary item in the same list.
    pub checked: Option<bool>,
    /// Its blocks as Markdown, out-dented: drawn as any document is, so
    /// its inline code is the same chip (PIX-2 f).
    pub body: Option<String>,
}

/// A list with at least one task item (`- [ ]`).
#[derive(Debug, Clone, PartialEq)]
pub struct TaskList {
    pub ordered: bool,
    pub start: u32,
    pub items: Vec<TaskItem>,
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
        mdast::Node::Table(table) => {
            let rows = table
                .children
                .iter()
                .map(|row| {
                    row.children()
                        .map(|cells| {
                            cells
                                .iter()
                                .map(|cell| Inline::of(cell.children().map_or(&[][..], |c| c)))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect();
            Some(MarkdownNode::new(TABLE, TableBlock { rows, offset }).text(node.to_string()))
        }
        mdast::Node::List(list) => {
            let tasks = list
                .children
                .iter()
                .any(|i| matches!(i, mdast::Node::ListItem(item) if item.checked.is_some()));
            if !tasks {
                return None;
            }
            let items = list
                .children
                .iter()
                .filter_map(|item| match item {
                    mdast::Node::ListItem(item) => Some(task_item(item, source)),
                    _ => None,
                })
                .collect();
            Some(
                MarkdownNode::new(
                    TASKS,
                    TaskList {
                        ordered: list.ordered,
                        start: list.start.unwrap_or(1),
                        items,
                        offset,
                    },
                )
                .text(node.to_string()),
            )
        }
        _ => None,
    }
}

/// A list item's blocks as Markdown source, from where its first block
/// starts (after any `[x] `), each later line losing the item's indent
/// and a container's `>` markers: as many columns as its second block is
/// indented by (any, with one block).
fn task_item(item: &mdast::ListItem, source: &str) -> TaskItem {
    let indent = item
        .children
        .get(1)
        .and_then(mdast::Node::position)
        .map_or(usize::MAX, |p| p.start.column.saturating_sub(1));
    let span = item.children.first().zip(item.children.last());
    let body = span.and_then(|(a, b)| {
        let text = source.get(a.position()?.start.offset..b.position()?.end.offset)?;
        let mut lines = text.lines();
        let first = lines.next()?;
        let rest = lines.map(|l| {
            let cut = l
                .char_indices()
                .take(indent)
                .take_while(|(_, c)| matches!(c, ' ' | '>' | '\t'))
                .last()
                .map_or(0, |(i, c)| i + c.len_utf8());
            &l[cut..]
        });
        Some(
            std::iter::once(first)
                .chain(rest)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    });
    TaskItem {
        checked: item.checked,
        body,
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
        .text_size(tk.text_px(style.size))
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

/// A face's ascent and descent per em, as the text system loads it.
fn em_metrics(family: SharedString, window: &Window) -> EmMetrics {
    let ts = window.text_system();
    let id = ts.resolve_font(&gpui_kit::font(family));
    EmMetrics {
        ascent: f32::from(ts.ascent(id, px(1.))).abs(),
        descent: f32::from(ts.descent(id, px(1.))).abs(),
    }
}

/// `pre.md-code`: its lines never wrap, a long one scrolls the block
/// alone, and the block then grows a horizontal bar under its padding
/// (`overflow-x: auto`). Each line is the line box of the `pre`'s
/// `monospace` strut and the code face ([`mixed_line_box`]).
fn render_code(block: &CodeBlock, font: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let tk = Tokens::get(cx);
    let dark = tk.t.dark;
    let base = crate::domain::syntax::TokenKind::Plain.color(dark);
    let code_font = mono_stack(MonoStack::Preview, cx);
    let line = mixed_line_box(
        font,
        LINE_HEIGHT,
        em_metrics(css_monospace(cx), window),
        em_metrics(code_font.clone(), window),
    );
    let line_h = px(line * tk.scale);
    let scroll = window
        .use_keyed_state(("md-code-scroll", block.offset), cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let gutter = tk.px(tk.t.scrollbar().gutter);
    let body = |guttered: bool| {
        div()
            .id("md-code-body")
            .test_support()
            .w_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&scroll)
            .when(guttered, |d| d.pb(gutter))
            // A row, so the lines' column takes its max-content width and
            // the scroller has something to scroll.
            .flex()
            .child(
                div()
                    .flex_none()
                    .min_w_full()
                    .flex()
                    .flex_col()
                    .px(tk.px(12.))
                    .py(tk.px(10.))
                    .font_family(code_font.clone())
                    .font_features(crate::ui::theme::no_ligatures())
                    .text_size(tk.text_px(font))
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
    };
    div()
        .id(("md-code", block.offset))
        .test_support()
        .relative()
        .w_full()
        .my(tk.px(8.0 - BLOCK_GAP))
        .rounded(tk.px(8.))
        .bg(tk.c(|t| t.hover))
        .border_1()
        .border_color(tk.c(|t| t.divider))
        .child(crate::ui::scrollbar::auto_gutter_horizontal(
            &scroll,
            body(false),
            body(true),
        ))
        .child(crate::ui::scrollbar::horizontal(
            "md-code-hbar",
            &scroll,
            &tk,
        ))
        .into_any_element()
}

/// `table` / `th` / `td` (`display: block; border-collapse: collapse`;
/// `text-align: left` overrides a column's `:-:` / `--:`, so every cell
/// is left-aligned): 1px divider borders, `4px 8px` padding, cells
/// centred vertically, and a header row on the subtle fill in primary
/// semibold. The table lays out as WebKit's auto table layout does
/// ([`column_widths`]): as wide as its content up to the pane, its cells
/// wrapping until each column is down to its longest word, then scrolling
/// sideways. Each row is a flex row whose cells start at their column's
/// minimum and share the free width in proportion to `max - min`, so every
/// row resolves to the same column edges and a wrapped cell makes its whole
/// row taller.
fn render_table(table: &TableBlock, font: f32, window: &Window, cx: &App) -> AnyElement {
    let tk = Tokens::get(cx);
    let columns = table.columns();
    let style = TextStyle {
        font_size: tk.text_px(font).into(),
        ..window.text_style()
    };
    // `padding: 4px 8px` and the cell's own 1px right border.
    let chrome = f32::from(tk.px(8.)) * 2.0 + 1.0;
    let widths = column_widths(table, columns, &style, &tk, window)
        .into_iter()
        .map(|(min, max)| (min + chrome, max + chrome))
        .collect::<Vec<_>>();
    let (min, max) = widths
        .iter()
        .fold((1.0, 1.0), |(a, b), (min, max)| (a + min, b + max));
    let row = |(r, row): (usize, &Vec<Inline>)| {
        div()
            .flex()
            .w_full()
            .children(widths.iter().enumerate().map(|(c, &(min, max))| {
                let cell = row.get(c).cloned().unwrap_or_default();
                let text = cell.text.clone();
                div()
                    .id(("md-cell", r * columns + c))
                    .test_support()
                    .flex_basis(px(min))
                    .min_w(px(min))
                    .flex_grow(max - min)
                    .flex_shrink_0()
                    .px(tk.px(8.))
                    .py(tk.px(4.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .border_b_1()
                    .border_r_1()
                    .border_color(tk.c(|t| t.divider))
                    .when(r == 0, |d| {
                        d.bg(tk.c(|t| t.hover))
                            .text_color(tk.c(|t| t.text_primary))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(cell.styled(&tk).test_text(text))
            }))
    };
    div()
        .id(("md-table", table.offset))
        .test_support()
        .w_full()
        .my(tk.px(8.0 - BLOCK_GAP))
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .flex()
        .child(
            div()
                .flex_none()
                .w_full()
                .min_w(px(min))
                .max_w(px(max))
                .flex()
                .flex_col()
                .text_size(tk.text_px(font))
                .border_t_1()
                .border_l_1()
                .border_color(tk.c(|t| t.divider))
                .children(table.rows.iter().enumerate().map(row)),
        )
        .into_any_element()
}

/// Each column's (min-content, max-content) text width in `style`, the
/// header row semibold: its longest unbreakable word, and its longest cell
/// on one line, rounded up to whole pixels so the text laid out at exactly
/// that width does not wrap.
fn column_widths(
    table: &TableBlock,
    columns: usize,
    style: &TextStyle,
    tk: &Tokens,
    window: &Window,
) -> Vec<(f32, f32)> {
    let mut widths = vec![(0.0_f32, 0.0_f32); columns];
    for (r, row) in table.rows.iter().enumerate() {
        let style = match r {
            0 => style.clone().highlight(HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            }),
            _ => style.clone(),
        };
        for (cell, slot) in row.iter().zip(widths.iter_mut()) {
            let (min, max) = cell_widths(cell, &style, tk, window);
            *slot = (slot.0.max(min), slot.1.max(max));
        }
    }
    widths
}

/// A cell's text in `style` with its marks: (longest word, whole line).
fn cell_widths(cell: &Inline, style: &TextStyle, tk: &Tokens, window: &Window) -> (f32, f32) {
    if cell.text.is_empty() {
        return (0.0, 0.0);
    }
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, highlight) in cell.highlights(tk) {
        if at < range.start {
            runs.push(style.to_run(range.start - at));
        }
        runs.push(style.clone().highlight(highlight).to_run(range.len()));
        at = range.end;
    }
    if at < cell.text.len() {
        runs.push(style.to_run(cell.text.len() - at));
    }
    let font_size = style.font_size.to_pixels(window.rem_size());
    let line = window.text_system().layout_line_with_spacing(
        cell.text.as_str(),
        font_size,
        &runs,
        None,
        style.letter_spacing,
    );
    let longest_word = words(&cell.text)
        .map(|w| f32::from(line.x_for_index(w.end) - line.x_for_index(w.start)))
        .fold(0.0, f32::max);
    (longest_word.ceil(), f32::from(line.width).ceil())
}

/// The byte ranges of `text`'s whitespace-separated words.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.split_whitespace().map(move |w| {
        let start = w.as_ptr() as usize - text.as_ptr() as usize;
        start..start + w.len()
    })
}

/// `.preview-markdown li input[type=checkbox]`: WebKit's native 12px box
/// after the UA's 2px left margin (headless WPE: 16.8px at 140%, the
/// capture's 17).
const TASK_BOX: f32 = 12.0;
const TASK_BOX_INSET: f32 = 2.0;
/// `ul, ol { padding-left: 22px }`: the marker hangs in this gutter.
const LIST_INDENT: f32 = 22.0;

/// A task item's checkbox is the native one `marked` emits `disabled`, which
/// the engine draws at half opacity (measured in the WebView capture of
/// 2026-12-13 on selenized-light: checked #91b3d8 and unchecked #f6f1e6 over
/// a #ece3cc page, border #d5cdb8; a #0072d4 accent).
const TASK_BOX_OPACITY: f32 = 0.5;

/// The (fill, border) WebKitGTK draws a native checkbox in (a task item's
/// before its half opacity; SCM's Amend). Light: a checked box is WebKitGTK's Adwaita accent #3584e4 whatever the
/// theme's (`.preview-markdown` sets no `accent-color`; the flexoki-light
/// capture's (142,180,222) and the selenized-light one's #91b3d8 are both
/// it at half opacity over their pages), an unchecked one white with a grey
/// 40% border. A dark
/// colour scheme (`color-scheme: dark`, as the dark themes declare) draws
/// WebKitGTK's dark native control, whatever the theme's accent (measured
/// under aurora, run 2026-12-14-041742, PIX-3(f)).
pub fn native_checkbox_colors(t: &ThemeTokens, checked: bool) -> (Rgba, Rgba) {
    match (t.dark, checked) {
        (false, true) => (Rgba::hex(0x3584e4), Rgba::hex(0x3584e4)),
        (false, false) => (Rgba::hex(0xffffff), Rgba(118, 118, 118, 102)),
        (true, true) => (Rgba(22, 84, 157, 255), Rgba(22, 84, 157, 255)),
        (true, false) => (Rgba(46, 46, 45, 255), Rgba(62, 66, 71, 255)),
    }
}

/// A list holding task items (`ul` with `li > input[type=checkbox]`):
/// every item keeps its bullet or number in the 22px gutter, and a task
/// item shows its box, then its 6px margin and the space `marked` writes
/// after the `<input>`, before its text in the item's colour (a done task
/// is not dimmed). Items are `margin: 2px 0`.
fn render_tasks(list: &TaskList, font: f32, window: &Window, cx: &App) -> AnyElement {
    let tk = Tokens::get(cx);
    let line_h = tk.px(font * LINE_HEIGHT);
    let size = tk.text_px(font);
    let ts = window.text_system();
    let space = ts
        .advance(
            ts.resolve_font(&gpui_kit::font(crate::ui::theme::ui_font_family(cx))),
            size,
            ' ',
        )
        .map_or(px(0.), |a| a.width);
    div()
        .id(("md-tasks", list.offset))
        .test_support()
        .w_full()
        .flex()
        .flex_col()
        // `li { margin: 2px 0 }`: sibling margins collapse to one 2px gap,
        // and the first and last margins collapse into the list's own.
        .gap(tk.px(2.))
        .children(list.items.iter().enumerate().map(|(i, item)| {
            let marker = if list.ordered {
                format!("{}.", list.start as usize + i)
            } else {
                "•".to_string()
            };
            let task = list.items[..i]
                .iter()
                .filter(|it| it.checked.is_some())
                .count();
            let checkbox = item.checked.map(|checked| {
                div()
                    .h(line_h)
                    .flex_none()
                    .flex()
                    .items_center()
                    .ml(tk.px(TASK_BOX_INSET))
                    .mr(tk.px(6.) + space)
                    .child(
                        div()
                            .id(("md-task-box", task))
                            .test_support()
                            .size(tk.px(TASK_BOX))
                            .opacity(TASK_BOX_OPACITY)
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(tk.px(3.))
                            .border_1()
                            .map(|d| {
                                let (fill, stroke) = native_checkbox_colors(&tk.t, checked);
                                let d = d.bg(hsla(fill)).border_color(hsla(stroke));
                                if checked {
                                    d.child(
                                        gpui_kit::component::Icon::new(
                                            gpui_kit::assets::IconName::Check,
                                        )
                                        .size(tk.px(TASK_BOX - 3.))
                                        .text_color(hsla(Rgba::hex(0xffffff))),
                                    )
                                } else {
                                    d
                                }
                            }),
                    )
            });
            div()
                .id(("md-task-item", i))
                .test_support()
                .w_full()
                .flex()
                .items_start()
                .child(
                    div()
                        .flex_none()
                        .w(tk.px(LIST_INDENT))
                        .pr(tk.px(6.))
                        .h(line_h)
                        .flex()
                        .justify_end()
                        .child(marker.clone().test_text(marker)),
                )
                .children(checkbox)
                .child(div().flex_1().min_w_0().children(
                    item.body.as_ref().map(|body| {
                        view(("md-task-body", list.offset + i), body.clone(), font, cx)
                    }),
                ))
        }))
        .into_any_element()
}

/// A document's links as the WebView draws them (`markdown.ts` `safeUrl`):
/// a link to a refused scheme is drawn as its text, and a click opens only
/// web and mail links.
pub fn links(view: TextView) -> TextView {
    view.link(|link, _| (link_target(&link.url) != LinkTarget::Refused).then(|| link.clone()))
        .on_link_click(|url, click, _, cx| open_link(url, click, cx))
}

/// Opens `url` for a primary or middle click (the kit's own rule), if it
/// is a web or mail link.
pub fn open_link(url: &str, click: &ClickEvent, cx: &mut App) {
    let button = match click {
        ClickEvent::Mouse(m) => matches!(m.up.button, MouseButton::Left | MouseButton::Middle),
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
    };
    if button && link_target(url) == LinkTarget::External {
        cx.open_url(url.trim());
    }
}

/// `.preview-markdown .md-image-placeholder { color: var(--text-tertiary);
/// font-style: italic }`, which wins over `a`'s colour.
fn image_text_style(tk: &Tokens) -> HighlightStyle {
    HighlightStyle {
        color: Some(tk.c(|t| t.text_tertiary)),
        font_style: Some(FontStyle::Italic),
        ..Default::default()
    }
}

/// The rich-text style the preview's Markdown is drawn in.
fn text_style() -> TextViewStyle {
    TextViewStyle::default()
        .paragraph_gap(rems(BLOCK_GAP / 16.0))
        // The chip's fill is its rounded box's ([`inline_code_style`]); the
        // kit's square run background under it squared its corners.
        .inline_code(HighlightStyle {
            background_color: Some(transparent_black()),
            ..Default::default()
        })
}

/// `.preview-markdown code { font-family: <mono>; font-size: 1em;
/// background: var(--subtle-fill-secondary); padding: 1px 4px;
/// border-radius: 3px }` (`PreviewTextDocument.svelte`).
fn inline_code_style(font: f32, cx: &App) -> StyleRefinement {
    let tk = Tokens::get(cx);
    StyleRefinement::default()
        .font_family(mono_stack(MonoStack::Preview, cx))
        // `1em`: the kit's own inline code is 0.875em.
        .text_size(tk.text_px(font))
        .bg(tk.c(|t| t.hover))
        .px(tk.px(4.))
        .py(tk.px(1.))
        .rounded(tk.px(3.))
}

/// The colour the preview's Markdown paragraphs are drawn in
/// (`.preview-markdown { color: var(--text-secondary) }`): its math is
/// typeset in it, as KaTeX inherits the text colour.
pub fn foreground(cx: &App) -> Hsla {
    Tokens::get(cx).c(|t| t.text_secondary)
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
    // The WebView's Markdown never draws `<img>` (`domain/markdown.ts`): an
    // image is its placeholder text, so nothing is read or decoded; an
    // inline HTML `<img>` draws nothing.
    let images = MarkdownExtensions::default().image_text(
        |url, alt| {
            let placeholder = image_placeholder(url, alt);
            ImageText {
                text: placeholder.text.into(),
                link: placeholder.link.map(Into::into),
            }
        },
        image_text_style(&tk),
    );
    links(TextView::markdown(id, source).markdown_extensions(images))
        .image_source(|_| crate::ui::preview::picture::refused())
        .style(text_style())
        .inline_code_style(inline_code_style(font, cx))
        .text_color(foreground(cx))
        .markdown_block_parser(|node, ctx| parse_block(node, ctx.source()))
        .markdown_block_renderer(HEADING, move |node, _, cx| {
            node.data::<Heading>()
                .map(|h| render_heading(h, font, cx))
                .unwrap_or_else(|| div().into_any_element())
        })
        .markdown_block_renderer(CODE, move |node, window, cx| {
            node.data::<CodeBlock>()
                .map(|c| render_code(c, font, window, cx))
                .unwrap_or_else(|| div().into_any_element())
        })
        .markdown_block_renderer(TABLE, move |node, window, cx| {
            node.data::<TableBlock>()
                .map(|t| render_table(t, font, window, cx))
                .unwrap_or_else(|| div().into_any_element())
        })
        .markdown_block_renderer(TASKS, move |node, window, cx| {
            node.data::<TaskList>()
                .map(|t| render_tasks(t, font, window, cx))
                .unwrap_or_else(|| div().into_any_element())
        })
        // `blockquote { margin: 8px 0; padding: 2px 12px; border-left: 3px
        // solid var(--accent); color: var(--text-tertiary) }`.
        .blockquote_style(
            StyleRefinement::default()
                .border_l(tk.px(3.))
                .border_color(tk.c(|t| t.accent))
                .pl(tk.px(12.))
                .pr(tk.px(12.))
                // `margin: 8px 0` collapsing into the 6px block gap before
                // it (the gap after is the next block's to widen).
                .mt(tk.px(8.0 - BLOCK_GAP))
                // `padding: 2px 12px`; its last paragraph keeps its 6px
                // bottom margin inside the padding (only `p:first-child`
                // drops a margin).
                .pt(tk.px(2.))
                .pb(tk.px(2.0 + BLOCK_GAP))
                .text_color(tk.c(|t| t.text_tertiary)),
        )
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use gpui_kit::component::text::{markdown_ast as mdast, MarkdownNode};
    use gpui_kit::HighlightStyle;

    use super::{
        heading_style, line_highlights, parse_block, CodeBlock, Heading, InlineMarks, TableBlock,
        TaskList, CODE, HEADING, TABLE, TASKS,
    };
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
    fn a_remote_image_in_a_table_is_its_placeholder_link() {
        let src = "| A |\n| - |\n| ![cat](https://x.org/c.png) |\n";
        let nodes = parse(src);
        let t = nodes[0].data::<TableBlock>().unwrap();
        assert_eq!(t.rows[1][0].text, "cat (image)");
        let marks = t.rows[1][0].runs[0].1;
        assert!(marks.image && marks.link, "{marks:?}");
    }

    #[test]
    fn tables_keep_their_cells_and_marks_and_images_their_alt_text() {
        let src =
            "| Column | **Value** |\n| :-- | --: |\n| `a` | [b](x) |\n| ![alt text](p.png) |\n";
        let nodes = parse(src);
        assert_eq!(nodes[0].name(), TABLE);
        let t = nodes[0].data::<TableBlock>().unwrap();
        let texts: Vec<Vec<&str>> = t
            .rows
            .iter()
            .map(|r| r.iter().map(|c| c.text.as_str()).collect())
            .collect();
        assert_eq!(
            texts,
            [vec!["Column", "Value"], vec!["a", "b"], vec!["alt text"]],
            "a local image stands as its alt text"
        );
        let image = t.rows[2][0].runs[0].1;
        assert!(image.image && !image.link, "{image:?}");
        assert_eq!(t.columns(), 2, "a short row still has two columns");
        let bold = InlineMarks {
            bold: true,
            ..Default::default()
        };
        assert_eq!(t.rows[0][1].runs, [(0..5, bold)]);
        assert!(t.rows[1][0].runs[0].1.code && t.rows[1][1].runs[0].1.link);
    }

    #[test]
    fn only_lists_with_a_task_item_are_taken_over() {
        let src = "- plain\n- list\n\n1. [x] done *now*\n2. [ ] open\n3. note\n   \n   more text\n\n   - nested\n";
        let nodes = parse(src);
        let names: Vec<&str> = nodes.iter().map(|n| n.name()).collect();
        assert_eq!(names, [TASKS], "the plain list stays the TextView's");
        let list = nodes[0].data::<TaskList>().unwrap();
        assert!(list.ordered);
        assert_eq!(list.start, 1);
        let checked: Vec<_> = list.items.iter().map(|i| i.checked).collect();
        assert_eq!(checked, [Some(true), Some(false), None]);
        assert_eq!(
            list.items[0].body.as_deref(),
            Some("done *now*"),
            "the first paragraph keeps its marks, after the box"
        );
        assert_eq!(
            list.items[2].body.as_deref(),
            Some("note\n\nmore text\n\n- nested"),
            "later blocks keep their Markdown, out-dented"
        );
    }

    /// Review finding: a task list inside a blockquote kept the `>`
    /// markers on its items' later blocks, which re-rendered as a quote.
    #[test]
    fn a_quoted_task_items_later_blocks_lose_the_quote_markers() {
        let src = "> - [ ] first\n>   wrapped\n>\n>   more text\n";
        let ast = mdast_of(src);
        let mut out = Vec::new();
        collect(&ast, src, &mut out);
        let list = out
            .iter()
            .find_map(|n| n.data::<TaskList>())
            .expect("the quoted task list");
        assert_eq!(
            list.items[0].body.as_deref(),
            Some("first\nwrapped\n\nmore text")
        );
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
