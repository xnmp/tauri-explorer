//! Where a tab or pane dragged over a tab strip goes (#1749, #2536), and how
//! the strip shows it: the tab a pane would join lights whole (#2594), or the
//! strip opens a gap.

use super::tabs::{contains, Carried, DraggedTab, Geometry, TabLabel};
use super::*;
use crate::domain::tab_reorder::{self, TabSlot};
use crate::domain::tab_strip::EDGE_FADE;

/// How the strip shows where a dragged tab would land
/// (`WorkspaceView::tab_landing`): each tab's shift, the tab standing in
/// its place on its own strip, and the stand-in's place (left edge and
/// width, design pixels) and face for a tab arriving from another window.
pub(super) struct Landing {
    pub shifts: Vec<f32>,
    pub dragged: Option<usize>,
    pub arriving: Option<(f32, f32, TabLabel)>,
    /// The tab (by id) a pane would join, which lights whole.
    pub joins: Option<u64>,
}

/// Where a tab of this strip goes from `from`, let go at `x`: a tab to the one
/// under the pointer, as it is reordered, and a pane that has its tab to itself
/// between those it is let go between.
fn own_place(dragged: &DraggedTab, slots: &[TabSlot], from: usize, x: f32) -> usize {
    match dragged.carries {
        Carried::Tab(_) => tab_reorder::target_index(slots, from, x),
        Carried::Pane(_) => {
            let before = tab_reorder::insertion_index(slots, x);
            before - usize::from(before > from)
        }
    }
}

/// What a release at `x` does with what comes from another window.
fn strip_arrival(joins: Option<u64>, slots: &[TabSlot], x: f32) -> Arrival {
    match joins {
        Some(tab) => Arrival::Into(tab),
        None => Arrival::Tab(Some(tab_reorder::insertion_index(slots, x))),
    }
}

impl WorkspaceView {
    /// Whether a release at `at` is the tab strip's to take.
    pub(super) fn on_strip(&self, at: Point<Pixels>, cx: &App) -> bool {
        self.shows_tab_strip(cx) && self.content_x(at, Tokens::get(cx).scale).is_some()
    }

    /// [`Self::content_x`] for what `dragged` carries: right of the tabs in
    /// view a pane is after the last one, not at those scrolled out of view.
    fn dragged_x(&self, dragged: &DraggedTab, at: Point<Pixels>, scale: f32) -> Option<f32> {
        let x = self.content_x(at, scale)?;
        let past = at.x >= self.tabs.scroll.bounds().right();
        match dragged.carries {
            Carried::Pane(_) if past => Some(f32::INFINITY),
            _ => Some(x),
        }
    }

    /// The tab (by id) the pane carried by `dragged` joins at `at`, which is
    /// `x` along the strip: the one whose title is seen there, unless the pane
    /// is in it already.
    fn joined_tab(
        &self,
        dragged: &DraggedTab,
        (g, slots): (&Geometry, &[TabSlot]),
        (at, x): (Point<Pixels>, f32),
        here: bool,
        scale: f32,
    ) -> Option<u64> {
        let Carried::Pane(pane) = dragged.carries else {
            return None;
        };
        // The scroll buttons and the fades beside them cover the ends.
        let (view, scrolled) = (self.tabs.scroll.bounds(), self.strip_scroll(scale));
        let covered = |more: bool| px(if more { EDGE_FADE * scale } else { 0. });
        let seen = at.x >= view.left() + covered(scrolled > 0.5)
            && at.x < view.right() - covered(scrolled < g.max_scroll() - 0.5);
        let at = tab_reorder::title_at(slots, x).filter(|_| seen)?;
        let own = here.then(|| self.model.tab_of(pane)).flatten();
        (own != Some(at)).then(|| self.model.tabs().get(at).map(|tab| tab.id))?
    }

    /// Moves `pane`, live, into the tab `into`, where New Pane would put one,
    /// and shows it there.
    fn join_tab(&mut self, pane: PaneId, into: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_closing(window, cx);
        self.end_address_edit(window, cx);
        // One of several gets a tab of its own first, which then merges.
        if !self.model.pane_to_tab(pane, self.model.tabs().len()) {
            // Its tab's name, from when it was split, does not come along.
            if let Some(own) = self.model.tab_of(pane) {
                self.model.set_tab_name(own, None);
            }
        }
        let from = self.model.tab_of(pane).map(|tab| self.model.tabs()[tab].id);
        let (Some(from), Some(to)) = (from, self.model.tab_by_id(into)) else {
            return;
        };
        self.model.activate_tab(to);
        let beside = [self.model.active_pane()];
        let side = self.new_pane_side(window, cx);
        self.merge_tab(from, &beside, side, window, cx);
    }

