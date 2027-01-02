//! The binary split tree a tab's panes lie in (`pane-layout.ts`): live tabs
//! hold pane ids in its leaves (`model::workspace`), saved ones folders
//! (`domain::window_session`).

use serde::{Deserialize, Serialize};

pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// Children side by side.
    Row,
    /// Children stacked.
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];

    pub(crate) fn axis(self) -> Axis {
        match self {
            Side::Left | Side::Right => Axis::Row,
            Side::Up | Side::Down => Axis::Column,
        }
    }

    pub(crate) fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Up => Side::Down,
            Side::Down => Side::Up,
        }
    }

    /// Whether the new pane goes before the existing one.
    pub(crate) fn before(self) -> bool {
        matches!(self, Side::Left | Side::Up)
    }
}

/// A leaf, or a split of two trees with the first one's share of the room.
/// The serialized form is `gpui-state.json`'s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Node<T> {
    Leaf(T),
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Node<T>>,
        second: Box<Node<T>>,
    },
}

impl<T> Node<T> {
    /// Whether one pane alone runs along this node's whole edge facing a
    /// divider on `axis`: its far edge when `far` (the node is before the
    /// divider), else its near one.
    pub fn unbroken_edge(&self, axis: Axis, far: bool) -> bool {
        match self {
            Node::Leaf(_) => true,
            Node::Split {
                axis: own,
                first,
                second,
                ..
            } => {
                let facing = if far { second } else { first };
                *own == axis && facing.unbroken_edge(axis, far)
            }
        }
    }

