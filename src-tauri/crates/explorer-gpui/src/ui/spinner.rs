//! The WebView's loading spinners (`.spinner`, backlog `KIT-6`, `AUD-8`):
//! a ring drawn as a CSS circle border, its top border in another colour,
//! turning linearly (`@keyframes spin`). Most are `--divider` under
//! `--accent` every 600ms. The kit's `Spinner` turned a `Loader` glyph
//! with no track every 0.8s, eased; it appears nowhere. Sources:
//! `QuickOpen.svelte:441-449`, `ContentSearchDialog.svelte:541-549` (16px,
//! 2px border), `PreviewPane.svelte:762-769` (20px, 1.5px border),
//! `GitGraphView.svelte:821-829`, `JobsPanel.svelte:261-268`,
//! `ProgressDialog.svelte:410-417` and `FilterBar.svelte:191-198`.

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
    /// The git graph's "Loading more…" row: 13px, 2px.
    GraphMore,
    /// A running Background Jobs row: 16px, 2px, on a `--text-tertiary`
    /// track, once a second.
    Job,
    /// A running progress-panel row (`.spinner-small`): 14px, 2px.
    ProgressRow,
    /// A pane's folder load (`FileList.svelte`'s `.spinner`): 24px, 2px,
    /// every 800ms.
    Folder,
    /// A mounting drive's row (`DriveDetail.svelte`): 12px, 1.5px of a
    /// 16-unit box, in the row's tertiary text, every 0.9s.
    Mount,
    /// The AI filter chip's: 9px, 1.5px, the chip's text colour over a 35%
    /// track of it, every 700ms.
    AiChip,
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
    /// One revolution (`animation: spin <period> linear infinite`).
    pub period: Duration,
}

/// `animation: spin 600ms linear infinite`.
pub const PERIOD: Duration = Duration::from_millis(600);

