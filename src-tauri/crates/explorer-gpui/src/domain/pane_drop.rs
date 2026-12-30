//! Dropping a folder or a tab on a pane's edge opens it in a new pane there
//! (#2369), and dropping another pane moves it there (#2466): which side the pointer asks for, the box the new pane will take,
//! and the highlight's motion over it. Pure: `ui::workspace::pane_drop`
//! paints it.

use std::time::{Duration, Instant};

use super::marquee::Rect;
use super::pane_reveal;
use super::pane_tree::{Axis, InLine, Node, Side};

/// What the middle of a pane does with the drag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Middle {
    /// Nothing else takes it: the whole pane splits ([`side_over`]).
    Splits,
    /// It has a meaning of its own (a move into the folder, a window), so
    /// only the edges split ([`side_near`]).
    Keeps(Edge),
}

/// How far in from an edge [`side_near`] still splits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// As a share of the pane, and at most in design px.
    share: f32,
    most: f32,
}

impl Edge {
    /// A tab's: the middle only takes it out of the window.
    pub const TAB: Self = Self {
        share: 0.25,
        most: 160.0,
    };
    /// A folder's: the middle is the list it is most often moved in (#2638).
    pub const FOLDER: Self = Self {
        share: 0.1,
        most: 64.0,
    };

    /// How deep it is in a pane `len` long.
    fn depth(self, len: f32, scale: f32) -> f32 {
        (len * self.share).min(self.most * scale)
    }
}

/// How deep the bands either side of a `place` are in [`side_over`], as a
/// share of the pane.
const BAND: f32 = 0.375;
/// How much further the lit side holds once lit, as a share of the pane and at
/// most in design px, so a hand resting on a boundary does not flip it.
const HOLD: f32 = 0.06;
const HOLD_MOST: f32 = 16.0;

/// What is dragged over the panes: `moved` when it is one of them.
#[derive(Debug, Clone, Copy)]
pub struct Dragged<T> {
    pub moved: Option<T>,
    pub middle: Middle,
}

/// The panes something goes beside.
#[derive(Debug, Clone, PartialEq)]
pub struct Beside<T> {
    /// The pane under the pointer.
    pub under: T,
    /// The one, or the group, it goes beside; the pane being moved itself
    /// where it stays.
    pub panes: Vec<T>,
    /// Which of the groups that share the edge that is ([`spans`]).
    group: Option<usize>,
}

