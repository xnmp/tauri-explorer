//! A sidebar place, a folder or one of this window's tabs that is not showing
//! dropped on a pane's edge opens in a new pane there (#2369), and another pane of
//! the tab moves there (#2466). The preview moves to another edge of them all
//! (#2469). Over itself, a pane being moved goes beside those that take its
//! room, or stays (#2477). Which side, where and how the highlight moves is
//! `domain::pane_drop`. With Alt held, a place, tab or pane is linked to in the
//! folder of the pane under the pointer instead (#2505).
//!
//! A pane of another window lights and lands the same way (#2591). Where the
//! platform carries the drag there (Wayland), its window hears the pointer
//! itself. Elsewhere the window it left keeps the pointer and passes it on.
//!
//! What is lit is worked out anew each frame, from the drag in flight and
//! the boxes and drop targets that frame placed, and a release opens a pane
//! only from a lit place. So a drag that ends any other way lights nothing,
//! and a pane never lights while a folder under the pointer would take the
//! drop.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::*;

use super::tabs::DraggedTab;
use super::{Arrival, WorkspaceView};
use crate::domain::layout::Stroke;
use crate::domain::marquee::Rect;
use crate::domain::pane_drop::{self, Beside, Edge, Glow, Middle};
use crate::domain::pane_reveal::Reveal;
use crate::domain::preview::{dock_box, DockPosition};
use crate::domain::wire;
use crate::model::pane::PaneState;
use crate::model::workspace::{PaneId, Side};
use crate::ui::app_state::AppState;
use crate::ui::file_actions::{link_into, linkable};
use crate::ui::layout;
use crate::ui::mutations;
use crate::ui::pane::{drop_links, EntryDrag};
use crate::ui::pane_grip::{Moves, PaneGrip};
use crate::ui::preview;
use crate::ui::sidebar::{BookmarkDrag, RowDrag};
use crate::ui::theme::{hsla, Tokens};

#[derive(Default)]
pub(super) struct PaneDrop {
    /// Each pane of the active tab and its box, as this frame placed it. A
    /// lone pane whose Miller columns stand in an island of their own has
    /// two: a split takes the columns back in.
    boxes: Rc<RefCell<Vec<(PaneId, Rect)>>>,
    /// The room the panes share with the docked preview, while it shows.
    dock_room: Rc<Cell<Option<Rect>>>,
    lit: Option<NewPane>,
    glow: Glow,
    /// Where in this window a pane of another one is: as this window heard
    /// (Wayland), or as the other told, which keeps the pointer elsewhere.
    arriving: Option<Point<Pixels>>,
    /// A pane of this window may be over another, which has to hear the end.
    away: bool,
}

/// What a release does, and the box that lights.
#[derive(Debug, Clone, PartialEq)]
struct NewPane {
    lands: Lands,
    rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
enum Lands {
    /// Opens or moves a pane on that side of these.
    Beside(Side, Beside<PaneId>),
    /// The preview docks there.
    Dock(Side),
    /// A link to the folder `target` goes `into` a pane's.
    Link { target: PathBuf, into: PathBuf },
}

/// How far off the panes one being moved still finds the nearest, in design
/// px: the gutter round them.
const REACH: f32 = 12.0;

/// What the drag in flight opens there.
enum Dragged {
    Folder(String),
    /// A drive to mount first, by its device id.
    Unmounted(String),
    Tab(u64),
    Pane(PaneId),
    /// A pane of another window.
    Arriving(DraggedTab),
}

impl PaneDrop {
    pub(super) fn begin_frame(&self) {
        self.boxes.borrow_mut().clear();
        self.dock_room.set(None);
    }

    /// Records `el` as the room the panes share with the docked preview.
    pub(super) fn record_dock_room<E: gpui_kit::base::ElementExt>(&self, el: E) -> E {
        let room = self.dock_room.clone();
        el.on_prepaint(move |b, _, _| room.set(Some(crate::ui::pane::rect(b))))
    }

