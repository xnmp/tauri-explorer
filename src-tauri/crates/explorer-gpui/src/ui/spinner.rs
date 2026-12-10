//! The WebView's loading spinner (`.spinner`, backlog `KIT-6`): a ring
//! drawn as a CSS circle border in `--divider` with its top border in
//! `--accent`, turning once every 600ms, linearly (`@keyframes spin`).
//! The kit's `Spinner` turned a `Loader` glyph with no track every 0.8s,
//! eased; it appears nowhere. Sources: `QuickOpen.svelte:441-449`,
//! `ContentSearchDialog.svelte:541-549` (16px, 2px border) and
//! `PreviewPane.svelte:762-769` (20px, 1.5px border).

use std::time::Duration;

use gpui_kit::*;

use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{hsla, Tokens};

/// One WebView `.spinner` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// Quick Open's and Search in Files' 16px ring with a 2px border.
    Search,
    /// The preview pane's 20px ring with a 1.5px border.
    Preview,
}

/// A spinner's measured look (CSS px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// The border box's side.
    pub side: f32,
    /// The border's width.
    pub stroke: f32,
    /// `border-color: var(--divider)`: the ring.
    pub track: Rgba,
    /// `border-top-color: var(--accent)`: the arc.
    pub arc: Rgba,
}

/// `animation: spin 600ms linear infinite`.
pub const PERIOD: Duration = Duration::from_millis(600);

pub fn look(size: Size, t: &ThemeTokens) -> Look {
    let (side, stroke) = match size {
        Size::Search => (16., 2.),
        Size::Preview => (20., 1.5),
    };
    Look {
        side,
        stroke,
        track: t.divider,
        arc: t.accent,
    }
}

/// The accent arc's ends in degrees, clockwise from the positive x axis
/// (screen coordinates, y down), at `turn` (0..1) of a revolution. A
/// circle's top border, with the 45-degree joins CSS gives equal border
/// widths, spans the quarter centred on the top: -135 to -45 at rest.
pub fn arc_degrees(turn: f32) -> (f32, f32) {
    let turn = if turn.is_finite() {
        turn.rem_euclid(1.0)
    } else {
        0.0
    };
    let spin = turn * 360.0;
    (-135.0 + spin, -45.0 + spin)
}

/// The ring and its arc in `bounds`, turned `turn` of a revolution.
fn paint(
    bounds: Bounds<Pixels>,
    stroke: Pixels,
    track: Hsla,
    arc: Hsla,
    turn: f32,
    w: &mut Window,
) {
    let centre = bounds.center();
    let r = ((bounds.size.width.min(bounds.size.height) - stroke) / 2.0).max(px(0.));
    let at = |deg: f32| {
        let rad = deg.to_radians();
        centre + point(r * rad.cos(), r * rad.sin())
    };
    let radii = point(r, r);
    let mut ring = PathBuilder::stroke(stroke);
    ring.move_to(at(-90.0));
    ring.arc_to(radii, px(0.), false, true, at(90.0));
    ring.arc_to(radii, px(0.), false, true, at(270.0));
    if let Ok(p) = ring.build() {
        w.paint_path(p, track);
    }
    let (from, to) = arc_degrees(turn);
    let mut top = PathBuilder::stroke(stroke);
    top.move_to(at(from));
    top.arc_to(radii, px(0.), false, true, at(to));
    if let Ok(p) = top.build() {
        w.paint_path(p, arc);
    }
}

/// A turning spinner, `id` unique among its siblings. Reduced motion (the
/// platform setting) holds it still at its resting angle.
pub fn spinner(id: impl Into<ElementId>, size: Size, tk: &Tokens) -> impl IntoElement {
    let l = look(size, &tk.t);
    let (track, arc) = (hsla(l.track), hsla(l.arc));
    let stroke = px(l.stroke * tk.scale);
    let id = id.into();
    div()
        .id(id.clone())
        .test_support()
        .flex_none()
        .size(tk.px(l.side))
        .with_animation(id, Animation::new(PERIOD).repeat(), move |d, turn| {
            d.child(
                canvas(
                    |_, _, _| {},
                    move |b, _, w, _| paint(b, stroke, track, arc, turn, w),
                )
                .size_full(),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{arc_degrees, look, Size, PERIOD};
    use crate::domain::theme::{DARK, LIGHT};
    use std::time::Duration;

    #[test]
    fn each_rule_takes_its_size_and_the_themes_divider_and_accent() {
        for t in [LIGHT, DARK] {
            let s = look(Size::Search, &t);
            assert_eq!((s.side, s.stroke), (16., 2.));
            assert_eq!((s.track, s.arc), (t.divider, t.accent));
            let p = look(Size::Preview, &t);
            assert_eq!((p.side, p.stroke), (20., 1.5));
            assert_eq!((p.track, p.arc), (t.divider, t.accent));
        }
        assert_eq!(PERIOD, Duration::from_millis(600));
    }

    #[test]
    fn the_arc_is_the_top_quarter_and_turns_clockwise_once_a_period() {
        assert_eq!(arc_degrees(0.0), (-135.0, -45.0));
        assert_eq!(arc_degrees(0.25), (-45.0, 45.0));
        assert_eq!(arc_degrees(1.0), arc_degrees(0.0));
        assert_eq!(arc_degrees(1.25), arc_degrees(0.25));
        assert_eq!(arc_degrees(f32::NAN), arc_degrees(0.0));
        assert_eq!(arc_degrees(f32::INFINITY), arc_degrees(0.0));
    }
}
