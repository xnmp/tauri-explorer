//! Unified native GPUI buttons.
//!
//! [`paint`] computes theme-driven button colours for a [`Kind`], [`metrics`]
//! supplies the unified button geometry, and [`frame`] / [`sized_frame`] draw
//! the interactive container for callers to attach labels, icons, and handlers.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::bevel;
use crate::ui::theme::{hsla, Tokens};

/// Button caller family (retained for call-site clarity; all families share
/// one unified native GPUI button look).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Modal,
    Conflict,
    Scm,
    GoUp,
}

/// Visual role of a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Secondary,
    Primary,
    Danger,
    Quiet,
}

/// Button paint across rest, hover, and active states.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub fill: Hsla,
    pub stroke: Hsla,
    pub text: Hsla,
    pub hover: Option<Hsla>,
    pub active: Option<Hsla>,
    pub hover_opacity: Option<f32>,
}

/// Unified theme paint for `kind`, compositing translucent tokens over `base`.
pub fn paint(_family: Family, kind: Kind, base: Rgba, t: &ThemeTokens) -> Paint {
    let c = |v: Rgba| hsla(v.over(base));
    let clear = hsla(Rgba::with_alpha(0, 0.));
    match kind {
        Kind::Primary => Paint {
            fill: c(t.accent),
            stroke: clear,
            text: hsla(t.text_on_accent),
            hover: Some(c(t.accent_dark)),
            active: Some(c(t.accent_dark)),
            hover_opacity: None,
        },
        Kind::Danger => Paint {
            fill: c(t.critical),
            stroke: clear,
            text: hsla(Rgba::hex(0xffffff)),
            hover: None,
            active: None,
            hover_opacity: Some(0.9),
        },
        Kind::Secondary | Kind::Quiet => Paint {
            fill: c(t.control_fill),
            stroke: c(t.control_stroke),
            text: hsla(if kind == Kind::Quiet {
                t.text_secondary
            } else {
                t.text_primary
            }),
            hover: Some(c(t.control_fill_secondary)),
            active: Some(c(t.control_fill_tertiary)),
            hover_opacity: None,
        },
    }
}

/// Button box geometry in design px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub py: f32,
    pub px: f32,
    pub radius: f32,
    pub size: f32,
    pub weight: FontWeight,
    pub min_w: f32,
    pub gap: f32,
    pub ring_offset: f32,
}

/// Line-height multiplier for button labels.
pub const LINE: f32 = 1.21;

/// Unified native GPUI button metrics.
pub fn metrics(family: Family) -> Metrics {
    Metrics {
        py: 6.,
        px: 14.,
        radius: 8.,
        size: 13.,
        weight: FontWeight::MEDIUM,
        min_w: 0.,
        gap: 6.,
        ring_offset: if family == Family::GoUp { -2. } else { 1. },
    }
}

/// Size override for compact or toolbar-aligned buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Regular,
    Compact,
    Crop,
}

/// A button frame in [`Size::Regular`].
pub fn frame(
    id: impl Into<ElementId>,
    family: Family,
    kind: Kind,
    base: Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    sized_frame(id, family, kind, Size::Regular, base, tk)
}

/// A button frame in `size`.
pub fn sized_frame(
    id: impl Into<ElementId>,
    family: Family,
    kind: Kind,
    size: Size,
    base: Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    sized_frame_enabled(id, family, kind, size, true, base, tk)
}