    /// The leaves in visual order.
    pub fn leaves(&self) -> Vec<&T> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a T>) {
        match self {
            Node::Leaf(leaf) => out.push(leaf),
            Node::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    /// What stands in a line along `axis` here, however it is nested.
    fn line(&self, axis: Axis) -> Vec<&Node<T>> {
        match self {
            Node::Split {
                axis: own,
                first,
                second,
                ..
            } if *own == axis => {
                let mut line = first.line(axis);
                line.extend(second.line(axis));
                line
            }
            _ => vec![self],
        }
    }

    /// The same tree with `f` of each leaf, called in visual order.
    pub fn map<U>(self, f: &mut impl FnMut(T) -> U) -> Node<U> {
        match self {
            Node::Leaf(leaf) => Node::Leaf(f(leaf)),
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => Node::Split {
                axis,
                ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
                first: Box::new(first.map(f)),
                second: Box::new(second.map(f)),
            },
        }
    }
}

impl<T: Copy + PartialEq> Node<T> {
    pub fn panes(&self) -> Vec<T> {
        self.leaves().into_iter().copied().collect()
    }

    pub(crate) fn contains(&self, pane: T) -> bool {
        match self {
            Node::Leaf(id) => *id == pane,
            Node::Split { first, second, .. } => first.contains(pane) || second.contains(pane),
        }
    }

    /// Removes `pane`, promoting its sibling. `None` when the tree becomes empty.
    pub fn remove(self, pane: T) -> Option<Node<T>> {
        match self {
            Node::Leaf(id) if id == pane => None,
            leaf @ Node::Leaf(_) => Some(leaf),
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => match (first.remove(pane), second.remove(pane)) {
                (Some(a), Some(b)) => Some(Node::Split {
                    axis,
                    ratio,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }

    /// This tree with `pane` taken out and put on `side` of the panes
    /// `beside`, all together. Across those next to it in its row or column,
    /// the two change places, each with the other's room. `None` when one is
    /// not in it, or `pane` is there already.
    pub fn moved(&self, pane: T, beside: &[T], side: Side) -> Option<Node<T>> {
        let (sibling, at, _) = self.sibling_context(pane)?;
        if beside.is_empty() || (sibling == beside && at == side) {
            return None;
        }
        let next_to = InLine::of(self, pane).and_then(|line| line.next_to(beside));
        if next_to == Some(side.opposite()) {
            let node = self.of_just(beside)?;
            return Some(self.with_changed_places(&Node::Leaf(pane), node));
        }
        let mut root = self.clone().remove(pane)?;
        (root.wrap(beside, Node::Leaf(pane), side, 0.5)).then_some(root)
    }

    /// The subtree of just the panes `of`.
    fn of_just(&self, of: &[T]) -> Option<&Node<T>> {
        if self.leaves().into_iter().eq(of) {
            return Some(self);
        }
        match self {
            Node::Leaf(_) => None,
            Node::Split { first, second, .. } => first.of_just(of).or_else(|| second.of_just(of)),
        }
    }

    /// This tree with the subtrees `a` and `b` in each other's place.
    fn with_changed_places(&self, a: &Node<T>, b: &Node<T>) -> Node<T> {
        match self {
            node if node == a => b.clone(),
            node if node == b => a.clone(),
            Node::Leaf(leaf) => Node::Leaf(*leaf),
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => Node::Split {
                axis: *axis,
                ratio: *ratio,
                first: Box::new(first.with_changed_places(a, b)),
                second: Box::new(second.with_changed_places(a, b)),
            },
        }
    }

    /// Where `pane` sits relative to its sibling (`leafSiblingContext`, #229):
    /// the sibling subtree's leaves, the side `pane` occupied, and the split's
    /// ratio. `None` when `pane` is the root or absent.
    pub fn sibling_context(&self, pane: T) -> Option<(Vec<T>, Side, f32)> {
        match self {
            Node::Leaf(_) => None,
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first_hit = matches!(first.as_ref(), Node::Leaf(id) if *id == pane);
                let second_hit = matches!(second.as_ref(), Node::Leaf(id) if *id == pane);
                if first_hit || second_hit {
                    let sibling = if first_hit { second } else { first };
                    let side = match (axis, first_hit) {
                        (Axis::Row, true) => Side::Left,
                        (Axis::Row, false) => Side::Right,
                        (Axis::Column, true) => Side::Up,
                        (Axis::Column, false) => Side::Down,
                    };
                    return Some((sibling.panes(), side, *ratio));
                }
                first
                    .sibling_context(pane)
                    .or_else(|| second.sibling_context(pane))
            }
        }
    }

    /// Wraps the smallest subtree containing all surviving `sibling_leaves`
    /// with `new_pane` on `side` at `ratio` (#229). Returns `false` if none of
    /// `sibling_leaves` survive in this tree.
    pub(crate) fn reinsert_against(
        &mut self,
        sibling_leaves: &[T],
        new_pane: T,
        side: Side,
        ratio: f32,
    ) -> bool {
        let surviving: Vec<T> = sibling_leaves
            .iter()
            .copied()
            .filter(|id| self.contains(*id))
            .collect();
        if surviving.is_empty() {
            return false;
        }
        self.wrap(&surviving, Node::Leaf(new_pane), side, ratio)
    }

    fn contains_all(&self, leaves: &[T]) -> bool {
        leaves.iter().all(|id| self.contains(*id))
    }

    /// Splits the smallest tree with all of `leaves`, `new` on `side` of it.
    /// False when one of them is not in this tree.
    pub(crate) fn wrap(&mut self, leaves: &[T], new: Node<T>, side: Side, ratio: f32) -> bool {
        if leaves.is_empty() || !self.contains_all(leaves) {
            return false;
        }
        if let Node::Split { first, second, .. } = self {
            if first.contains_all(leaves) {
                return first.wrap(leaves, new, side, ratio);
            }
            if second.contains_all(leaves) {
                return second.wrap(leaves, new, side, ratio);
            }
        }
        let existing = std::mem::replace(self, Node::Leaf(leaves[0]));
        let (first, second) = match side.before() {
            true => (new, existing),
            false => (existing, new),
        };
        *self = Node::Split {
            axis: side.axis(),
            ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
            first: Box::new(first),
            second: Box::new(second),
        };
        true
    }

    /// Unit-square rectangles `(pane, x, y, w, h)` for directional focus.
    pub fn rects(&self) -> Vec<(T, f32, f32, f32, f32)> {
        let mut out = Vec::new();
        self.layout(0.0, 0.0, 1.0, 1.0, &mut out);
        out
    }

    fn layout(&self, x: f32, y: f32, w: f32, h: f32, out: &mut Vec<(T, f32, f32, f32, f32)>) {
        match self {
            Node::Leaf(id) => out.push((*id, x, y, w, h)),
            Node::Split {
                axis: Axis::Row,
                ratio,
                first,
                second,
            } => {
                first.layout(x, y, w * ratio, h, out);
                second.layout(x + w * ratio, y, w * (1.0 - ratio), h, out);
            }
            Node::Split {
                axis: Axis::Column,
                ratio,
                first,
                second,
            } => {
                first.layout(x, y, w, h * ratio, out);
                second.layout(x, y + h * ratio, w, h * (1.0 - ratio), out);
            }
        }
    }
}

/// A pane in the row or column it is in, however the splits that make that up
/// are nested: `(1|2)|3` and `1|(2|3)` look the same.
#[derive(Debug, Clone, PartialEq)]
pub struct InLine<T> {
    pub axis: Axis,
    /// The panes next to it on either side, if any: one, or several that are
    /// split the other way.
    before: Option<Vec<T>>,
    after: Option<Vec<T>>,
    /// All the others of the line.
    pub others: Vec<T>,
}

impl<T: Copy + PartialEq> InLine<T> {
    pub fn of(root: &Node<T>, pane: T) -> Option<InLine<T>> {
        let Node::Split { axis, .. } = root else {
            return None;
        };
        let line = root.line(*axis);
        let Some(at) = (line.iter()).position(|n| matches!(n, Node::Leaf(l) if *l == pane)) else {
            return line.into_iter().find_map(|node| Self::of(node, pane));
        };
        let next = |i: usize| line.get(i).map(|node| node.panes());
        let others = root.panes().into_iter().filter(|other| *other != pane);
        Some(InLine {
            axis: *axis,
            before: at.checked_sub(1).and_then(next),
            after: next(at + 1),
            others: others.collect(),
        })
    }

    /// Its sides on which nothing of the line is next to it.
    pub fn is_open(&self, side: Side) -> bool {
        side.axis() != self.axis
            || match side.before() {
                true => self.before.is_none(),
                false => self.after.is_none(),
            }
    }

    /// The side of `panes` it is next to, when they are all there is there.
    pub fn next_to(&self, panes: &[T]) -> Option<Side> {
        let (first, last) = match self.axis {
            Axis::Row => (Side::Left, Side::Right),
            Axis::Column => (Side::Up, Side::Down),
        };
        let is = |next: &Option<Vec<T>>| next.as_deref() == Some(panes);
        (is(&self.before).then_some(last)).or_else(|| is(&self.after).then_some(first))
    }
}
