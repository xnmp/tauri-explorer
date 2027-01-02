//! The window's tab strip (`TitleBar.svelte`, `WindowTabBar.svelte`,
//! `window-tab-bar.css`): Chrome-style tab sizing, a scrolling strip with
//! New tab and tab search outside the scroller (#1705, #1881), and
//! drag-reorder with live displacement (#1642, #1749).
//!
//! Sizes, search admission and reveal come from `domain::tab_strip`; the
//! drag's geometry from `domain::tab_reorder`. This file measures the strip,
//! routes the pointer and paints.

mod panes;

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use crate::ui::tooltip::TooltipExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Arrival, FocusReturn, TabAction, WorkspaceView};
use crate::domain::commands::{display_shortcut, CommandId};
use crate::domain::file_icons::pixel::Picture;
use crate::domain::file_icons::IconPack;
use crate::domain::tab_reorder::{self, PanePlace};
use crate::domain::tab_strip::{self, SearchableTab, StripLayout, TAB_ACTIVE_MIN_WIDTH, TAB_BLEED};
use crate::domain::{paths, titlebar, wire};
use crate::model::workspace::{Leaving, PaneId};
use crate::ui::actions;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::icons;
use crate::ui::keyed;
use crate::ui::pane::{drop_links, folder_drop, EntryDrag, FolderDest, TrashDrag};
use crate::ui::pane_grip::PaneGrip;
use crate::ui::tab_search::{TabSearch, TabSearchEvent};
use crate::ui::theme::Tokens;
use crate::ui::window_chrome;

/// New tab: its 4px margin and 30px, after `.tab-area`'s gap
/// (`tabRoomAtFloor`'s buttons).
const NEW_TAB_WIDTH: f32 = 34.;
/// The tab search button: 30px after the area's gap (`searchWidth`).
const SEARCH_WIDTH: f32 = 30.;
/// Title bar left free to drag the window by, however crowded the tabs
/// (`TitleBar.svelte`: `.spacer { min-width: 32px }`, 16px in a window at
/// most 500px wide, PIX-2(g)).
const DRAG_RESERVE: f32 = 32.;
const DRAG_RESERVE_NARROW: f32 = 16.;
/// `@media (max-width: 500px)`: the window's width, which the app zoom
/// does not scale.
const NARROW_WINDOW: f32 = 500.;
/// The scroll arrows overlaid on each end of an overflowing strip.
const SCROLL_BUTTON_WIDTH: f32 = 24.;
/// `WindowTabBar.svelte`'s picker chevron: 12px, 1.5 round stroke
/// (the kit's 14px chevron was a different shape, PIX-4(f)).
const PICKER_CHEVRON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M3 4.5L6 7.5L9 4.5" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
/// Room an overflowing strip keeps beside a revealed tab for the arrow and
/// the edge fade.
const EDGE_FADE: f32 = tab_strip::EDGE_FADE;
/// Narrowest icon-only tab that keeps the usual padding before its icon.
const ICON_ONLY_PADDED: f32 = 40.;
/// `.tab-title`: its widest, and its fade at rest and under the close button.
const TITLE_MAX: f32 = 150.;
const TITLE_FADE: f32 = 16.;
const TITLE_FADE_HOVER: f32 = 34.;
/// Edge scrolling's frame.
const EDGE_FRAME: Duration = Duration::from_millis(16);

/// A tab's id and its box as painted.
type TabBox = (u64, Bounds<Pixels>);

/// Tab strip state owned by the window.
#[derive(Default)]
pub(super) struct TabStrip {
    /// The tab area as last painted (window pixels).
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The search button's bounds as last painted (the popover's anchor).
    search_button: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    /// The reveal inputs last acted on: a change (activation, count,
    /// layout, room) reveals the active tab; manual scrolling stays put.
    revealed: Cell<Option<RevealKey>>,
    /// The tab (by id) under a left press and where the press was, until it
    /// is released or travels far enough to drag ([`DraggedTab`]).
    press: Option<(u64, Point<Pixels>)>,
    /// The active tab (by id) once a drag pulls it off the strip: the tab
    /// behind it shows until the drag, whose [`DraggedTab::floating`] this
    /// watches, is gone (#2401).
    lifted: Option<(u64, Weak<Cell<bool>>)>,
    /// Edge scrolling while a tab is dragged; dropping it stops the scroll.
    edge: Option<Task<()>>,
    search: Option<(Entity<TabSearch>, Subscription)>,
    /// The layout's lead before the first tab this frame.
    lead: Cell<crate::ui::layout::StripLead>,
    /// The layout's strip and list gaps this frame (`TabSeam`).
    gaps: Cell<(f32, f32)>,
    /// The window is at most [`NARROW_WINDOW`] wide this frame.
    narrow: Cell<bool>,
    /// The active tab and the tab viewport as this frame's prepaint laid
    /// them out, for the island seam painted under them.
    active_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    view_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The `+` (or search) button's bounds, for a tight cutout tab strip's right end.
    strip_end_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// A split tab's inline rename (`.tab-rename-input`, #228).
    rename: Option<TabRename>,
    /// A tab's open context menu (`WindowTabMenu.svelte`).
    menu: Option<TabMenu>,
    /// Each tab's box as last painted, unlifted: the tab a file drag is
    /// over lifts, which moves its box, so `drag_over` cannot draw it, and
    /// its hitbox no longer covers its bottom edge, so the strip takes the
    /// drop (`file_drop_tab`).
    drop_boxes: Rc<std::cell::RefCell<Vec<TabBox>>>,
}

/// An open tab menu: its tab (by id), where the pointer was (window
/// pixels), the row with the keyboard, and whether that row shows it
/// (`:focus-visible`: arrow keys, not the pointer that opened it).
struct TabMenu {
    tab: u64,
    at: Point<Pixels>,
    selected: Option<usize>,
    lit: bool,
    focus: FocusHandle,
    /// No tooltip while it is open.
    _tooltips: crate::ui::tooltip::MenuGuard,
}

/// The tab being renamed (by id, so a reorder keeps it) and its field.
struct TabRename {
    tab: u64,
    input: Entity<InputState>,
    _sub: Subscription,
}

