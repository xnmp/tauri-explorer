//! Plain text and code, a row a line. A data file's sections close on their
//! caret (#2676).

use std::ops::RangeInclusive;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{PreviewView, TEXT_LINE_HEIGHT};
use crate::domain::syntax::{LineTokens, TokenKind};
use crate::ui::markdown;
use crate::ui::theme::Tokens;

impl PreviewView {
    /// `code` is the sections of a code file; `None` draws wrapped text.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_text(
        &self,
        text: &str,
        tokens: Option<&[LineTokens]>,
        code: Option<&[RangeInclusive<usize>]>,
        gutter: bool,
        font: f32,
        tk: &Tokens,
        cx: &Context<Self>,
    ) -> AnyElement {
        let dark = tk.t.dark;
        let sections = code.unwrap_or_default();
        let code = code.is_some();
        let color = if code {
            crate::ui::theme::hsla(TokenKind::Plain.color(dark))
        } else {
            tk.c(|t| t.text_secondary)
        };
        let line_h = tk.px(font * TEXT_LINE_HEIGHT);
        let mut rows = Vec::new();
        let mut shown_from = 0;
        for (i, line) in text.split('\n').enumerate() {
            if i < shown_from {
                continue;
            }
            let section = sections
                .binary_search_by_key(&i, |s| *s.start())
                .ok()
                .map(|at| &sections[at]);
            let closed = section.is_some() && self.closed_sections.contains(&i);
            if let Some(section) = section.filter(|_| closed) {
                shown_from = section.end() + 1;
            }
            let styled = StyledText::new(SharedString::from(line.to_string()));
            let styled = match tokens.and_then(|t| t.get(i)) {
                Some(runs) => styled.with_highlights(markdown::line_highlights(runs, dark)),
                None => styled,
            };
            rows.push(
                div()
                    .id(("preview-line", i))
                    .test_support()
                    .relative()
                    .w_full()
                    .min_h(line_h)
                    .map(|d| match code {
                        true => d.whitespace_nowrap(),
                        false => d.whitespace_normal(),
                    })
                    .when(closed, |d| d.flex())
                    .child(styled.test_text(line.to_string()))
                    .when(closed, |d| {
                        d.child(div().text_color(tk.c(|t| t.text_tertiary)).child(" …"))
                    })
                    .when(section.is_some(), |d| {
                        d.child(Self::section_caret(i, !closed, line_h, tk, cx))
                    }),
            );
        }
        div()
            .id(if code { "preview-code" } else { "preview-text" })
            .test_support()
            .size_full()
            .map(|d| match code {
                // As wide as its longest line, and no shorter than the box.
                true => d.flex().items_start().overflow_scroll(),
                false => d.overflow_y_scroll(),
            })
            .track_scroll(&self.text_scroll)
            .map(|d| Self::text_padding(d, gutter, tk))
            .font_family(crate::ui::theme::mono_stack(
                crate::ui::theme::MonoStack::Preview,
                cx,
            ))
            .font_features(crate::ui::theme::no_ligatures())
            .word_break(gpui_kit::WordBreak::BreakAll)
            .text_size(tk.text_px(font))
            .line_height(line_h)
            .text_color(color)
            .child(
                div()
                    .map(|d| match code {
                        true => d.flex_none().min_w_full(),
                        false => d.w_full(),
                    })
                    .children(rows),
            )
            .into_any_element()
    }

    /// The caret that closes the section opening at `line`, in the margin.
    fn section_caret(
        line: usize,
        open: bool,
        line_h: Pixels,
        tk: &Tokens,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(("preview-section", line))
            .test_support()
            .aria_label(if open { "Collapse" } else { "Expand" })
            .absolute()
            .left(-tk.px(15.))
            .top_0()
            .w(tk.px(14.))
            .h(line_h)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                // Two quick clicks are not the preview's double click.
                cx.stop_propagation();
                if !this.closed_sections.remove(&line) {
                    this.closed_sections.insert(line);
                }
                cx.notify();
            }))
            .child(crate::ui::motion::chevron(
                ("preview-section-chevron", line),
                open,
                tk.px(10.),
                1.5,
                tk.c(|t| t.text_tertiary),
            ))
    }
}
