//! Loading spinners: a ring with a quarter-turn accent arc turning linearly.

use std::time::Duration;

use gpui_kit::*;

use crate::domain::theme::ThemeTokens;
use crate::ui::theme::{hsla, Tokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Search,
    Preview,
    GraphMore,
    Job,
    ProgressRow,
    Folder,
    Mount,
    AiChip,
}

fn spec(
    size: Size,
    t: &ThemeTokens,
    reduce_motion: bool,
) -> (f32, f32, Hsla, Hsla, Option<Duration>) {
    let (side, stroke) = match size {
        Size::Search | Size::Job => (16., 2.),
        Size::Preview => (20., 1.5),
        Size::GraphMore => (13., 2.),
        Size::ProgressRow => (14., 2.),
        Size::AiChip => (9., 1.5),
        Size::Folder => (24., 2.),
        Size::Mount => (12., 1.125),
    };
    let (track, arc, ms) = match size {
        Size::Job => (t.text_tertiary, t.accent, 1000),
        Size::AiChip => (t.text_on_accent.mix_transparent(35.), t.text_on_accent, 700),
        Size::Folder => (t.divider, t.accent, 800),
        Size::Mount => (t.text_tertiary.mix_transparent(25.), t.text_tertiary, 900),
        _ => (t.divider, t.accent, 600),
    };
    let period = match (reduce_motion, size) {
        (true, Size::ProgressRow) => None,
        (true, Size::AiChip) => Some(Duration::from_secs(2)),
        (true, Size::Mount) => Some(Duration::from_millis(2500)),
        _ => Some(Duration::from_millis(ms)),
    };
    (side, stroke, hsla(track), hsla(arc), period)
}

/// The accent arc's ends in degrees (screen coordinates, y down) at `turn` (0..1).
pub fn arc_degrees(turn: f32) -> (f32, f32) {
    let spin = if turn.is_finite() {
        turn.rem_euclid(1.0)
    } else {
        0.0
    } * 360.0;
    (-135.0 + spin, -45.0 + spin)
}

pub fn spinner(id: impl Into<ElementId>, size: Size, tk: &Tokens) -> impl IntoElement {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let (side, stroke, track, arc, _) = spec(size, &tk.t, false);
    let tokens = tk.t;
    let stroke = px(stroke * tk.scale);
    div()
        .id(id.into())
        .test_support()
        .flex_none()
        .size(tk.px(side))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, w, cx| {
                    let (_, _, _, _, period) = spec(size, &tokens, cx.reduce_motion());
                    let turn = period.map_or(0.0, |p| {
                        w.request_animation_frame();
                        let now = cx.background_executor().now();
                        let since = now.saturating_duration_since(*EPOCH.get_or_init(|| now));
                        (since.as_secs_f64() / p.as_secs_f64()).fract() as f32
                    });
                    let centre = b.center();
                    let r = ((b.size.width.min(b.size.height) - stroke) / 2.0).max(px(0.));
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
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::arc_degrees;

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