impl TabStrip {
    pub(super) fn clear_reveal(&self) {
        self.revealed.set(None);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RevealKey {
    active: usize,
    count: usize,
    layout: (i32, i32, i32),
    view: i32,
}

/// The strip's geometry this frame (CSS pixels, before zoom).
#[derive(Debug, Clone, Copy)]
struct Geometry {
    layout: StripLayout,
    search: bool,
    /// The tab viewport's widest: the strip's room after the buttons.
    room: f32,
    /// Padding after the last tab inside the scroller.
    trail: f32,
    arrows: bool,
    /// Padding before the first tab.
    lead: f32,
}

impl Geometry {
    fn content(&self) -> f32 {
        self.lead + self.layout.total_width + self.trail
    }

    /// The tab viewport's width: its slot, and once the strip overflows
    /// the bleed it overhangs New tab by, where the scroll extent's
    /// `trail` shows (`.tab-viewport`'s padding and negative margin hold
    /// in both states, #1734).
    fn view(&self) -> f32 {
        if self.layout.overflowing {
            self.room + TAB_BLEED
        } else {
            self.content().min(self.room)
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.content() - self.view()).max(0.)
    }

    /// Room kept beside a revealed tab.
    fn reveal_room(&self) -> f32 {
        if self.layout.overflowing {
            TAB_BLEED + if self.arrows { SCROLL_BUTTON_WIDTH } else { 0. } + EDGE_FADE
        } else {
            TAB_BLEED
        }
    }
}

/// A tab's label: inside a repository, its root and the folder; otherwise
/// the (disambiguated) folder name.
#[derive(Clone)]
enum TabLabel {
    Git(titlebar::GitTabLabel),
    Plain {
        title: String,
        folder: String,
    },
    /// A tab with two or more panes (#1935): each pane's folder, or the
    /// name it was renamed to (#228).
    Split(titlebar::SplitTabLabel),
}

impl TabLabel {
    /// The tab's icon as artwork (`TabIcon.svelte`): the branch glyph in a
    /// repository, a special folder's own icon, else the accent folder. A
    /// split tab's layout miniature is drawn, not artwork: the folder
    /// stands in for it where only artwork will do (the OS drag image).
    fn artwork(&self, tk: &Tokens, cx: &App) -> icons::Artwork {
        match self {
            TabLabel::Git(_) => icons::glyph("git-branch", tk.t.accent),
            TabLabel::Plain { folder, .. }
                if crate::domain::special_folders::special_folder_kind(folder).is_some() =>
            {
                icons::Artwork::for_entry(tk, folder, true, false, false, 16., cx)
            }
            _ => icons::glyph("tab-folder", tk.t.accent),
        }
    }

    fn text(&self) -> String {
        match self {
            TabLabel::Git(g) => match &g.repo {
                Some(repo) => format!("{repo} \u{203a} {}", g.name),
                None => g.name.to_string(),
            },
            TabLabel::Plain { title, .. } => title.clone(),
            TabLabel::Split(split) => split.title(),
        }
    }
}

impl WorkspaceView {
    /// The island seam (`ui::layout::seam`): built at paint time from the
    /// active tab and viewport bounds this frame's prepaint recorded.
    fn seam_layer(&self, lt: &crate::domain::layout::LayoutTokens, tk: &Tokens) -> AnyElement {
        let zoom = tk.scale;
        let t = lt.tab.clone();
        let active = self.tabs.active_bounds.clone();
        let view = self.tabs.view_bounds.clone();
        let height = tk.px(t.titlebar_height + t.surface_radius.max(1.0) + 1.0);
        crate::ui::layout::seam(zoom, height, move |bounds, window| {
            let device = window.scale_factor();
            Some(seam_in(&t, zoom, device, bounds, active.get(), view.get()))
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn seam(
        &self,
        t: &crate::domain::layout::TabSeam,
        zoom: f32,
        device: f32,
        bar: Bounds<Pixels>,
    ) -> crate::domain::island_seam::Seam {
        let (active, view) = (self.tabs.active_bounds.get(), self.tabs.view_bounds.get());
        seam_in(t, zoom, device, bar, active, view)
    }

    fn strip_geometry(&self, scale: f32) -> Geometry {
        let count = self.model.tabs().len();
        let reserve = if self.tabs.narrow.get() {
            DRAG_RESERVE_NARROW
        } else {
            DRAG_RESERVE
        };
        let (strip_gap, list_gap) = self.tabs.gaps.get();
        let search_width = strip_gap + SEARCH_WIDTH;
        let room = f32::from(self.tabs.area.get().size.width) / scale
            - (strip_gap + NEW_TAB_WIDTH)
            - reserve;
        // `WindowTabBar.svelte`'s `layoutFor`: the tabs' room with the
        // strip at its floor, and the start it can afford in that room.
        let (aligned, floor) = match self.tabs.lead.get() {
            crate::ui::layout::StripLead::Fixed(lead) => (lead, lead),
            crate::ui::layout::StripLead::Aligned(lead) => {
                (lead, crate::domain::island_seam::TAB_STRIP_PADDING)
            }
        };
        // The strip's bleed overhangs New tab and takes no room.
        let at_floor = room - floor;
        let start =
            |room: f32| tab_strip::strip_start(aligned, floor, room, count, TAB_ACTIVE_MIN_WIDTH);
        // Judged on the room without the button, so showing it cannot
        // un-crowd the tabs and hide it again; it stays while it is open.
        let search = self.tabs.search.is_some()
            || tab_strip::search_shown(
                count,
                &tab_strip::layout(
                    count,
                    at_floor - (start(at_floor) - floor),
                    TAB_ACTIVE_MIN_WIDTH,
                    list_gap,
                ),
            );
        let tabs_room = at_floor - if search { search_width } else { 0. };
        let lead = start(tabs_room);
        let space = tabs_room - (lead - floor);
        let minimum = if space > 0. {
            TAB_ACTIVE_MIN_WIDTH.min(space)
        } else {
            TAB_ACTIVE_MIN_WIDTH
        };
        let layout = tab_strip::layout(count, space, minimum, list_gap);
        let trail = if layout.overflowing { TAB_BLEED } else { 0. };
        Geometry {
            layout,
            search,
            room: (room - if search { search_width } else { 0. }).max(0.),
            trail,
            arrows: layout.overflowing && space >= 240.,
            lead,
        }
    }

    /// How far the strip is scrolled (CSS pixels).
    fn strip_scroll(&self, scale: f32) -> f32 {
        -f32::from(self.tabs.scroll.offset().x) / scale
    }

    fn set_strip_scroll(&self, to: f32, geometry: &Geometry, scale: f32) {
        let to = to.clamp(0., geometry.max_scroll());
        self.tabs.scroll.set_offset(point(px(-to * scale), px(0.)));
    }

    /// Reveals the active tab when what decides its place changed.
    fn reveal_active_tab(&self, geometry: &Geometry, scale: f32) {
        let active = self.model.active_index();
        let key = RevealKey {
            active,
            count: self.model.tabs().len(),
            layout: (
                geometry.layout.active_width.round() as i32,
                geometry.layout.inactive_width.round() as i32,
                geometry.layout.total_width.round() as i32,
            ),
            view: geometry.view().round() as i32,
        };
        if self.tabs.revealed.replace(Some(key)) == Some(key) {
            return;
        }
        let to = tab_strip::reveal_scroll(
            &geometry.layout,
            active,
            self.strip_scroll(scale),
            geometry.view(),
            geometry.reveal_room(),
            geometry.lead,
            geometry.trail,
        );
        self.set_strip_scroll(to, geometry, scale);
    }

    /// Activates the tab at `index` and reveals it, even if it already
    /// was the active one (search picks the current tab too); `how` the
    /// keyboard goes.
    pub(super) fn activate_and_reveal(
        &mut self,
        index: usize,
        how: FocusReturn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_address_edit(window, cx);
        self.model.activate_tab(index);
        self.tabs.revealed.set(None);
        self.focus_active_as(how, window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    fn scroll_tabs(&mut self, direction: f32, cx: &mut Context<Self>) {
        let scale = Tokens::get(cx).scale;
        let g = self.strip_geometry(scale);
        let step = (g.view() * 0.8).max(120.);
        self.set_strip_scroll(self.strip_scroll(scale) + direction * step, &g, scale);
        cx.notify();
    }

    // ── Tab search ───────────────────────────────────────────────────

    fn toggle_tab_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.search.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
            return;
        }
        let labels = self.tab_labels(cx);
        let tabs: Vec<SearchableTab> = self
            .model
            .tabs()
            .iter()
            .zip(labels)
            .enumerate()
            .map(|(index, (tab, (label, _)))| SearchableTab {
                index,
                title: label.text(),
                path: tab
                    .panes()
                    .iter()
                    .filter(|p| !self.pane_at_home(**p, cx))
                    .filter_map(|p| self.panes.get(p))
                    .map(|p| wire::display(p.read(cx).state.path()))
                    .collect::<Vec<_>>()
                    .join("\n"),
            })
            .collect();
        let current = self.model.active_index();
        // The list is a snapshot: a pick resolves to the tab it showed, by
        // id, wherever tabs opened, closed or moved meanwhile put it.
        let ids: Vec<u64> = self.model.tabs().iter().map(|t| t.id).collect();
        let search = cx.new(|cx| TabSearch::new(tabs, current, window, cx));
        let sub = cx.subscribe_in(
            &search,
            window,
            move |this, _, ev: &TabSearchEvent, w, cx| {
                this.tabs.search = None;
                let picked = match *ev {
                    TabSearchEvent::Select(i) => ids
                        .get(i)
                        .and_then(|id| this.model.tabs().iter().position(|t| t.id == *id)),
                    TabSearchEvent::Dismissed { .. } => None,
                };
                match picked {
                    Some(index) => this.activate_and_reveal(index, FocusReturn::Ordinary, w, cx),
                    None => {
                        this.focus_active(w, cx);
                        cx.notify();
                    }
                }
            },
        );
        self.tabs.search = Some((search, sub));
        cx.notify();
    }

    fn close_tab_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.search.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Where the island seam drew the selected tab's hole last frame (its
    /// recorded bounds), if the layout draws the seam.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seam_tab_bounds(&self) -> Option<Bounds<Pixels>> {
        self.tabs.active_bounds.get()
    }

    // ── Drag-reorder ─────────────────────────────────────────────────

    /// Where `at` falls along the strip's content (CSS pixels); `None` off
    /// the tab area (`tabAreaAtPoint`).
    fn content_x(&self, at: Point<Pixels>, scale: f32) -> Option<f32> {
        if !self.tabs.area.get().contains(&at) {
            return None;
        }
        let view = self.tabs.scroll.bounds();
        Some(f32::from(at.x - view.left()) / scale + self.strip_scroll(scale))
    }

    /// This window's dragged tab while it still belongs to the strip: not
    /// yet pulled off it, so a release off the strip leaves it home.
    fn strip_drag(&self, cx: &Context<Self>) -> Option<DraggedTab> {
        cx.active_drag_value::<DraggedTab>()
            .filter(|d| !d.floating.get() && d.source == cx.weak_entity())
            .cloned()
    }

    fn tab_drag_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = e.pressed_button == Some(MouseButton::Left);
        if let Some((tab, at)) = self.tabs.press {
            let travelled = (e.position - at).magnitude() >= f64::from(tab_reorder::DRAG_THRESHOLD);
            if !held || travelled {
                self.tabs.press = None;
            }
            if held && travelled {
                self.drag_tab(tab, at, window, cx);
            }
        }
        let Some(dragged) = self.strip_drag(cx) else {
            return;
        };
        if !held {
            // The release happened where this window could not see it.
            cx.stop_active_drag(window);
            return;
        }
        let scale = Tokens::get(cx).scale;
        let pulled_down = crate::domain::tab_transfer::should_vertical_detach(
            f32::from(dragged.start_y),
            f32::from(e.position.y),
            self.content_x(e.position, scale).is_none(),
            scale,
        );
        if pulled_down && self.model.tabs().len() <= 1 {
            // A window's only tab pulled down moves its window.
            cx.stop_active_drag(window);
            window.start_window_move();
        } else if pulled_down || !contains(window, e.position) {
            dragged.floating.set(true);
            self.show_tab_behind(&dragged, window, cx);
        } else {
            self.start_edge_scroll(window, cx);
        }
    }

    /// `dragged` has been pulled off the strip: if it is the active tab, the
    /// one behind it shows, so its panes take the drop (`pane_drop`).
    fn show_tab_behind(
        &mut self,
        dragged: &DraggedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Carried::Tab(tab) = dragged.carries else {
            return;
        };
        if self.model.active_tab().id != tab {
            return;
        }
        if let Some(behind) = self.model.tab_behind(self.model.active_index()) {
            self.tabs.lifted = Some((tab, Rc::downgrade(&dragged.floating)));
            self.activate_and_reveal(behind, FocusReturn::Ordinary, window, cx);
        }
    }

    /// Once its drag is over, a lifted tab that is still in this window
    /// comes back to the front, however the drag ended. Asked every frame.
    /// The app's active drag does not tell: on Wayland a drag outside the
    /// window is the compositor's, and may yet come back.
    pub(super) fn settle_lifted_tab(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lifted = self.tabs.lifted.as_ref();
        if lifted.is_none_or(|(_, drag)| drag.strong_count() > 0) {
            return;
        }
        cx.defer_in(window, |this, window, cx| {
            let lifted = this.tabs.lifted.take();
            if let Some(index) = lifted.and_then(|(tab, _)| this.model.tab_by_id(tab)) {
                this.activate_and_reveal(index, FocusReturn::Ordinary, window, cx);
            }
        });
    }

    /// While a dragged tab is held near an end of an overflowing strip,
    /// scroll toward it until the pointer leaves the edge or the strip
    /// ends (`startEdgeScroll`). Fractional travel accumulates, so a slow
    /// speed still moves.
    fn start_edge_scroll(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.tabs.edge.is_some() {
            return;
        }
        self.tabs.edge = Some(cx.spawn_in(window, async move |this, cx| {
            let mut desired: Option<f32> = None;
            let mut last = cx.background_executor().now();
            loop {
                cx.background_executor().timer(EDGE_FRAME).await;
                let now = cx.background_executor().now();
                let elapsed = now.duration_since(last).as_secs_f32().min(0.032);
                last = now;
                let go_on = this
                    .update_in(cx, |this, window, cx| {
                        this.edge_scroll_step(&mut desired, elapsed, window, cx)
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
            let _ = this.update(cx, |this, _| this.tabs.edge = None);
        }));
    }

    /// One frame of edge scrolling; false once it should stop.
    fn edge_scroll_step(
        &mut self,
        desired: &mut Option<f32>,
        elapsed: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.strip_drag(cx).is_none() {
            return false;
        }
        let scale = Tokens::get(cx).scale;
        let g = self.strip_geometry(scale);
        let pointer = window.mouse_position();
        let view = self.tabs.scroll.bounds();
        if pointer.y < view.top() || pointer.y > view.bottom() {
            return false;
        }
        let speed =
            tab_strip::edge_scroll_speed(f32::from(pointer.x - view.left()) / scale, g.view());
        if speed == 0. {
            return false;
        }
        let applied = self.strip_scroll(scale);
        // Another scroll (the wheel) moved the strip: continue from there.
        let from = match *desired {
            Some(d) if (d - applied).abs() < 1. => d,
            _ => applied,
        };
        let to = (from + speed * elapsed).clamp(0., g.max_scroll());
        *desired = Some(to);
        self.set_strip_scroll(to, &g, scale);
        cx.notify();
        if speed < 0. {
            to > 0.
        } else {
            to < g.max_scroll()
        }
    }

    /// The pressed tab `tab` starts to drag. While the pointer keeps near
    /// the strip it is a reorder; pulled off it (Chrome's tear-off) the tab
    /// floats, carried by the platform between windows where it can
    /// (Wayland), until released. Either way it is one GPUI drag: a ghost
    /// of the tab follows the pointer, Escape ends it with every other
    /// drag's, and the release decides where the tab goes
    /// ([`Self::drop_tab`], else [`DraggedTab::released`]).
    fn drag_tab(
        &mut self,
        tab: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.model.tab_by_id(tab) else {
            return;
        };
        let Some((label, _)) = self.tab_labels(cx).into_iter().nth(from) else {
            return;
        };
        let tk = Tokens::in_window(window, cx);
        let selected = from == self.model.active_index();
        let dragged = DraggedTab {
            source: cx.entity().downgrade(),
            source_window: window.window_handle(),
            carries: Carried::Tab(tab),
            count: self.model.tabs().len(),
            start_y: at.y,
            floating: Rc::default(),
            label,
        };
        let ghost = cx.new(|_| TabGhost {
            dragged: dragged.clone(),
            selected,
        });
        let (unclaimed, outside) = (dragged.clone(), dragged.clone());
        cx.start_drag(AnyDrag {
            view: ghost.into(),
            // `AnyDrag` takes an `Arc`; the drag never leaves the UI thread.
            #[allow(clippy::arc_with_non_send_sync)]
            value: std::sync::Arc::new(dragged),
            // The ghost sits 12px right of and below the pointer.
            cursor_offset: point(-tk.px(12.), -tk.px(12.)),
            cursor_style: None,
            external_payload_source: Some(Box::new(move |window, cx| outside.payload(window, cx))),
            on_unclaimed: Some(Box::new(move |at, window, cx| {
                unclaimed.released(at, window, cx);
            })),
            outside_image: None,
        });
        window.refresh();
    }

    /// Where a dragged tab would land if released now, as the tabs show
    /// it: those it passes move aside to its place, as `.tab-list.reordering`
    /// does. Its own strip shows it dimmed and outlined in that place, or
    /// at home while a tab not yet pulled off is beside the strip. A pane on
    /// another tab's title goes into that tab, which lights; nothing moves
    /// (#2594). Another window's strip opens a gap for it, under the pointer on the strip and
    /// after the last tab elsewhere over the window, where
    /// `DraggedTab::released` puts it. A floating tab moves nothing over its
    /// own window off the strip, where the release makes a window instead.
    fn tab_landing(&self, g: &Geometry, window: &Window, cx: &Context<Self>) -> Landing {
        let count = self.model.tabs().len();
        let rest = Landing {
            shifts: vec![0.0; count],
            dragged: None,
            arriving: None,
            joined: None,
        };
        let Some(dragged) = DraggedTab::in_flight(cx) else {
            return rest;
        };
        let Some(at) = (self.drag_point(window, cx)).filter(|at| contains(window, *at)) else {
            return rest;
        };
        let x = self.content_x(at, Tokens::get(cx).scale);
        let active = self.model.active_index();
        let slots = tab_reorder::slots(&g.layout, count, active, g.lead);
        let here = dragged.source == cx.entity().downgrade();
        let place = match dragged.carries {
            Carried::Pane(pane) => self.pane_place(g, at, here.then_some(pane), cx),
            Carried::Tab(_) => None,
        };
        if let Some(PanePlace::In(tab)) = place {
            return Landing {
                joined: Some(self.model.tabs()[tab].id),
                ..rest
            };
        }
        if let Some(tab) = self.whole_tab(dragged).filter(|_| here) {
            let Some(from) = self.model.tab_by_id(tab) else {
                return rest;
            };
            let to = match (place, x) {
                // Its own tab leaves a place free.
                (Some(PanePlace::Before(to)), _) => to - usize::from(to > from),
                (_, Some(x)) => tab_reorder::target_index(&slots, from, x),
                _ if dragged.floating.get() => return rest,
                _ => from,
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
        let index = match (place, x) {
            (Some(PanePlace::Before(index)), _) => index,
            (_, x) => x.map_or(count, |x| tab_reorder::insertion_index(&slots, x)),
        };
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

    /// The stand-in for a tab arriving from another window: dimmed and
    /// outlined in the gap the strip opens for it, as its own strip shows
    /// it (`.tab.dragging`).
    fn arriving_tab(
        &self,
        arriving: Option<(f32, f32, TabLabel)>,
        tab_box: Option<Bounds<Pixels>>,
        cx: &App,
    ) -> Option<AnyElement> {
        let (left, width, label) = arriving?;
        let tab_box = tab_box?;
        let tk = Tokens::get(cx);
        let scale = tk.scale;
        let view = self.tabs.scroll.bounds();
        let at = point(
            view.left() + px((left - self.strip_scroll(scale)) * scale),
            tab_box.top(),
        );
        let icon = tab_icon(&label, false, &tk, cx);
        Some(
            deferred(
                anchored().position(at).child(
                    div()
                        .id("tab-landing")
                        .test_support()
                        .relative()
                        .w(tk.px(width))
                        .h(tab_box.size.height)
                        .flex()
                        .items_center()
                        .gap(tk.px(6.))
                        .pl(tk.px(10.))
                        .pr(tk.px(8.))
                        .overflow_hidden()
                        .rounded(tk.radius(6.))
                        .opacity(0.5)
                        .bg(tk.c(|t| t.control_fill_secondary.over(t.tab_strip_shade())))
                        .text_size(tk.text_px(13.))
                        .text_color(tk.c(|t| t.text_primary))
                        .whitespace_nowrap()
                        .child(icon)
                        .child(label.text())
                        .child(
                            div()
                                .absolute()
                                .inset(px(3.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(tk.c(|t| t.accent)),
                        ),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// A dragged tab released at `at` over this window's strip goes there:
    /// to its place among its own tabs, or into this window from another.
    /// Released beside its strip without having been pulled off, it stays
    /// home. `false` elsewhere, where `DraggedTab::released` decides.
    fn drop_tab(
        &mut self,
        dragged: &DraggedTab,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let scale = Tokens::get(cx).scale;
        let Some(x) = self.content_x(at, scale) else {
            return !dragged.floating.get() && contains(window, at);
        };
        let g = self.strip_geometry(scale);
        let count = self.model.tabs().len();
        let slots = tab_reorder::slots(&g.layout, count, self.model.active_index(), g.lead);
        if dragged.source == cx.entity().downgrade() {
            match dragged.carries {
                Carried::Tab(tab) => {
                    if let Some(from) = self.model.tab_by_id(tab) {
                        let to = tab_reorder::target_index(&slots, from, x);
                        self.model.move_tab(from, to);
                        self.persist_session(cx);
                        cx.notify();
                    }
                }
                Carried::Pane(pane) => match self.strip_takes(at, Some(pane), cx) {
                    Some(Arrival::Into(tab)) => self.pane_into_tab(pane, tab, window, cx),
                    Some(Arrival::Tab(Some(to))) => match self.whole_tab(dragged) {
                        Some(tab) => {
                            let from = self.model.tab_by_id(tab).unwrap_or(to);
                            self.model.move_tab(from, to - usize::from(to > from));
                            self.persist_session(cx);
                            cx.notify();
                        }
                        None => self.pane_to_tab(pane, Some(to), window, cx),
                    },
                    _ => {}
                },
            }
            return true;
        }
        let Some(source) = dragged.source.upgrade() else {
            return false;
        };
        let to = match dragged.carries {
            Carried::Tab(_) => Some(Arrival::Tab(Some(tab_reorder::insertion_index(&slots, x)))),
            Carried::Pane(_) => self.strip_takes(at, None, cx),
        };
        if let Some(to) = to {
            dragged.arrive(source, self.client, to, cx);
        }
        true
    }

    /// Double-click (`startRename`): a split tab becomes active and its
    /// title an input holding the current title, selected.
    pub(super) fn start_tab_rename(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.model.tabs().get(index) else {
            return;
        };
        if !titlebar::can_rename_tab(tab.panes().len()) {
            return;
        }
        let tab_id = tab.id;
        self.end_address_edit(window, cx);
        self.model.activate_tab(index);
        let text = self
            .tab_labels(cx)
            .get(index)
            .map(|(label, _)| label.text())
            .unwrap_or_default();
        let len = text.len();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        input.update(cx, |st, cx| {
            st.focus(window, cx);
            st.set_selected_range(0..len, cx);
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.commit_tab_rename(window, cx)
                }
                _ => {}
            },
        );
        self.tabs.rename = Some(TabRename {
            tab: tab_id,
            input,
            _sub: sub,
        });
        self.persist_session(cx);
        cx.notify();
    }

    /// Enter or leaving the field (`commitRename`).
    fn commit_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.tabs.rename.take() else {
            return;
        };
        let text = rename.input.read(cx).value().to_string();
        if let Some(index) = self.model.tab_by_id(rename.tab) {
            self.rename_tab(index, &text, cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Escape: the tab keeps its title.
    fn cancel_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.rename.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// A right press on tab `index` opens its menu at the pointer, its first
    /// enabled row focused.
    fn open_tab_menu(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.model.tabs().get(index) else {
            return;
        };
        if self.tabs.rename.as_ref().is_some_and(|r| r.tab == tab.id) {
            return;
        }
        let items = self.tab_menu_items(index, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.tabs.menu = Some(TabMenu {
            tab: tab.id,
            at,
            selected: tab_strip::tab_menu_step(&items, None, 1),
            lit: false,
            focus,
            _tooltips: crate::ui::tooltip::MenuGuard::new(window, cx),
        });
        cx.notify();
    }

    fn tab_menu_items(&self, index: usize, cx: &App) -> [tab_strip::TabMenuItem; 5] {
        let can_restore = self.has_live_closed_pane() || !AppState::get(cx).closed_tabs.is_empty();
        tab_strip::tab_menu_items(self.model.tabs().len(), index, can_restore)
    }

    /// Closes the tab menu (Escape, an outside press, the window resizing
    /// or losing focus); the keyboard goes back to the list.
    pub(super) fn close_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.menu.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// The open menu's tab menu row `row` chosen: the menu closes, then the
    /// action runs.
    fn choose_tab_menu(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        use tab_strip::TabMenuAction as A;
        let Some(menu) = self.tabs.menu.take() else {
            return;
        };
        let Some(index) = self.model.tab_by_id(menu.tab) else {
            return cx.notify();
        };
        let items = self.tab_menu_items(index, cx);
        let Some(item) = items.get(row).filter(|i| !i.disabled) else {
            return cx.notify();
        };
        self.focus_active(window, cx);
        match item.action {
            A::Close => self.run_tab(TabAction::Close(index), window, cx),
            A::CloseOthers => self.run_tab(TabAction::CloseOthers(index), window, cx),
            A::CloseRight => self.run_tab(TabAction::CloseRight(index), window, cx),
            A::Duplicate => self.run_tab(TabAction::Duplicate(index), window, cx),
            A::Reopen => self.run(CommandId::RestoreClosedTab, window, cx),
        }
        cx.notify();
    }

    fn tab_menu_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self
            .tabs
            .menu
            .as_ref()
            .and_then(|m| self.model.tab_by_id(m.tab))
        else {
            return;
        };
        let items = self.tab_menu_items(index, cx);
        match e.keystroke.key.as_str() {
            "escape" => self.close_tab_menu(window, cx),
            key @ ("down" | "up") => {
                if let Some(menu) = self.tabs.menu.as_mut() {
                    let step = if key == "down" { 1 } else { -1 };
                    menu.selected = tab_strip::tab_menu_step(&items, menu.selected, step);
                    menu.lit = true;
                }
                cx.notify();
            }
            "enter" | "space" => {
                if let Some(row) = self.tabs.menu.as_ref().and_then(|m| m.selected) {
                    self.choose_tab_menu(row, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// `WindowTabMenu.svelte`: min 190px, 4px padding, the solid background
    /// with the surface stroke, `--radius-md` and the flyout shadow; 13px
    /// rows padded 6/10 at `--radius-sm`, hovered or keyboard-focused rows
    /// on `--control-fill-secondary`, disabled ones tertiary; 1px dividers
    /// inset 4/6.
    fn render_tab_menu(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.tabs.menu.as_ref()?;
        let index = self.model.tab_by_id(menu.tab)?;
        let items = self.tab_menu_items(index, cx);
        let fill = tk.c(|t| t.control_fill_secondary.over(t.background));
        let rows = items.iter().enumerate().flat_map(|(row, item)| {
            let lit = menu.lit && menu.selected == Some(row);
            let sep = item.separator_before.then(|| {
                div()
                    .h(px(1.))
                    .my(tk.px(4.))
                    .mx(tk.px(6.))
                    .bg(tk.c(|t| t.divider))
                    .into_any_element()
            });
            let label = item.label;
            let enabled = !item.disabled;
            let row_el = div()
                .id(("tab-menu-item", row))
                .test_support()
                .px(tk.px(10.))
                .py(tk.px(6.))
                .rounded(tk.radius(8.))
                .text_size(tk.text_px(13.))
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .text_color(if enabled {
                    tk.c(|t| t.text_primary)
                } else {
                    tk.c(|t| t.text_tertiary)
                })
                .when(lit, |d| d.bg(fill))
                .when(enabled, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(fill)).on_click(
                        cx.listener(move |this, _, w, cx| this.choose_tab_menu(row, w, cx)),
                    )
                })
                .child(label.test_text(label))
                .into_any_element();
            sep.into_iter().chain(std::iter::once(row_el))
        });
        Some(
            deferred(
                anchored()
                    .position(menu.at)
                    .snap_to_window_with_margin(tk.px(8.))
                    .child(
                        crate::ui::menus::menu_card(
                            "tab-menu",
                            crate::ui::menus::MenuStyle::Caret,
                            tk,
                            cx,
                        )
                        .track_focus(&menu.focus)
                        .on_key_down(cx.listener(Self::tab_menu_key))
                        .on_mouse_down_out(crate::ui::modal::outside_press(
                            cx.listener(|this, _, w, cx| this.close_tab_menu(w, cx)),
                        ))
                        .min_w(tk.px(190.))
                        .children(rows),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    // ── Rendering ────────────────────────────────────────────────────

    /// Tab `id`'s active pane and its folder, where a drop on the tab goes
    /// (`windowTabsManager.getTabPath`). A home screen has none: the folder
    /// behind it is out of sight.
    fn tab_folder(&self, id: u64, cx: &App) -> Option<FolderDest> {
        let tab = self.model.tabs().iter().find(|t| t.id == id)?;
        let pane = self.panes.get(&tab.active)?.clone();
        if self.pane_at_home(tab.active, cx) {
            return None;
        }
        let path = pane.read(cx).state.path().to_string();
        (!path.is_empty() && !crate::model::trash::is_location(&path)).then_some((pane, path))
    }

    /// The tab under the pointer, by the tabs' last painted, unlifted
    /// boxes: the tab a file drag lights and its drop goes to.
    fn tab_at(&self, window: &Window) -> Option<u64> {
        let at = window.mouse_position();
        let boxes = self.tabs.drop_boxes.borrow();
        Some(boxes.iter().find(|(_, b)| b.contains(&at))?.0)
    }

    /// The tab a file drag is over (`fileDropTargetTabId`). An entry drag
    /// lights no tab its drop would leave unchanged (`refreshHover`'s
    /// `isNoOpDropPath`).
    fn file_drop_tab(&self, window: &Window, cx: &App) -> Option<u64> {
        let entries = cx.active_drag_value::<EntryDrag>();
        let files = entries.is_some()
            || cx.active_drag_value::<TrashDrag>().is_some()
            || cx.active_drag_value::<ExternalPaths>().is_some();
        let id = self.tab_at(window).filter(|_| files)?;
        let (_, dest) = self.tab_folder(id, cx)?;
        let idle = entries.is_some_and(|d| {
            crate::model::mutations::drop_sources(d.paths(), &wire::native(&dest), true).is_empty()
        });
        (!idle).then_some(id)
    }

    /// Each tab's label, and its pane's path.
    fn tab_labels(&self, cx: &App) -> Vec<(TabLabel, String)> {
        // Off: every tab reads as its plain folder (#471).
        let git_titles = AppState::get(cx).settings.tab_title_git_root;
        let pane_path = |id: &crate::model::workspace::PaneId| {
            self.panes
                .get(id)
                .map(|p| p.read(cx).state.path().to_string())
                .unwrap_or_default()
        };
        // Split tabs name every pane (`splitTabDisplay`), told apart among
        // themselves (#2443); they take no part in the disambiguation of the
        // other tabs or the repository title.
        let splits: Vec<Option<titlebar::SplitTabLabel>> = self
            .model
            .tabs()
            .iter()
            .map(|t| {
                let rects = self.staying(t).rects();
                let ids: Vec<_> = rects.iter().map(|&(id, ..)| id).collect();
                (rects.len() > 1).then(|| titlebar::SplitTabLabel {
                    panes: rects
                        .iter()
                        .zip(self.pane_names(&ids, cx))
                        .map(|(&(id, x, y, w, h), name)| titlebar::SplitPaneTitle {
                            name,
                            focused: id == t.active,
                            rect: [x, y, w, h],
                        })
                        .collect(),
                    custom: t.name.clone(),
                })
            })
            .collect();
        let (tab_paths, roots): (Vec<String>, Vec<Option<String>>) = self
            .model
            .tabs()
            .iter()
            .zip(&splits)
            .filter(|(_, split)| split.is_none())
            .map(|(t, _)| match self.panes.get(&t.active) {
                Some(_) if self.pane_at_home(t.active, cx) => (super::home::TITLE.into(), None),
                Some(p) => {
                    let pane = p.read(cx);
                    (
                        pane.state.path().to_string(),
                        pane.repo_root().filter(|_| git_titles).map(str::to_string),
                    )
                }
                None => (String::new(), None),
            })
            .unzip();
        // Tabs inside a repository show its root and the folder (#471);
        // the rest disambiguate against each other (`tab-display`).
        let plain: Vec<String> = tab_paths
            .iter()
            .zip(&roots)
            .filter(|(_, r)| r.is_none())
            .map(|(p, _)| p.clone())
            .collect();
        let drive_name = |p: &str| crate::ui::drives::name_of_root(p, cx);
        let mut plain_titles = paths::disambiguate_titles(&plain, &drive_name).into_iter();
        let mut singles = tab_paths.into_iter().zip(roots).map(|(p, root)| {
            let label = match root {
                Some(root) => TabLabel::Git(titlebar::git_tab_label(&p, &root, &drive_name)),
                None => TabLabel::Plain {
                    title: wire::display(&plain_titles.next().unwrap_or_default()),
                    folder: paths::basename(&p).to_string(),
                },
            };
            (label, p)
        });
        self.model
            .tabs()
            .iter()
            .zip(splits)
            .map(|(t, split)| match split {
                Some(split) => (TabLabel::Split(split), pane_path(&t.active)),
                None => singles.next().unwrap_or_else(|| {
                    (
                        TabLabel::Plain {
                            title: String::new(),
                            folder: String::new(),
                        },
                        String::new(),
                    )
                }),
            })
            .collect()
    }

    /// What the active tab calls its panes, where it is split.
    #[cfg(any(test, feature = "test-support"))]
    pub fn tab_pane_names(&self, cx: &App) -> Vec<String> {
        match self.tab_labels(cx).swap_remove(self.model.active_index()).0 {
            TabLabel::Split(split) => split.panes.into_iter().map(|p| p.name).collect(),
            _ => Vec::new(),
        }
    }

    /// Whether the strip ends after its last button, leaving the desktop
    /// beside it: there is nothing at its far end, and the window can be seen
    /// through.
    pub(super) fn strip_stops_at_last_tab(
        lt: &crate::domain::layout::LayoutTokens,
        window: &Window,
        cx: &App,
    ) -> bool {
        lt.placement.tab_strip_extent == crate::domain::layout::TabStripExtent::TightWhenNoControls
            && !window_chrome::draws_controls(cx)
            && crate::ui::layout::window_material(window, cx).is_some()
    }

    /// Whether the tab strip shows under `lt`. A file picker has a header in its place.
    pub(super) fn shows_tab_strip_for(
        &self,
        lt: &crate::domain::layout::LayoutTokens,
        cx: &App,
    ) -> bool {
        let app = AppState::get(cx);
        let controls_hold = lt.placement.single_tab_controls
            == crate::domain::layout::SingleTabControlsPlace::HoldTitleRow;
        let held_open = titlebar::title_row_held_open(
            self.integrated_title_bar,
            controls_hold && app.settings.show_window_controls,
            app.window_os.is_mac(),
        );
        self.file_picker.is_none() && titlebar::show_tab_strip(self.model.tabs().len(), held_open)
    }

    /// Whether the tab strip shows. A file picker has a header in its place.
    pub(super) fn shows_tab_strip(&self, cx: &App) -> bool {
        let app = AppState::get(cx);
        let controls_hold = !crate::ui::layout::single_tab_controls_in_notch(cx);
        let held_open = titlebar::title_row_held_open(
            self.integrated_title_bar,
            controls_hold && app.settings.show_window_controls,
            app.window_os.is_mac(),
        );
        self.file_picker.is_none() && titlebar::show_tab_strip(self.model.tabs().len(), held_open)
    }

    /// The title row: a 38px bar in the strip shade with the tabs on its
    /// bottom edge, the active tab cut out of the shade in the pane colour
    /// under a 2px accent edge, New tab and (when tabs crowd) tab search
    /// after the strip, then (off macOS) the window controls. The bar drags
    /// the window and a double click maximizes it (gpui-component's
    /// `TitleBar`). `None` while the row is hidden, which also ends a drag.
    pub(super) fn render_title_bar(
        &mut self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lt = crate::ui::layout::tokens(window, cx);
        let count = self.model.tabs().len();
        let shown = self.shows_tab_strip_for(&lt, cx);
        // Tabs opened or closed under a drag end it, as does the strip
        // going away.
        if self
            .strip_drag(cx)
            .is_some_and(|d| !shown || d.count != count)
        {
            cx.stop_active_drag(window);
        }
        if !shown {
            self.tabs.press = None;
            self.tabs.search = None;
            return None;
        }
        let scale = tk.scale;
        // The layout's seam (`domain::layout::TabSeam`): its lead, the row
        // under the strip, and whether quads draw it (a flat seam) or the
        // island raster does (`ui::layout::raster_seam`).
        let cutout_mode = lt.cutout.is_some();
        // Over a window material what lies beneath a title is see-through,
        // so no overlay colour can fade into it (`tab_title`), and so it is
        // over a wallpaper where the tabs stand on the bare body (Terminal).
        let faded = crate::ui::layout::window_material(window, cx).is_none()
            && !((lt.frame.is_some() || lt.cutout.is_some()) && lt.backdrop.shown());
        let raster = crate::ui::layout::raster_seam(&lt);
        let base_row = lt.tab.base_row;
        let bar_h = lt.tab.titlebar_height;
        // The open tab rises above the strip only where the desktop shows
        // beside it; an opaque window's strip fills the row to the top.
        let see_through = crate::ui::layout::window_material(window, cx).is_some();
        let tab_raise = (lt.cutout.filter(|_| see_through)).map_or(0., |c| c.tab_raise);
        let tab_h = if lt.cutout.is_some() {
            bar_h - tab_raise
        } else {
            lt.tab.tab_height
        };
        let active_tab_h = if lt.cutout.is_some() { bar_h } else { tab_h };
        let tab_mb = lt.tab.tab_margin_bottom;
        let fillets_on = lt.tab.fillets;
        let active_accent_bar = lt.tab.active_accent_bar;
        let active_border = lt.tab.active_border;
        let rest_border = lt.tab.border;
        let active_shadows = lt.tab.active_shadows.clone();
        let right_rule = lt.tab.right_rule;
        let inactive_pad = lt.tab.pad;
        let active_weight = if lt.tab.active_semibold {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        };
        let show_separator = lt.tab.show_separator;
        let mono_font = lt
            .chrome_mono
            .then(|| crate::ui::layout::mono_font(&lt, cx));
        let area_left = if self.integrated_title_bar {
            crate::domain::titlebar::TRAFFIC_LIGHT_INSET
        } else {
            0.0
        };
        self.tabs
            .lead
            .set(crate::ui::layout::strip_lead(&lt, area_left));
        self.tabs.gaps.set((lt.tab.strip_gap, lt.tab.list_gap));
        self.tabs
            .narrow
            .set(f32::from(window.viewport_size().width) <= NARROW_WINDOW);
        let g = self.strip_geometry(scale);
        self.reveal_active_tab(&g, scale);
        let labels = self.tab_labels(cx);
        let active = self.model.active_index();
        let landing = self.tab_landing(&g, window, cx);
        let (shifts, dragged) = (landing.shifts, landing.dragged);
        let tab_box = self.tabs.drop_boxes.borrow().first().map(|(_, b)| *b);
        let arriving = self.arriving_tab(landing.arriving, tab_box, cx);
        // The surface the active tab shows: the pane's (a flat seam or
        // standalone card paints it), or the window body / titlebar surface
        // through the raster's hole.
        let viewport = window.viewport_size();
        let (vw, vh) = (
            f32::from(viewport.width) / scale,
            f32::from(viewport.height) / scale,
        );
        let body = crate::ui::layout::body_at(&lt, vw / 2.0, bar_h / 2.0, vw, vh);
        let under_tab = lt
            .tab
            .titlebar
            .map_or(body, |t| crate::domain::layout::over_any(t, body));
        let pane_fill = if let Some(c) = lt.cutout {
            crate::ui::theme::hsla(c.frame)
        } else if raster {
            crate::ui::theme::hsla(under_tab)
        } else if let Some(fill) = lt.tab.active_fill {
            crate::ui::theme::hsla(fill.over(body))
        } else {
            // A tab without a fill of its own (Terminal) shows the body.
            crate::ui::theme::hsla(body)
        };
        let filled = !raster && lt.tab.active_fill.is_some();
        let strip = if let Some(c) = lt.cutout {
            c.strip_fill.over(body)
        } else if raster {
            lt.tab.shade.over(under_tab)
        } else if lt.tab.shade.3 > 0 {
            tk.t.tab_strip_shade()
        } else {
            // No strip shade (Terminal): the tabs float on the window body.
            body
        };
        // What shows through an inactive tab, which its title fades into:
        // the strip.
        let strip = crate::ui::theme::hsla(strip);
        let inactive_text = lt
            .tab
            .inactive_text
            .map(crate::ui::theme::hsla)
            .unwrap_or_else(|| tk.c(|t| t.text_secondary));
        let tab_radius = lt.tab.tab_radius;
        let (hover_pill, pill_radius) = (lt.tab.hover_pill, lt.tab.pill_radius);
        let bottom_radius = lt.tab.bottom_radius;
        let active_bounds = self.tabs.active_bounds.clone();
        active_bounds.set(None);
        let pill = tk.c(|t| t.control_fill_secondary.over(t.tab_strip_shade()));
        let divider = tk.c(|t| t.divider.over(t.tab_strip_shade()));
        let primary = tk.c(|t| t.text_primary);
        let active_text = lt.tab.active_text.map_or(primary, crate::ui::theme::hsla);
        let taking = (landing.joined).or_else(|| self.file_drop_tab(window, cx));
        self.tabs.drop_boxes.borrow_mut().clear();
        let lift = crate::ui::layout::len(tk, 1.);
        let ids: Vec<u64> = self.model.tabs().iter().map(|t| t.id).collect();
        let tabs: Vec<AnyElement> = labels
            .into_iter()
            .enumerate()
            .map(|(i, (label, path))| {
                let selected = i == active;
                let icon_only = !selected && g.layout.icon_only;
                let is_dragged = dragged == Some(i);
                let width = g.layout.width_of(i, active);
                // A separator sits on a tab's right edge, hidden beside the
                // active tab and while tabs move (`default.css`).
                let separator = show_separator
                    && !selected
                    && i + 1 != active
                    && i + 1 < count
                    && dragged.is_none();
                let right_rule_here =
                    right_rule.filter(|_| !selected && i + 1 != active && dragged.is_none());
                let tip: SharedString = wire::display(&path).into();
                let tab_id = self.model.tabs()[i].id;
                let rename_field = self
                    .tabs
                    .rename
                    .as_ref()
                    .filter(|r| r.tab == tab_id)
                    .map(|r| r.input.clone());
                let renaming = rename_field.is_some();
                // `.window-tab { font-size: 12px; letter-spacing: -0.01em }`
                // (`window-tab-bar.css`): -0.12px, not the body's -0.14.
                let tab = div()
                    .id(("tab", i))
                    .test_support()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(tk.px(8.))
                    .when(!selected, |d| d.h(tk.px(tab_h)))
                    .when(selected, |d| d.h(tk.px(active_tab_h)))
                    .mb(tk.px(tab_mb))
                    .when_some(mono_font.clone(), |d, f| d.font_family(f))
                    .text_size(tk.text_px(12.))
                    .letter_spacing(tk.tracking(-0.01, 12.))
                    .group("tab")
                    .relative()
                    .left(tk.px(shifts.get(i).copied().unwrap_or(0.)))
                    .map(|d| strip_share(d, width, tk.scale))
                    // An icon-only tab keeps its icon where it was, and
                    // centres it only once too narrow for the padding.
                    .map(|d| {
                        if icon_only && width < ICON_ONLY_PADDED {
                            d.justify_center()
                        } else {
                            // `.tab.active` keeps `--tab-pad-l`/`-r`.
                            let [l, r] = if selected { [12., 5.] } else { inactive_pad };
                            d.pl(tk.px(l)).pr(tk.px(r))
                        }
                    })
                    // `--rt`: the layout's radius, never more than half
                    // the tab's width.
                    .rounded_t(crate::ui::layout::len(tk, tab_radius.min(width / 2.)))
                    .when(bottom_radius > 0.0, |d| {
                        d.rounded_b(crate::ui::layout::len(tk, bottom_radius.min(width / 2.)))
                    })
                    .when(active_accent_bar, |d| d.border_t(tk.px(2.)))
                    .map(|d| {
                        if selected {
                            // Under the raster seam the tab is a hole in
                            // the strip: it paints nothing.
                            let cell = active_bounds.clone();
                            let top_border = if active_accent_bar {
                                tk.px(2.)
                            } else if let Some(b) = active_border {
                                crate::ui::layout::len(tk, b.width)
                            } else {
                                px(0.)
                            };
                            d.when(filled, |d| d.bg(pane_fill))
                                .child(
                                    // Pinned to the tab's corner: an absolute
                                    // child sits inside its parent's top border,
                                    // so restore the border box for the seam's
                                    // contour (`tabEl.getBoundingClientRect()`).
                                    canvas(
                                        move |mut b, _, _| {
                                            b.origin.y -= top_border;
                                            b.size.height += top_border;
                                            cell.set(Some(b));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                )
                                .when(active_accent_bar, |d| d.border_color(tk.c(|t| t.accent)))
                                .when_some(active_border, |d, b| {
                                    d.border(crate::ui::layout::len(tk, b.width))
                                        .border_color(crate::ui::theme::hsla(b.color))
                                })
                                .when(!active_shadows.is_empty(), |d| {
                                    d.shadow(crate::ui::layout::shadows(tk, &active_shadows))
                                })
                                .font_weight(active_weight)
                                .text_color(active_text)
                        } else {
                            // `.tab:hover::before`: a pill inset 4/2/3/2px
                            // (the 2px top border included). Beside the
                            // active tab it keeps 10px clear of that tab's
                            // foot (`.tab.before-active`, `.after-active`).
                            let inset =
                                |beside: bool| tk.px(if beside && fillets_on { 10. } else { 2. });
                            d.when(active_accent_bar, |d| d.border_color(transparent_black()))
                                .when_some(rest_border, |d, b| {
                                    d.border(crate::ui::layout::len(tk, b.width))
                                        .border_color(crate::ui::theme::hsla(b.color))
                                })
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(inactive_text)
                                .hover(move |s| s.text_color(primary))
                                .when(hover_pill, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .top(tk.px(2.))
                                            .left(inset(i == active + 1))
                                            .right(inset(i + 1 == active))
                                            .bottom(tk.px(3.))
                                            .rounded(tk.radius(pill_radius))
                                            .bg(pill)
                                            .invisible()
                                            .group_hover("tab", |s| s.visible()),
                                    )
                                })
                        }
                    })
                    // The dragged tab stands, dimmed and outlined, where it
                    // will land (`.tab.dragging`).
                    .when(is_dragged, |d| {
                        d.opacity(0.5).child(
                            div()
                                .absolute()
                                .inset(px(3.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(tk.c(|t| t.accent)),
                        )
                    })
                    .gtk_tooltip(tip.clone())
                    // Files dropped on a tab go into its folder (AUD-3): the
                    // strip takes the drop.
                    .on_prepaint({
                        let boxes = self.tabs.drop_boxes.clone();
                        let lit = taking == Some(ids[i]);
                        let (id, lift) = (ids[i], if lit { lift } else { px(0.) });
                        move |b, _, _| boxes.borrow_mut().push((id, b + point(px(0.), lift)))
                    })
                    .when(taking == Some(ids[i]), |d| file_drop_target(d, tk))
                    // A press on a tab must not start a window move, and its
                    // double click must not maximize.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, _| {
                            // The rename field owns the pointer.
                            if renaming {
                                return;
                            }
                            window.prevent_default();
                            this.tabs.press = Some((tab_id, e.position));
                        }),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if renaming {
                            return;
                        }
                        if e.click_count() >= 2
                            && titlebar::can_rename_tab(this.model.tabs()[i].panes().len())
                        {
                            return this.start_tab_rename(i, w, cx);
                        }
                        this.end_address_edit(w, cx);
                        this.model.activate_tab(i);
                        this.focus_active(w, cx);
                        this.persist_session(cx);
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |this, _, w, cx| this.run_tab(TabAction::Close(i), w, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .opacity(if selected { 1.0 } else { 0.85 })
                            .child(tab_icon(&label, selected, tk, cx)),
                    )
                    .when(!icon_only, |d| {
                        let close = div()
                            .id(("tab-close", i))
                            .test_support()
                            .flex_none()
                            // `.tab-close { margin-left: -4px }`: the x sits
                            // closer to the title than the 8px gap (#363).
                            .ml(-tk.px(4.))
                            .size(tk.px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .text_color(tk.c(|t| t.text_tertiary))
                            // An inactive tab's button overlays the end of
                            // its title and shows on hover; it reserves no
                            // room (`.tab:not(.active) .tab-close`).
                            .when(!selected, |d| {
                                d.absolute()
                                    .right(tk.px(5.))
                                    .top(tk.px(5.))
                                    .invisible()
                                    .group_hover("tab", |s| s.visible())
                            })
                            .hover(move |s| s.bg(pill).text_color(primary))
                            .gtk_tooltip("Close")
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.run_tab(TabAction::Close(i), w, cx);
                            }))
                            .child(Icon::new(IconName::X).with_size(tk.px(12.)));
                        let fade = if !faded {
                            None
                        } else if selected {
                            Some(TitleFade::Fixed(pane_fill))
                        } else {
                            Some(TitleFade::Hover {
                                rest: strip,
                                hover: if hover_pill { pill } else { strip },
                            })
                        };
                        let d = match rename_field.clone() {
                            Some(input) => d.child(
                                div()
                                    .id("tab-rename-input")
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .max_w(tk.px(130.))
                                    .capture_key_down(cx.listener(
                                        |this, e: &KeyDownEvent, w, cx| {
                                            if e.keystroke.key == "escape" {
                                                cx.stop_propagation();
                                                this.cancel_tab_rename(w, cx);
                                            }
                                        },
                                    ))
                                    .child(
                                        crate::ui::field::TextField::new(
                                            "tab-rename-field",
                                            crate::ui::field::Field::TabRename,
                                            &input,
                                        )
                                        .w_full(),
                                    ),
                            ),
                            None => d.child(tab_title(label, i, selected, fade, tk)),
                        };
                        d.child(close)
                    })
                    .when(separator, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-1.))
                                .top(tk.px(8.))
                                .bottom(tk.px(8.))
                                .w(px(1.))
                                .bg(divider)
                                .opacity(0.5),
                        )
                    })
                    // A raised tab with no lower edge; the one shown stands
                    // taller and over the line the others sit on.
                    .when_some(tk.bevel, |d, b| {
                        d.shadow(bevel::tab_edge(&b, tk))
                            .when(!selected, |d| d.h(tk.px(tab_h - 3.)).mb(tk.px(1.)))
                    })
                    .when_some(right_rule_here, |d, rule| {
                        d.child(
                            div()
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .w(px(1.))
                                .bg(crate::ui::theme::hsla(rule)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                            cx.stop_propagation();
                            this.open_tab_menu(i, e.position, w, cx);
                        }),
                    )
                    // `handleTabKeydown`: F2 renames it.
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                        if e.keystroke.key == "f2" && !e.keystroke.modifiers.modified() {
                            cx.stop_propagation();
                            this.start_tab_rename(i, w, cx);
                        }
                    }));
                // `role="tab" tabindex="0"`: Enter and Space activate it on
                // their press and keep the keyboard (`handleTabKeydown`);
                // the pointer has its own.
                let activate = keyed::press(cx, move |this, w, cx| {
                    this.activate_and_reveal(i, FocusReturn::Stay, w, cx)
                });
                let stop = keyed::Stop {
                    id: SharedString::from(format!("window-tab-{tab_id}")),
                    radius: tk.px(8.),
                    keys: keyed::Keys::KeyDown,
                    click: false,
                };
                keyed::control(tab, stop, activate, tk, window, cx).into_any_element()
            })
            .collect();

        let scroll = self.strip_scroll(scale);
        // `.new-tab-btn` is 30px; the compact sheet's control height stands
        // in for its compact size.
        let btn_h = lt.tab.control_height.min(30.);
        let arrow = |id: &'static str, glyph: &'static str, direction: f32| {
            let stroke = tk.c(|t| t.surface_stroke.over(t.tab_strip_shade()));
            div()
                .id(id)
                .test_support()
                .absolute()
                .bottom(tk.px(base_row))
                // `.tab-scroll-btn` sits at the scroll group's ends: after
                // the lead, and the bleed inside the viewport's far edge.
                .when(direction < 0., |d| d.left(tk.px(g.lead)))
                .when(direction > 0., |d| d.right(tk.px(TAB_BLEED)))
                .w(tk.px(SCROLL_BUTTON_WIDTH))
                .h(tk.px(btn_h))
                .mb(tk.px(2.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(strip)
                .border_1()
                .border_color(transparent_black())
                .text_size(tk.text_px(20.))
                .text_color(tk.c(|t| t.text_secondary))
                .hover(move |s| s.bg(pill).border_color(stroke).text_color(primary))
                .child(glyph)
        };
        // `.tab-scroll-btn` is a `<button>`, a stop only while it is shown
        // (`disabled` otherwise): the start one is ahead of the tabs in the
        // page's order, so its stop is painted before them.
        let arrow_stop = |id: &'static str, direction: f32, cx: &mut Context<Self>| {
            let press = keyed::press(cx, move |this, _, cx| this.scroll_tabs(direction, cx));
            let stop = keyed::Stop {
                id: id.into(),
                radius: px(4.),
                keys: keyed::Keys::Button,
                click: true,
            };
            (stop, press)
        };
        // `.fade-start`/`.fade-end`: an overflowing strip fades its tabs out
        // under each end that has more to scroll to, solid under the arrow
        // and ramping over the next 24px (`--tab-edge-fade`). A mask in the
        // WebView; here the strip's own colour drawn over the tabs. The mask
        // is the viewport's, which overhangs the scroll group by the bleed,
        // so it also hides what lies outside the group: the lead at the
        // start, the bleed at the end.
        let (fade_start, fade_end) =
            tab_strip::edge_fade(g.layout.overflowing, scroll, g.max_scroll());
        let solid = if g.arrows { SCROLL_BUTTON_WIDTH } else { 0. };
        let edge_fade = |id: &'static str, start: bool| {
            let solid = solid + if start { g.lead } else { TAB_BLEED };
            let clear = strip.opacity(0.);
            let (from, to) = if start {
                (strip, clear)
            } else {
                (clear, strip)
            };
            div()
                .id(id)
                .test_support()
                .absolute()
                .top_0()
                .bottom_0()
                .w(tk.px(solid + EDGE_FADE))
                .when(start, |d| d.left_0())
                .when(!start, |d| d.right_0())
                .flex()
                .when(!start, |d| d.flex_row_reverse())
                .child(div().flex_none().w(tk.px(solid)).h_full().bg(strip))
                .child(
                    div()
                        .flex_none()
                        .w(tk.px(EDGE_FADE))
                        .h_full()
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(from, 0.),
                            linear_color_stop(to, 1.),
                        )),
                )
        };
        let view_cell = self.tabs.view_bounds.clone();
        let ws = cx.weak_entity();
        let (start_stop, start_arrow) = (g.arrows && scroll >= 1.)
            .then(|| {
                let (stop, press) = arrow_stop("tab-scroll-left", -1., cx);
                let early = div().id("tab-scroll-left-stop").absolute().size_0();
                let late = arrow("tab-scroll-left", "\u{2039}", -1.);
                keyed::control_split(early, late, stop, press, tk, window, cx)
            })
            .unzip();
        let end_arrow = (g.arrows && scroll < g.max_scroll() - 1.).then(|| {
            let (stop, press) = arrow_stop("tab-scroll-right", 1., cx);
            keyed::control(
                arrow("tab-scroll-right", "\u{203a}", 1.),
                stop,
                press,
                tk,
                window,
                cx,
            )
        });
        let viewport = div()
            .relative()
            .flex_none()
            .when(raster, |d| {
                d.child(
                    canvas(move |b, _, _| view_cell.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
            })
            // A strip that fits is exactly its tabs.
            // The scroller overhangs New tab by the bleed, unseen by the
            // layout: the active tab's right foot and ring hang there while
            // the strip fits, the scroll extent's `trail` once it overflows.
            // On the device grid, not whole CSS pixels, as the tabs it
            // holds.
            .w(px((g.content().min(g.room) + TAB_BLEED) * tk.scale))
            .mr(-px(TAB_BLEED * tk.scale))
            .h_full()
            .children(start_stop)
            .child(
                folder_drop(
                    div().id("tab-viewport").test_support(),
                    true,
                    move |_, _, w, cx| {
                        let ws = ws.upgrade()?.read(cx);
                        ws.tab_folder(ws.tab_at(w)?, cx)
                    },
                )
                .size_full()
                .overflow_x_scroll()
                .track_scroll(&self.tabs.scroll)
                .flex()
                // The strip ends a row above the bar's base, where the
                // outline runs (`default.css`: `padding-bottom: 1px`).
                .pb(tk.px(base_row))
                .pl(tk.px(g.lead))
                .pr(tk.px(TAB_BLEED))
                .child(
                    // The list is as wide as its tabs draw (`--tab-list-width`)
                    // and shares that among them (`strip_share`).
                    div()
                        .id("tab-list")
                        .test_support()
                        .relative()
                        .flex()
                        .flex_none()
                        .items_end()
                        .h_full()
                        .w(px(g.layout.total_width * tk.scale))
                        .gap(px(g.layout.gap * tk.scale))
                        .children(tabs),
                ),
            )
            .when(fade_start, |d| d.child(edge_fade("tab-fade-start", true)))
            .when(fade_end, |d| d.child(edge_fade("tab-fade-end", false)))
            .children(start_arrow)
            .children(end_arrow);

        let stroke = tk.c(|t| t.surface_stroke.over(t.tab_strip_shade()));
        // `.new-tab-btn { margin-left: 4px }`; the search button has none.
        let button = |id: &'static str, margin: f32| {
            div()
                .id(id)
                .test_support()
                .flex_none()
                .size(tk.px(btn_h))
                .ml(tk.px(margin))
                .mb(tk.px(if cutout_mode {
                    // Level with the tabs' titles.
                    (bar_h - tab_raise - btn_h) / 2.
                } else {
                    2. + base_row
                }))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .text_color(tk.c(|t| t.text_tertiary))
                .hover(move |s| s.bg(pill).border_color(stroke).text_color(primary))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .when_some(tk.bevel, |d, b| {
                    bevel::button(d, true, &b, tk)
                        .border_0()
                        .size(tk.px(22.))
                        .mb(tk.px(4.))
                })
        };
        // `.new-tab-btn` and `.tab-picker-btn` are `<button>`s.
        let stop = |id: &'static str| keyed::Stop {
            id: id.into(),
            radius: px(6.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let end_cell = self.tabs.strip_end_bounds.clone();
        let new_tab = button("new-tab", 4.)
            .gtk_tooltip(match actions::shortcut(cx, CommandId::NewTab) {
                Some(keys) => format!("New Tab ({})", display_shortcut(&keys)),
                None => "New Tab".to_string(),
            })
            .relative()
            .on_prepaint(move |b, _, _| end_cell.set(Some(b)))
            .child(match &tk.bevel {
                Some(b) => bevel::glyph("plus", b, tk),
                None => Icon::new(IconName::Plus)
                    .with_size(tk.px(14.))
                    .into_any_element(),
            });
        let new_tab = keyed::control(
            new_tab,
            stop("new-tab"),
            keyed::press(cx, |this, w, cx| this.run(CommandId::NewTab, w, cx)),
            tk,
            window,
            cx,
        );
        let search_open = self.tabs.search.is_some();
        let anchor = self.tabs.search_button.clone();
        let end_cell_search = self.tabs.strip_end_bounds.clone();
        let search_button = g.search.then(|| {
            let el = button("tab-search-button", 0.)
                .group("tab-search-button")
                .when(search_open, |d| d.bg(pill))
                .gtk_tooltip("Search open tabs")
                .child(
                    canvas(
                        move |bounds, _, _| {
                            anchor.set(bounds);
                            end_cell_search.set(Some(bounds));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .relative()
                // `.tab-picker-btn`'s own chevron, in `--text-secondary`.
                .child(
                    svg()
                        .data(PICKER_CHEVRON.as_bytes())
                        .size(tk.px(12.))
                        .text_color(if search_open {
                            primary
                        } else {
                            tk.c(|t| t.text_secondary)
                        })
                        .group_hover("tab-search-button", move |s| s.text_color(primary)),
                );
            let toggle = keyed::press(cx, |this, w, cx| this.toggle_tab_search(w, cx));
            keyed::control(el, stop("tab-search-button"), toggle, tk, window, cx)
        });

        let area = self.tabs.area.clone();
        let tab_area = div()
            .id("tab-strip")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                canvas(
                    // The tabs' widths follow this room; redraw when it changes.
                    move |bounds, window, _| {
                        if area.replace(bounds).size.width != bounds.size.width {
                            crate::ui::redraw_after_frame(window);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            // Out of flow, so the strip never widens the bar it measures:
            // the title bar's row cannot shrink below its content.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_end()
                    // `.tab-area { gap }`.
                    .gap(tk.px(lt.tab.strip_gap))
                    .child(viewport)
                    .child(new_tab)
                    .children(search_button)
                    // The caption (Windows `HTCAPTION`): only the room the
                    // tabs and buttons leave, since Windows takes a press on
                    // it for a window move and the click never arrives (see
                    // `window_chrome::title_row`).
                    .child(
                        div()
                            .id("title-caption")
                            .window_control_area(WindowControlArea::Drag)
                            .test_support()
                            .flex_1()
                            .h_full(),
                    ),
            );

        let popover = self.tabs.search.as_ref().map(|(search, _)| {
            let at = self.tabs.search_button.get();
            let button = at;
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .position(point(at.right(), at.bottom() + tk.px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .on_mouse_down_out(crate::ui::modal::outside_press(cx.listener(
                                move |this, e: &MouseDownEvent, w, cx| {
                                    // The button toggles it itself.
                                    if !button.contains(&e.position) {
                                        this.close_tab_search(w, cx);
                                    }
                                },
                            )))
                            .child(search.clone()),
                    ),
            )
            .with_priority(1)
        });
        let listeners = self.tab_drag_listeners(cx);

        let seam = if let Some(cutout) = lt.cutout {
            let active_cell = self.tabs.active_bounds.clone();
            let end_cell = self.tabs.strip_end_bounds.clone();
            let tight = Self::strip_stops_at_last_tab(&lt, window, cx);
            let left_inset = if self.integrated_title_bar {
                crate::domain::titlebar::TRAFFIC_LIGHT_INSET
            } else {
                0.0
            };
            let first_active = active == 0;
            let paint = crate::domain::cutout_shape::TabStripPaint {
                frame: cutout.frame,
                strip: cutout.strip_fill,
                edge: cutout.edge,
                edge_width: cutout.edge_width,
            };
            let client_rounded =
                gpui_kit::component::window_corner_radii(window, cx).top_left > px(0.);
            let total_h = tk.px(bar_h
                + if tight {
                    cutout.surface_radius.max(cutout.window_radius)
                } else {
                    cutout.surface_radius
                });
            Some(crate::ui::cutout::tab_strip_layer(
                scale,
                total_h,
                paint,
                move |bounds, window| {
                    let w_css = (f32::from(bounds.size.width) / scale).max(0.0);
                    let active_tab = active_cell.get().map(|b| {
                        let l = (f32::from(b.left() - bounds.left()) / scale).max(0.0);
                        let r = (f32::from(b.right() - bounds.left()) / scale).min(w_css);
                        (l, r)
                    });
                    let strip_end_x = if tight {
                        end_cell.get().map(|b| {
                            (f32::from(b.right() - bounds.left()) / scale + 10.0).min(w_css)
                        })
                    } else {
                        None
                    };
                    let wr = if !client_rounded || window.is_maximized() {
                        0.0
                    } else {
                        cutout.window_radius
                    };
                    Some(crate::domain::cutout_shape::TabStripShape {
                        width: w_css,
                        base: bar_h,
                        tab_raise,
                        window_radius: wr,
                        surface_radius: cutout.surface_radius,
                        active_tab,
                        first_tab_active: first_active,
                        tab_radius: cutout.tab_radius,
                        tab_fillet: cutout.tab_fillet,
                        left_inset,
                        strip_end_x,
                    })
                },
            ))
        } else {
            raster.then(|| self.seam_layer(&lt, tk))
        };
        let bar_fill = if cutout_mode {
            transparent_black()
        } else if raster {
            // The raster paints the strip; the tab's hole shows the body or
            // titlebar surface composited over it (preserving translucency when
            // `body` is transparent over a window material).
            lt.tab
                .titlebar
                .map(|t| crate::ui::theme::hsla(crate::domain::layout::over_any(t, body)))
                .unwrap_or(transparent_black())
        } else if lt.tab.shade.3 > 0 {
            strip
        } else {
            lt.tab
                .titlebar
                .map(crate::ui::theme::hsla)
                .unwrap_or(transparent_black())
        };
        let bar = window_chrome::title_row(
            tk.px(bar_h),
            bar_fill,
            self.integrated_title_bar,
            window,
            cx,
        )
        .text_color(tk.c(|t| t.text_secondary))
        .children(seam)
        // The lit edge the tabs stand on, which the one shown covers.
        .children(tk.bevel.map(|b| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(tk.px(1.))
                .bg(crate::ui::theme::hsla(b.light))
        }))
        .child(tab_area)
        .children(window_chrome::controls(tk, window, cx))
        .test_support();
        Some(
            div()
                .id("title-row")
                .test_support()
                .w_full()
                .flex_none()
                .child(bar)
                .child(listeners)
                .children(self.render_tab_menu(tk, cx))
                .children(popover)
                .children(arriving)
                .into_any_element(),
        )
    }

    /// Window-level listeners for a tab press and drag: the release ends
    /// either wherever it lands, and another press ends a drag still in the
    /// strip (Escape is `ui::init`'s). They are there in every frame, idle
    /// without a press, because a press and its release can both arrive
    /// before the next frame is drawn.
    fn tab_drag_listeners(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let weak = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = weak.update(cx, |w, cx| w.tab_drag_move(e, window, cx));
                    }
                });
                let weak = this.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                        return;
                    }
                    let _ = weak.update(cx, |w, _| w.tabs.press = None);
                    let Some(dragged) = DraggedTab::in_flight(cx).cloned() else {
                        return;
                    };
                    let dropped = weak
                        .update(cx, |w, cx| w.drop_tab(&dragged, e.position, window, cx))
                        .unwrap_or(false);
                    if dropped {
                        cx.stop_active_drag(window);
                        cx.stop_propagation();
                    }
                });
                let weak = this.clone();
                window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = weak.update(cx, |w, cx| {
                        w.tabs.press = None;
                        if w.strip_drag(cx).is_some() {
                            cx.stop_active_drag(window);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}

/// Whether `at` (window pixels) lies inside `window`.
fn contains(window: &Window, at: Point<Pixels>) -> bool {
    Bounds::new(Point::default(), window.viewport_size()).contains(&at)
}

/// How the strip shows where a dragged tab would land
/// (`WorkspaceView::tab_landing`): each tab's shift, the tab standing in
/// its place on its own strip, and the stand-in's place (left edge and
/// width, design pixels) and face for a tab arriving from another window.
struct Landing {
    shifts: Vec<f32>,
    dragged: Option<usize>,
    arriving: Option<(f32, f32, TabLabel)>,
    /// The tab a pane goes into.
    joined: Option<u64>,
}

/// What of its window is being carried.
#[derive(Clone, Copy)]
pub(super) enum Carried {
    Tab(u64),
    /// A pane of a split tab, which gets a tab of its own where it lands
    /// (#2536).
    Pane(PaneId),
}

/// A tab being dragged, shown under the pointer as a ghost: on a strip it
/// goes there (`WorkspaceView::drop_tab`), anywhere else `released` decides.
#[derive(Clone)]
pub struct DraggedTab {
    pub(super) source: WeakEntity<WorkspaceView>,
    source_window: AnyWindowHandle,
    pub(super) carries: Carried,
    /// How many tabs its window had: opening or closing one ends a drag
    /// still in the strip.
    count: usize,
    /// Where the press was, for the vertical tear-off distance.
    start_y: Pixels,
    /// Pulled off its strip (Chrome's tear-off): a release over its own
    /// window makes a window of it instead of leaving it home.
    floating: Rc<Cell<bool>>,
    /// What its stand-in on another window's strip shows.
    label: TabLabel,
}

impl DraggedTab {
    /// The tab in flight, or the pane that lands as one.
    fn in_flight(cx: &App) -> Option<&Self> {
        cx.active_drag_value::<Self>()
            .or_else(|| cx.active_drag_value::<PaneGrip>()?.tab.as_ref())
    }

    /// The tab, once pulled off the strip of `ws`, its own window.
    pub(super) fn pulled_off(&self, ws: &WeakEntity<WorkspaceView>) -> Option<u64> {
        match self.carries {
            Carried::Tab(tab) if self.floating.get() && self.source == *ws => Some(tab),
            _ => None,
        }
    }

    /// Let go over the window of `target`, it goes `to` there.
    pub(super) fn arrive(
        &self,
        source: Entity<WorkspaceView>,
        target: u64,
        to: Arrival,
        cx: &mut App,
    ) {
        self.in_source_window(cx, move |from, window, cx| {
            let _ = crate::ui::transfer(source, from, target, to, window, cx);
        });
    }

    /// What the platform carries outside the window, with the ghost.
    pub fn payload(&self, window: &mut Window, cx: &mut App) -> Option<ExternalDragPayload> {
        let tk = Tokens::in_window(window, cx);
        let (title, art) = (self.label.text(), self.label.artwork(&tk, cx));
        let image = window
            .can_show_external_drag_image()
            .then(|| crate::ui::pane::drag_ghost::tab_os_image(&title, &art, window, cx))
            .flatten();
        Some(ExternalDragPayload::InApp(InAppDrag { image }))
    }

    /// Runs `f` with what is carried in the source window once the window
    /// handling the release is done, since a drop over another window
    /// arrives inside its update.
    fn in_source_window(
        &self,
        cx: &mut App,
        f: impl FnOnce(Leaving, &mut Window, &mut App) + 'static,
    ) {
        let (handle, source, carries) = (self.source_window, self.source.clone(), self.carries);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let from = source.update(cx, |ws, cx| {
                    ws.finish_closing(window, cx);
                    match carries {
                        Carried::Tab(tab) => ws.model.tab_by_id(tab).map(Leaving::Tab),
                        Carried::Pane(pane) => ws.model.leaving(pane),
                    }
                });
                if let Ok(Some(from)) = from {
                    f(from, window, cx);
                }
            });
        });
    }

    /// Released where no strip took it, over `window` at `at`, or outside
    /// every window (`None`: the platform carried it there and knows no
    /// place). Over another window it joins that window, as the WebView's
    /// release does (`sendTabToWindow`); over its own window or the desktop
    /// it becomes a window there. Where the platform kept the pointer with
    /// the source (X11, Windows, macOS), a release past the window's edge
    /// resolves on the screen.
    /// A pane let go over its own window, where no place was lit, stays; so
    /// does a tab that was to leave a link.
    pub fn released(self, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut App) {
        use crate::domain::tab_transfer::{TEAR_OFF_OFFSET_X, TEAR_OFF_OFFSET_Y};
        let Some(source) = self.source.upgrade() else {
            return;
        };
        let here = window.window_handle();
        let on_screen = at.map(|at| window.bounds().origin + at);
        let past_edge = on_screen.filter(|_| at.is_some_and(|at| !contains(window, at)));
        let home = here == self.source_window && at.is_some() && past_edge.is_none();
        if home && (matches!(self.carries, Carried::Pane(_)) || drop_links(window)) {
            return;
        }
        let joined = (here != self.source_window)
            .then(|| AppState::client_of(here, cx))
            .flatten();
        // Where the pointer stayed with this window, the one under it shows
        // where the pane goes ([`WorkspaceView::carry_over_others`]).
        let lit = past_edge.and_then(|_| WorkspaceView::lit_elsewhere(cx));
        self.in_source_window(cx, move |from, window, cx| {
            if let Some((target, to)) = lit {
                let _ = crate::ui::transfer(source, from, target, to, window, cx);
                return;
            }
            let own = source.read(cx).client_id();
            let target = match past_edge {
                Some(p) => AppState::window_at_screen_pos(
                    f32::from(p.x),
                    f32::from(p.y),
                    Some((own, window.bounds())),
                    cx,
                ),
                None => joined,
            };
            match target {
                Some(target) if target == own => {}
                Some(target) => {
                    let _ = crate::ui::transfer_tab(source, from, target, None, window, cx);
                }
                None => {
                    let offset = point(px(TEAR_OFF_OFFSET_X), px(TEAR_OFF_OFFSET_Y));
                    let origin = on_screen.map(|p| p - offset);
                    let _ = crate::ui::tear_off_tab(source, from, origin, window, cx);
                }
            }
        });
    }
}

/// The dragged tab's ghost (`makeTabGhost`, `tab-strip-dom.ts`).
struct TabGhost {
    dragged: DraggedTab,
    selected: bool,
}

impl Render for TabGhost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let floating = self.dragged.floating.get();
        // Any window drawing a frame draws the drag in flight: a reorder
        // is its own window's alone.
        if !floating && window.window_handle() != self.dragged.source_window {
            return Empty.into_any_element();
        }
        let tk = Tokens::in_window(window, cx);
        let label = &self.dragged.label;
        let icon = tab_icon(label, self.selected, &tk, cx);
        let chip = tab_ghost_chip(icon, label.text(), &tk);
        if floating {
            return chip;
        }
        // Beside the strip the ghost keeps inside the window.
        anchored()
            .snap_to_window_with_margin(px(4.))
            .child(chip)
            .into_any_element()
    }
}

/// The ghost's chip: the tab's icon and title on the card, a little
/// translucent, lifted by a shadow (`makeTabGhost`).
fn tab_ghost_chip(icon: AnyElement, title: String, tk: &Tokens) -> AnyElement {
    div()
        .id("tab-drag-ghost")
        .test_support()
        .flex()
        .items_center()
        .gap(tk.px(6.))
        .pl(tk.px(10.))
        .pr(tk.px(12.))
        .py(tk.px(4.))
        .rounded(tk.radius(6.))
        .opacity(0.92)
        .bg(tk.c(|t| t.card.over(t.background)))
        .border_1()
        .border_color(tk.c(|t| t.divider.over(t.background)))
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., 0.35),
            offset: point(px(0.), tk.px(4.)),
            blur_radius: tk.px(14.),
            spread_radius: px(0.),
            inset: false,
        }])
        .text_size(tk.text_px(13.))
        .text_color(tk.c(|t| t.text_primary))
        .whitespace_nowrap()
        .child(div().id("tab-drag-ghost-icon").test_support().child(icon))
        .child(title.clone().test_text(title))
        .into_any_element()
}

/// `TabIcon.svelte`: the branch glyph inside a repository, a special
/// folder's pack icon (#1499), else the accent folder.
/// `.tab.file-drop-target` (`window-tab-bar.css`): the accent border and a
/// 1px accent ring with an 8px glow, a 15% accent fill, fully opaque and
/// lifted 1px.
fn file_drop_target<E: Styled>(s: E, tk: &Tokens) -> E {
    let accent = tk.c(|t| t.accent);
    s.border_color(accent)
        .bg(tk.c(|t| t.accent.mix(t.card.over(t.background), 15.0)))
        .shadow(vec![
            BoxShadow {
                color: accent,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: crate::ui::layout::len(tk, 1.),
                inset: false,
            },
            BoxShadow {
                color: tk.c(|t| t.accent.mix_transparent(40.0)),
                offset: point(px(0.), px(0.)),
                blur_radius: crate::ui::layout::len(tk, 4.),
                spread_radius: px(0.),
                inset: false,
            },
        ])
        .opacity(1.)
        .top(-crate::ui::layout::len(tk, 1.))
}

/// A tab in the strip's list: `width` design pixels at `scale`, with its
/// edges where the WebView's fractional `--tab-px` puts them. An authored
/// width is snapped to the device grid, so forty 44.8px tabs drew 46.5px
/// apart and the newest overran New tab by 11px (PIX-3(g)); the list's one
/// width shares out what the snapping gained or lost.
fn strip_share<S: Styled>(d: S, width: f32, scale: f32) -> S {
    d.flex_basis(px(width * scale))
        .flex_grow_1()
        .flex_shrink_1()
        .min_w(px(0.))
}

fn tab_icon(label: &TabLabel, selected: bool, tk: &Tokens, cx: &App) -> AnyElement {
    let size = f32::from(tk.px(16.));
    match label {
        TabLabel::Git(_) => div()
            .id("tab-icon-git")
            .test_support()
            .child(icons::artwork_image(label.artwork(tk, cx), size))
            .into_any_element(),
        TabLabel::Split(split) => split_icon(split, selected, tk),
        TabLabel::Plain { folder, .. }
            if crate::domain::special_folders::special_folder_kind(folder).is_some() =>
        {
            icons::entry_icon(tk, folder, true, false, false, 16., cx).into_any_element()
        }
        TabLabel::Plain { .. } if tk.icon_pack == IconPack::Pixel => {
            icons::artwork_image(icons::picture(Picture::Folder, tk), size).into_any_element()
        }
        TabLabel::Plain { .. } => {
            icons::artwork_image(label.artwork(tk, cx), size).into_any_element()
        }
    }
}

/// `.tab-title`: the repository name (dimmed, first to ellipsize), "›",
/// then the folder; or the plain title. It takes the tab's free width, so
/// the close button stays on the tab's right edge (#1705).
/// The colour a tab title fades into at its right edge: what is painted
/// beneath it, which for an inactive tab changes on hover.
#[derive(Clone, Copy)]
enum TitleFade {
    Fixed(Hsla),
    Hover { rest: Hsla, hover: Hsla },
}

/// `TabIcon.svelte`'s split icon (#1935): a miniature of the pane layout,
/// a 12x11 frame at (2, 2.5) of the 16px box with a divider at each
/// pane's leading edge, stroked 1.3px in the accent; on the active tab the
/// focused pane's cell fills at 60%.
fn split_icon(split: &titlebar::SplitTabLabel, selected: bool, tk: &Tokens) -> AnyElement {
    const FRAME: (f32, f32, f32, f32) = (2., 2.5, 12., 11.);
    const STROKE: f32 = 1.3;
    let accent = tk.c(|t| t.accent);
    let mut icon = div()
        .id("tab-icon-split")
        .test_support()
        .relative()
        .flex_none()
        .size(tk.px(16.));
    for (k, pane) in split.panes.iter().enumerate() {
        let [rx, ry, rw, rh] = pane.rect;
        let x = FRAME.0 + rx * FRAME.2;
        let y = FRAME.1 + ry * FRAME.3;
        let (w, h) = (rw * FRAME.2, rh * FRAME.3);
        if pane.focused && selected {
            icon = icon.child(
                div()
                    .id("split-focus")
                    .test_support()
                    .absolute()
                    .left(tk.px(x + 1.4))
                    .top(tk.px(y + 1.4))
                    .w(tk.px((w - 2.8).max(0.5)))
                    .h(tk.px((h - 2.8).max(0.5)))
                    .rounded(tk.radius(0.6))
                    .bg(accent.opacity(0.6)),
            );
        }
        if rx > 0. {
            icon = icon.child(
                div()
                    .id(("split-divider-v", k))
                    .absolute()
                    .left(tk.px(x - STROKE / 2.))
                    .top(tk.px(y))
                    .w(tk.px(STROKE))
                    .h(tk.px(h))
                    .bg(accent),
            );
        }
        if ry > 0. {
            icon = icon.child(
                div()
                    .id(("split-divider-h", k))
                    .absolute()
                    .left(tk.px(x))
                    .top(tk.px(y - STROKE / 2.))
                    .w(tk.px(w))
                    .h(tk.px(STROKE))
                    .bg(accent),
            );
        }
    }
    icon.child(
        div()
            .absolute()
            .left(tk.px(FRAME.0 - STROKE / 2.))
            .top(tk.px(FRAME.1 - STROKE / 2.))
            .w(tk.px(FRAME.2 + STROKE))
            .h(tk.px(FRAME.3 + STROKE))
            .rounded(tk.radius(2. + STROKE / 2.))
            .border(tk.px(STROKE))
            .border_color(accent),
    )
    .into_any_element()
}

/// `.tab-title`: at most 150px, clipped with a 16px fade at its right edge
/// instead of an ellipsis (`mask-image`), so a shrinking tab loses letters
/// smoothly. Under an inactive tab's hovered close button the fade widens
/// to 34px, solid from 16px. GPUI has no masks, so the fade is a gradient
/// from transparent to the colour beneath the title laid over the text's
/// end; any other colour shows as a block where the title has no ink. Over
/// a window material that colour is see-through, so there is no fade
/// (`fade` is `None`) and a long title ends in an ellipsis instead.
fn tab_title(
    label: TabLabel,
    i: usize,
    selected: bool,
    fade: Option<TitleFade>,
    tk: &Tokens,
) -> AnyElement {
    let ramp = |c: Hsla, solid_from: f32| {
        linear_gradient(
            90.,
            linear_color_stop(c.opacity(0.), 0.),
            linear_color_stop(c, solid_from),
        )
    };
    let overlay = fade.map(|fade| {
        let (rest, hover) = match fade {
            TitleFade::Fixed(c) => (c, None),
            TitleFade::Hover { rest, hover } => (rest, Some(hover)),
        };
        div()
            .id(("tab-fade", i))
            .test_support()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(tk.px(TITLE_FADE))
            .bg(ramp(rest, 1.))
            .when_some(hover, |d, hover| {
                d.group_hover("tab", move |s| {
                    s.w(tk.px(TITLE_FADE_HOVER)).bg(ramp(
                        hover,
                        (TITLE_FADE_HOVER - TITLE_FADE) / TITLE_FADE_HOVER,
                    ))
                })
            })
    });
    let clip = overlay.is_none();
    let title = div()
        .id(("tab-title", i))
        .test_support()
        .relative()
        .flex_1()
        .min_w_0()
        .max_w(tk.px(TITLE_MAX))
        .flex()
        .items_baseline()
        .gap(tk.px(3.))
        .overflow_hidden()
        .whitespace_nowrap();
    let title = match label {
        TabLabel::Plain { title: text, .. } => title.child(
            div()
                .when(!clip, |d| d.flex_none())
                .when(clip, |d| d.min_w_0().overflow_hidden().text_ellipsis())
                .child(text.clone().test_text(text)),
        ),
        TabLabel::Git(git) => title
            .when_some(git.repo, |d, repo| {
                d.child(
                    div()
                        .flex_shrink(999.)
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .opacity(0.6)
                        .child(repo.clone().test_text(repo)),
                )
                .child(div().flex_none().opacity(0.5).child("\u{203a}"))
            })
            .child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .overflow_hidden()
                    .child(git.name.clone().test_text(git.name)),
            ),
        // A renamed split tab shows its name (`.tab-cwd`).
        TabLabel::Split(titlebar::SplitTabLabel {
            custom: Some(name), ..
        }) => title.child(
            div()
                .id("tab-cwd")
                .test_support()
                .flex_none()
                .child(name.clone().test_text(name)),
        ),
        // One name per pane, a 1px rule between them; the active tab dims
        // all but the focused pane's (`.tab-pane`, `.tab-pane-sep`).
        TabLabel::Split(split) => {
            let mut title = title;
            for (k, pane) in split.panes.into_iter().enumerate() {
                if k > 0 {
                    title = title.child(
                        div()
                            .id(("tab-pane-sep", k))
                            .test_support()
                            .flex_none()
                            .self_center()
                            .w(px(1.))
                            .h(tk.px(12. * 0.95))
                            .mx(tk.px(4. - 3.))
                            .bg(tk.c(|t| t.text_primary).opacity(0.3)),
                    );
                }
                let dim = selected && !pane.focused;
                let name = pane.name;
                title = title.child(
                    div()
                        .id(if dim {
                            ElementId::from(("tab-pane-dim", k))
                        } else {
                            ElementId::from(("tab-pane", k))
                        })
                        .test_support()
                        .flex_none()
                        .when(dim, |d| d.opacity(0.5))
                        .child(name.clone().test_text(name)),
                );
            }
            title
        }
    };
    title.children(overlay).into_any_element()
}

/// The seam over `bounds` (window pixels) with the selected tab at
/// `active` and the strip's viewport at `view`, in the bar's CSS pixels.
/// The strip base is the tab's bottom as layout placed it, on the device
/// grid (`snapY`), so the outline's stroke covers whole device rows.
fn seam_in(
    t: &crate::domain::layout::TabSeam,
    zoom: f32,
    device: f32,
    bounds: Bounds<Pixels>,
    active: Option<Bounds<Pixels>>,
    view: Option<Bounds<Pixels>>,
) -> crate::domain::island_seam::Seam {
    use crate::domain::island_seam::{Contour, Seam, TAB_FILLET};
    let css = |v: Pixels, from: Pixels| f32::from(v - from) / zoom;
    let scale = zoom * device;
    let snap = |v: f32| (v * scale).round() / scale;
    let base = snap(
        active
            .map(|b| css(b.bottom(), bounds.origin.y))
            .unwrap_or(t.titlebar_height - t.base_row),
    );
    let width = f32::from(bounds.size.width) / zoom;
    let (x0, y0) = (bounds.origin.x, bounds.origin.y);
    let view = view
        .map(|v| (css(v.left(), x0), css(v.right(), x0)))
        .unwrap_or((0.0, width));
    let tab = active.and_then(|b| {
        let left = css(b.left(), x0);
        let tab_width = f32::from(b.size.width) / zoom;
        let shown = left.max(view.0) + 1.0 <= (left + tab_width).min(view.1);
        shown.then(|| {
            let fillet = if t.fillets { TAB_FILLET } else { 0.0 };
            let radius = t.tab_radius.min(tab_width / 2.0);
            (
                Contour::new(left, tab_width, css(b.top(), y0), base, radius, fillet),
                tab_width,
            )
        })
    });
    Seam {
        width,
        base,
        surface_radius: t.surface_radius,
        view,
        presence: tab
            .map(|(_, w)| ((w - 2.0) / 16.0).clamp(0.0, 1.0))
            .unwrap_or(0.0),
        tab: tab.map(|(c, _)| c),
        shade: t.shade,
        lift: t.lift,
        key: t.key,
        edge: t.edge,
    }
}
