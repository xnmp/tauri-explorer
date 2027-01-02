//! Tabs and panes going to another window (#2007, #2536, #2591): what they
//! take along, what the window that takes them in does with it, and what the
//! one they leave does.

use super::tabs::Carried;
use super::*;
use crate::ui::{open_workspace_window, WindowRequest};

/// A tab, or a pane on its own, on its way to another window, with what each of
/// its panes has beyond what a session saves, in the layout's order.
#[derive(Clone)]
pub struct Transfer {
    pub tab: SavedTab,
    luggage: Vec<Option<Luggage>>,
    /// What the filter bar over its active pane says.
    filter: Option<String>,
}

impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.tab.fmt(f)
    }
}

/// Where a [`Transfer`] goes in the window that takes it in.
pub enum Arrival {
    /// A tab at this place in the strip, or after the last.
    Tab(Option<usize>),
    /// Panes in this tab, where New Pane would open one (#2594).
    Into(u64),
    /// Panes on this side of those of the tab it shows.
    Beside(Vec<PaneId>, Side),
}

impl WorkspaceView {
    /// The tab that goes where `dragged` goes: a tab, or a pane that has one
    /// to itself.
    pub(super) fn whole_tab(&self, dragged: &DraggedTab) -> Option<u64> {
        match dragged.carries {
            Carried::Tab(tab) => Some(tab),
            Carried::Pane(pane) => {
                let tab = self.model.tab_of(pane)?;
                (self.model.is_alone(pane)).then(|| self.model.tabs()[tab].id)
            }
        }
    }

    /// Moves `pane` out of its split tab into one of its own, at `to` or right
    /// after its old one, and shows it.
    pub(super) fn pane_to_tab(
        &mut self,
        pane: PaneId,
        to: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_closing(window, cx);
        let Some(from) = self.model.tab_of(pane) else {
            return;
        };
        if self.model.pane_to_tab(pane, to.unwrap_or(from + 1)) {
            self.reveal = None;
            self.dimming.set(None);
            let own = self.model.active_index();
            self.activate_and_reveal(own, FocusReturn::Ordinary, window, cx);
        }
    }

    /// Moves `pane` into the tab `id`, where New Pane would open one, and shows
    /// it (#2594).
    pub(super) fn pane_into_tab(
        &mut self,
        pane: PaneId,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_closing(window, cx);
        let from = self.model.tab_of(pane).map(|t| self.model.tabs()[t].id);
        let side = self.new_pane_side(window, cx);
        if !self.model.pane_into_tab(pane, id, side) {
            return;
        }
        if let Some(from) = from.filter(|from| self.model.tab_by_id(*from).is_none()) {
            self.closed_panes_follow(from, id);
        }
        self.reveal = None;
        self.dimming.set(None);
        let shown = self.model.active_index();
        self.activate_and_reveal(shown, FocusReturn::Ordinary, window, cx);
    }

    /// The tab `from` has gone into the tab `into`: what was closed in it
    /// reopens there, beside its old neighbours.
    pub(super) fn closed_panes_follow(&mut self, from: u64, into: u64) {
        for closed in self.closed_panes.iter_mut().filter(|c| c.tab_id == from) {
            closed.tab_id = into;
        }
    }

    /// The panes of what another window hands over, made anew here with all
    /// they had there.
    fn materialize(
        &mut self,
        moving: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Node, PaneId, Option<String>) {
        let mut luggage = moving.luggage.into_iter();
        let root = moving.tab.layout.map(&mut |leaf| {
            let luggage = luggage.next().flatten();
            self.materialize_leaf(leaf, None, luggage, true, window, cx)
        });
        let panes = root.panes();
        let active = *panes.get(moving.tab.active_leaf).unwrap_or(&panes[0]);
        (root, active, moving.tab.name)
    }

