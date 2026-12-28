//! A sidebar place, a folder or one of this window's tabs that is not showing
//! dropped on a pane's edge opens in a new pane there (#2369), and another pane of
//! the tab moves there (#2466). The preview moves to another edge of them all
//! (#2469). Over itself, a pane being moved goes beside the one that takes its
//! room, or stays (#2477). Which side, where and how the highlight moves is
//! `domain::pane_drop`.
//!
//! What is lit is worked out anew each frame, from the drag in flight and
//! the boxes and drop targets that frame placed, and a release opens a pane
//! only from a lit place. So a drag that ends any other way lights nothing,
//! and a pane never lights while a folder under the pointer would take the
//! drop.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::*;

use super::tabs::DraggedTab;
use super::WorkspaceView;
use crate::domain::layout::Stroke;
use crate::domain::marquee::Rect;
use crate::domain::pane_drop::{self, Glow, Middle};
use crate::domain::pane_reveal::Reveal;
use crate::domain::preview::{dock_box, DockPosition};
use crate::domain::wire;
use crate::model::pane::PaneState;
use crate::model::workspace::{Node, PaneId, Side};
use crate::ui::layout;
use crate::ui::mutations;
use crate::ui::pane::EntryDrag;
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
}

/// Where a release opens a new pane, or moves one, and the box it will take.
#[derive(Debug, Clone, PartialEq)]
struct NewPane {
    side: Side,
    rect: Rect,
    /// Beside which panes; `None` for the preview, which goes beside all.
    beside: Option<Beside>,
}

#[derive(Debug, Clone, PartialEq)]
struct Beside {
    /// The pane under the pointer.
    under: PaneId,
    /// The one, or the group, it goes beside.
    panes: Vec<PaneId>,
    /// Which of the groups that share the edge that is
    /// ([`pane_drop::spans`]).
    group: Option<usize>,
}

/// How far off the panes one being moved still finds the nearest, in design
/// px: the gutters between and round them.
const REACH: f32 = 12.0;

/// What the drag in flight opens there.
enum Dragged {
    Folder(String),
    Tab(u64),
    Pane(PaneId),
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

    /// The pane at `at`, or within `reach` of it, and the point of it nearest
    /// to that.
    fn pane_at(&self, at: (f32, f32), reach: f32) -> Option<(PaneId, (f32, f32))> {
        let boxes = self.boxes.borrow();
        let nearest = boxes
            .iter()
            .filter(|(_, b)| !b.is_empty())
            .map(|(pane, b)| {
                let near = (at.0.clamp(b.left, b.right), at.1.clamp(b.top, b.bottom));
                ((near.0 - at.0).hypot(near.1 - at.1), *pane, near)
            });
        nearest
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(off, ..)| *off <= reach)
            .map(|(_, pane, near)| (pane, near))
    }

    /// The box round `panes`.
    fn whole(&self, panes: &[PaneId]) -> Option<Rect> {
        let boxes = self.boxes.borrow();
        (boxes.iter().filter(|(id, _)| panes.contains(id)))
            .map(|(_, b)| *b)
            .reduce(|a, b| a.union(&b))
    }

    /// The room all the panes share.
    fn all(&self) -> Option<Rect> {
        let boxes = self.boxes.borrow();
        boxes.iter().map(|(_, b)| *b).reduce(|a, b| a.union(&b))
    }
}

