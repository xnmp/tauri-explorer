//! Dropping a folder or a tab on a pane's edge opens it in a new pane there
//! (#2369), and dropping another pane moves it there (#2466): which side the pointer asks for, the box the new pane will take,
//! and the highlight's motion over it. Pure: `ui::workspace::pane_drop`
//! paints it.

use std::time::{Duration, Instant};

use super::marquee::Rect;
use super::pane_reveal;
use super::pane_tree::{Axis, Node, Side};

/// What the middle of a pane does with the drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Middle {
    /// Nothing else takes it: the nearest edge wins over the whole pane.
    Splits,
    /// It has a meaning of its own (a move into the folder, a window), so
    /// only the edges split.
    Keeps,
}

/// How far in from an edge [`Middle::Keeps`] still splits: this share of
/// the pane, and at most this many design px.
const EDGE_SHARE: f32 = 0.25;
const EDGE_MAX: f32 = 160.0;
/// How much further the lit side holds once lit, as a share of its zone, so
/// a hand resting on a boundary does not flip it.
const HOLD: f32 = 0.06;

/// What a pane on the `held` side of its neighbour, dragged over itself,
/// offers of its own box: that side, where it stays, and the two next to it.
/// Towards the neighbour, the neighbour itself is there to drop on.
pub fn sides_over_itself(held: Side) -> [Side; 3] {
    match held.axis() {
        Axis::Row => [held, Side::Up, Side::Down],
        Axis::Column => [held, Side::Left, Side::Right],
    }
}

/// Which of the `sides` of `area` a drag at `at` opens a pane on. `lit` is
/// the side already lit there, if any; it holds only as one of them.
pub fn side_at(
    area: &Rect,
    at: (f32, f32),
    sides: &[Side],
    middle: Middle,
    lit: Option<Side>,
    scale: f32,
) -> Option<Side> {
    if area.is_empty() || !area.contains(at) {
        return None;
    }
    let depth = |len: f32| match middle {
        Middle::Splits => len,
        Middle::Keeps => (len * EDGE_SHARE).min(EDGE_MAX * scale),
    };
    let (w, h) = (depth(area.width()), depth(area.height()));
    let share = |side| match side {
        Side::Left => (at.0 - area.left) / w,
        Side::Right => (area.right - at.0) / w,
        Side::Up => (at.1 - area.top) / h,
        Side::Down => (area.bottom - at.1) / h,
    };
    let nearest = (sides.iter().copied()).min_by(|a, b| share(*a).total_cmp(&share(*b)))?;
    let side = lit
        .filter(|lit| sides.contains(lit) && share(*lit) <= share(nearest) + HOLD)
        .unwrap_or(nearest);
    let limit = if lit == Some(side) { 1.0 + HOLD } else { 1.0 };
    (share(side) <= limit).then_some(side)
}

/// The two boxes a split at `ratio` makes of `area`, `gap` apart.
fn halves(area: &Rect, axis: Axis, ratio: f32, gap: f32) -> (Rect, Rect) {
    let half = gap / 2.0;
    let (mut first, mut second) = (*area, *area);
    match axis {
        Axis::Row => {
            let x = area.left + area.width() * ratio;
            (first.right, second.left) = (x - half, x + half);
        }
        Axis::Column => {
            let y = area.top + area.height() * ratio;
            (first.bottom, second.top) = (y - half, y + half);
        }
    }
    (first, second)
}

/// The box of a new pane on `side` of `area`: half of it, short of the
/// middle by half the `gap` between split panes.
pub fn new_pane(area: &Rect, side: Side, gap: f32) -> Rect {
    let (first, second) = halves(area, side.axis(), 0.5, gap);
    match side.before() {
        true => first,
        false => second,
    }
}

/// The box of `pane` in the layout `root` of `area`.
pub fn pane_box<T: PartialEq>(root: &Node<T>, pane: &T, area: &Rect, gap: f32) -> Option<Rect> {
    match root {
        Node::Leaf(leaf) => (leaf == pane).then_some(*area),
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (a, b) = halves(area, *axis, *ratio, gap);
            pane_box(first, pane, &a, gap).or_else(|| pane_box(second, pane, &b, gap))
        }
    }
}

/// How long the highlight takes to fade or to glide to another place.
pub const GLIDE: Duration = Duration::from_millis(150);

/// The highlight as painted: its box and its opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shade {
    rect: Rect,
    alpha: f32,
}

