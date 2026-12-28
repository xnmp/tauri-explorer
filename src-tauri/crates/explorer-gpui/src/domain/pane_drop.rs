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
    /// Nothing else takes it: the whole pane splits ([`side_over`]).
    Splits,
    /// It has a meaning of its own (a move into the folder, a window), so
    /// only the edges split ([`side_near`]).
    Keeps,
}

/// How far in from an edge [`side_near`] still splits: this share of
/// the pane, and at most this many design px.
const EDGE_SHARE: f32 = 0.25;
const EDGE_MAX: f32 = 160.0;
/// How deep the bands at two opposite edges are in [`side_over`], as a share
/// of the pane.
const BAND: f32 = 0.375;
/// How much further the lit side holds once lit, as a share of its zone
/// or the pane, so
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

/// How far `at` is in from the edge of `area` on `side`, as a share of it.
fn share(area: &Rect, at: (f32, f32), side: Side) -> f32 {
    match side {
        Side::Left => (at.0 - area.left) / area.width(),
        Side::Right => (area.right - at.0) / area.width(),
        Side::Up => (at.1 - area.top) / area.height(),
        Side::Down => (area.bottom - at.1) / area.height(),
    }
}

/// The side of `area` whose edge a drag at `at` is close to, if any. `lit` is
/// the side already lit there.
pub fn side_near(area: &Rect, at: (f32, f32), lit: Option<Side>, scale: f32) -> Option<Side> {
    if area.is_empty() || !area.contains(at) {
        return None;
    }
    let depth = |side: Side| {
        let len = match side.axis() {
            Axis::Row => area.width(),
            Axis::Column => area.height(),
        };
        EDGE_SHARE.min(EDGE_MAX * scale / len)
    };
    let of_zone = |side| share(area, at, side) / depth(side);
    let nearest = (Side::ALL.into_iter()).min_by(|a, b| of_zone(*a).total_cmp(&of_zone(*b)))?;
    let side = lit
        .filter(|lit| of_zone(*lit) <= of_zone(nearest) + HOLD)
        .unwrap_or(nearest);
    let limit = if lit == Some(side) { 1.0 + HOLD } else { 1.0 };
    (of_zone(side) <= limit).then_some(side)
}

/// Which of the `sides` of `area` a drag at `at` is for, wherever on it that
/// is: a band at each of two opposite edges, over the whole breadth, and
/// between them the halves for the other two. A nearest-edge rule would leave
/// a side almost nothing next to the corners. The bands are along the longer
/// way, or, for something moved that is on side `held` already, on the two
/// sides that change the split, since `held` changes nothing. `lit` is the
/// side already lit there.
pub fn side_over(
    area: &Rect,
    at: (f32, f32),
    sides: &[Side],
    held: Option<Side>,
    lit: Option<Side>,
) -> Option<Side> {
    if area.is_empty() || !area.contains(at) {
        return None;
    }
    let banded = |side: Side| match held {
        Some(held) => side.axis() != held.axis(),
        None => (side.axis() == Axis::Row) == (area.width() >= area.height()),
    };
    let zone = |at| {
        let of = |side: &Side| share(area, at, *side);
        let nearest =
            |sides: &mut dyn Iterator<Item = Side>| sides.min_by(|a, b| of(a).total_cmp(&of(b)));
        let sides = || sides.iter().copied();
        nearest(&mut sides().filter(|s| banded(*s) && of(s) <= BAND))
            .or_else(|| nearest(&mut sides().filter(|s| !banded(*s))))
            .or_else(|| nearest(&mut sides()))
    };
    // The lit side holds while a little further towards it would still be it.
    let (dx, dy) = (area.width() * HOLD, area.height() * HOLD);
    let towards = |side| match side {
        Side::Left => (at.0 - dx, at.1),
        Side::Right => (at.0 + dx, at.1),
        Side::Up => (at.0, at.1 - dy),
        Side::Down => (at.0, at.1 + dy),
    };
    lit.filter(|lit| zone(towards(*lit)) == Some(*lit))
        .or_else(|| zone(at))
}

/// How deep the strip along an edge is that puts something beside all the
/// panes there, in design px, and at most in all as a share of the pane.
const SPAN: f32 = 64.0;
const SPAN_SHARE: f32 = 0.25;
/// How far past its strip a lit one holds, in design px.
const SPAN_HOLD: f32 = 8.0;