impl WorkspaceView {
    /// What the drag in flight opens in a new pane of this window, and what
    /// the middle of a pane does with it.
    fn opens_in_pane(&self, cx: &Context<Self>) -> Option<(Dragged, Middle)> {
        if let Some(d) = cx.active_drag_value::<BookmarkDrag>() {
            // A bookmark folder is no place to open.
            return (d.source == cx.weak_entity() && d.row != RowDrag::Folder)
                .then(|| (Dragged::Folder(d.path.clone()), Middle::Splits));
        }
        if let Some(d) = cx.active_drag_value::<EntryDrag>() {
            let folder = d.lone_folder().filter(|_| d.client == self.client)?;
            return Some((Dragged::Folder(wire::to_wire(folder)), Middle::Keeps));
        }
        if let Some(d) = cx.active_drag_value::<PaneGrip>() {
            return match d.moves {
                Moves::Pane(pane) if d.source == cx.weak_entity() => {
                    Some((Dragged::Pane(pane), Middle::Splits))
                }
                _ => None,
            };
        }
        let tab = cx
            .active_drag_value::<DraggedTab>()?
            .pulled_off(&cx.weak_entity())
            .filter(|&tab| tab != self.model.active_tab().id)?;
        Some((Dragged::Tab(tab), Middle::Keeps))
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
            if grip.barely_moved(at, tk.scale) {
                return None;
            }
            if grip.moves == Moves::Preview && grip.source == cx.weak_entity() {
                return self.preview_dock_at(point, window, cx);
            }
        }
        let (dragged, middle) = self.opens_in_pane(cx)?;
        let reach = match dragged {
            Dragged::Pane(_) => REACH * tk.scale,
            Dragged::Folder(_) | Dragged::Tab(_) => 0.,
        };
        let (under, point) = self.pane_drop.pane_at(point, reach)?;
        let area = self.pane_drop.whole(&[under])?;
        if self.dialog_pane(cx) == Some(under) {
            return None;
        }
        if cx.active_drag_value::<EntryDrag>().is_some() {
            let on_crumb = (self.nav_measures.get(&under))
                .is_some_and(|m| m.crumb_boxes.borrow().iter().any(|b| b.contains(&at)));
            if on_crumb || self.panes.get(&under)?.read(cx).has_drop_target(at) {
                return None;
            }
        }
        let root = self.staying(self.model.active_tab());
        let moved = match dragged {
            Dragged::Pane(pane) => Some(pane),
            Dragged::Folder(_) | Dragged::Tab(_) => None,
        };
        let lit = (self.pane_drop.lit.as_ref())
            .and_then(|l| Some((l.side, l.beside.as_ref()?)))
            .filter(|(_, beside)| beside.under == under);
        // The layout without a pane being moved, and what is then here.
        let rest = match moved {
            Some(pane) => root.clone().remove(pane)?,
            None => root.clone(),
        };
        let itself = moved == Some(under);
        let behind = match itself {
            true => self.pane_behind(&rest, point)?,
            false => under,
        };
        let groups =
            Side::ALL.map(|side| (side, pane_drop::spans(&root, under, (&rest, behind), side)));
        let on = |side| {
            let mut groups = groups.iter();
            groups.find(|(s, _)| *s == side).map_or(&[][..], |(_, g)| g)
        };
        let lit_group = lit.and_then(|(side, beside)| Some((side, beside.group?)));
        let span = pane_drop::span_at(&area, point, |s| on(s).len(), lit_group, tk.scale);
        let (side, panes) = match span {
            Some((side, group)) => (side, on(side)[group].clone()),
            None => {
                let lit = lit.filter(|(_, b)| b.group.is_none()).map(|(side, _)| side);
                // The side it has already, over itself or its one neighbour.
                let held = moved
                    .and_then(|pane| root.sibling_context(pane))
                    .filter(|(sibling, ..)| itself || *sibling == [under])
                    .map(|(_, held, _)| held);
                let own = held.filter(|_| itself).map(pane_drop::sides_over_itself);
                let sides = own.as_ref().map_or(&Side::ALL[..], |own| own);
                let side = match middle {
                    Middle::Keeps => pane_drop::side_near(&area, point, lit, tk.scale)?,
                    Middle::Splits => pane_drop::side_over(&area, point, sides, held, lit)?,
                };
                let pane = match itself && held != Some(side) {
                    true => behind,
                    // Beside itself it stays.
                    false => under,
                };
                (side, vec![pane])
            }
        };
        let gap = tk.px(layout::tokens(window, cx).pane_divider / 2.0) * 2.;
        let gap = f32::from(gap);
        let rect = match moved {
            // The room it leaves goes to its neighbour, so its new box can
            // reach past the present one of what it goes beside.
            Some(pane) => {
                // Where it is already, it stays in the box it has.
                let root = root.moved(pane, &panes, side).unwrap_or(root);
                pane_drop::pane_box(&root, &pane, &self.pane_drop.all()?, gap)?
            }
            None => pane_drop::new_pane(&self.pane_drop.whole(&panes)?, side, gap),
        };
        let group = span.map(|(_, group)| group);
        let beside = Some(Beside {
            under,
            panes,
            group,
        });
        Some(NewPane { side, rect, beside })
    }

    /// The pane at `at` once the panes are laid out as `rest`.
    fn pane_behind(&self, rest: &Node, at: (f32, f32)) -> Option<PaneId> {
        let all = self.pane_drop.all()?;
        // Without gutters: they would be nothing to see.
        let area = |pane: &PaneId| pane_drop::pane_box(rest, pane, &all, 0.0);
        (rest.panes().into_iter()).find(|pane| area(pane).is_some_and(|b| b.contains(at)))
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
        // Over itself, by its own box: narrow, it is all near one edge of
        // the room.
        let now = preview::dock_position(&settings, window);
        let own = dock(now);
        let held = *(DockPosition::SIDES.iter()).find(|s| DockPosition::on(**s) == Some(now))?;
        let offered = pane_drop::sides_over_itself(held);
        let (area, sides) = match own.contains(at) {
            true => (
                own,
                (DockPosition::SIDES.into_iter())
                    .filter(|side| offered.contains(side))
                    .collect(),
            ),
            false => (room, DockPosition::SIDES.to_vec()),
        };
        let lit = self.pane_drop.lit.as_ref().map(|l| l.side);
        let side = pane_drop::side_over(&area, at, &sides, Some(held), lit)?;
        Some(NewPane {
            beside: None,
            side,
            rect: dock(DockPosition::on(side)?),
        })
    }

    /// Whether a release at `at` would open a new pane.
    pub(crate) fn opens_new_pane(
        &self,
        at: Point<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        self.new_pane_at(at, window, cx).is_some()
    }

    /// The cursor while a pane is dragged, as a sidebar row's over the panes.
    pub(super) fn pane_dragged(
        &mut self,
        e: &DragMoveEvent<PaneGrip>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = match self.opens_new_pane(e.event.position, window, cx) {
            true => CursorStyle::Arrow,
            false => CursorStyle::OperationNotAllowed,
        };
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
                let at = window.mouse_position();
                let now = cx.background_executor().now();
                let still = cx.reduce_motion();
                let glow = placed.update(cx, |ws, cx| {
                    ws.pane_drop.lit = ws.new_pane_at(at, window, cx);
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
        let Some(beside) = place.beside else {
            mutations::cancel_drag(window, cx);
            let now = preview::dock_position(&self.effective_settings(cx), window);
            if let Some(position) = DockPosition::on(place.side).filter(|p| *p != now) {
                self.dock_preview(|_| position.into(), cx);
            }
            return true;
        };
        let Some((dragged, _)) = self.opens_in_pane(cx) else {
            return false;
        };
        mutations::cancel_drag(window, cx);
        self.finish_closing(window, cx);
        self.end_address_edit(window, cx);
        match dragged {
            Dragged::Folder(path) => {
                self.split_at(beside.under, &beside.panes, &path, place.side, window, cx)
            }
            Dragged::Tab(tab) => self.merge_tab(tab, &beside.panes, place.side, window, cx),
            Dragged::Pane(pane) => {
                let was_active = self.model.active_pane();
                if self.model.move_pane(pane, &beside.panes, place.side) {
                    self.show_split(&beside.panes, was_active, window, cx);
                }
            }
        }
        true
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
        // What closed in the moved tab reopens beside its old neighbours.
        let into = self.model.active_tab().id;
        for closed in self.closed_panes.iter_mut().filter(|c| c.tab_id == id) {
            closed.tab_id = into;
        }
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