/// A button frame in `size`; when `enabled` is false it renders dimmed with
/// `not-allowed` cursor and no hover/active fill changes.
pub fn sized_frame_enabled(
    id: impl Into<ElementId>,
    family: Family,
    kind: Kind,
    size: Size,
    enabled: bool,
    base: Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    let p = paint(family, kind, base, &tk.t);
    let mut m = metrics(family);
    match size {
        Size::Regular => {}
        Size::Compact => {
            m.py = 5.;
            m.px = 10.;
            m.size = 12.;
        }
        Size::Crop => {
            m.py = 4.;
            m.px = 12.;
            m.size = 11.;
            m.min_w = 0.;
        }
    }
    let frame = div()
        .id(id)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(tk.px(m.gap))
        .min_w(tk.px(m.min_w))
        .py(tk.px(m.py))
        .px(tk.px(m.px))
        .rounded(tk.radius(m.radius))
        .border_1()
        .border_color(p.stroke)
        .bg(p.fill)
        .text_size(tk.text_px(m.size))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .line_height(tk.px(m.size * LINE))
        .font_weight(m.weight)
        .text_color(p.text)
        .whitespace_nowrap()
        .when(enabled, |d| {
            d.cursor_pointer()
                .when_some(p.hover, |d, h| d.hover(move |s| s.bg(h)))
                .when_some(p.hover_opacity, |d, o| d.hover(move |s| s.opacity(o)))
                .when_some(p.active, |d, a| d.active(move |s| s.bg(a)))
        })
        .when(!enabled, |d| d.opacity(0.5).cursor_not_allowed())
        .when(size == Size::Crop, |d| d.h(tk.px(32.)));
    let Some(b) = &tk.bevel else { return frame };
    // Every push button is the face; the main one has a dark outline and a
    // dangerous one its colour in the label.
    let main = matches!(kind, Kind::Primary | Kind::Danger);
    bevel::button(frame, enabled, b, tk)
        .border_color(if main {
            hsla(b.dark)
        } else {
            transparent_black()
        })
        .text_color(hsla(match kind {
            Kind::Danger => tk.t.critical,
            _ => b.idle_ink,
        }))
}

/// Disabled styling for buttons: dims the element, switches to `not-allowed`
/// and drops any hover and press styles set before it.
pub trait Unavailable: Styled + InteractiveElement + Sized {
    fn unavailable(mut self, disabled: bool, opacity: f32) -> Self {
        if disabled {
            self = self.opacity(opacity).cursor_not_allowed();
            self.interactivity().clear_pointer_styles();
        }
        self
    }
}

impl<E: Styled + InteractiveElement> Unavailable for E {}

/// Keyboard `:focus-visible` ring around a button frame.
pub fn focus_ring(family: Family, tk: &Tokens) -> impl IntoElement {
    let m = metrics(family);
    let edge = m.ring_offset + 2.;
    let out = tk.px(edge) + px(1.);
    div()
        .id("button-focus-ring")
        .test_support()
        .absolute()
        .top(-out)
        .left(-out)
        .right(-out)
        .bottom(-out)
        .rounded(tk.radius((m.radius + edge).max(0.)))
        .border(tk.px(2.))
        .border_color(tk.c(|t| t.focus_stroke))
}

/// Empty-state "Go back" button with leading left chevron.
pub fn go_up(id: impl Into<ElementId>, tk: &Tokens) -> Stateful<Div> {
    let text = crate::ui::icons::rgb_hex(tk.t.text_primary.over(tk.t.background));
    let chevron = crate::ui::icons::Artwork::Markup {
        key: format!("go-back-chevron:{text}"),
        svg: format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M10 3L5 8L10 13" stroke="{text}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        ),
    };
    frame(id, Family::GoUp, Kind::Secondary, tk.t.background, tk)
        .mt(tk.px(8.))
        .child(crate::ui::icons::artwork_image(
            chevron,
            (14. * tk.scale).round(),
        ))
        .child("Go back".test_text("Go back"))
}

/// A checkbox and its text, the whole of it the target.
pub(crate) fn checkbox(
    id: impl Into<ElementId>,
    on: bool,
    text: &str,
    tk: &Tokens,
) -> Stateful<Div> {
    let text = SharedString::from(text.to_string());
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(tk.px(8.))
        .cursor_pointer()
        .child(
            div()
                .flex_none()
                .size(tk.px(14.))
                .rounded(tk.radius(3.))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                .when(on, |d| d.bg(tk.c(|t| t.accent))),
        )
        .child(
            div()
                .min_w_0()
                .text_size(tk.text_px(13.))
                .child(text.clone().test_text(text)),
        )
}

#[cfg(test)]
mod tests {
    use super::Unavailable as _;
    use gpui_kit::{div, CursorStyle, Styled as _};

    #[test]
    fn disabled_buttons_fade_and_show_not_allowed() {
        let mut off = div().cursor_pointer().unavailable(true, 0.5);
        assert_eq!(
            off.style().mouse_cursor,
            Some(CursorStyle::OperationNotAllowed)
        );
        assert_eq!(off.style().opacity, Some(0.5));

        let mut on = div().cursor_pointer().unavailable(false, 0.5);
        assert_eq!(on.style().mouse_cursor, Some(CursorStyle::PointingHand));
        assert_eq!(on.style().opacity, None);
    }
}