/// The highlight's motion: it fades in where it appears, glides from side
/// to side and fades out where it stood, always from where it is now.
#[derive(Debug, Default)]
pub struct Glow {
    motion: Option<(Shade, Shade, Instant)>,
}

impl Glow {
    /// Where it should be at `now`: over `target`, or gone.
    pub fn aim(&mut self, target: Option<Rect>, now: Instant) {
        let aimed = self.motion.map(|(_, to, _)| to).filter(|to| to.alpha > 0.0);
        if target == aimed.map(|to| to.rect) {
            return;
        }
        let shown = self.at(now);
        let from = match (shown, target) {
            (Some((rect, alpha)), _) => Shade { rect, alpha },
            (None, Some(rect)) => Shade { rect, alpha: 0.0 },
            (None, None) => return self.motion = None,
        };
        let to = match target {
            Some(rect) => Shade { rect, alpha: 1.0 },
            None => Shade { alpha: 0.0, ..from },
        };
        self.motion = Some((from, to, now));
    }

    /// Its box and opacity at `now`; `None` once it is gone.
    pub fn at(&self, now: Instant) -> Option<(Rect, f32)> {
        let (from, to, start) = self.motion?;
        let t = now.saturating_duration_since(start).as_secs_f32() / GLIDE.as_secs_f32();
        if t >= 1.0 {
            return (to.alpha > 0.0).then_some((to.rect, to.alpha));
        }
        let t = pane_reveal::easing(t);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let rect = Rect::new(
            mix(from.rect.left, to.rect.left),
            mix(from.rect.top, to.rect.top),
            mix(from.rect.right, to.rect.right),
            mix(from.rect.bottom, to.rect.bottom),
        );
        Some((rect, mix(from.alpha, to.alpha)))
    }

