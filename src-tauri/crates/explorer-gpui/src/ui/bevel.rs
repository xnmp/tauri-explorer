//! The two-tone 3D edges of a layout that has them
//! (`domain::layout::Bevel`, #2388): raised boxes, sunken wells, title bars
//! and the buttons in them. Views reach the shades through `Tokens::bevel`
//! and never ask which layout is on.
//!
//! An edge is a stack of blur-free inset shadows, so it paints on its
//! element's own fill and under its children: a box with one pads its
//! content clear of it.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::layout::Bevel;
use crate::domain::theme::Rgba;
use crate::ui::icons;
use crate::ui::layout::FrameText;
use crate::ui::theme::{hsla, Tokens};

/// An element tests can find.
type Observed = gpui_kit::base::ObservedElement<Stateful<Div>>;

/// The scrollbars' width.
pub const SCROLLBAR: f32 = 16.0;
/// A title bar's height.
pub const CAPTION: f32 = 20.0;
/// A full edge's width, and a raised box's padding round what it holds.
pub const EDGE: f32 = 2.0;
const PAD: f32 = 3.0;

/// Which way an edge goes, and how deep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Raised,
    Sunken,
    /// One pixel instead of two.
    ThinRaised,
    ThinSunken,
}

/// A line inside a box: down its left and top by a positive `x` and `y`,
/// its right and bottom by a negative one (design pixels).
fn line(color: Rgba, x: f32, y: f32, tk: &Tokens) -> BoxShadow {
    BoxShadow {
        color: hsla(color),
        offset: point(tk.px(x), tk.px(y)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    }
}

/// `edge`'s shadows, the lowest first.
pub fn edge(e: Edge, b: &Bevel, tk: &Tokens) -> Vec<BoxShadow> {
    let line = |color, by| line(color, by, by, tk);
    match e {
        Edge::Raised => vec![
            line(b.soft, 2.),
            line(b.shade, -2.),
            line(b.light, 1.),
            line(b.dark, -1.),
        ],
        Edge::Sunken => vec![
            line(b.dark, 2.),
            line(b.soft, -2.),
            line(b.shade, 1.),
            line(b.light, -1.),
        ],
        Edge::ThinRaised => vec![line(b.light, 1.), line(b.shade, -1.)],
        Edge::ThinSunken => vec![line(b.shade, 1.), line(b.light, -1.)],
    }
}

/// A tab's edge: raised, with no lower side.
pub fn tab_edge(b: &Bevel, tk: &Tokens) -> Vec<BoxShadow> {
    vec![
        line(b.soft, 2., 2., tk),
        line(b.shade, -2., 0., tk),
        line(b.light, 1., 1., tk),
        line(b.dark, -1., 0., tk),
    ]
}

/// `el` as a raised box of the face.
pub fn raised<E: Styled>(el: E, b: &Bevel, tk: &Tokens) -> E {
    el.bg(hsla(b.face)).shadow(edge(Edge::Raised, b, tk))
}

/// `el` as a sunken box in the content's colour.
pub fn sunken<E: Styled>(el: E, b: &Bevel, tk: &Tokens) -> E {
    el.bg(hsla(b.well)).shadow(edge(Edge::Sunken, b, tk))
}

/// `el` as a push button in place of a flat one: raised, and sunken while it is pressed.
pub fn button<E: StatefulInteractiveElement + Styled>(
    el: E,
    enabled: bool,
    b: &Bevel,
    tk: &Tokens,
) -> E {
    let mut el = raised(el, b, tk).rounded(px(0.));
    // Its own, in place of the flat button's.
    el.interactivity().clear_pointer_styles();
    if !enabled {
        return el;
    }
    let down = edge(Edge::Sunken, b, tk);
    el.active(move |s| s.shadow(down.clone()))
}

/// The pixel glyph for the artwork `name`, or that artwork where there is
/// none, in the face's ink.
pub fn glyph(name: &'static str, b: &Bevel, tk: &Tokens) -> AnyElement {
    let (art, side) = icons::pixel_glyph(name, b.idle_ink)
        .unwrap_or_else(|| (icons::glyph(name, b.idle_ink), 16.));
    icons::artwork_image(art, f32::from(tk.px(side))).into_any_element()
}

/// `el` filling a sunken box.
pub fn well(el: impl IntoElement, b: &Bevel, tk: &Tokens) -> Div {
    sunken(div(), b, tk)
        .size_full()
        .min_w_0()
        .min_h_0()
        .p(tk.px(EDGE))
        .child(el)
}

/// A title bar's fill, left to right.
pub fn caption_fill(active: bool, b: &Bevel) -> Background {
    let (from, to) = if active { b.caption } else { (b.idle, b.idle) };
    linear_gradient(
        90.,
        linear_color_stop(hsla(from), 0.),
        linear_color_stop(hsla(to), 1.),
    )
}

/// `el`, a dialog's own header row, as its title bar where the layout has
/// edges.
pub fn header<E: Styled>(el: E, tk: &Tokens) -> E {
    let Some(b) = &tk.bevel else { return el };
    el.border_b_0()
        .px(tk.px(6.))
        .py(tk.px(3.))
        .bg(caption_fill(true, b))
}

/// `el`, a title bar's close button, as a small push button.
pub fn caption_button<E>(el: E, b: &Bevel, tk: &Tokens) -> E
where
    E: StatefulInteractiveElement + Styled,
{
    button(el, true, b, tk)
        .px(tk.px(4.))
        .py(px(0.))
        .text_size(tk.text_px(13.))
        .text_color(hsla(b.idle_ink))
}

/// A panel's title bar, in the accent while it is `active`.
pub fn caption(text: FrameText, b: &Bevel, tk: &Tokens) -> Observed {
    let title = text.title;
    let ink = if text.active {
        b.caption_ink
    } else {
        b.idle_ink
    };
    div()
        .id("panel-caption")
        .test_support()
        .aria_selected(text.active)
        .flex()
        .flex_none()
        .items_center()
        .gap(tk.px(6.))
        .h(tk.px(CAPTION))
        .px(tk.px(5.))
        .bg(caption_fill(text.active, b))
        .text_size(tk.text_px(13.))
        .line_height(tk.px(CAPTION))
        .font_weight(FontWeight::BOLD)
        .text_color(hsla(ink))
        .children(
            text.icon
                .map(|p| icons::artwork_image(icons::picture(p, tk), f32::from(tk.px(16.)))),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.clone().test_text(title)),
        )
}