    /// Records `el`, with `border` round it, as (part of) `pane`'s box.
    pub(super) fn record<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        pane: PaneId,
        border: Option<Stroke>,
        tk: &Tokens,
    ) -> E {
        let boxes = self.boxes.clone();
        let border = layout::len(tk, border.map_or(0.0, |b| b.width));
        // What it is told is the box inside the border.
        el.on_prepaint(move |b, _, _| {
            let whole = crate::ui::pane::rect(b.dilate(border));
            boxes.borrow_mut().push((pane, whole));
        })
    }

    /// The pane at `at`, or the nearest in a gutter between them or within
    /// `reach` of them all, and the point of it nearest to that.
    pub(super) fn pane_at(&self, at: (f32, f32), reach: f32) -> Option<(PaneId, (f32, f32))> {
        let boxes = self.boxes.borrow();
        let nearest = boxes
            .iter()
            .filter(|(_, b)| !b.is_empty())
            .map(|(pane, b)| {
                let near = (at.0.clamp(b.left, b.right), at.1.clamp(b.top, b.bottom));
                ((near.0 - at.0).hypot(near.1 - at.1), *pane, near)
            });
        let all = boxes.iter().map(|(_, b)| *b).reduce(|a, b| a.union(&b))?;
        nearest
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(off, ..)| *off <= reach || all.contains(at))
            .map(|(_, pane, near)| (pane, near))
    }

    /// The box round `panes`.
    fn whole(&self, panes: &[PaneId]) -> Option<Rect> {
        let boxes = self.boxes.borrow();
        (boxes.iter().filter(|(id, _)| panes.contains(id)))
            .map(|(_, b)| *b)
            .reduce(|a, b| a.union(&b))
    }
}

/// The open explorer windows.
fn explorer_windows(cx: &App) -> Vec<(u64, AnyWindowHandle)> {
    let windows = AppState::get(cx).windows.iter();
    windows
        .filter(|w| w.is_explorer() && !w.closing())
        .map(|w| (w.id, w.handle))
        .collect()
}

impl WorkspaceView {
    /// What the drag in flight opens in a new pane of this window, and what
    /// the middle of a pane does with it.
    fn opens_in_pane(&self, cx: &Context<Self>) -> Option<(Dragged, Middle)> {
        if let Some(d) = cx.active_drag_value::<BookmarkDrag>() {
            // A bookmark folder is no place to open.
            let opens = match d.row {
                RowDrag::Folder => return None,
                RowDrag::Unmounted => Dragged::Unmounted,
                _ => Dragged::Folder,
            };
            return (d.source == cx.weak_entity()).then(|| (opens(d.path.clone()), Middle::Splits));
        }
        if let Some(d) = cx.active_drag_value::<EntryDrag>() {
            let folder = d.lone_folder().filter(|_| d.client == self.client)?;
            return Some((
                Dragged::Folder(wire::to_wire(folder)),
                Middle::Keeps(Edge::FOLDER),
            ));
        }
        if let Some(d) = cx.active_drag_value::<PaneGrip>() {
            return match d.moves {
                Moves::Pane(pane) if d.source == cx.weak_entity() => {
                    Some((Dragged::Pane(pane), Middle::Splits))
                }
                Moves::Pane(_) => Some((Dragged::Arriving(d.tab.clone()?), Middle::Splits)),
                Moves::Preview => None,
            };
        }
        let tab = cx
            .active_drag_value::<DraggedTab>()?
            .pulled_off(&cx.weak_entity())
            .filter(|&tab| tab != self.model.active_tab().id)?;
        Some((Dragged::Tab(tab), Middle::Keeps(Edge::TAB)))
    }