    /// Whether it still moves at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.motion
            .is_some_and(|(_, _, start)| now.saturating_duration_since(start) < GLIDE)
    }

    /// Ends its motion where it was going (reduced motion).
    pub fn settle(&mut self) {
        self.motion = self
            .motion
            .filter(|(_, to, _)| to.alpha > 0.0)
            .map(|(_, to, start)| (to, to, start));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Rect = Rect {
        left: 100.0,
        top: 50.0,
        right: 1100.0,
        bottom: 650.0,
    };

    fn side(at: (f32, f32), middle: Middle) -> Option<Side> {
        side_at(&PANE, at, &Side::ALL, middle, None, 1.0)
    }

    #[test]
    fn near_an_edge_every_drag_splits_on_that_side() {
        for middle in [Middle::Splits, Middle::Keeps] {
            assert_eq!(side((110.0, 350.0), middle), Some(Side::Left));
            assert_eq!(side((1090.0, 350.0), middle), Some(Side::Right));
            assert_eq!(side((600.0, 60.0), middle), Some(Side::Up));
            assert_eq!(side((600.0, 640.0), middle), Some(Side::Down));
            assert_eq!(side((99.0, 350.0), middle), None, "outside");
        }
    }

    #[test]
    fn the_middle_splits_only_a_drag_nothing_else_takes() {
        assert_eq!(side((590.0, 350.0), Middle::Splits), Some(Side::Left));
        assert_eq!(side((600.0, 340.0), Middle::Splits), Some(Side::Up));
        assert_eq!(side((600.0, 350.0), Middle::Keeps), None);
        // 160px in, the most an edge reaches in a large pane, by the zoom.
        assert_eq!(side((259.0, 350.0), Middle::Keeps), Some(Side::Left));
        assert_eq!(side((261.0, 350.0), Middle::Keeps), None);
        let zoomed = side_at(&PANE, (261.0, 350.0), &Side::ALL, Middle::Keeps, None, 1.5);
        assert_eq!(zoomed, Some(Side::Left));
    }

    #[test]
    fn a_lit_side_holds_across_its_boundary() {
        let at = |x, lit| side_at(&PANE, (x, 350.0), &Side::ALL, Middle::Keeps, lit, 1.0);
        assert_eq!(at(265.0, Some(Side::Left)), Some(Side::Left));
        assert_eq!(at(280.0, Some(Side::Left)), None);
        let wide = |x, lit| side_at(&PANE, (x, 350.0), &Side::ALL, Middle::Splits, lit, 1.0);
        assert_eq!(wide(610.0, Some(Side::Left)), Some(Side::Left));
        assert_eq!(wide(610.0, None), Some(Side::Right));
        assert_eq!(wide(700.0, Some(Side::Left)), Some(Side::Right));
    }

    #[test]
    fn the_new_pane_takes_half_less_the_gutter() {
        assert_eq!(
            new_pane(&PANE, Side::Right, 6.0),
            Rect::new(603.0, 50.0, 1100.0, 650.0)
        );
        assert_eq!(
            new_pane(&PANE, Side::Up, 6.0),
            Rect::new(100.0, 50.0, 1100.0, 347.0)
        );
    }

    #[test]
    fn a_side_not_offered_leaves_its_room_to_the_others() {
        let docks = [Side::Right, Side::Up, Side::Down];
        let at = |p| side_at(&PANE, p, &docks, Middle::Splits, None, 1.0);
        assert_eq!(at((110.0, 340.0)), Some(Side::Up));
        assert_eq!(at((110.0, 360.0)), Some(Side::Down));
        assert_eq!(at((1000.0, 340.0)), Some(Side::Right));
        let lit = Some(Side::Left);
        let held = side_at(&PANE, (110.0, 340.0), &docks, Middle::Splits, lit, 1.0);
        assert_eq!(held, Some(Side::Up), "nor does it hold from before");
    }

    #[test]
    fn over_itself_a_pane_stays_at_its_outer_side_and_moves_to_the_next() {
        let at = |held, p| {
            let sides = sides_over_itself(held);
            side_at(&PANE, p, &sides, Middle::Splits, None, 1.0)
        };
        for (p, side) in [
            ((1090.0, 350.0), Side::Right),
            ((600.0, 640.0), Side::Down),
            ((600.0, 60.0), Side::Up),
            // Nothing leads back to the neighbour on the left.
            ((110.0, 400.0), Side::Down),
        ] {
            assert_eq!(at(Side::Right, p), Some(side), "{p:?}");
        }
        assert_eq!(at(Side::Down, (110.0, 350.0)), Some(Side::Left));
        assert_eq!(at(Side::Down, (600.0, 640.0)), Some(Side::Down));
    }

    #[test]
    fn a_panes_box_allows_for_the_gutters_round_it() {
        let split = |axis, ratio, first, second| Node::Split {
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        };
        let column = split(Axis::Column, 0.5, Node::Leaf(2), Node::Leaf(3));
        let root = split(Axis::Row, 0.25, Node::Leaf(1), column);
        let of = |pane| pane_box(&root, &pane, &PANE, 6.0);
        assert_eq!(of(1), Some(Rect::new(100.0, 50.0, 347.0, 650.0)));
        assert_eq!(of(2), Some(Rect::new(353.0, 50.0, 1100.0, 347.0)));
        assert_eq!(of(3), Some(Rect::new(353.0, 353.0, 1100.0, 650.0)));
        assert_eq!(of(4), None);
    }

    #[test]
    fn the_highlight_fades_in_glides_and_fades_out() {
        let (left, right) = (
            new_pane(&PANE, Side::Left, 0.0),
            new_pane(&PANE, Side::Right, 0.0),
        );
        let t0 = Instant::now();
        let mut glow = Glow::default();
        glow.aim(None, t0);
        assert_eq!(glow.at(t0), None);
        glow.aim(Some(left), t0);
        assert_eq!(glow.at(t0), Some((left, 0.0)));
        let t1 = t0 + GLIDE;
        assert_eq!(glow.at(t1), Some((left, 1.0)));
        assert!(!glow.running(t1));

        glow.aim(Some(right), t1);
        let (mid, alpha) = glow.at(t1 + GLIDE / 2).unwrap();
        assert_eq!(alpha, 1.0, "it stays lit on its way");
        assert!(mid.left > left.left && mid.left < right.left);
        // Turned back, it goes from where it is.
        glow.aim(Some(left), t1 + GLIDE / 2);
        assert_eq!(glow.at(t1 + GLIDE / 2), Some((mid, 1.0)));

        let t2 = t1 + GLIDE * 2;
        glow.aim(None, t2);
        assert_eq!(glow.at(t2), Some((left, 1.0)));
        assert_eq!(glow.at(t2 + GLIDE), None);

        glow.aim(Some(right), t2 + GLIDE);
        glow.settle();
        assert_eq!(glow.at(t2 + GLIDE), Some((right, 1.0)));
        glow.aim(None, t2 + GLIDE);
        glow.settle();
        assert_eq!(glow.at(t2 + GLIDE), None);
    }
}