/// Where `leaf` is in `node`: the nodes from it out to `node`, each with
/// whether it is the first half of the next.
fn way_out<'a, T: PartialEq>(node: &'a Node<T>, leaf: &T) -> Option<Vec<(&'a Node<T>, bool)>> {
    let Node::Split { first, second, .. } = node else {
        return matches!(node, Node::Leaf(l) if l == leaf).then(|| vec![(node, true)]);
    };
    let (mut way, in_first) = match way_out(first, leaf) {
        Some(way) => (way, true),
        None => (way_out(second, leaf)?, false),
    };
    way.last_mut()?.1 = in_first;
    way.push((node, true));
    Some(way)
}

/// The nodes `leaf` is at the `side` edge of, from itself out.
fn along_edge<'a, T: PartialEq>(node: &'a Node<T>, leaf: &T, side: Side) -> Vec<&'a Node<T>> {
    let way = way_out(node, leaf).unwrap_or_default();
    let mut out: Vec<&Node<T>> = Vec::new();
    let mut in_first = true;
    for (node, first) in way {
        let inner = matches!(node, Node::Split { axis, .. }
            if *axis == side.axis() && in_first != side.before());
        if inner {
            break;
        }
        out.push(node);
        in_first = first;
    }
    out
}

/// The groups of panes that share the edge of the pane `under` the pointer on
/// `side`, from the smallest out, each reaching further along it than the
/// last: what something can go beside there other than one pane. `root` is
/// the layout as it is; a pane being moved is not in `rest`, in which
/// `behind` stands at the pointer.
pub fn spans<T: Copy + PartialEq>(
    root: &Node<T>,
    under: T,
    (rest, behind): (&Node<T>, T),
    side: Side,
) -> Vec<Vec<T>> {
    let edge = along_edge(root, &under, side);
    let further = along_edge(rest, &behind, side).into_iter();
    let further =
        further.filter(|node| matches!(node, Node::Split { axis, .. } if *axis != side.axis()));
    let groups = further.map(|node| node.leaves().into_iter().copied().collect::<Vec<_>>());
    // It has to be an edge now too, or the strip would be inside.
    let has = |node: &Node<T>, group: &[T]| {
        let leaves = node.leaves();
        group.iter().all(|pane| leaves.contains(&pane))
    };
    let whole = |group: &Vec<T>| {
        let way = way_out(root, &under).unwrap_or_default();
        let smallest = way.iter().position(|(node, _)| has(node, group));
        smallest.is_some_and(|out| out < edge.len())
    };
    groups.filter(whole).collect()
}

