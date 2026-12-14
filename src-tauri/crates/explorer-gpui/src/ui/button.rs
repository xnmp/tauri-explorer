//! The shell's buttons, drawn from the WebView's button CSS (#2022, backlog
//! `KIT-7`): one [`Family`] per stylesheet, one [`Kind`] per variant
//! inside it. [`paint`] is a state's colours, read from the theme's tokens;
//! [`metrics`] is the family's box; [`frame`] draws both onto an element
//! the caller finishes (label, click, focus). The confirmation dialogs
//! (`ui/modal.rs`) and the file list's Go back pills (`ui/pane.rs`) draw
//! through it; the kit's `Button` appears nowhere. Measured values and
//! their sources: `docs/gpui-polish-spec.md` § "Buttons, spinner, slider,
//! tooltips and small menus".

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{hsla, Tokens};

/// One WebView button stylesheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `modal.css` `.modal-card .btn`.
    Modal,
    /// `ConflictDialog.svelte` `.btn`.
    Conflict,
    /// `ScmSidebarView.svelte` `.scm-confirm-btn`.
    Scm,
    /// `FileList.svelte` `.go-up-button`: the Go back pill under an empty
    /// folder, an unavailable drive or a failed listing.
    GoUp,
}

/// A button's variant within its family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `.btn.secondary` / `.btn` / `.scm-confirm-btn` / `.go-up-button`.
    Secondary,
    /// `.btn.primary` / `.btn-primary`.
    Primary,
    /// `.btn.danger` / `.scm-confirm-btn.danger`.
    Danger,
    /// `ConflictDialog.svelte`'s `.btn-cancel`: secondary text.
    Quiet,
}

/// A button's paint: at rest, hovered and pressed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub fill: Hsla,
    pub stroke: Hsla,
    pub text: Hsla,
    pub hover: Option<Hsla>,
    pub active: Option<Hsla>,
    /// `.btn-primary:hover { opacity: .9 }`.
    pub hover_opacity: Option<f32>,
}

/// The paint of `kind` in `family`, its translucent tokens composited over
/// `base` (the surface the button sits on).
pub fn paint(family: Family, kind: Kind, base: Rgba, t: &ThemeTokens) -> Paint {
    let c = |v: Rgba| hsla(v.over(base));
    let white = Rgba::hex(0xffffff);
    let clear = hsla(Rgba::with_alpha(0, 0.));
    match (family, kind) {
        (Family::Modal, Kind::Primary) => Paint {
            fill: c(t.accent),
            stroke: clear,
            text: hsla(t.text_on_accent),
            hover: Some(c(t.accent_dark)),
            active: Some(c(t.accent_dark)),
            hover_opacity: None,
        },
        // `.btn.danger`: `--system-critical`, white; hover `#a61b0f`,
        // pressed `#8a1610`; in a dark scheme `#dc3545`, hover `#c82333`.
        (Family::Modal, Kind::Danger) => Paint {
            fill: hsla(if t.dark {
                Rgba::hex(0xdc3545)
            } else {
                t.critical.over(base)
            }),
            stroke: clear,
            text: hsla(white),
            hover: Some(hsla(Rgba::hex(if t.dark { 0xc82333 } else { 0xa61b0f }))),
            active: Some(hsla(Rgba::hex(0x8a1610))),
            hover_opacity: None,
        },
        (Family::Modal, _) => Paint {
            fill: c(t.control_fill),
            stroke: c(t.control_stroke),
            text: hsla(t.text_primary),
            hover: Some(c(t.control_fill_secondary)),
            active: Some(c(t.control_fill_tertiary)),
            hover_opacity: None,
        },
        (Family::Conflict, Kind::Primary) => Paint {
            fill: c(t.accent),
            stroke: c(t.accent),
            text: hsla(white),
            hover: None,
            active: None,
            hover_opacity: Some(0.9),
        },
        (Family::Conflict, kind) => Paint {
            fill: c(t.control_fill),
            stroke: c(t.divider),
            text: hsla(if kind == Kind::Quiet {
                t.text_secondary
            } else {
                t.text_primary
            }),
            hover: Some(c(t.hover)),
            active: None,
            hover_opacity: None,
        },
        // `.scm-confirm-btn.danger { background: var(--system-critical,
        // #dc2626); color: #fff; border-color: transparent }`.
        (Family::Scm, Kind::Danger) => Paint {
            fill: c(t.critical),
            stroke: clear,
            text: hsla(white),
            hover: None,
            active: None,
            hover_opacity: None,
        },
        (Family::Scm, _) => Paint {
            fill: c(t.card),
            stroke: c(t.divider),
            text: hsla(t.text_primary),
            hover: None,
            active: None,
            hover_opacity: None,
        },
        // `.go-up-button`: `--control-fill` inside a 1px `--control-stroke`,
        // `--text-primary`; `:hover` `--subtle-fill-secondary` (the theme's
        // hover fill, not the control's own secondary fill). No `:active`.
        (Family::GoUp, _) => Paint {
            fill: hsla(t.control_fill),
            stroke: hsla(t.control_stroke),
            text: hsla(t.text_primary),
            hover: Some(hsla(t.hover)),
            active: None,
            hover_opacity: None,
        },
    }
}