/// Where a release of `dragged` at `at`, over the pane `under` of the layout
/// `root`, puts it, and the box that lights for that. `whole` is the box round
/// panes as they stand, `gap` that between them, and `lit` what is lit there
/// already.
///
/// It is for the nearest edge of the pane, and what lights is under the
/// pointer: the half of the pane on that side as it stands now, whatever room
/// the panes then come to have. The line between the pane being moved and one
/// next to it is no edge, since it would change nothing there; the middle of
/// that one is its place, which the moved one takes, and the middle of the
/// moved one is where it stays.
pub fn place<T: Copy + PartialEq>(
    root: &Node<T>,
    whole: impl Fn(&[T]) -> Option<Rect>,
    dragged: Dragged<T>,
    (under, at): (T, (f32, f32)),
    lit: Option<(Side, &Beside<T>)>,
    (gap, scale): (f32, f32),
) -> Option<(Side, Rect, Beside<T>)> {
    let area = whole(&[under])?;
    let moved = dragged.moved;
    let rest = match moved {
        Some(pane) => root.clone().remove(pane)?,
        None => root.clone(),
    };
    let line = moved.and_then(|pane| InLine::of(root, pane));
    let itself = (line.as_ref()).filter(|_| moved == Some(under));
    let next_to = |panes: &[T]| line.as_ref().and_then(|line| line.next_to(panes));
    // Over itself, it goes beside the others of its line.
    let there = itself.map_or_else(|| vec![under], |line| line.others.clone());
    let edges = |side: &Side| match itself {
        Some(line) => line.is_open(*side),
        None => next_to(&[under]) != Some(*side),
    };
    let sides: Vec<_> = Side::ALL.into_iter().filter(edges).collect();
    let stays = |side: Side| itself.is_some_and(|line| side.axis() == line.axis);
    let middle = match itself {
        Some(_) => {
            let open = sides.iter().copied().find(|side| stays(*side));
            open.or_else(|| Side::ALL.into_iter().find(|side| stays(*side)))
        }
        None => next_to(&[under]).map(Side::opposite),
    };

    let groups = Side::ALL.map(|side| {
        let mut groups = spans(root, under, (&rest, &there), side);
        groups.retain(|group| *group != there && next_to(group) != Some(side));
        (side, groups)
    });
    let on = |side| {
        let mut groups = groups.iter();
        groups.find(|(s, _)| *s == side).map_or(&[][..], |(_, g)| g)
    };
    let lit = lit.filter(|(_, beside)| beside.under == under);
    let lit_group = lit.and_then(|(side, beside)| Some((side, beside.group?)));
    let strips = |side: Side| {
        let len = extent(&area, side);
        let zone = match dragged.middle {
            Middle::Keeps(edge) => edge.depth(len, scale),
            Middle::Splits => len / 2.0,
        };
        (on(side).len(), zone / 2.0)
    };
    let span = span_at(&area, at, &sides, strips, lit_group, scale);
    let (side, panes) = match span {
        Some((side, group)) => (side, on(side)[group].clone()),
        None => {
            let lit = lit.filter(|(_, b)| b.group.is_none()).map(|(side, _)| side);
            let side = match dragged.middle {
                Middle::Keeps(edge) => side_near(&area, at, edge, lit, scale)?,
                Middle::Splits => side_over(&area, at, &sides, middle, lit, scale)?,
            };
            (side, if stays(side) { vec![under] } else { there })
        }
    };
    let rect = if stays(side) && span.is_none() {
        area
    } else if next_to(&panes) == Some(side.opposite()) {
        whole(&panes)?
    } else {
        new_pane(&whole(&sharing(root, &panes, moved))?, side, gap)
    };
    let group = span.map(|(_, group)| group);
    let beside = Beside {
        under,
        panes,
        group,
    };
    Some((side, rect, beside))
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

/// How long `area` is from `side` to the one across from it.
fn extent(area: &Rect, side: Side) -> f32 {
    match side.axis() {
        Axis::Row => area.width(),
        Axis::Column => area.height(),
    }
}

/// How far the lit side holds past its zone, in a pane `len` long.
fn hold(len: f32, scale: f32) -> f32 {
    (len * HOLD).min(HOLD_MOST * scale)
}

/// The side of `area` whose edge a drag at `at` is close to, if any: the
/// nearest, as in [`side_over`]. `lit` is the side already lit there.
fn side_near(
    area: &Rect,
    at: (f32, f32),
    edge: Edge,
    lit: Option<Side>,
    scale: f32,
) -> Option<Side> {
    let side = side_over(area, at, &Side::ALL, None, lit, scale)?;
    let len = extent(area, side);
    let held = if lit == Some(side) {
        hold(len, scale)
    } else {
        0.0
    };
    (share(area, at, side) * len <= edge.depth(len, scale) + held).then_some(side)
}

/// Which of the `sides` of `area` a drag at `at` is for, wherever on it that
/// is: the one with the nearest edge. With a `place`, one of the sides, the
/// middle is for that, and the sides next to it have a band each. `sides` then
/// leaves out the one across from it, the line between a pane that moves and
/// its neighbour: next to it, as anywhere, low on the panes is the bottom.
/// `lit` is the side already lit there.
pub fn side_over(
    area: &Rect,
    at: (f32, f32),
    sides: &[Side],
    place: Option<Side>,
    lit: Option<Side>,
    scale: f32,
) -> Option<Side> {
    if area.is_empty() || !area.contains(at) {
        return None;
    }
    let zone = |at| {
        let of = |side: &Side| share(area, at, *side);
        let nearest = (sides.iter().copied()).min_by(|a, b| of(a).total_cmp(&of(b)))?;
        let in_band = |place: &Side| nearest.axis() != place.axis() && of(&nearest) <= BAND;
        Some(place.filter(|place| !in_band(place)).unwrap_or(nearest))
    };
    // The lit side holds while a little further towards it would still be it.
    let (dx, dy) = (hold(area.width(), scale), hold(area.height(), scale));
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
/// panes there, in design px, where there is room.
const SPAN: f32 = 64.0;
/// How far past its strip a lit one holds, in design px.
const SPAN_HOLD: f32 = 8.0;

/// The nodes from the one of just the panes `of` out to the root, each with
/// whether the one before it is its first half.
fn way_out<'a, T: PartialEq>(node: &'a Node<T>, of: &[T]) -> Option<Vec<(&'a Node<T>, bool)>> {
    if node.leaves().into_iter().eq(of) {
        return Some(vec![(node, true)]);
    }
    let Node::Split { first, second, .. } = node else {
        return None;
    };
    let (mut way, in_first) = match way_out(first, of) {
        Some(way) => (way, true),
        None => (way_out(second, of)?, false),
    };
    way.last_mut()?.1 = in_first;
    way.push((node, true));
    Some(way)
}

/// The nodes the panes `of` are at the `side` edge of, from their own out.
fn along_edge<'a, T: PartialEq>(node: &'a Node<T>, of: &[T], side: Side) -> Vec<&'a Node<T>> {
    let way = way_out(node, of).unwrap_or_default();
    let mut out: Vec<&Node<T>> = Vec::new();
    // Which half of a node the one before it is; the first has none before it.
    let mut in_first = side.before();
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
/// the layout as it is; a pane being moved is not in `rest`, in which `there`
/// stand at the pointer.
fn spans<T: Copy + PartialEq>(
    root: &Node<T>,
    under: T,
    (rest, there): (&Node<T>, &[T]),
    side: Side,
) -> Vec<Vec<T>> {
    let edge = along_edge(root, &[under], side);
    let split = |node: &Node<T>| match node {
        Node::Split { axis, .. } => Some(*axis),
        Node::Leaf(_) => None,
    };
    let further = along_edge(rest, there, side);
    // Whole rows or columns, not a part of one that splits happen to nest.
    let whole_line = |(i, node): &(usize, &&Node<T>)| {
        let outer = further.get(i + 1).and_then(|outer| split(outer));
        split(node).is_some_and(|axis| axis != side.axis() && outer != Some(axis))
    };
    let groups = (further.iter().enumerate()).filter(whole_line);
    let groups = groups.map(|(_, node)| node.panes());
    // It has to be an edge now too, or the strip would be inside.
    let here = edge.last().map_or_else(Vec::new, |node| node.leaves());
    groups
        .filter(|group| group.iter().all(|pane| here.contains(&pane)))
        .collect()
}