    /// What a release at `at` of this window does on its strip with
    /// `dragged` from another; `None` off the strip.
    pub(super) fn arrives_on_strip(
        &self,
        dragged: &DraggedTab,
        at: Point<Pixels>,
        cx: &App,
    ) -> Option<Arrival> {
        let scale = Tokens::get(cx).scale;
        let x = (self.dragged_x(dragged, at, scale)).filter(|_| self.shows_tab_strip(cx))?;
        let g = self.strip_geometry(scale);
        let (count, active) = (self.model.tabs().len(), self.model.active_index());
        let slots = tab_reorder::slots(&g.layout, count, active, g.lead);
        let joins = self.joined_tab(dragged, (&g, &slots), (at, x), false, scale);
        Some(strip_arrival(joins, &slots, x))
    }

    /// Where a dragged tab would land if released now, as the tabs show
    /// it: those it passes move aside to its place, as `.tab-list.reordering`
    /// does. Its own strip shows it dimmed and outlined in that place, or
    /// at home while a tab not yet pulled off is beside the strip; another
    /// window's strip opens a gap for it, under the pointer on the strip and
    /// after the last tab elsewhere over the window, where
    /// `DraggedTab::released` puts it. A floating tab moves nothing over its
    /// own window off the strip, where the release makes a window instead.
    pub(super) fn tab_landing(&self, g: &Geometry, window: &Window, cx: &Context<Self>) -> Landing {
        let count = self.model.tabs().len();
        let rest = Landing {
            shifts: vec![0.0; count],
            dragged: None,
            arriving: None,
            joins: None,
        };
        let Some(dragged) = DraggedTab::in_flight(cx) else {
            return rest;
        };
        let at = self.drag_point(window, cx);
        let Some(at) = at.filter(|at| contains(window, *at)) else {
            return rest;
        };
        let scale = Tokens::get(cx).scale;
        let x = self.dragged_x(dragged, at, scale);
        let active = self.model.active_index();
        let slots = tab_reorder::slots(&g.layout, count, active, g.lead);
        let here = dragged.source == cx.entity().downgrade();
        if let Some(joins) =
            x.and_then(|x| self.joined_tab(dragged, (g, &slots), (at, x), here, scale))
        {
            return Landing {
                joins: Some(joins),
                ..rest
            };
        }
        if let Some(tab) = self.whole_tab(dragged).filter(|_| here) {
            let Some(from) = self.model.tab_by_id(tab) else {
                return rest;
            };
            let to = match x {
                Some(x) => own_place(dragged, &slots, from, x),
                None if dragged.floating.get() => return rest,
                None => from,
            };
            return Landing {
                shifts: tab_reorder::shifts(&slots, from, to, g.layout.gap),
                dragged: Some(from),
                ..rest
            };
        }
        // A pane over its own window becomes a tab on the strip alone, and
        // over another's panes it goes beside the one that is lit.
        if !dragged.floating.get() || (x.is_none() && (here || self.lights_a_pane())) {
            return rest;
        }
        let index = x.map_or(count, |x| tab_reorder::insertion_index(&slots, x));
        // As wide as the others, or as the only one.
        let width = g
            .layout
            .width_of(usize::from(active == 0 && count > 1), active);
        let left = match slots.get(index) {
            Some(slot) => slot.left,
            None => slots
                .last()
                .map_or(g.lead, |s| s.left + s.width + g.layout.gap),
        };
        Landing {
            shifts: tab_reorder::arrival_shifts(count, index, width + g.layout.gap),
            arriving: Some((left, width, dragged.label.clone())),
            ..rest
        }
    }

    /// A dragged tab released at `at` over this window's strip goes there:
    /// to its place among its own tabs, or into this window from another.
    /// Released beside its strip without having been pulled off, it stays
    /// home. `false` elsewhere, where `DraggedTab::released` decides.
    pub(super) fn drop_tab(
        &mut self,
        dragged: &DraggedTab,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let scale = Tokens::get(cx).scale;
        let Some(x) = self.dragged_x(dragged, at, scale) else {
            return !dragged.floating.get() && contains(window, at);
        };
        let g = self.strip_geometry(scale);
        let count = self.model.tabs().len();
        let slots = tab_reorder::slots(&g.layout, count, self.model.active_index(), g.lead);
        let here = dragged.source == cx.entity().downgrade();
        let joins = self.joined_tab(dragged, (&g, &slots), (at, x), here, scale);
        if here {
            if let (Some(into), Carried::Pane(pane)) = (joins, dragged.carries) {
                self.join_tab(pane, into, window, cx);
                return true;
            }
            match (self.whole_tab(dragged), dragged.carries) {
                (Some(tab), _) | (None, Carried::Tab(tab)) => {
                    if let Some(from) = self.model.tab_by_id(tab) {
                        let to = own_place(dragged, &slots, from, x);
                        self.model.move_tab(from, to);
                        self.persist_session(cx);
                        cx.notify();
                    }
                }
                (None, Carried::Pane(pane)) => {
                    let to = tab_reorder::insertion_index(&slots, x);
                    self.pane_to_tab(pane, Some(to), window, cx);
                }
            }
            return true;
        }
        let Some(source) = dragged.source.upgrade() else {
            return false;
        };
        let to = strip_arrival(joins, &slots, x);
        dragged.arrive(source, self.client, to, cx);
        true
    }
}