pub fn look(size: Size, t: &ThemeTokens) -> Look {
    let (side, stroke) = match size {
        Size::Search | Size::Job => (16., 2.),
        Size::Preview => (20., 1.5),
        Size::GraphMore => (13., 2.),
        Size::ProgressRow => (14., 2.),
        Size::AiChip => (9., 1.5),
        Size::Folder => (24., 2.),
        Size::Mount => (12., 1.125),
    };
    let (track, arc, period) = match size {
        Size::Job => (t.text_tertiary, t.accent, Duration::from_secs(1)),
        // `color-mix(in srgb, currentColor 35%, transparent)` under
        // `currentColor`, the chip's `--text-on-accent`.
        Size::AiChip => (
            t.text_on_accent.mix_transparent(35.),
            t.text_on_accent,
            Duration::from_millis(700),
        ),
        Size::Folder => (t.divider, t.accent, Duration::from_millis(800)),
        // `currentColor` at 25% under `currentColor`.
        Size::Mount => (
            t.text_tertiary.mix_transparent(25.),
            t.text_tertiary,
            Duration::from_millis(900),
        ),
        _ => (t.divider, t.accent, PERIOD),
    };
    Look {
        side,
        stroke,
        track,
        arc,
        period,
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

/// One revolution's time under the platform's reduced-motion setting
/// (`prefers-reduced-motion: reduce`), `None` for a spinner held still at
/// rest. The WebView stops only the progress panel's `.spinner-small`
/// (`ProgressDialog.svelte:278`) and slows the AI chip's to 2s
/// (`FilterBar.svelte:202-204`); every other `.spinner` keeps turning.
pub fn period(size: Size, l: &Look, reduce_motion: bool) -> Option<Duration> {
    match (reduce_motion, size) {
        (false, _) => Some(l.period),
        (true, Size::ProgressRow) => None,
        (true, Size::AiChip) => Some(Duration::from_secs(2)),
        (true, Size::Mount) => Some(Duration::from_millis(2500)),
        (true, _) => Some(l.period),
    }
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

/// A turning spinner, `id` unique among its siblings, at its [`period`]
/// (GPUI's `with_animation` would hold every one still under reduced
/// motion, where the WebView keeps most turning). Every spinner turns on
/// one clock, from the first frame that drew one.
pub fn spinner(id: impl Into<ElementId>, size: Size, tk: &Tokens) -> impl IntoElement {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let l = look(size, &tk.t);
    let (track, arc) = (hsla(l.track), hsla(l.arc));
    let stroke = px(l.stroke * tk.scale);
    div()
        .id(id.into())
        .test_support()
        .flex_none()
        .size(tk.px(l.side))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, w, cx| {
                    let turn = period(size, &l, cx.reduce_motion()).map_or(0.0, |p| {
                        w.request_animation_frame();
                        let now = cx.background_executor().now();
                        let since = now.saturating_duration_since(*EPOCH.get_or_init(|| now));
                        (since.as_secs_f64() / p.as_secs_f64()).fract() as f32
                    });
                    paint(b, stroke, track, arc, turn, w)
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::{arc_degrees, look, Size, PERIOD};
    use crate::domain::theme::{Rgba, DARK, LIGHT};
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
            for (size, side) in [(Size::GraphMore, 13.), (Size::ProgressRow, 14.)] {
                let l = look(size, &t);
                assert_eq!((l.side, l.stroke), (side, 2.), "{size:?}");
                assert_eq!((l.track, l.arc, l.period), (t.divider, t.accent, PERIOD));
            }
            let j = look(Size::Job, &t);
            assert_eq!((j.side, j.stroke), (16., 2.));
            assert_eq!((j.track, j.arc), (t.text_tertiary, t.accent));
            assert_eq!(j.period, Duration::from_secs(1));
            let f = look(Size::Folder, &t);
            assert_eq!((f.side, f.stroke), (24., 2.));
            assert_eq!((f.track, f.arc), (t.divider, t.accent));
            assert_eq!(f.period, Duration::from_millis(800));
            let a = look(Size::AiChip, &t);
            assert_eq!((a.side, a.stroke), (9., 1.5));
            assert_eq!(a.arc, t.text_on_accent);
            let Rgba(r, g, b, alpha) = a.track;
            assert_eq!((r, g, b), (a.arc.0, a.arc.1, a.arc.2), "the chip's colour");
            assert_eq!(alpha, 89, "at 35%");
            assert_eq!(a.period, Duration::from_millis(700));
        }
        assert_eq!(PERIOD, Duration::from_millis(600));
        assert_eq!(look(Size::Search, &LIGHT).period, PERIOD);
    }

    /// KIT-B-R6: under `prefers-reduced-motion: reduce` the WebView holds
    /// only `.spinner-small` still and slows the AI chip's to 2s; the
    /// search, preview, graph, jobs and folder spinners keep their period.
    #[test]
    fn reduced_motion_stops_only_the_progress_row_and_slows_the_ai_chip() {
        use super::period;
        let t = LIGHT;
        for size in [
            Size::Search,
            Size::Preview,
            Size::GraphMore,
            Size::Job,
            Size::Folder,
        ] {
            let l = look(size, &t);
            assert_eq!(period(size, &l, true), Some(l.period), "{size:?}");
            assert_eq!(period(size, &l, false), Some(l.period), "{size:?}");
        }
        let row = look(Size::ProgressRow, &t);
        assert_eq!(period(Size::ProgressRow, &row, true), None);
        assert_eq!(period(Size::ProgressRow, &row, false), Some(PERIOD));
        let chip = look(Size::AiChip, &t);
        assert_eq!(
            period(Size::AiChip, &chip, true),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            period(Size::AiChip, &chip, false),
            Some(Duration::from_millis(700))
        );
    }

    /// `DriveDetail.svelte`: a 12px ring of the tertiary text, a 25% track,
    /// 0.9s a turn, slowed to 2.5s under reduced motion.
    #[test]
    fn the_mount_spinner_is_the_tertiary_text_and_slows_under_reduced_motion() {
        let l = look(Size::Mount, &LIGHT);
        assert_eq!(l.side, 12.);
        assert_eq!(l.arc, LIGHT.text_tertiary);
        assert_eq!(l.track, LIGHT.text_tertiary.mix_transparent(25.));
        assert_eq!(
            super::period(Size::Mount, &l, false),
            Some(Duration::from_millis(900))
        );
        assert_eq!(
            super::period(Size::Mount, &l, true),
            Some(Duration::from_millis(2500))
        );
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