/// `content` in a raised box under its title bar. Without a title it has no
/// bar, and the focused one is marked by its box instead (#2402).
pub fn window(content: impl IntoElement, text: FrameText, b: &Bevel, tk: &Tokens) -> Div {
    let titled = !text.title.is_empty();
    raised(div(), b, tk)
        .when(!titled && text.active, |d| d.bg(hsla(b.caption.0)))
        .relative()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .p(tk.px(PAD))
        .when(titled, |d| d.child(caption(text, b, tk)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .pt(tk.px(EDGE))
                .child(content),
        )
}

/// What [`window`] round a [`well`] adds to its content, across and down.
pub fn frame_extra(tk: &Tokens) -> (Pixels, Pixels) {
    let across = tk.px(PAD) * 2. + tk.px(EDGE) * 2.;
    (across, across + tk.px(CAPTION) + tk.px(EDGE))
}

/// `el`, a floating card, as a raised box where the layout has edges.
pub fn card<E: Styled>(el: E, tk: &Tokens) -> E {
    let Some(b) = &tk.bevel else { return el };
    // The border keeps the content clear of the edge under it.
    raised(el, b, tk)
        .rounded(px(0.))
        .border(tk.px(EDGE))
        .border_color(transparent_black())
}

/// `el`, a tooltip, in a plain dark line where the layout has edges.
pub fn tip<E: Styled>(el: E, tk: &Tokens) -> E {
    let Some(b) = &tk.bevel else { return el };
    el.rounded(px(0.))
        .bg(hsla(b.well))
        .border_color(hsla(b.dark))
        .shadow(Vec::new())
}

/// `el`, a text field, as a sunken box where the layout has edges.
pub fn field<E: Styled>(el: E, tk: &Tokens) -> E {
    let Some(b) = &tk.bevel else { return el };
    sunken(el, b, tk)
        .rounded(px(0.))
        .border_color(transparent_black())
}

/// `el`, a bar over or under content, as a raised one where the layout has
/// edges.
pub fn strip<E: Styled>(el: E, tk: &Tokens) -> E {
    match &tk.bevel {
        Some(b) => raised(el, b, tk).border_0(),
        None => el,
    }
}

/// `el`, a flat push button, as a raised one where the layout has edges.
/// `down` keeps it sunken, for a toggle that is on.
pub fn push<E: StatefulInteractiveElement + Styled>(
    el: E,
    enabled: bool,
    down: bool,
    tk: &Tokens,
) -> E {
    let Some(b) = &tk.bevel else { return el };
    let el = button(el, enabled, b, tk)
        .border_color(transparent_black())
        .text_color(hsla(b.idle_ink));
    match down {
        true => el.shadow(edge(Edge::Sunken, b, tk)),
        false => el,
    }
}

/// The line round a sheet of paper: a plain dark one where the layout has
/// edges, else the `soft` shadow.
pub fn sheet(soft: BoxShadow, tk: &Tokens) -> BoxShadow {
    match &tk.bevel {
        Some(b) => BoxShadow {
            color: hsla(b.dark),
            offset: Point::default(),
            blur_radius: px(0.),
            spread_radius: tk.px(1.),
            inset: false,
        },
        None => soft,
    }
}

/// The grip that resizes a panel by its edge: a small raised bar.
pub fn grip(b: &Bevel, tk: &Tokens) -> Div {
    raised(div(), b, tk).w(tk.px(38.)).h(tk.px(8.))
}

/// A sunken cell of the status bar.
pub fn cell(b: &Bevel, tk: &Tokens) -> Div {
    div()
        .shadow(edge(Edge::ThinSunken, b, tk))
        .h(tk.px(20.))
        .px(tk.px(8.))
        .flex()
        .items_center()
}

/// A progress bar's fill, in blocks cut off at its end.
pub fn blocks(tk: &Tokens) -> Div {
    let block = || {
        div()
            .flex_none()
            .w(tk.px(10.))
            .h_full()
            .bg(tk.c(|t| t.accent))
    };
    div()
        .size_full()
        .overflow_hidden()
        .flex()
        .gap(tk.px(2.))
        .children((0..64).map(|_| block()))
}

/// The ink of a plain line on the content: a dark theme's edges are too close
/// to its well to be one.
pub fn ink(b: &Bevel) -> Hsla {
    hsla(b.idle_ink.over(b.well).mix(b.well, 45.))
}

/// A tree's dotted line.
pub fn dots(b: &Bevel, tk: &Tokens) -> Background {
    checkerboard(ink(b), f32::from(tk.px(1.)))
}

/// The side of a tree's [`fold_box`], and of the larger one on a tile.
pub const FOLD: f32 = 9.0;
pub const TILE_FOLD: f32 = 13.0;

/// The box that folds a tree's branch, `side` wide (an odd number): a minus
/// while it is open.
pub fn fold_box(open: bool, side: f32, b: &Bevel, tk: &Tokens) -> Observed {
    let bar = || div().absolute().bg(hsla(b.idle_ink));
    let near = tk.px((side / 4.).round());
    let mid = tk.px((side - 1.) / 2.);
    let side = tk.px(side);
    let line = px(tk.scale.round().max(1.));
    div()
        .id("fold-box")
        .test_support()
        .aria_expanded(open)
        .relative()
        .flex_none()
        .size(side)
        .bg(hsla(b.well))
        .child(div().absolute().inset_0().border(line).border_color(ink(b)))
        .child(bar().left(near).right(near).top(mid).h(line))
        .when(!open, |d| {
            d.child(bar().top(near).bottom(near).left(mid).w(line))
        })
}

/// `row` on its tree's dotted line, the `last` one ending it.
pub fn branch(row: impl IntoElement, last: bool, b: &Bevel, tk: &Tokens) -> Div {
    let dot = tk.px(1.);
    let line = || div().absolute().left(tk.px(6.)).bg(dots(b, tk));
    div()
        .relative()
        .pl(tk.px(18.))
        .child(line().top(-dot).w(dot).map(|d| match last {
            true => d.h(relative(0.5)),
            false => d.bottom_0(),
        }))
        .child(line().top(relative(0.5)).h(dot).w(tk.px(14.)))
        .child(row)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring GPUI's own `test` attribute.
    use super::{edge, hsla, px, Bevel, Edge, Rgba, Tokens};

    #[test]
    fn a_sunken_edge_is_a_raised_one_lit_from_the_other_side() {
        let c = |v: u8| Rgba(v, v, v, 255);
        let b = Bevel {
            face: c(4),
            light: c(6),
            soft: c(5),
            shade: c(2),
            dark: c(1),
            well: c(7),
            caption: (c(3), c(3)),
            caption_ink: c(7),
            idle: c(3),
            idle_ink: c(0),
        };
        let tk = Tokens {
            t: crate::domain::theme::LIGHT,
            scale: 1.5,
            icon_pack: crate::domain::file_icons::IconPack::Pixel,
            bevel: Some(b),
        };
        let outer = |e| {
            let list = edge(e, &b, &tk);
            assert!(list.iter().all(|s| s.inset && s.offset.x == s.offset.y));
            let top = list[list.len() - 2..].to_vec();
            (top[0].color, top[1].color)
        };
        assert_eq!(outer(Edge::Raised), (hsla(b.light), hsla(b.dark)));
        assert_eq!(outer(Edge::Sunken), (hsla(b.shade), hsla(b.light)));
        // Whole pixels at every zoom, both sides alike.
        let list = edge(Edge::Raised, &b, &tk);
        assert_eq!(list[0].offset.x, px(3.));
        assert_eq!(list[1].offset.x, px(-3.));
    }
}
