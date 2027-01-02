//! What the preview's viewers share of their chrome: the HTML and PDF
//! toolbars (`.html-controls`, `.pdf-controls`), and the header's file name
//! and pill, of a file and of a diff.
//!
//! `u` turns a toolbar's CSS pixels into window pixels: the PDF's keeps
//! fractions, the HTML bar's are rounded ([`Tokens::px`]).

use gpui_kit::base::{ObservedElement, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::layout::PreviewHeaderPlace;
use crate::domain::theme::Rgba;
use crate::ui::bevel;
use crate::ui::keyed;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// A toolbar's `<button>`: 28px tall, at least `min` wide.
pub(super) struct ToolButton {
    pub id: &'static str,
    pub label: &'static str,
    pub glyph: &'static str,
    pub enabled: bool,
    pub pressed: bool,
    /// The glyph is a word (Fit, 100%), in the smaller text.
    pub word: bool,
    pub min: f32,
    pub pad: f32,
}

impl ToolButton {
    pub fn render(
        self,
        handle: Option<&FocusHandle>,
        press: keyed::Press,
        u: impl Fn(f32) -> Pixels,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let el = div()
            .id(self.id)
            .test_support()
            .aria_label(self.label)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(u(self.min))
            .h(u(28.))
            .px(u(self.pad))
            .rounded(u(4.))
            // A <button>: letter-spacing: normal (UA stylesheet).
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.text_secondary))
            .when(self.word, |d| d.text_size(tk.text_px(11.)))
            .when(self.pressed, |d| {
                d.text_color(tk.c(|t| t.text_primary)).bg(tk.c(|t| t.hover))
            })
            .when(!self.enabled, |d| d.opacity(0.4))
            .when(self.enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(tk.c(|t| t.hover)).text_color(tk.c(|t| t.text_primary)))
            })
            .relative()
            .map(|d| bevel::push(d, self.enabled, self.pressed, tk))
            .when(tk.bevel.is_some(), |d| d.h(u(24.)))
            .child(self.glyph.test_text(self.glyph));
        let stop = keyed::Stop {
            id: self.id.into(),
            radius: tk.bevel.map_or(u(4.), |_| px(0.)),
            keys: keyed::Keys::Button,
            click: true,
        };
        keyed::control_on(el, handle, stop, press, tk, window, cx).into_any_element()
    }
}

/// A toolbar over a viewer: its controls centred on the secondary card,
/// above a divider.
pub(super) fn toolbar(
    id: &'static str,
    label: &'static str,
    [gap, pad_x, pad_y]: [f32; 3],
    u: impl Fn(f32) -> Pixels,
    tk: &Tokens,
) -> ObservedElement<Stateful<Div>> {
    let el = div()
        .id(id)
        .test_support()
        .aria_label(label)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(u(gap))
        .px(u(pad_x))
        .py(u(pad_y))
        .border_b_1()
        .border_color(tk.c(|t| t.divider))
        .bg(tk.c(|t| t.card_secondary));
    bevel::strip(el, tk)
}

/// `.preview-filename`: the header's 14px semibold name, on one line.
pub(super) fn file_name(tk: &Tokens) -> ObservedElement<Stateful<Div>> {
    div()
        .id("preview-filename")
        .test_support()
        .max_w_full()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(tk.text_px(14.))
}

/// `.preview-type-badge`: the header's pill.
pub(super) fn type_badge(
    id: &'static str,
    color: Rgba,
    fill: Rgba,
    tk: &Tokens,
) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .px(tk.px(8.))
        .py(tk.px(3.))
        .rounded_full()
        .text_size(tk.text_px(10.))
        // `letter-spacing: 0.03em`.
        .letter_spacing(tk.tracking(0.03, 10.))
        .line_height(relative(1.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(crate::ui::theme::hsla(color))
        .bg(crate::ui::theme::hsla(fill))
        // Plain text where the layout has 3D edges.
        .when_some(tk.bevel, |d, b| {
            d.px(px(0.))
                .py(px(0.))
                .rounded(px(0.))
                .bg(transparent_black())
                .text_size(tk.text_px(11.))
                .letter_spacing(px(0.))
                .line_height(relative(1.3))
                .font_weight(FontWeight::NORMAL)
                .text_color(crate::ui::theme::hsla(b.idle_ink))
        })
}

/// A [`type_badge`]'s words.
pub(super) fn badge_text(text: &str, tk: &Tokens) -> SharedString {
    match tk.bevel {
        Some(_) => text.to_string().into(),
        None => text.to_uppercase().into(),
    }
}

impl super::PreviewView {
    /// Whether the docked pane's header stands in its opening's notch.
    pub fn header_in_notch(&self, window: &Window, cx: &App) -> bool {
        let place = crate::ui::layout::tokens(window, cx)
            .placement
            .preview_header;
        !self.fullscreen && place == PreviewHeaderPlace::TopLeftNotch
    }

    /// Compact horizontal header (filename + type badge) for a cutout
    /// preview notch (`Placement::preview_header == TopLeftNotch`). A diff
    /// heads itself.
    pub fn notch_header(&self, tk: &Tokens) -> Option<AnyElement> {
        let (name, badge) = self.header().filter(|_| self.diff_target().is_none())?;
        let path: SharedString = self
            .subject()
            .map(|s| crate::domain::wire::display(&s.path))
            .or_else(|| self.target().map(|t| t.title.clone()))
            .unwrap_or_default()
            .into();
        let accent = tk.t.accent;
        Some(
            div()
                .id("preview-header")
                .test_support()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .pl(tk.px(8.))
                .pr(tk.px(6.))
                .min_w_0()
                .child(
                    file_name(tk)
                        .text_size(tk.text_px(13.))
                        .aria_label(name.clone())
                        .text_color(tk.c(|t| t.text_primary))
                        .gtk_tooltip(path)
                        .whitespace_nowrap()
                        .child(name),
                )
                .child(
                    type_badge("preview-type", accent, accent.mix_transparent(14.0), tk)
                        .text_size(tk.text_px(11.))
                        .letter_spacing(px(0.))
                        .aria_label(badge.clone())
                        .flex_none()
                        .whitespace_nowrap()
                        .child(badge.clone().test_text(badge)),
                )
                .into_any_element(),
        )
    }
}
