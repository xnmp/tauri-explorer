//! Panes on the tab strip: carried there as a tab is, and what the strip does
//! with one (#2536, #2594).

use super::*;

impl WorkspaceView {
    /// Where the strip takes a pane released at `at`, if it does. `own` is
    /// that pane where it is one of this window's.
    pub(in crate::ui::workspace) fn strip_takes(
        &self,
        at: Point<Pixels>,
        own: Option<PaneId>,
        cx: &App,
    ) -> Option<Arrival> {
        if !self.shows_tab_strip(cx) {
            return None;
        }
        let g = self.strip_geometry(Tokens::get(cx).scale);
        Some(match self.pane_place(&g, at, own, cx)? {
            PanePlace::In(tab) => Arrival::Into(self.model.tabs()[tab].id),
            PanePlace::Before(at) => Arrival::Tab(Some(at)),
        })
    }

    /// Where on the strip `at` is for a pane; `None` off it. Beside the tabs
    /// that show is past all of them: one scrolled out of sight is not under
    /// the pointer.
    pub(super) fn pane_place(
        &self,
        g: &Geometry,
        at: Point<Pixels>,
        own: Option<PaneId>,
        cx: &App,
    ) -> Option<PanePlace> {
        let x = self.content_x(at, Tokens::get(cx).scale)?;
        let tabs = self.model.tabs().len();
        let shown = self.tabs.scroll.bounds();
        if at.x >= shown.right() {
            return Some(PanePlace::Before(tabs));
        }
        if at.x < shown.left() {
            return Some(PanePlace::Before(0));
        }
        let slots = tab_reorder::slots(&g.layout, tabs, self.model.active_index(), g.lead);
        let own = own.and_then(|pane| self.model.tab_of(pane));
        Some(tab_reorder::pane_place(&slots, own, x))
    }

    /// Whether `at` is on the strip.
    pub(in crate::ui::workspace) fn on_strip(&self, at: Point<Pixels>, cx: &App) -> bool {
        self.shows_tab_strip(cx) && self.content_x(at, Tokens::get(cx).scale).is_some()
    }

    /// Whether the pane dragged to `at` would get a tab or window of its own.
    pub(in crate::ui::workspace) fn lands_as_tab(
        &self,
        at: Point<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        DraggedTab::in_flight(cx).is_some_and(|d| {
            let here = d.source == cx.weak_entity();
            !here || !contains(window, at) || self.on_strip(at, cx)
        })
    }

    /// `grip`, which drags `pane`, with the tab it is on a strip or outside
    /// this window.
    pub(in crate::ui::workspace) fn carried_by_strips(
        &self,
        mut grip: PaneGrip,
        pane: PaneId,
        cx: &App,
    ) -> PaneGrip {
        let state = AppState::get(cx);
        let path = self.panes.get(&pane).map(|p| p.read(cx).state.path());
        let tab = state.window(self.client).map(|entry| DraggedTab {
            source: grip.source.clone(),
            source_window: entry.handle,
            carries: Carried::Pane(pane),
            count: self.model.tabs().len(),
            start_y: Pixels::ZERO,
            floating: Rc::new(Cell::new(true)),
            label: TabLabel::Plain {
                title: grip.name.to_string(),
                folder: paths::basename(path.unwrap_or_default()).to_string(),
            },
        });
        grip.tab = tab;
        grip
    }
}