    /// Starts this new window with what was torn off into it.
    pub(super) fn start_with(
        &mut self,
        moving: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filter = moving.filter.clone();
        let (root, active, name) = self.materialize(moving, window, cx);
        self.model = Workspace::from_tabs(vec![(root, active)], 0);
        self.model.set_tab_name(0, name);
        self.refilter(filter, window, cx);
    }

    /// Shows the filter that came along with the active pane in its bar.
    fn refilter(&mut self, filter: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = filter else {
            return;
        };
        self.open_filter(window, cx);
        if let Some((input, _)) = &self.filter {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.focus_active(window, cx);
    }

    /// Captures what is about to move to another window.
    pub fn capture_leaving(&self, what: Leaving, cx: &App) -> Option<Transfer> {
        let (tab, panes) = match what {
            Leaving::Tab(index) => {
                let (tab, _) = self.capture_tab(index, cx)?;
                (tab, self.model.tabs()[index].panes())
            }
            Leaving::Pane(pane) => {
                self.model.tab_of(pane)?;
                let alone = SavedTab {
                    layout: crate::domain::pane_tree::Node::Leaf(self.capture_leaf(pane, cx).0),
                    active_leaf: 0,
                    name: None,
                };
                (alone, vec![pane])
            }
        };
        let luggage = |pane: &PaneId| Some(self.panes.get(pane)?.read(cx).luggage());
        let filtered = self.filter_pane.is_some_and(|pane| panes.contains(&pane));
        Some(Transfer {
            luggage: panes.iter().map(luggage).collect(),
            filter: self.filter_field(cx).filter(|_| filtered),
            tab,
        })
    }

    /// Takes in what another window hands over (#2007), with fresh pane IDs and
    /// live watchers, and shows it. False when its place is gone; then nothing
    /// changes here.
    pub fn adopt(
        &mut self,
        moving: Transfer,
        to: Arrival,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.finish_closing(window, cx);
        let to = match to {
            Arrival::Into(id) => {
                let Some(tab) = self.model.tab_by_id(id) else {
                    return false;
                };
                self.activate_and_reveal(tab, FocusReturn::Ordinary, window, cx);
                let beside = vec![self.model.active_pane()];
                Arrival::Beside(beside, self.new_pane_side(window, cx))
            }
            to => to,
        };
        if let Arrival::Beside(beside, _) = &to {
            let shown = self.model.active_tab().panes();
            if beside.is_empty() || !beside.iter().all(|pane| shown.contains(pane)) {
                return false;
            }
        }
        self.end_address_edit(window, cx);
        let filter = moving.filter.clone();
        let (root, active, name) = self.materialize(moving, window, cx);
        self.tabs.clear_reveal();
        match to {
            Arrival::Tab(at) => {
                let count = self.model.tabs().len();
                let at = at.map_or(count, |at| at.min(count));
                self.model.insert_tab_at(at, root, active);
                self.model.set_tab_name(self.model.active_index(), name);
                self.focus_active(window, cx);
                self.persist_session(cx);
            }
            Arrival::Into(_) => unreachable!("it is beside the tab's active pane"),
            Arrival::Beside(beside, side) => {
                let was_active = self.model.active_pane();
                self.model.graft(root, active, &beside, side);
                self.show_split(&beside, was_active, window, cx);
            }
        }
        self.refilter(filter, window, cx);
        cx.notify();
        true
    }

    /// Removes a tab or pane whose ownership has already been confirmed by
    /// another window (#2007). Does NOT push onto `closed_tabs`. If it was the
    /// last tab, closes this window without recording it there either.
    pub fn remove_transferred(
        &mut self,
        what: Leaving,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.model.tabs().len();
        if matches!(what, Leaving::Tab(index) if index >= tabs) {
            return;
        }
        if matches!(what, Leaving::Tab(_)) && tabs <= 1 {
            if self.terminal().is_none() {
                AppState::mark_window_closing_recorded(self.client, cx);
                window.remove_window();
                return;
            }
            // What runs in its terminal keeps the window, on the same folder.
            let folder = self.active_pane().read(cx).state.path().to_string();
            self.new_tab_seeded(&folder, None, window, cx);
        }
        self.end_address_edit(window, cx);
        let closed = match what {
            Leaving::Tab(index) => self.model.close_tab(index),
            Leaving::Pane(pane) => self.model.close_pane(pane),
        };
        if let Closed::Panes(ids) = closed {
            self.remove_pane_entities(&ids, cx);
        }
        self.prune_closed_panes();
        self.focus_active(window, cx);
        self.persist_session(cx);
        cx.notify();
    }
}

/// Transfers a tab or pane (`what`) from `source` to the explorer window
/// `target_client` (#2007): the target adopts it as a tab, then the source
/// removes it. Returns `true` iff the target adopted it; otherwise `source`
/// keeps it untouched, a pane in its split. `at` is where it lands in the target's strip (a drop on
/// it), else after its last tab. Admission, adoption and removal run in this one synchronous
/// call on the UI thread, so nothing can interleave between them and the
/// WebView's claim/confirm registry (separate JS contexts) is not needed.
pub fn transfer_tab(
    source: Entity<WorkspaceView>,
    what: impl Into<Leaving>,
    target_client: u64,
    at: Option<usize>,
    source_window: &mut Window,
    cx: &mut App,
) -> bool {
    let to = Arrival::Tab(at);
    transfer(source, what.into(), target_client, to, source_window, cx)
}

/// [`transfer_tab`], to wherever in the target `to` says: also beside panes of
/// the tab it shows (#2591).
pub(crate) fn transfer(
    source: Entity<WorkspaceView>,
    what: Leaving,
    target_client: u64,
    to: Arrival,
    source_window: &mut Window,
    cx: &mut App,
) -> bool {
    let source_client = source.read(cx).client_id();
    if source_client == target_client {
        return false;
    }
    let Some(moving) = source.read(cx).capture_leaving(what, cx) else {
        return false;
    };
    let (target_handle, target_ws) = {
        let state = AppState::get(cx);
        let Some(entry) = state.window(target_client) else {
            return false;
        };
        if !entry.visible || !entry.accepts_transfers || entry.closing() {
            return false;
        }
        let Some(ws) = state.workspace(target_client).and_then(|w| w.upgrade()) else {
            return false;
        };
        (entry.handle, ws)
    };
    let adopted = target_handle
        .update(cx, |_, target_window, cx| {
            target_ws.update(cx, |ws, cx| ws.adopt(moving, to, target_window, cx))
        })
        .unwrap_or(false);
    if !adopted {
        return false;
    }
    source.update(cx, |ws, cx| {
        ws.remove_transferred(what, source_window, cx);
    });
    true
}

/// Tears off a tab or pane (`what`) from `source` into a brand-new explorer window
/// (preserving split layouts, view modes, and transient Folder Peek state)
/// and selects the moved path in the new window's address bar.
/// Source removes it ONLY after the new window opens.
pub fn tear_off_tab(
    source: Entity<WorkspaceView>,
    what: impl Into<Leaving>,
    origin: Option<Point<Pixels>>,
    source_window: &mut Window,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<WorkspaceView>)> {
    let what = what.into();
    // A window's only tab is in a window of its own already.
    if matches!(what, Leaving::Tab(_)) && source.read(cx).workspace().tabs().len() <= 1 {
        return None;
    }
    let moving = source.read(cx).capture_leaving(what, cx)?;
    let path = moving.tab.active_path().to_string();
    let parent = Some(source_window.bounds());
    let opened = open_workspace_window(
        WindowRequest {
            path,
            parent,
            origin,
            focus_address: true,
            tab_seed: Some(moving),
            ..Default::default()
        },
        cx,
    )?;
    source.update(cx, |ws, cx| {
        ws.remove_transferred(what, source_window, cx);
    });
    Some(opened)
}