/// Which strip along the edges of `area` a drag at `at` is in: its side, and
/// which of the `count` groups there, the largest at the very edge. `lit` is
/// the one already lit there.
pub fn span_at(
    area: &Rect,
    at: (f32, f32),
    count: impl Fn(Side) -> usize,
    lit: Option<(Side, usize)>,
    scale: f32,
) -> Option<(Side, usize)> {
    if area.is_empty() || !area.contains(at) {
        return None;
    }
    // How far in, and how deep each strip is.
    let of = |side: Side| {
        let len = match side.axis() {
            Axis::Row => area.width(),
            Axis::Column => area.height(),
        };
        let depth = (SPAN * scale).min(len * SPAN_SHARE / count(side) as f32);
        (share(area, at, side) * len, depth)
    };
    let holds = |&(side, group): &(Side, usize)| {
        let ((inward, depth), hold) = (of(side), SPAN_HOLD * scale);
        let strip = (count(side).checked_sub(group + 1)).map(|n| n as f32 * depth);
        strip.is_some_and(|from| (from - hold..from + depth + hold).contains(&inward))
    };
    lit.filter(holds).or_else(|| {
        let near = (Side::ALL.into_iter()).filter(|side| count(*side) > 0);
        let near = near.filter_map(|side| {
            let (inward, depth) = of(side);
            let group = count(side).checked_sub((inward / depth) as usize + 1)?;
            Some((inward, (side, group)))
        });
        near.min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, span)| span)
    })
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

    fn near(at: (f32, f32), lit: Option<Side>) -> Option<Side> {
        side_near(&PANE, at, lit, 1.0)
    }

    fn over(at: (f32, f32), held: Option<Side>) -> Option<Side> {
        side_over(&PANE, at, &Side::ALL, held, None)
    }

    #[test]
    fn near_an_edge_every_drag_splits_on_that_side() {
        for at in [|p| near(p, None), |p| over(p, None)] {
            assert_eq!(at((110.0, 350.0)), Some(Side::Left));
            assert_eq!(at((1090.0, 350.0)), Some(Side::Right));
            assert_eq!(at((600.0, 60.0)), Some(Side::Up));
            assert_eq!(at((600.0, 640.0)), Some(Side::Down));
            assert_eq!(at((99.0, 350.0)), None, "outside");
        }
    }

    #[test]
    fn a_drag_with_a_use_for_the_middle_splits_only_near_an_edge() {
        assert_eq!(near((600.0, 350.0), None), None);
        // 160px in, the most an edge reaches in a large pane, by the zoom.
        assert_eq!(near((259.0, 350.0), None), Some(Side::Left));
        assert_eq!(near((261.0, 350.0), None), None);
        let zoomed = side_near(&PANE, (261.0, 350.0), None, 1.5);
        assert_eq!(zoomed, Some(Side::Left));
        // Lit, it holds a little past that.
        assert_eq!(near((265.0, 350.0), Some(Side::Left)), Some(Side::Left));
        assert_eq!(near((280.0, 350.0), Some(Side::Left)), None);
    }

    #[test]
    fn any_other_splits_wherever_it_is() {
        // The ends of the longer way over the whole breadth, then halves.
        for y in [55.0, 350.0, 645.0] {
            assert_eq!(over((470.0, y), None), Some(Side::Left), "{y}");
            assert_eq!(over((730.0, y), None), Some(Side::Right), "{y}");
        }
        assert_eq!(over((480.0, 340.0), None), Some(Side::Up));
        assert_eq!(over((720.0, 360.0), None), Some(Side::Down));
        let tall = Rect::new(0.0, 0.0, 300.0, 1000.0);
        let at = |p| side_over(&tall, p, &Side::ALL, None, None);
        assert_eq!(at((5.0, 370.0)), Some(Side::Up));
        assert_eq!(at((295.0, 630.0)), Some(Side::Down));
        assert_eq!(at((140.0, 500.0)), Some(Side::Left));
        assert_eq!(at((160.0, 500.0)), Some(Side::Right));
    }

    /// A pane on the right, dragged over the one on the left: next to the
    /// line between them, as anywhere, the lower part is the bottom.
    #[test]
    fn a_pane_moved_has_the_sides_that_change_the_split_over_the_whole_breadth() {
        for x in [105.0, 600.0, 1095.0] {
            assert_eq!(over((x, 270.0), Some(Side::Right)), Some(Side::Up), "{x}");
            assert_eq!(over((x, 430.0), Some(Side::Right)), Some(Side::Down), "{x}");
        }
        assert_eq!(over((1095.0, 350.0), Some(Side::Right)), Some(Side::Right));
        assert_eq!(over((590.0, 350.0), Some(Side::Right)), Some(Side::Left));
        for y in [55.0, 645.0] {
            assert_eq!(over((470.0, y), Some(Side::Down)), Some(Side::Left), "{y}");
        }
        assert_eq!(over((600.0, 645.0), Some(Side::Down)), Some(Side::Down));
    }

    #[test]
    fn a_lit_side_holds_across_its_boundary() {
        let at = |p, lit| side_over(&PANE, p, &Side::ALL, Some(Side::Right), Some(lit));
        // The band at the bottom begins at 425.
        assert_eq!(at((1000.0, 400.0), Side::Down), Some(Side::Down));
        assert_eq!(at((1000.0, 400.0), Side::Right), Some(Side::Right));
        assert_eq!(at((1000.0, 380.0), Side::Down), Some(Side::Right));
        assert_eq!(at((630.0, 350.0), Side::Left), Some(Side::Left));
        assert_eq!(at((700.0, 350.0), Side::Left), Some(Side::Right));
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
        let at = |p, lit| side_over(&PANE, p, &docks, Some(Side::Down), lit);
        assert_eq!(at((110.0, 340.0), None), Some(Side::Up));
        assert_eq!(at((110.0, 360.0), None), Some(Side::Down));
        assert_eq!(at((1000.0, 640.0), None), Some(Side::Right));
        let held = at((110.0, 340.0), Some(Side::Left));
        assert_eq!(held, Some(Side::Up), "nor does it hold from before");
    }

    #[test]
    fn over_itself_a_pane_moves_at_its_ends_and_stays_between_them() {
        let at = |held, p| side_over(&PANE, p, &sides_over_itself(held), Some(held), None);
        for x in [105.0, 600.0, 1095.0] {
            assert_eq!(at(Side::Right, (x, 270.0)), Some(Side::Up), "{x}");
            assert_eq!(at(Side::Right, (x, 350.0)), Some(Side::Right), "{x}");
            assert_eq!(at(Side::Right, (x, 430.0)), Some(Side::Down), "{x}");
        }
        assert_eq!(at(Side::Down, (110.0, 640.0)), Some(Side::Left));
        assert_eq!(at(Side::Down, (600.0, 60.0)), Some(Side::Down));
    }

    fn split(axis: Axis, first: Node<u64>, second: Node<u64>) -> Node<u64> {
        Node::Split {
            axis,
            ratio: 0.5,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    #[test]
    fn an_edge_several_panes_share_offers_them_together() {
        // 1 and 2 side by side above 3.
        let row = split(Axis::Row, Node::Leaf(1), Node::Leaf(2));
        let root = split(Axis::Column, row.clone(), Node::Leaf(3));
        let new = |leaf, side| spans(&root, leaf, (&root, leaf), side);
        assert_eq!(new(1, Side::Left), [vec![1, 2, 3]]);
        assert_eq!(new(1, Side::Up), [vec![1, 2]]);
        assert!(new(1, Side::Right).is_empty(), "inside");
        assert!(new(3, Side::Down).is_empty(), "3 has it to itself");
        assert!(spans(&Node::Leaf(1), 1, (&Node::Leaf(1), 1), Side::Up).is_empty());

        // 2, moved, can have the whole right, over itself and over 3, and
        // the whole left. The top is 1's alone once 2 has left it.
        let rest = split(Axis::Column, Node::Leaf(1), Node::Leaf(3));
        let of = |under, behind, side| spans(&root, under, (&rest, behind), side);
        assert_eq!(of(2, 1, Side::Right), [vec![1, 3]]);
        assert_eq!(of(3, 3, Side::Right), [vec![1, 3]]);
        assert_eq!(of(1, 1, Side::Left), [vec![1, 3]]);
        assert!(of(1, 1, Side::Right).is_empty(), "2 is between");
        assert!(of(1, 1, Side::Up).is_empty());

        // Deeper, the groups grow outwards.
        let deep = split(Axis::Row, root.clone(), Node::Leaf(4));
        let new = |leaf, side| spans(&deep, leaf, (&deep, leaf), side);
        assert_eq!(new(1, Side::Up), [vec![1, 2], vec![1, 2, 3, 4]]);
        assert!(new(4, Side::Right).is_empty());
        // Without 4 the outer one is no wider.
        assert_eq!(spans(&deep, 1, (&root, 1), Side::Up), [vec![1, 2]]);
        // Beside two others, above them both from over itself.
        let three = split(Axis::Row, Node::Leaf(4), row.clone());
        assert_eq!(spans(&three, 4, (&row, 1), Side::Up), [vec![1, 2]]);
    }

    #[test]
    fn the_nearer_the_edge_the_more_it_spans() {
        let two = |side| if side == Side::Right { 2 } else { 0 };
        let at = |x, lit| span_at(&PANE, (x, 600.0), two, lit, 1.0);
        assert_eq!(at(1099.0, None), Some((Side::Right, 1)));
        assert_eq!(at(1030.0, None), Some((Side::Right, 0)));
        assert_eq!(at(970.0, None), None, "beside the pane alone");
        assert_eq!(at(101.0, None), None, "no group there");
        assert_eq!(at(1101.0, None), None, "outside");
        // The lit one holds a little further, either way.
        assert_eq!(at(1030.0, Some((Side::Right, 1))), Some((Side::Right, 1)));
        assert_eq!(at(1040.0, Some((Side::Right, 0))), Some((Side::Right, 0)));
        assert_eq!(at(966.0, Some((Side::Right, 0))), Some((Side::Right, 0)));
        assert_eq!(at(960.0, Some((Side::Right, 0))), None);
        assert_eq!(at(1099.0, Some((Side::Right, 7))), Some((Side::Right, 1)));
        // Where two edges meet, the nearer; a small pane keeps its middle.
        let all = |_| 1;
        let corner = |p| span_at(&PANE, p, all, None, 1.0);
        assert_eq!(corner((1090.0, 620.0)), Some((Side::Right, 0)));
        assert_eq!(corner((1070.0, 645.0)), Some((Side::Down, 0)));
        let small = Rect::new(0.0, 0.0, 100.0, 80.0);
        assert_eq!(span_at(&small, (50.0, 40.0), all, None, 1.0), None);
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
