//! A sidebar place, a folder or one of this window's tabs that is not showing
//! dropped on a pane's edge opens in a new pane there (#2369), and another pane of
//! the tab moves there (#2466). The preview moves to another edge of them all
//! (#2469). Which side, where and how the highlight moves is `domain::pane_drop`.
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
use crate::model::workspace::{PaneId, Side};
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

/// Where a release opens a new pane, or moves one: beside which one (the
/// preview goes beside them all), on which side, and the box it will take.
#[derive(Debug, Clone, Copy, PartialEq)]
struct NewPane {
    beside: Option<PaneId>,
    side: Side,
    rect: Rect,
}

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

    /// The pane at `at` and its whole box.
    fn pane_at(&self, at: (f32, f32)) -> Option<(PaneId, Rect)> {
        let boxes = self.boxes.borrow();
        let (pane, _) = *boxes.iter().find(|(_, b)| b.contains(at))?;
        let whole = (boxes.iter().filter(|(id, _)| *id == pane))
            .map(|(_, b)| *b)
            .reduce(|a, b| a.union(&b))?;
        Some((pane, whole))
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
        if (cx.active_drag_value::<PaneGrip>())
            .is_some_and(|d| d.moves == Moves::Preview && d.source == cx.weak_entity())
        {
            return self.preview_dock_at(point, window, cx);
        }
        let (dragged, middle) = self.opens_in_pane(cx)?;
        let (beside, area) = self.pane_drop.pane_at(point)?;
        if self.dialog_pane(cx) == Some(beside) {
            return None;
        }
        if cx.active_drag_value::<EntryDrag>().is_some() {
            let on_crumb = (self.nav_measures.get(&beside))
                .is_some_and(|m| m.crumb_boxes.borrow().iter().any(|b| b.contains(&at)));
            if on_crumb || self.panes.get(&beside)?.read(cx).has_drop_target(at) {
                return None;
            }
        }
        let tk = Tokens::in_window(window, cx);
        let lit = self.pane_drop.lit.filter(|l| l.beside == Some(beside));
        let side = pane_drop::side_at(
            &area,
            point,
            &Side::ALL,
            middle,
            lit.map(|l| l.side),
            tk.scale,
        )?;
        let gap = tk.px(layout::tokens(window, cx).pane_divider / 2.0) * 2.;
        let gap = f32::from(gap);
        let rect = match dragged {
            // The room it leaves goes to its neighbour, so its new box can
            // reach past `beside`'s present one.
            Dragged::Pane(pane) => {
                let root = self.staying(self.model.active_tab());
                let root = root.moved(pane, beside, side)?;
                pane_drop::pane_box(&root, &pane, &self.pane_drop.all()?, gap)?
            }
            Dragged::Folder(_) | Dragged::Tab(_) => pane_drop::new_pane(&area, side, gap),
        };
        let beside = Some(beside);
        Some(NewPane { beside, side, rect })
    }

    /// Where a release of the preview at `at` docks it, if that moves it.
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
        let now = preview::dock_position(&settings, window);
        // A tall one covers most of the room, so over itself the window's
        // edges still count: not the top, where its grips are.
        let (sides, middle) = match dock(now).contains(at) {
            true => (&[Side::Right, Side::Down][..], Middle::Keeps),
            false => (&DockPosition::SIDES[..], Middle::Splits),
        };
        let lit = self.pane_drop.lit.map(|l| l.side);
        let lit = lit.filter(|side| sides.contains(side));
        let side = pane_drop::side_at(&room, at, sides, middle, lit, tk.scale)?;
        let position = DockPosition::on(side).filter(|p| *p != now)?;
        Some(NewPane {
            beside: None,
            side,
            rect: dock(position),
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
        self.pane_drop.lit.map(|l| bounds(l.rect))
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
                    drop.glow.aim(drop.lit.map(|l| l.rect), now);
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
            if let Some(position) = DockPosition::on(place.side) {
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
            Dragged::Folder(path) => self.split_at(beside, &path, place.side, window, cx),
            Dragged::Tab(tab) => self.merge_tab(tab, beside, place.side, window, cx),
            Dragged::Pane(pane) => {
                let was_active = self.model.active_pane();
                if self.model.move_pane(pane, beside, place.side) {
                    self.show_split(beside, was_active, window, cx);
                }
            }
        }
        true
    }

    /// Opens `path` in a new pane on `side` of `beside`, with its view.
    pub(super) fn split_at(
        &mut self,
        beside: PaneId,
        path: &str,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.panes.get(&beside).map(|p| &p.read(cx).state) else {
            return;
        };
        let state = (source.clone_seed(path)).unwrap_or_else(|| PaneState::split_at(source, path));
        self.open_beside(beside, state, side, window, cx);
    }

    /// Moves the tab `id`, all its live panes in their layout, beside a pane
    /// of the active tab.
    fn merge_tab(
        &mut self,
        id: u64,
        beside: PaneId,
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
    /// is revealed, takes the keyboard and is saved in the session.
    pub(super) fn show_split(
        &mut self,
        beside: PaneId,
        was_active: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dimming.set((beside == was_active).then_some(beside));
        self.reveal = (!cx.reduce_motion()).then(|| Reveal::new(beside, self.model.active_pane()));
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