/// The panes whose room something put beside `panes` shares with them: them,
/// and `moved` where they are to take its room.
fn sharing<T: Copy + PartialEq>(root: &Node<T>, panes: &[T], moved: Option<T>) -> Vec<T> {
    let leaves = root.leaves();
    let others = leaves.iter().filter(|leaf| Some(***leaf) != moved);
    if others.copied().eq(panes) {
        return leaves.into_iter().copied().collect();
    }
    let of = |node| Some(sharing(node, panes, moved)).filter(|found| !found.is_empty());
    match root {
        Node::Split { first, second, .. } => of(first).or_else(|| of(second)).unwrap_or_default(),
        Node::Leaf(_) => Vec::new(),
    }
}

/// Which strip along the edges of `area` a drag at `at` is in: its side, and
/// which of the groups there, the largest at the very edge. Of a side,
/// `strips` tells how many there are and how deep they may be in all. Where
/// the nearest of the `sides` has none, none. `lit` is the one already lit there.
fn span_at(
    area: &Rect,
    at: (f32, f32),
    sides: &[Side],
    strips: impl Fn(Side) -> (usize, f32),
    lit: Option<(Side, usize)>,
    scale: f32,
) -> Option<(Side, usize)> {
    if area.is_empty() || !area.contains(at) {
        return None;
    }
    // How far in, how many strips there and how deep each is.
    let of = |side: Side| {
        let (count, room) = strips(side);
        let depth = (SPAN * scale).min(room / count as f32);
        (share(area, at, side) * extent(area, side), count, depth)
    };
    let edge = |side: &Side| share(area, at, *side);
    let nearest = (sides.iter().copied()).min_by(|a, b| edge(a).total_cmp(&edge(b)))?;
    let holds = |&(side, group): &(Side, usize)| {
        let (inward, count, depth) = of(side);
        // Never over the whole of the next strip.
        let hold = (SPAN_HOLD * scale).min(depth / 4.0);
        let strip = (count.checked_sub(group + 1)).map(|n| n as f32 * depth);
        edge(&side) <= edge(&nearest) + HOLD
            && strip.is_some_and(|from| (from - hold..from + depth + hold).contains(&inward))
    };
    lit.filter(holds).or_else(|| {
        let (inward, count, depth) = of(nearest);
        let group = count.checked_sub((inward / depth) as usize + 1)?;
        Some((nearest, group))
    })
}