/// A family's box (CSS px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub py: f32,
    pub px: f32,
    pub radius: f32,
    pub size: f32,
    pub weight: FontWeight,
    pub min_w: f32,
    /// The gap between a leading glyph and the label.
    pub gap: f32,
    /// The `:focus-visible` outline's offset (2px wide); negative is inset.
    pub ring_offset: f32,
}

/// `--radius-sm` / `--radius-md` (`+page.svelte`).
const RADIUS_SM: f32 = 8.;
const RADIUS_MD: f32 = 12.;

/// `line-height: normal` of a `<button>` in Inter (ascent + descent over
/// the em: 1.21).
pub const LINE: f32 = 1.21;

pub fn metrics(family: Family) -> Metrics {
    match family {
        // `min-width: 100px; padding: 8px 16px; border-radius: 8px;
        // font: 14px/500; gap: var(--spacing-sm)`; `:focus-visible` 2px
        // outline, offset 1px.
        Family::Modal => Metrics {
            py: 8.,
            px: 16.,
            radius: RADIUS_SM,
            size: 14.,
            weight: FontWeight::MEDIUM,
            min_w: 100.,
            gap: 8.,
            ring_offset: 1.,
        },
        // `padding: 6px 16px; border-radius: 4px; font-size: 13px`.
        Family::Conflict => Metrics {
            py: 6.,
            px: 16.,
            radius: 4.,
            size: 13.,
            weight: FontWeight::NORMAL,
            min_w: 0.,
            gap: 6.,
            ring_offset: 1.,
        },
        // `padding: 6px 14px; border-radius: var(--radius-sm); 12px`;
        // outline offset 2px.
        Family::Scm => Metrics {
            py: 6.,
            px: 14.,
            radius: RADIUS_SM,
            size: 12.,
            weight: FontWeight::NORMAL,
            min_w: 0.,
            gap: 6.,
            ring_offset: 2.,
        },
        // `display: inline-flex; gap: 6px; padding: 6px 14px;
        // border-radius: var(--radius-md); font-size: 13px`; no focus rule
        // of its own, so the page's `:focus-visible` (2px, offset -2px).
        Family::GoUp => Metrics {
            py: 6.,
            px: 14.,
            radius: RADIUS_MD,
            size: 13.,
            weight: FontWeight::NORMAL,
            min_w: 0.,
            gap: 6.,
            ring_offset: -2.,
        },
    }
}

/// A button's frame: `id`, its family's box and `kind`'s paint over
/// `base`, hover and press, ready for a label, a click and a focus handle.
pub fn frame(
    id: impl Into<ElementId>,
    family: Family,
    kind: Kind,
    base: Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    sized_frame(id, family, kind, Size::Regular, base, tk)
}

/// Which box a button takes: its family's, or `UserReportDialog.svelte`'s
/// own `.compact` (`padding: 6px 10px; font-size: 12px`, which wins over
/// `.btn`'s on the dialog's attachment buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Regular,
    Compact,
    /// `ImageCropEditor.svelte`'s `.crop-actions .btn`: `min-width: 0;
    /// height: 32px; padding: 4px 12px; font-size: 11px` (callers narrow
    /// the padding or square the box, as `.crop-reset` and `.crop-zoom
    /// .btn` do).
    Crop,
}