    /// Where a release at `at` opens a new pane, if it does.
    fn new_pane_at(
        &self,
        at: Point<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<NewPane> {
        if self.file_picker.is_some() || self.modal_open(cx) {
            return None;
        }
        let point = (f32::from(at.x), f32::from(at.y));
        let tk = Tokens::in_window(window, cx);
        if let Some(grip) = cx.active_drag_value::<PaneGrip>() {
            // Another window's points do not compare.
            if grip.source == cx.weak_entity() && grip.barely_moved(at, tk.scale) {
                return None;
            }
            if grip.moves == Moves::Preview && grip.source == cx.weak_entity() {
                return self.preview_dock_at(point, window, cx);
            }
        }
        let (dragged, middle) = self.opens_in_pane(cx)?;
        // On the strip it is the strip that shows where a pane goes.
        let pane = matches!(dragged, Dragged::Pane(_) | Dragged::Arriving(_));
        if pane && self.on_strip(at, cx) {
            return None;
        }
        let reach = match dragged {
            Dragged::Pane(_) | Dragged::Arriving(_) => REACH * tk.scale,
            Dragged::Folder(_) | Dragged::Unmounted(_) | Dragged::Tab(_) => 0.,
        };
        let (under, point) = self.pane_drop.pane_at(point, reach)?;
        if self.dialog_pane(cx) == Some(under) {
            return None;
        }
        let entries = cx.active_drag_value::<EntryDrag>().is_some();
        // A pane is linked to in its own window only: the keys held are not
        // known in another.
        if drop_links(window) && !matches!(dragged, Dragged::Arriving(_)) {
            // The pane's own drop links to entries.
            return self.link_in(dragged, under, cx).filter(|_| !entries);
        }
        if entries {
            let on_crumb = (self.nav_measures.get(&under))
                .is_some_and(|m| m.crumb_boxes.borrow().iter().any(|b| b.contains(&at)));
            if on_crumb || self.panes.get(&under)?.read(cx).has_drop_target(at) {
                return None;
            }
        }
        let dragged = pane_drop::Dragged {
            moved: match dragged {
                Dragged::Pane(pane) => Some(pane),
                _ => None,
            },
            middle,
        };
        let gap = tk.px(layout::tokens(window, cx).pane_divider / 2.0) * 2.;
        let lit = self.pane_drop.lit.as_ref();
        let (side, rect, beside) = pane_drop::place(
            &self.staying(self.model.active_tab()),
            |panes| self.pane_drop.whole(panes),
            dragged,
            (under, point),
            lit.and_then(|l| match &l.lands {
                Lands::Beside(side, beside) => Some((*side, beside)),
                Lands::Dock(_) | Lands::Link { .. } => None,
            }),
            (gap.into(), tk.scale),
        )?;
        Some(NewPane {
            lands: Lands::Beside(side, beside),
            rect,
        })
    }

    /// A link to what `dragged` shows, in the folder of `under`, if both are
    /// on the disk and it is not in itself.
    fn link_in(&self, dragged: Dragged, under: PaneId, cx: &Context<Self>) -> Option<NewPane> {
        let folder = |pane: PaneId| {
            let shown = (self.panes.get(&pane)).filter(|_| !self.pane_at_home(pane, cx));
            shown.map(|p| wire::native(p.read(cx).state.path()))
        };
        let target = match dragged {
            Dragged::Folder(path) => wire::native(&path),
            Dragged::Tab(id) => folder(self.model.tabs()[self.model.tab_by_id(id)?].active)?,
            Dragged::Pane(pane) => folder(pane)?,
            Dragged::Unmounted(_) | Dragged::Arriving(_) => return None,
        };
        let into = folder(under)?;
        if linkable(std::slice::from_ref(&target), &into).is_empty() {
            return None;
        }
        Some(NewPane {
            lands: Lands::Link { target, into },
            rect: self.pane_drop.whole(&[under])?,
        })
    }

    /// Whether a release now would put something beside a pane.
    pub(super) fn lights_a_pane(&self) -> bool {
        self.pane_drop.lit.is_some()
    }

    /// Where the drag in flight is in this window, if it is.
    pub(super) fn drag_point(&self, window: &Window, cx: &Context<Self>) -> Option<Point<Pixels>> {
        let foreign = (cx.active_drag_value::<PaneGrip>())
            .is_some_and(|grip| grip.source != cx.weak_entity());
        // Where its own pointer was last says nothing of that drag.
        match foreign {
            true => self.pane_drop.arriving,
            false => Some(window.mouse_position()),
        }
    }

    /// Lights the place in the window `over` for the pane that is at that
    /// point of it, and none in the others but `except`.
    fn arrives_over(over: Option<(u64, Point<Pixels>)>, except: u64, cx: &mut App) {
        for (client, handle) in explorer_windows(cx) {
            if client == except {
                continue;
            }
            let _ = handle.update(cx, |_, window, cx| {
                let Some(ws) = crate::ui::workspace_of(window.window_handle(), cx) else {
                    return;
                };
                ws.update(cx, |ws, cx| {
                    let at = over.filter(|(over, _)| *over == client).map(|(_, at)| at);
                    if ws.pane_drop.arriving != at {
                        ws.pane_drop.arriving = at;
                        // A release may come before this window draws again.
                        ws.pane_drop.lit = at.and_then(|at| ws.new_pane_at(at, window, cx));
                        cx.notify();
                    }
                });
            });
        }
    }

    /// The pane dragged to `at` past this window's edge is over another of
    /// ours, which shows where it would go. Not where the platform has taken
    /// the drag on (Wayland): that window hears the pointer itself, and
    /// nobody knows where on the screen the windows are.
    fn carry_over_others(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let own = (self.client, window.bounds());
        let outside = !Bounds::new(Point::default(), window.viewport_size()).contains(&at);
        self.pane_drop.away = outside;
        cx.defer(move |cx| {
            let on_screen = own.1.origin + at;
            let kept = outside && cx.active_drag_value::<PaneGrip>().is_some();
            let (x, y) = (on_screen.x.into(), on_screen.y.into());
            let over = (kept.then(|| AppState::window_at_screen_pos(x, y, Some(own), cx)))
                .flatten()
                .and_then(|client| {
                    let handle = AppState::get(cx).window(client)?.handle;
                    let origin = handle.update(cx, |_, window, _| window.bounds().origin);
                    Some((client, on_screen - origin.ok()?))
                });
            Self::arrives_over(over, own.0, cx);
        });
    }

    /// The window lit for the pane another window has just let go, and the
    /// place in it.
    pub(super) fn lit_elsewhere(cx: &mut App) -> Option<(u64, Arrival)> {
        let windows = explorer_windows(cx);
        windows.into_iter().find_map(|(client, handle)| {
            let ws = crate::ui::workspace_of(handle, cx)?;
            ws.update(cx, |ws, cx| {
                let at = ws.pane_drop.arriving.take()?;
                cx.notify();
                let to = match ws.pane_drop.lit.take() {
                    Some(lit) => match lit.lands {
                        Lands::Beside(side, beside) => Arrival::Beside(beside.panes, side),
                        Lands::Dock(_) | Lands::Link { .. } => return None,
                    },
                    None => ws.strip_takes(at, None, cx)?,
                };
                Some((client, to))
            })
        })
    }

    /// Where a release of the preview at `at` docks it.
    fn preview_dock_at(
        &self,
        at: (f32, f32),
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<NewPane> {
        let room = self.pane_drop.dock_room.get()?;
        let settings = self.effective_settings(cx);
        let (tk, lt) = (Tokens::in_window(window, cx), layout::tokens(window, cx));
        let dock = |position| {
            let (size, gap) = self.dock_size(position, &settings, &tk, &lt, cx);
            dock_box(&room, position, size.into(), gap.into(), tk.scale)
        };
        let lit = self.pane_drop.lit.as_ref().and_then(|l| match l.lands {
            Lands::Dock(side) => Some(side),
            _ => None,
        });
        let side = pane_drop::side_over(&room, at, &DockPosition::SIDES, None, lit, tk.scale)?;
        Some(NewPane {
            lands: Lands::Dock(side),
            rect: dock(DockPosition::on(side)?),
        })
    }

    /// The cursor where a release at `at` would do something over the panes.
    pub(crate) fn cursor_over_panes(
        &self,
        at: Point<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<CursorStyle> {
        let place = self.new_pane_at(at, window, cx)?;
        Some(match place.lands {
            Lands::Link { .. } => CursorStyle::DragLink,
            Lands::Beside(..) | Lands::Dock(_) => CursorStyle::Arrow,
        })
    }

    /// The cursor while a pane is dragged, as a sidebar row's over the panes.
    pub(super) fn pane_dragged(
        &mut self,
        e: &DragMoveEvent<PaneGrip>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = e.event.position;
        let grip = e.drag(cx);
        if matches!(grip.moves, Moves::Pane(_)) {
            if grip.source == cx.weak_entity() {
                self.carry_over_others(at, window, cx);
            } else if self.pane_drop.arriving.replace(at).is_none() {
                let here = self.client;
                cx.defer(move |cx| Self::arrives_over(None, here, cx));
            }
        }
        let as_tab = || {
            self.lands_as_tab(at, window, cx)
                .then_some(CursorStyle::Arrow)
        };
        let cursor = (self.cursor_over_panes(at, window, cx))
            .or_else(as_tab)
            .unwrap_or(CursorStyle::OperationNotAllowed);
        if cx.active_drag_cursor_style() != Some(cursor) {
            cx.set_active_drag_cursor_style(cursor, window);
        }
    }

    /// The box the highlight stands for, once it has glided there.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_pane_highlight(&self) -> Option<Bounds<Pixels>> {
        self.pane_drop.lit.as_ref().map(|l| bounds(l.rect))
    }

    /// The highlight as painted at `now`, and its opacity.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_pane_glow(&self, now: std::time::Instant) -> Option<(Bounds<Pixels>, f32)> {
        self.pane_drop.glow.at(now).map(|(r, a)| (bounds(r), a))
    }

    /// The highlight, over the panes, and the release that opens one.
    /// Painted last in the window, so it sees every box this frame placed
    /// and hears a release before anything under it.
    pub(super) fn pane_drop_layer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (placed, released) = (cx.weak_entity(), cx.weak_entity());
        canvas(
            move |_, window, cx| {
                let now = cx.background_executor().now();
                let still = cx.reduce_motion();
                let glow = placed.update(cx, |ws, cx| {
                    if !cx.has_active_drag() {
                        ws.pane_drop.arriving = None;
                        if std::mem::take(&mut ws.pane_drop.away) {
                            let own = ws.client;
                            cx.defer(move |cx| Self::arrives_over(None, own, cx));
                        }
                    }
                    let was_lit = ws.lights_a_pane();
                    let at = ws.drag_point(window, cx);
                    ws.pane_drop.lit = at.and_then(|at| ws.new_pane_at(at, window, cx));
                    if was_lit != ws.lights_a_pane() {
                        // The tab strip, drawn already, shows the other place.
                        window.request_animation_frame();
                    }
                    let drop = &mut ws.pane_drop;
                    drop.glow.aim(drop.lit.as_ref().map(|l| l.rect), now);
                    if still {
                        drop.glow.settle();
                    }
                    (drop.glow.at(now), drop.glow.running(now))
                });
                let (shown, running) = glow.unwrap_or_default();
                if running {
                    window.request_animation_frame();
                }
                shown
            },
            move |_, shown, window, cx| {
                if let Some((rect, alpha)) = shown {
                    paint_highlight(rect, alpha, window, cx);
                }
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                        return;
                    }
                    let opened =
                        released.update(cx, |ws, cx| ws.drop_in_new_pane(e.position, window, cx));
                    if opened.unwrap_or(false) {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// The drag released at `at` opens a new pane there, if one was lit.
    fn drop_in_new_pane(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pane_drop.lit.is_none() {
            return false;
        }
        let Some(place) = self.new_pane_at(at, window, cx) else {
            return false;
        };
        let (side, beside) = match place.lands {
            Lands::Beside(side, beside) => (side, beside),
            Lands::Dock(side) => {
                mutations::cancel_drag(window, cx);
                let now = preview::dock_position(&self.effective_settings(cx), window);
                if let Some(position) = DockPosition::on(side).filter(|p| *p != now) {
                    self.dock_preview(|_| position.into(), cx);
                }
                return true;
            }
            Lands::Link { target, into } => {
                mutations::cancel_drag(window, cx);
                link_into(&[target], &into, window, cx);
                return true;
            }
        };
        let Some((dragged, _)) = self.opens_in_pane(cx) else {
            return false;
        };
        mutations::cancel_drag(window, cx);
        self.finish_closing(window, cx);
        self.end_address_edit(window, cx);
        match dragged {
            Dragged::Folder(path) => self.drop_folder(&beside, &path, side, window, cx),
            // The panes may be gone, or in a tab behind, once it is mounted.
            Dragged::Unmounted(device) => {
                self.mount_drive(&device, window, cx, move |ws, path, window, cx| {
                    let shown = ws.model.active_tab().panes();
                    if beside.panes.iter().all(|p| shown.contains(p)) {
                        ws.drop_folder(&beside, &path, side, window, cx);
                    }
                })
            }
            Dragged::Tab(tab) => self.merge_tab(tab, &beside.panes, side, window, cx),
            Dragged::Arriving(tab) => {
                if let Some(source) = tab.source.upgrade() {
                    tab.arrive(source, self.client, Arrival::Beside(beside.panes, side), cx);
                }
            }
            Dragged::Pane(pane) => {
                let was_active = self.model.active_pane();
                if self.model.move_pane(pane, &beside.panes, side) {
                    self.show_split(&beside.panes, was_active, window, cx);
                }
            }
        }
        true
    }

    /// The folder `path`, dropped, opens as it does in a pane already there:
    /// past the lone subfolders under it, if that is on (#2669).
    fn drop_folder(
        &mut self,
        beside: &Beside<PaneId>,
        path: &str,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_at(beside.under, &beside.panes, path, side, window, cx);
        if AppState::get(cx).settings.auto_enter_single_subdir {
            let pane = self.active_pane().clone();
            pane.update(cx, |p, cx| p.navigate(path, cx));
        }
    }

    /// Opens `path` in a new pane on `side` of the panes `beside`, with the
    /// view of `like`.
    pub(super) fn split_at(
        &mut self,
        like: PaneId,
        beside: &[PaneId],
        path: &str,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.panes.get(&like).map(|p| &p.read(cx).state) else {
            return;
        };
        let state = (source.clone_seed(path)).unwrap_or_else(|| PaneState::split_at(source, path));
        self.open_beside(beside, state, side, window, cx);
    }

    /// Moves the tab `id`, all its live panes in their layout, beside panes
    /// of the active tab.
    fn merge_tab(
        &mut self,
        id: u64,
        beside: &[PaneId],
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_active = self.model.active_pane();
        if !self.model.merge_tab(id, beside, side) {
            return;
        }
        self.closed_panes_follow(id, self.model.active_tab().id);
        self.tabs.clear_reveal();
        self.show_split(beside, was_active, window, cx);
    }

    /// The active tab has just split off its active pane from `beside`: it
    /// takes the keyboard and is saved in the session. Beside one pane it is
    /// revealed from under it.
    pub(super) fn show_split(
        &mut self,
        beside: &[PaneId],
        was_active: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dimming
            .set(beside.contains(&was_active).then_some(was_active));
        self.reveal = match beside {
            [one] if !cx.reduce_motion() => Some(Reveal::new(*one, self.model.active_pane())),
            _ => None,
        };
        self.focus_active(window, cx);
        self.persist_session(cx);
    }
}

fn bounds(r: Rect) -> Bounds<Pixels> {
    Bounds::from_corners(
        point(px(r.left), px(r.top)),
        point(px(r.right), px(r.bottom)),
    )
}

/// A lit split pane's corners and edge, in the accent, round the pane's own
/// surface tinted with it. What it covers fades behind it, so the drag's
/// ghost, plain text, reads over a full list.
fn paint_highlight(rect: Rect, alpha: f32, window: &mut Window, cx: &App) {
    let tk = Tokens::in_window(window, cx);
    let lt = layout::tokens(window, cx);
    let pane = &lt.split_active;
    // A framed layout's lines stand short of the pane's box by the reach of
    // the titles set in them.
    let reach = lt.frame.as_ref().map_or(0.0, layout::frame_reach);
    let shown = bounds(rect).extend(Edges {
        top: -tk.px(reach),
        bottom: -tk.px(reach),
        ..Default::default()
    });
    let fade = |mut c: Hsla| {
        c.a *= alpha;
        c
    };
    // A layout that frames its panes itself gives them no edge.
    let edge = pane.border.map_or(0.0, |b| b.width).max(1.0);
    let accent = tk.t.accent;
    let surface = accent.mix(pane.fill.over(tk.t.background), 15.0);
    window.paint_quad(quad(
        shown,
        layout::len(&tk, pane.radius),
        fade(hsla(surface.mix_transparent(80.0))),
        layout::len(&tk, edge),
        fade(hsla(accent)),
        BorderStyle::Solid,
    ));
}
