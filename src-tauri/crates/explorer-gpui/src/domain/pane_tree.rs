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