/// `frame` in `size`.
pub fn sized_frame(
    id: impl Into<ElementId>,
    family: Family,
    kind: Kind,
    size: Size,
    base: Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    let p = paint(family, kind, base, &tk.t);
    let mut m = metrics(family);
    match size {
        Size::Regular => {}
        Size::Compact => {
            m.py = 6.;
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
    // `.modal-card .btn.primary:active`, `.btn.danger:active`: `transform:
    // scale(0.98)`. A GPUI box has no transform, so while pressed the
    // frame's own paint goes clear and a face over its padding box, 1px in
    // from the border box, takes the pressed fill: scale(0.98) of a 100px
    // button to the pixel and within 0.7px on any dialog button. The label
    // keeps its size, 0.3px off, so the button's width never moves its
    // neighbours (DLG-10).
    let press = (family == Family::Modal && matches!(kind, Kind::Primary | Kind::Danger))
        .then_some(p.active)
        .flatten();
    let clear = hsla(Rgba::with_alpha(0, 0.));
    div()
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
        .rounded(tk.px(m.radius))
        .border_1()
        .border_color(p.stroke)
        .bg(p.fill)
        .text_size(tk.text_px(m.size))
        // A `<button>`: `letter-spacing: normal` (UA stylesheet).
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .line_height(tk.px(m.size * LINE))
        .font_weight(m.weight)
        .text_color(p.text)
        .whitespace_nowrap()
        .cursor_pointer()
        .when_some(p.hover, |d, h| d.hover(move |s| s.bg(h)))
        .when_some(p.hover_opacity, |d, o| d.hover(move |s| s.opacity(o)))
        .when_some(p.active, |d, a| match press {
            Some(_) => d.active(move |s| s.bg(clear).border_color(clear)),
            None => d.active(move |s| s.bg(a)),
        })
        .when_some(press, |d, a| {
            let (radius, stroke) = (tk.px(m.radius * 0.98), p.stroke);
            d.group(PRESS).child(
                div()
                    .id("button-press-face")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_1()
                    .border_color(clear)
                    .group_active(PRESS, move |s| s.bg(a).border_color(stroke))
                    // A group's active style is read on the element's own
                    // hitbox, which only a listener gives it.
                    .on_mouse_down(MouseButton::Left, |_, _, _| {}),
            )
        })
        .when(size == Size::Crop, |d| d.h(tk.px(32.)))
}

/// The group a pressed button's face follows.
const PRESS: &str = "button-press";

/// A `<button>` whose stylesheet declares `:disabled { opacity: <o>;
/// cursor: not-allowed }` (`modal.css` `.btn`, `.settings-button`,
/// `plugin-dialog.css` `.btn`, `.nav-btn`, `.search-btn`,
/// `.op-banner-btn`, `.commit-btn`, AI Rename's `.suggestion`), drawn
/// disabled when `disabled`. Buttons whose stylesheet keeps `cursor:
/// default` (the preview toolbars, `.settings-switch`, `.clear-btn`) only
/// fade.
pub trait Unavailable: Styled + Sized {
    fn unavailable(mut self, disabled: bool, opacity: f32) -> Self {
        if disabled {
            self = self.opacity(opacity).cursor_not_allowed();
        }
        self
    }

    /// [`Self::unavailable`] for a button whose label contrasts strongly
    /// with its fill (a primary button). CSS fades the button as one group:
    /// each of fill, border and label is its own `opacity` over `pane`, the
    /// surface behind, and `:hover:not(:disabled)` / `:active:not(:disabled)`
    /// leave the colours alone. GPUI's `opacity` fades each paint on its
    /// own, so the label would be faded over the already faded fill (paler
    /// than the WebView). The colours are the element's own, set before.
    fn unavailable_over(mut self, disabled: bool, opacity: f32, pane: Rgba) -> Self
    where
        Self: InteractiveElement,
    {
        if !disabled {
            return self;
        }
        let behind = hsla(pane);
        let fade = |c: Hsla| behind.blend(c.opacity(opacity));
        let style = self.style();
        let fill = style.background.as_ref().and_then(|f| match f {
            Fill::Color(b) => b.as_solid(),
        });
        let (label, stroke) = (style.text.color, style.border_color);
        if let Some(c) = fill {
            self = self.bg(fade(c));
        }
        if let Some(c) = label {
            self = self.text_color(fade(c));
        }
        if let Some(c) = stroke {
            self = self.border_color(fade(c));
        }
        self.interactivity().clear_pointer_styles();
        // Nor does its press face (`:active:not(:disabled)`).
        self.group("").cursor_not_allowed()
    }
}

impl<E: Styled> Unavailable for E {}

/// The `:focus-visible` outline of `family`'s button: 2px of
/// `--focus-stroke-outer` at the family's offset from the border box,
/// following its radius. An absolute child is placed from the padding box,
/// inside the frame's 1px border, so the ring reaches out by that border too
/// (KIT-B-R5: the Go back pill's `-2px` outline covers its border box
/// exactly).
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
        .rounded(tk.px((m.radius + edge).max(0.)))
        .border(tk.px(2.))
        .border_color(tk.c(|t| t.focus_stroke))
}

/// `FileList.svelte`'s `.go-up-button` (`KIT-7`): a 14px left chevron and
/// "Go back" (the `M10 3L5 8L10 13` path at 1.5px), 6px apart, 8px below
/// what precedes it. The caller adds the click.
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
        .child(gpui_kit::base::TestTextExt::test_text("Go back", "Go back"))
}

#[cfg(test)]
mod tests {
    use super::Unavailable as _;
    use gpui_kit::{div, CursorStyle, Styled as _};

    /// A disabled button fades and shows `not-allowed`; an enabled one
    /// keeps the cursor and opacity it had.
    #[test]
    fn a_disabled_button_fades_and_shows_not_allowed() {
        let mut off = div().cursor_pointer().unavailable(true, 0.4);
        assert_eq!(
            off.style().mouse_cursor,
            Some(CursorStyle::OperationNotAllowed)
        );
        assert_eq!(off.style().opacity, Some(0.4));
        let mut on = div().cursor_pointer().unavailable(false, 0.4);
        assert_eq!(on.style().mouse_cursor, Some(CursorStyle::PointingHand));
        assert_eq!(on.style().opacity, None);
    }
}
