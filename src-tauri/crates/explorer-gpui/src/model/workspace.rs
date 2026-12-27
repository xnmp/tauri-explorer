//! Window topology: tabs, each a binary split tree of panes
//! (`pane-layout.ts`, `window-tabs.svelte.ts`). Panes are opaque ids here;
//! the view layer owns their state.

use crate::domain::pane_tree;
pub use crate::domain::pane_tree::{Axis, Side};
use crate::domain::pane_tree::{MAX_RATIO, MIN_RATIO};

pub type PaneId = u64;
/// A live tab's layout.
pub type Node = pane_tree::Node<PaneId>;

impl Node {
    pub fn panes(&self) -> Vec<PaneId> {
        self.leaves().into_iter().copied().collect()
    }

    pub(crate) fn contains(&self, pane: PaneId) -> bool {
        match self {
            Node::Leaf(id) => *id == pane,
            Node::Split { first, second, .. } => first.contains(pane) || second.contains(pane),
        }
    }

    fn split_leaf(&mut self, target: PaneId, new: &Node, side: Side) -> bool {
        match self {
            Node::Leaf(id) if *id == target => {
                let (first, second) = if side.before() {
                    (new.clone(), Node::Leaf(target))
                } else {
                    (Node::Leaf(target), new.clone())
                };
                *self = Node::Split {
                    axis: side.axis(),
                    ratio: 0.5,
                    first: Box::new(first),
                    second: Box::new(second),
                };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { first, second, .. } => {
                first.split_leaf(target, new, side) || second.split_leaf(target, new, side)
            }
        }
    }

    /// Removes `pane`, promoting its sibling. `None` when the tree becomes empty.
    pub fn remove(self, pane: PaneId) -> Option<Node> {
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

    /// This tree with `pane` taken out and put on `side` of `target`. `None`
    /// when either is not in it, or `pane` already has that half beside
    /// `target` alone.
    pub fn moved(&self, pane: PaneId, target: PaneId, side: Side) -> Option<Node> {
        let (sibling, at, _) = self.sibling_context(pane)?;
        if sibling == [target] && at == side {
            return None;
        }
        let mut root = self.clone().remove(pane)?;
        (root.split_leaf(target, &Node::Leaf(pane), side)).then_some(root)
    }

    /// Where `pane` sits relative to its sibling (`leafSiblingContext`, #229):
    /// the sibling subtree's leaves, the side `pane` occupied, and the split's
    /// ratio. `None` when `pane` is the root or absent.
    pub fn sibling_context(&self, pane: PaneId) -> Option<(Vec<PaneId>, Side, f32)> {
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
    fn reinsert_against(
        &mut self,
        sibling_leaves: &[PaneId],
        new_pane: PaneId,
        side: Side,
        ratio: f32,
    ) -> bool {
        let surviving: Vec<PaneId> = sibling_leaves
            .iter()
            .copied()
            .filter(|id| self.contains(*id))
            .collect();
        if surviving.is_empty() {
            return false;
        }
        self.wrap_minimal(&surviving, new_pane, side, ratio)
    }

    fn contains_all(&self, leaves: &[PaneId]) -> bool {
        leaves.iter().all(|id| self.contains(*id))
    }

    fn wrap_minimal(
        &mut self,
        target_leaves: &[PaneId],
        new_pane: PaneId,
        side: Side,
        ratio: f32,
    ) -> bool {
        if !self.contains_all(target_leaves) {
            return false;
        }
        if let Node::Split { first, second, .. } = self {
            if first.contains_all(target_leaves) {
                return first.wrap_minimal(target_leaves, new_pane, side, ratio);
            }
            if second.contains_all(target_leaves) {
                return second.wrap_minimal(target_leaves, new_pane, side, ratio);
            }
        }
        let existing = std::mem::replace(self, Node::Leaf(0));
        let (first, second) = if side.before() {
            (Node::Leaf(new_pane), existing)
        } else {
            (existing, Node::Leaf(new_pane))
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
    pub fn rects(&self) -> Vec<(PaneId, f32, f32, f32, f32)> {
        let mut out = Vec::new();
        self.layout(0.0, 0.0, 1.0, 1.0, &mut out);
        out
    }

    fn layout(&self, x: f32, y: f32, w: f32, h: f32, out: &mut Vec<(PaneId, f32, f32, f32, f32)>) {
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

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: u64,
    pub root: Node,
    pub active: PaneId,
    /// The name a split tab was renamed to (`renameTab`, #228); shown only
    /// while the tab has two or more panes.
    pub name: Option<String>,
}

impl Tab {
    pub fn panes(&self) -> Vec<PaneId> {
        self.root.panes()
    }
}

/// What a close removed; the caller drops those panes' state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closed {
    Panes(Vec<PaneId>),
    /// The last tab closed: the window should close.
    Window(Vec<PaneId>),
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    tabs: Vec<Tab>,
    active: usize,
    next_tab_id: u64,
}

impl Workspace {
    pub fn new(first_pane: PaneId) -> Self {
        Self {
            tabs: vec![Tab {
                id: 1,
                root: Node::Leaf(first_pane),
                active: first_pane,
                name: None,
            }],
            active: 0,
            next_tab_id: 2,
        }
    }

    /// Builds a workspace from restored `(root, active_pane)` tabs.
    /// Panics if `tabs` is empty.
    pub fn from_tabs(tabs: Vec<(Node, PaneId)>, active: usize) -> Self {
        assert!(!tabs.is_empty(), "workspace requires at least one tab");
        let built: Vec<Tab> = tabs
            .into_iter()
            .enumerate()
            .map(|(i, (root, pane))| Tab {
                id: i as u64 + 1,
                root,
                active: pane,
                name: None,
            })
            .collect();
        let next_tab_id = built.len() as u64 + 1;
        let active = active.min(built.len() - 1);
        Self {
            tabs: built,
            active,
            next_tab_id,
        }
    }

    pub fn tab_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Inserts a tab with a full layout tree at `index` (clamped) and activates it.
    pub fn insert_tab_at(&mut self, index: usize, root: Node, active: PaneId) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let at = index.min(self.tabs.len());
        self.tabs.insert(
            at,
            Tab {
                id,
                root,
                active,
                name: None,
            },
        );
        self.active = at;
        id
    }

    /// Re-inserts a closed pane into `tab_id` against its recorded sibling
    /// subtree (or splits the active pane if the sibling is gone) and focuses it.
    pub fn reinsert_pane(
        &mut self,
        tab_id: u64,
        sibling_leaves: &[PaneId],
        new_pane: PaneId,
        side: Side,
        ratio: f32,
    ) -> bool {
        let Some(t) = self.tab_by_id(tab_id) else {
            return false;
        };
        let tab = &mut self.tabs[t];
        let placed = tab
            .root
            .reinsert_against(sibling_leaves, new_pane, side, ratio)
            || tab.root.split_leaf(tab.active, &Node::Leaf(new_pane), side);
        if !placed {
            return false;
        }
        tab.active = new_pane;
        self.active = t;
        true
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_pane(&self) -> PaneId {
        self.active_tab().active
    }

    pub fn all_panes(&self) -> Vec<PaneId> {
        self.tabs.iter().flat_map(Tab::panes).collect()
    }

    pub fn tab_of(&self, pane: PaneId) -> Option<usize> {
        self.tabs.iter().position(|t| t.root.contains(pane))
    }

    /// Opens `pane` in a new tab after the active one and activates it.
    pub fn new_tab(&mut self, pane: PaneId) {
        let tab = Tab {
            id: self.next_tab_id,
            root: Node::Leaf(pane),
            active: pane,
            name: None,
        };
        self.next_tab_id += 1;
        self.tabs.insert(self.active + 1, tab);
        self.active += 1;
    }

    /// Renames the tab at `index` (`renameTab`): only a split tab, and only
    /// to a non-blank name. True when it took the name.
    pub fn rename_tab(&mut self, index: usize, input: &str) -> bool {
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        let Some(name) = crate::domain::titlebar::tab_name(input) else {
            return false;
        };
        if !crate::domain::titlebar::can_rename_tab(tab.panes().len()) {
            return false;
        }
        tab.name = Some(name);
        true
    }

    /// Restores a persisted tab name (a session or workspace restore).
    pub fn set_tab_name(&mut self, index: usize, name: Option<String>) {
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.name = name.and_then(|n| crate::domain::titlebar::tab_name(&n));
        }
    }

    pub fn activate_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    pub fn next_tab(&mut self) {
        self.active = (self.active + 1) % self.tabs.len();
    }

    pub fn prev_tab(&mut self) {
        self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
    }

    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let active_id = self.active_tab().id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self
            .tabs
            .iter()
            .position(|t| t.id == active_id)
            .expect("active tab still present");
    }

    /// The tab that shows once the one at `index` is gone: its right
    /// neighbour, or the left one when it is last.
    pub fn tab_behind(&self, index: usize) -> Option<usize> {
        let right = index + 1;
        if right < self.tabs.len() {
            Some(right)
        } else {
            index.checked_sub(1)
        }
    }

    /// Closes a tab, showing the one behind it if it was active. Closing the
    /// last tab closes the window.
    pub fn close_tab(&mut self, index: usize) -> Closed {
        if index >= self.tabs.len() {
            return Closed::Nothing;
        }
        let Some(behind) = self.tab_behind(index) else {
            return Closed::Window(self.tabs[0].panes());
        };
        let next = if index == self.active {
            behind
        } else {
            self.active
        };
        self.active = next - usize::from(index < next);
        Closed::Panes(self.tabs.remove(index).panes())
    }

    pub fn focus_pane(&mut self, pane: PaneId) {
        if let Some(t) = self.tab_of(pane) {
            self.active = t;
            self.tabs[t].active = pane;
        }
    }

    /// Splits `target` placing `new` on `side`, and focuses it.
    pub fn split(&mut self, target: PaneId, new: PaneId, side: Side) -> bool {
        let Some(t) = self.tab_of(target) else {
            return false;
        };
        let tab = &mut self.tabs[t];
        if !tab.root.split_leaf(target, &Node::Leaf(new), side) {
            return false;
        }
        tab.active = new;
        self.active = t;
        true
    }

    /// Moves the tab `id` into the active one: its whole layout splits
    /// `target` on `side`, and its active pane takes the focus. The active
    /// tab keeps its own name if it has one. False when `target` is not in
    /// the active tab, or `id` is that tab.
    pub fn merge_tab(&mut self, id: u64, target: PaneId, side: Side) -> bool {
        let Some(from) = self.tab_by_id(id).filter(|&t| t != self.active) else {
            return false;
        };
        let moved = self.tabs[from].clone();
        let tab = &mut self.tabs[self.active];
        if !tab.root.split_leaf(target, &moved.root, side) {
            return false;
        }
        tab.active = moved.active;
        tab.name = tab.name.take().or(moved.name);
        self.close_tab(from);
        true
    }

    /// Moves `pane` of the active tab to `side` of its pane `target`, and
    /// focuses it. False when that changes nothing ([`Node::moved`]).
    pub fn move_pane(&mut self, pane: PaneId, target: PaneId, side: Side) -> bool {
        let tab = &mut self.tabs[self.active];
        let Some(root) = tab.root.moved(pane, target, side) else {
            return false;
        };
        tab.root = root;
        tab.active = pane;
        true
    }

    /// Dwindle placement for "New Pane": right of a wide pane, below a tall one.
    pub fn dwindle_side(width: f32, height: f32) -> Side {
        if width >= height {
            Side::Right
        } else {
            Side::Down
        }
    }

    /// Removes a pane; closes its tab when it was the only pane there.
    pub fn close_pane(&mut self, pane: PaneId) -> Closed {
        let Some(t) = self.tab_of(pane) else {
            return Closed::Nothing;
        };
        if self.tabs[t].panes().len() == 1 {
            return self.close_tab(t);
        }
        let tab = &mut self.tabs[t];
        let order = tab.panes();
        let pos = order
            .iter()
            .position(|&p| p == pane)
            .expect("pane is in this tab");
        let root = std::mem::replace(&mut tab.root, Node::Leaf(0));
        tab.root = root.remove(pane).expect("tab keeps at least one pane");
        if tab.active == pane {
            let remaining = tab.panes();
            tab.active = remaining[pos.min(remaining.len() - 1)];
        }
        Closed::Panes(vec![pane])
    }

    /// Ctrl+W: the focused pane when the tab is split, else the tab.
    pub fn close_surface(&mut self) -> Closed {
        let pane = self.active_pane();
        if self.active_tab().panes().len() > 1 {
            self.close_pane(pane)
        } else {
            self.close_tab(self.active)
        }
    }

    /// Ctrl+Shift+D: collapse a split tab to its focused pane. Returns the
    /// removed panes; empty when the tab was not split (caller then splits).
    pub fn collapse_to_active(&mut self) -> Vec<PaneId> {
        let tab = &mut self.tabs[self.active];
        let keep = tab.active;
        let removed: Vec<PaneId> = tab.panes().into_iter().filter(|&p| p != keep).collect();
        tab.root = Node::Leaf(keep);
        removed
    }

    /// Alt+Right: next pane in visual order, wrapping.
    pub fn focus_next_pane(&mut self) -> bool {
        let tab = &mut self.tabs[self.active];
        let order = tab.panes();
        if order.len() < 2 {
            return false;
        }
        let pos = order.iter().position(|&p| p == tab.active).unwrap_or(0);
        tab.active = order[(pos + 1) % order.len()];
        true
    }

    /// Focus the nearest pane on `side` of the active one that overlaps it
    /// on the cross axis.
    pub fn focus_direction(&mut self, side: Side) -> bool {
        let tab = &mut self.tabs[self.active];
        let rects = tab.root.rects();
        let Some(&(_, ax, ay, aw, ah)) = rects.iter().find(|r| r.0 == tab.active) else {
            return false;
        };
        const EPS: f32 = 1e-4;
        let best = rects
            .iter()
            .filter(|r| r.0 != tab.active)
            .filter_map(|&(id, x, y, w, h)| {
                let overlap_y = y < ay + ah - EPS && y + h > ay + EPS;
                let overlap_x = x < ax + aw - EPS && x + w > ax + EPS;
                let distance = match side {
                    Side::Left if overlap_y && x + w <= ax + EPS => ax - (x + w),
                    Side::Right if overlap_y && x >= ax + aw - EPS => x - (ax + aw),
                    Side::Up if overlap_x && y + h <= ay + EPS => ay - (y + h),
                    Side::Down if overlap_x && y >= ay + ah - EPS => y - (ay + ah),
                    _ => return None,
                };
                Some((distance, id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, id)) => {
                tab.active = id;
                true
            }
            None => false,
        }
    }

    /// Next pane after `pane` in its tab (the "other pane" for copy/move).
    pub fn other_pane(&self, pane: PaneId) -> Option<PaneId> {
        let order = self.tabs[self.tab_of(pane)?].panes();
        if order.len() < 2 {
            return None;
        }
        let pos = order.iter().position(|&p| p == pane)?;
        Some(order[(pos + 1) % order.len()])
    }

    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) {
        let tab = self.tabs[self.active].id;
        self.set_tab_ratio(tab, path, ratio);
    }

    /// Sets the ratio of the split at `path` (`true`: second child) in the
    /// tab whose id is `tab`; whether that changed anything. A tab that has
    /// since closed or reshaped is left alone.
    pub fn set_tab_ratio(&mut self, tab: u64, path: &[bool], ratio: f32) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab) else {
            return false;
        };
        let mut node = &mut tab.root;
        for &second in path {
            match node {
                Node::Split {
                    first, second: s, ..
                } => node = if second { s } else { first },
                Node::Leaf(_) => return false,
            }
        }
        match node {
            Node::Split { ratio: r, .. } if ratio.is_finite() => {
                let next = ratio.clamp(MIN_RATIO, MAX_RATIO);
                let changed = *r != next;
                *r = next;
                changed
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_tabs_activates_right_then_left_and_last_closes_window() {
        let mut w = Workspace::new(1);
        w.new_tab(2);
        w.new_tab(3);
        w.activate_tab(1);
        assert_eq!(w.close_tab(1), Closed::Panes(vec![2]));
        assert_eq!(w.active_pane(), 3, "right neighbour activates");
        assert_eq!(w.close_tab(1), Closed::Panes(vec![3]));
        assert_eq!(w.active_pane(), 1, "left when it was last");
        assert_eq!(w.close_tab(0), Closed::Window(vec![1]));
        assert_eq!(w.close_tab(7), Closed::Nothing);
    }

    #[test]
    fn only_a_split_tab_takes_a_name() {
        let mut w = Workspace::new(1);
        assert!(!w.rename_tab(0, "Solo"), "a lone pane keeps its folder");
        assert_eq!(w.active_tab().name, None);
        w.split(1, 2, Side::Right);
        assert!(!w.rename_tab(0, "   "), "blank renames nothing");
        assert!(w.rename_tab(0, " My Workspace "));
        assert_eq!(w.active_tab().name.as_deref(), Some("My Workspace"));
        assert!(!w.rename_tab(5, "x"), "no such tab");
        w.set_tab_name(0, Some("  ".into()));
        assert_eq!(w.active_tab().name, None, "a blank restored name is none");
    }

    #[test]
    fn closing_a_tab_left_of_the_active_keeps_the_active_tab() {
        let mut w = Workspace::new(1);
        w.new_tab(2);
        w.new_tab(3);
        assert_eq!(w.active_pane(), 3);
        w.close_tab(0);
        assert_eq!(w.active_pane(), 3);
    }

    #[test]
    fn new_tab_inserts_after_active_and_cycles_wrap() {
        let mut w = Workspace::new(1);
        w.new_tab(2);
        w.activate_tab(0);
        w.new_tab(3);
        assert_eq!(
            w.tabs().iter().map(|t| t.active).collect::<Vec<_>>(),
            [1, 3, 2]
        );
        w.activate_tab(2);
        w.next_tab();
        assert_eq!(w.active_index(), 0);
        w.prev_tab();
        assert_eq!(w.active_index(), 2);
        w.move_tab(2, 0);
        assert_eq!(w.active_index(), 0, "active follows the moved tab");
    }

    #[test]
    fn split_close_and_surface_close() {
        let mut w = Workspace::new(1);
        assert!(w.split(1, 2, Side::Right));
        assert!(w.split(2, 3, Side::Down));
        assert_eq!(w.active_tab().panes(), [1, 2, 3]);
        assert_eq!(w.active_pane(), 3);
        assert_eq!(w.close_surface(), Closed::Panes(vec![3]));
        assert_eq!(w.active_tab().panes(), [1, 2]);
        assert_eq!(w.active_pane(), 2);
        assert!(w.split(1, 4, Side::Left));
        assert_eq!(w.active_tab().panes(), [4, 1, 2]);
        assert_eq!(w.collapse_to_active(), vec![1, 2]);
        assert_eq!(w.active_tab().panes(), [4]);
        assert_eq!(w.close_surface(), Closed::Window(vec![4]));
    }

    #[test]
    fn a_tab_merges_whole_into_a_pane_of_the_active_one() {
        let mut w = Workspace::new(1);
        w.split(1, 2, Side::Right);
        w.rename_tab(0, "Pair");
        w.new_tab(3);
        w.split(3, 4, Side::Down);
        let (pair, here) = (w.tabs()[0].id, w.tabs()[1].id);
        assert!(!w.merge_tab(here, 3, Side::Left), "not into itself");
        assert!(!w.merge_tab(pair, 1, Side::Left), "not beside its own pane");
        assert_eq!(w.tabs().len(), 2);

        assert!(w.merge_tab(pair, 4, Side::Left));
        assert_eq!(w.tabs().len(), 1);
        assert_eq!(w.active_tab().id, here, "the active tab stays active");
        assert_eq!(w.active_tab().panes(), [3, 1, 2, 4]);
        assert_eq!(w.active_pane(), 2, "the moved tab's active pane");
        assert_eq!(w.active_tab().name.as_deref(), Some("Pair"));
        let rects = w.active_tab().root.rects();
        assert_eq!(rects[1], (1, 0.0, 0.5, 0.25, 0.5));
        assert_eq!(rects[3], (4, 0.5, 0.5, 0.5, 0.5));
    }

    #[test]
    fn a_pane_moves_to_any_side_of_another() {
        // 1 | (2 over 3)
        let mut w = Workspace::new(1);
        w.split(1, 2, Side::Right);
        w.split(2, 3, Side::Down);
        w.focus_pane(2);
        let before = w.clone();
        for side in [Side::Left, Side::Right, Side::Up, Side::Down] {
            assert!(!w.move_pane(1, 1, side), "beside itself");
            assert!(!w.move_pane(1, 9, side), "beside no pane");
            assert!(!w.move_pane(9, 1, side), "no such pane");
        }
        assert!(!w.move_pane(3, 2, Side::Down), "already there");
        assert_eq!(w.tabs(), before.tabs());
        assert_eq!(w.active_pane(), 2);

        // Its old sibling takes its room.
        assert!(w.move_pane(3, 1, Side::Up));
        let rects = w.active_tab().root.rects();
        assert_eq!(rects[0], (3, 0.0, 0.0, 0.5, 0.5));
        assert_eq!(rects[1], (1, 0.0, 0.5, 0.5, 0.5));
        assert_eq!(rects[2], (2, 0.5, 0.0, 0.5, 1.0));
        assert_eq!(w.active_pane(), 3);

        // The other side of the pane it is beside swaps the two.
        assert!(w.move_pane(3, 1, Side::Down));
        assert_eq!(w.active_tab().panes(), [1, 3, 2]);
    }

    #[test]
    fn a_lone_pane_and_another_tabs_pane_do_not_move() {
        let mut w = Workspace::new(1);
        w.split(1, 2, Side::Right);
        w.new_tab(3);
        assert!(!w.move_pane(3, 3, Side::Left));
        assert!(!w.move_pane(1, 3, Side::Left));
        assert!(!w.move_pane(1, 2, Side::Down), "not the active tab");
        assert_eq!(w.active_tab().panes(), [3]);
    }

    #[test]
    fn directional_and_cyclic_focus() {
        let mut w = Workspace::new(1);
        w.split(1, 2, Side::Right);
        w.split(2, 3, Side::Down);
        // [1 | (2 / 3)], focus 3 (bottom right)
        assert!(w.focus_direction(Side::Left));
        assert_eq!(w.active_pane(), 1);
        assert!(!w.focus_direction(Side::Left));
        assert!(w.focus_direction(Side::Right));
        assert!([2, 3].contains(&w.active_pane()));
        w.focus_pane(2);
        assert!(w.focus_direction(Side::Down));
        assert_eq!(w.active_pane(), 3);
        assert!(w.focus_next_pane());
        assert_eq!(w.active_pane(), 1, "wraps");
        assert_eq!(w.other_pane(1), Some(2));
        assert_eq!(Workspace::dwindle_side(800.0, 600.0), Side::Right);
        assert_eq!(Workspace::dwindle_side(300.0, 600.0), Side::Down);
    }

    #[test]
    fn ratios_clamp() {
        let mut w = Workspace::new(1);
        w.split(1, 2, Side::Right);
        w.set_ratio(&[], 0.01);
        match &w.active_tab().root {
            Node::Split { ratio, .. } => assert_eq!(*ratio, MIN_RATIO),
            _ => panic!("split expected"),
        }
    }

    #[test]
    fn pane_sibling_context_and_reinsert_restore_split_position_and_ratio() {
        let mut w = Workspace::new(1);
        assert!(w.split(1, 2, Side::Right));
        w.set_ratio(&[], 0.35);
        assert!(w.split(2, 3, Side::Down));
        // Close pane 1 (left of split [2 / 3], ratio 0.35).
        let (sib, side, ratio) = w.active_tab().root.sibling_context(1).unwrap();
        assert_eq!(sib, vec![2, 3]);
        assert_eq!(side, Side::Left);
        assert!((ratio - 0.35).abs() < 1e-5);
        assert_eq!(w.close_pane(1), Closed::Panes(vec![1]));
        assert_eq!(w.active_tab().panes(), [2, 3]);

        // Reinsert pane 4 against its sibling subtree [2, 3] on Left at 0.35.
        let tab_id = w.active_tab().id;
        assert!(w.reinsert_pane(tab_id, &sib, 4, side, ratio));
        assert_eq!(w.active_tab().panes(), [4, 2, 3]);
        assert_eq!(w.active_pane(), 4);
        match &w.active_tab().root {
            Node::Split {
                axis: Axis::Row,
                ratio: r,
                first,
                ..
            } => {
                assert!((*r - 0.35).abs() < 1e-5);
                assert_eq!(**first, Node::Leaf(4));
            }
            other => panic!("expected row split, got {other:?}"),
        }
    }
}