/// The box of a new pane on `side` of `area`: half of it, short of the
/// middle by half the `gap` between split panes.
fn new_pane(area: &Rect, side: Side, gap: f32) -> Rect {
    let mut half = *area;
    let middle = (
        area.left + area.width() / 2.0,
        area.top + area.height() / 2.0,
    );
    match side {
        Side::Left => half.right = middle.0 - gap / 2.0,
        Side::Right => half.left = middle.0 + gap / 2.0,
        Side::Up => half.bottom = middle.1 - gap / 2.0,
        Side::Down => half.top = middle.1 + gap / 2.0,
    }
    half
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
        side_near(&PANE, at, Edge::TAB, lit, 1.0)
    }

    fn over(at: (f32, f32), lit: Option<Side>) -> Option<Side> {
        side_over(&PANE, at, &Side::ALL, None, lit, 1.0)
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
        let zoomed = side_near(&PANE, (261.0, 350.0), Edge::TAB, None, 1.5);
        assert_eq!(zoomed, Some(Side::Left));
        // Lit, it holds a little past that.
        assert_eq!(near((265.0, 350.0), Some(Side::Left)), Some(Side::Left));
        assert_eq!(near((280.0, 350.0), Some(Side::Left)), None);
    }

    /// #2638: a folder moved about in its own list keeps clear of the split:
    /// only 64px of a large pane, and a tenth of a small one, are for it.
    #[test]
    fn a_folder_splits_closer_to_the_edge_than_a_tab() {
        let folder = |at, scale| side_near(&PANE, at, Edge::FOLDER, None, scale);
        assert_eq!(folder((163.0, 350.0), 1.0), Some(Side::Left));
        assert_eq!(folder((165.0, 350.0), 1.0), None);
        assert_eq!(folder((165.0, 350.0), 1.5), Some(Side::Left));
        // 600px tall: a tenth is 60.
        assert_eq!(folder((600.0, 109.0), 1.0), Some(Side::Up));
        assert_eq!(folder((600.0, 111.0), 1.0), None);
        assert_eq!(near((600.0, 111.0), None), Some(Side::Up), "a tab");
    }

    #[test]
    fn any_other_splits_on_the_side_of_the_nearest_edge() {
        // By its share of the pane, so the zones meet in the middle.
        assert_eq!(over((150.0, 200.0), None), Some(Side::Left));
        assert_eq!(over((1050.0, 200.0), None), Some(Side::Right));
        assert_eq!(over((400.0, 630.0), None), Some(Side::Down));
        assert_eq!(over((400.0, 70.0), None), Some(Side::Up));
        assert_eq!(over((590.0, 330.0), None), Some(Side::Up));
        assert_eq!(over((560.0, 350.0), None), Some(Side::Left));
    }

    /// A pane from the left, dragged over the one on the right: that one is a
    /// place, and its left edge the line between them.
    #[test]
    fn next_to_the_line_between_two_panes_low_is_the_bottom() {
        let sides = [Side::Right, Side::Up, Side::Down];
        let at = |p| side_over(&PANE, p, &sides, Some(Side::Right), None, 1.0);
        for x in [101.0, 400.0, 700.0] {
            assert_eq!(at((x, 270.0)), Some(Side::Up), "{x}");
            assert_eq!(at((x, 350.0)), Some(Side::Right), "{x}");
            assert_eq!(at((x, 430.0)), Some(Side::Down), "{x}");
        }
        // The far edge is one, nearer there than the bottom.
        assert_eq!(at((1090.0, 550.0)), Some(Side::Right));
        assert_eq!(at((1090.0, 648.0)), Some(Side::Down));
    }

    #[test]
    fn a_lit_side_holds_across_its_boundary() {
        let sides = [Side::Right, Side::Up, Side::Down];
        let at = |p, lit| side_over(&PANE, p, &sides, Some(Side::Right), Some(lit), 1.0);
        // The band at the bottom begins at 425.
        assert_eq!(at((400.0, 412.0), Side::Down), Some(Side::Down));
        assert_eq!(at((400.0, 412.0), Side::Right), Some(Side::Right));
        assert_eq!(at((400.0, 400.0), Side::Down), Some(Side::Right));
        let at = |p, lit| side_over(&PANE, p, &Side::ALL, None, Some(lit), 1.0);
        assert_eq!(at((612.0, 350.0), Side::Left), Some(Side::Left));
        assert_eq!(at((630.0, 350.0), Side::Left), Some(Side::Right));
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
        let at = |p, lit| side_over(&PANE, p, &docks, None, lit, 1.0);
        assert_eq!(at((110.0, 340.0), None), Some(Side::Up));
        assert_eq!(at((110.0, 360.0), None), Some(Side::Down));
        assert_eq!(at((1000.0, 500.0), None), Some(Side::Right));
        let held = at((110.0, 340.0), Some(Side::Left));
        assert_eq!(held, Some(Side::Up), "nor does it hold from before");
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
        let new = |leaf, side| spans(&root, leaf, (&root, &[leaf]), side);
        assert_eq!(new(1, Side::Left), [vec![1, 2, 3]]);
        assert_eq!(new(1, Side::Up), [vec![1, 2]]);
        assert!(new(1, Side::Right).is_empty(), "inside");
        assert!(new(3, Side::Down).is_empty(), "3 has it to itself");
        assert!(spans(&Node::Leaf(1), 1, (&Node::Leaf(1), &[1]), Side::Up).is_empty());

        // 2, moved, can have the whole right, over itself and over 3, and
        // the whole left. The top is 1's alone once 2 has left it.
        let rest = split(Axis::Column, Node::Leaf(1), Node::Leaf(3));
        let of = |under, behind, side| spans(&root, under, (&rest, &[behind]), side);
        assert_eq!(of(2, 1, Side::Right), [vec![1, 3]]);
        assert_eq!(of(3, 3, Side::Right), [vec![1, 3]]);
        assert_eq!(of(1, 1, Side::Left), [vec![1, 3]]);
        assert!(of(1, 1, Side::Right).is_empty(), "2 is between");
        assert!(of(1, 1, Side::Up).is_empty());

        // Deeper, the groups grow outwards.
        let deep = split(Axis::Row, root.clone(), Node::Leaf(4));
        let new = |leaf, side| spans(&deep, leaf, (&deep, &[leaf]), side);
        assert_eq!(new(1, Side::Up), [vec![1, 2], vec![1, 2, 3, 4]]);
        assert!(new(4, Side::Right).is_empty());
        // Without 4 the outer one is no wider.
        assert_eq!(spans(&deep, 1, (&root, &[1]), Side::Up), [vec![1, 2]]);
        // Beside two others, above them both from over itself.
        let three = split(Axis::Row, Node::Leaf(4), row.clone());
        assert_eq!(spans(&three, 4, (&row, &[1, 2]), Side::Up), [vec![1, 2]]);
    }

    #[test]
    fn what_a_moved_pane_goes_beside_shares_the_room_it_leaves_them() {
        // 1 and 2 side by side above 3.
        let row = split(Axis::Row, Node::Leaf(1), Node::Leaf(2));
        let root = split(Axis::Column, row, Node::Leaf(3));
        let of = |panes: &[u64], moved| sharing(&root, panes, Some(moved));
        assert_eq!(of(&[1], 2), [1, 2], "its neighbour");
        assert_eq!(of(&[3], 2), [3], "not that of another");
        assert_eq!(of(&[1], 3), [1], "nor that of one of several");
        assert_eq!(of(&[1, 2], 3), [1, 2, 3], "of them all");
        assert_eq!(of(&[1, 3], 2), [1, 2, 3], "from between them");
        assert_eq!(sharing(&root, &[1, 2], None), [1, 2], "nothing leaves");
        assert!(of(&[7], 2).is_empty());
    }

    /// Every way to lay `n` panes out, numbered in their order, the splits at
    /// `ratio` or halves by turns.
    fn layouts(n: u64, ratio: f32) -> Vec<Node<u64>> {
        fn of(from: u64, to: u64, ratio: f32) -> Vec<Node<u64>> {
            if to - from == 1 {
                return vec![Node::Leaf(from)];
            }
            let mut out = Vec::new();
            for middle in from + 1..to {
                for first in of(from, middle, 1.0 - ratio) {
                    for second in of(middle, to, 0.5) {
                        for axis in [Axis::Row, Axis::Column] {
                            out.push(Node::Split {
                                axis,
                                ratio,
                                first: Box::new(first.clone()),
                                second: Box::new(second.clone()),
                            });
                        }
                    }
                }
            }
            out
        }
        of(1, n + 1, ratio)
    }

    fn box_of(root: &Node<u64>, panes: &[u64]) -> Option<Rect> {
        let rects = root.rects().into_iter();
        let of = rects.filter(|(pane, ..)| panes.contains(pane));
        of.map(|(_, x, y, w, h)| {
            let (x, y) = (PANE.left + x * PANE.width(), PANE.top + y * PANE.height());
            Rect::new(x, y, x + w * PANE.width(), y + h * PANE.height())
        })
        .reduce(|a, b| a.union(&b))
    }

    /// How the panes look, but for their sizes: rows and columns in brackets.
    fn look(node: &Node<u64>) -> String {
        fn line(node: &Node<u64>, axis: Axis) -> String {
            match node {
                Node::Split {
                    axis: own,
                    first,
                    second,
                    ..
                } if *own == axis => format!("{} {}", line(first, axis), line(second, axis)),
                other => look(other),
            }
        }
        match node {
            Node::Leaf(pane) => pane.to_string(),
            Node::Split { axis, .. } if *axis == Axis::Row => format!("[{}]", line(node, *axis)),
            Node::Split { axis, .. } => format!("({})", line(node, *axis)),
        }
    }

    fn drop_at(
        root: &Node<u64>,
        moved: Option<u64>,
        under: u64,
        at: (f32, f32),
    ) -> Option<(Side, Rect, Beside<u64>)> {
        let dragged = Dragged {
            moved,
            middle: Middle::Splits,
        };
        let whole = |panes: &[u64]| box_of(root, panes);
        place(root, whole, dragged, (under, at), None, (0.0, 1.0))
    }

    /// Points over `area`, by their share of it, none on a line between zones.
    fn over_all_of(area: Rect) -> impl Iterator<Item = (f32, f32)> {
        let shares = [0.01, 0.08, 0.21, 0.34, 0.47, 0.59, 0.72, 0.85, 0.97];
        shares.into_iter().flat_map(move |x| {
            let down = shares.into_iter().map(|y| y + 0.006);
            down.map(move |y| (area.left + x * area.width(), area.top + y * area.height()))
        })
    }

    /// In every layout of up to four panes, whichever is dragged and wherever it is.
    #[test]
    fn every_drop_is_where_the_pointer_says() {
        let all = (2..=4).flat_map(|n| [0.5, 0.3].into_iter().flat_map(move |r| layouts(n, r)));
        let mut seen = 0;
        for root in all {
            let panes = root.panes();
            let cases = panes.iter().flat_map(|under| {
                let moved = panes.iter().map(|pane| Some(*pane)).chain([None]);
                moved.map(move |moved| (*under, moved))
            });
            for (under, moved) in cases {
                let area = box_of(&root, &[under]).unwrap();
                for at in over_all_of(area) {
                    let case = format!("{moved:?} over {under} at {at:?} in {}", look(&root));
                    let (side, lit, beside) = drop_at(&root, moved, under, at).expect(&case);
                    seen += 1;
                    assert!(lit.contains(at), "{case}: {lit:?} is under the pointer");
                    let after = match moved {
                        Some(pane) => root.moved(pane, &beside.panes, side),
                        None => {
                            let mut after = root.clone();
                            let done = after.wrap(&beside.panes, Node::Leaf(9), side, 0.5);
                            done.then_some(after)
                        }
                    };
                    let Some(after) = after else {
                        assert_eq!(moved, Some(under), "{case}: only itself can stay");
                        assert_eq!(lit, area, "{case}: its own box");
                        continue;
                    };
                    assert_ne!(look(&after), look(&root), "{case}: it would change nothing");
                    // It lands on that side of all it is put beside.
                    let new = box_of(&after, &[moved.unwrap_or(9)]).unwrap();
                    let old = box_of(&after, &beside.panes).unwrap();
                    let beyond = match side {
                        Side::Left => old.left - new.right,
                        Side::Right => new.left - old.right,
                        Side::Up => old.top - new.bottom,
                        Side::Down => new.top - old.bottom,
                    };
                    assert!(beyond > -0.1, "{case}: {side:?} of {:?}", beside.panes);
                    // Exactly where it was lit, unless its old room goes to others.
                    let next_to = |pane| InLine::of(&root, pane).unwrap().next_to(&beside.panes);
                    let swaps = moved.and_then(next_to) == Some(side.opposite());
                    let shared = sharing(&root, &beside.panes, moved).len() > beside.panes.len();
                    if moved.is_none() || swaps || shared {
                        let off = [
                            new.left - lit.left,
                            new.top - lit.top,
                            new.right - lit.right,
                            new.bottom - lit.bottom,
                        ];
                        let same = off.iter().all(|off| off.abs() < 0.1);
                        assert!(same, "{case}: lit {lit:?}, lands {new:?}");
                    }

                    // And it is for the nearest edge, but for one that would
                    // change nothing, or a middle that has a use.
                    let nearer = |other: &Side| share(&area, at, *other) < share(&area, at, side);
                    for other in Side::ALL.into_iter().filter(nearer) {
                        let own = share(&area, at, side);
                        let same = moved.is_some_and(|pane| {
                            let after = root.moved(pane, &[under], other);
                            pane == under || after.is_none_or(|after| look(&after) == look(&root))
                        });
                        let middle = own > BAND || share(&area, at, other) > BAND;
                        assert!(same || middle, "{case}: {side:?}, but {other:?} is nearer");
                    }
                }
            }
        }
        assert!(seen > 50_000, "{seen}");
    }

    /// Left is as right and up as down, down to the groups at the edges.
    #[test]
    fn a_mirrored_layout_offers_the_mirrored_places() {
        fn mirrored(node: &Node<u64>) -> Node<u64> {
            match node {
                Node::Leaf(pane) => Node::Leaf(*pane),
                Node::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => Node::Split {
                    axis: *axis,
                    ratio: 1.0 - ratio,
                    first: Box::new(mirrored(second)),
                    second: Box::new(mirrored(first)),
                },
            }
        }
        for root in (2..=4).flat_map(|n| layouts(n, 0.3)) {
            let turned = mirrored(&root);
            for under in root.panes() {
                for moved in root.panes().into_iter().map(Some).chain([None]) {
                    for at in over_all_of(box_of(&root, &[under]).unwrap()) {
                        let across = (PANE.left + PANE.right - at.0, PANE.top + PANE.bottom - at.1);
                        let of = |root: &Node<u64>, at| {
                            let (side, _, mut beside) = drop_at(root, moved, under, at).unwrap();
                            beside.panes.sort();
                            // Over itself in the middle of a line, either will do.
                            let stays = beside.panes == [under] && moved == Some(under);
                            ((!stays).then_some(side), beside.panes)
                        };
                        let (side, panes) = of(&root, at);
                        let case = format!("{moved:?} over {under} at {at:?} in {}", look(&root));
                        let same = (side.map(Side::opposite), panes);
                        assert_eq!(of(&turned, across), same, "{case}");
                    }
                }
            }
        }
    }

    /// A folder or a tab has the edge of a pane for that pane alone too, however
    /// small it is and however many groups share that edge.
    #[test]
    fn beside_one_pane_is_in_reach_past_the_strips() {
        for root in (2..=4).flat_map(|n| layouts(n, 0.3)) {
            for under in root.panes() {
                let area = box_of(&root, &[under]).unwrap();
                for middle in [
                    Middle::Keeps(Edge::TAB),
                    Middle::Keeps(Edge::FOLDER),
                    Middle::Splits,
                ] {
                    for side in Side::ALL {
                        let dragged = Dragged {
                            moved: None,
                            middle,
                        };
                        let whole = |panes: &[u64]| box_of(&root, panes);
                        let mut lit: Option<(Side, Beside<u64>)> = None;
                        // From the edge in, as a hand moves.
                        let mut alone = 0.0;
                        for inward in 0..200 {
                            let inward = inward as f32;
                            let centre = (
                                (area.left + area.right) / 2.0,
                                (area.top + area.bottom) / 2.0,
                            );
                            let at = match side {
                                Side::Left => (area.left + inward, centre.1),
                                Side::Right => (area.right - inward, centre.1),
                                Side::Up => (centre.0, area.top + inward),
                                Side::Down => (centre.0, area.bottom - inward),
                            };
                            let was = lit.as_ref().map(|(side, beside)| (*side, beside));
                            let now = place(&root, whole, dragged, (under, at), was, (0.0, 1.0));
                            let on_it = |(s, _, b): &(Side, Rect, Beside<u64>)| {
                                *s == side && b.panes == [under]
                            };
                            alone += if now.as_ref().is_some_and(on_it) {
                                1.0
                            } else {
                                0.0
                            };
                            lit = now.map(|(side, _, beside)| (side, beside));
                        }
                        let least = (extent(&area, side) * 0.08).min(16.0);
                        let case = format!("{middle:?} {side:?} of {under} in {}", look(&root));
                        assert!(alone >= least, "{case}: {alone} of at least {least}");
                    }
                }
            }
        }
    }

    #[test]
    fn next_to_the_pane_being_moved_low_on_a_pane_is_the_bottom() {
        let row = split(Axis::Row, Node::Leaf(1), Node::Leaf(2));
        for (under, x) in [(1, 595.0), (2, 605.0)] {
            let side = |y| drop_at(&row, Some(1), under, (x, y)).unwrap().0;
            assert_eq!(side(450.0), Side::Down, "over {under}");
            assert_eq!(side(250.0), Side::Up, "over {under}");
        }
    }

    /// What is offered goes by what is seen, not by how the splits are nested.
    #[test]
    fn three_in_a_row_are_the_same_however_they_are_split() {
        let row = |ratio, first, second| Node::Split {
            axis: Axis::Row,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        };
        let leaf = Node::Leaf::<u64>;
        let left = row(2.0 / 3.0, row(0.5, leaf(1), leaf(2)), leaf(3));
        let right = row(1.0 / 3.0, leaf(1), row(0.5, leaf(2), leaf(3)));
        for under in 1..=3 {
            for moved in [None, Some(1), Some(2), Some(3)] {
                for at in over_all_of(box_of(&left, &[under]).unwrap()) {
                    let of = |root| {
                        let (side, _, beside) = drop_at(root, moved, under, at).unwrap();
                        (side, beside.panes)
                    };
                    assert_eq!(of(&left), of(&right), "{moved:?} over {under} at {at:?}");
                }
            }
        }
    }

    #[test]
    fn the_nearer_the_edge_the_more_it_spans() {
        let two = |side| (if side == Side::Right { 2 } else { 0 }, 250.0);
        let at = |x, lit| span_at(&PANE, (x, 500.0), &Side::ALL, two, lit, 1.0);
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
        // An edge with no group is nearer, unless it is not one of the sides.
        let low = |sides: &[Side], lit| span_at(&PANE, (1070.0, 645.0), sides, two, lit, 1.0);
        assert_eq!(low(&Side::ALL, None), None);
        assert_eq!(low(&[Side::Right, Side::Up], None), Some((Side::Right, 1)));
        let far = span_at(
            &PANE,
            (1037.0, 649.0),
            &Side::ALL,
            two,
            Some((Side::Right, 1)),
            1.0,
        );
        assert_eq!(far, None, "nor does it hold there");
        // Where two edges meet, the nearer; a small pane keeps its middle.
        let all = |_| (1, 20.0);
        let corner = |p| span_at(&PANE, p, &Side::ALL, all, None, 1.0);
        assert_eq!(corner((1090.0, 620.0)), Some((Side::Right, 0)));
        assert_eq!(corner((1070.0, 645.0)), Some((Side::Down, 0)));
        let small = Rect::new(0.0, 0.0, 100.0, 80.0);
        assert_eq!(
            span_at(&small, (50.0, 40.0), &Side::ALL, all, None, 1.0),
            None
        );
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
