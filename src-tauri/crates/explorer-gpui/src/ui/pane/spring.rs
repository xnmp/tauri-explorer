//! Spring-loaded peeks during an in-window drag (#1242,
//! `composables/spring-load-driver.ts`): the pane turns what lies under the
//! drag point into a [`SpringObservation`] and steps
//! `domain::spring_load`; the open temporary peeks live in the pane's peek
//! session (`PeekSession::spring`), projected into the tree but never into
//! the user's expanded set, card heights or panel heights.
//!
//! Identity, not geometry: every drop target painted during a drag records
//! its bounds under the folder it drops into (a peek's card, panel, state
//! row, a row inside it), and the observation lists those containing the
//! point. A drop resolves against the frame the user saw: the drag's end is
//! deferred past the drop's own handlers (#1269).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::*;

use super::PaneView;
use crate::domain::marquee::HitItem;
use crate::domain::navigation::ViewMode;
use crate::domain::spring_load::{
    spring_drop_folder, SpringEvent, SpringFolder, SpringObservation, SPRING_LOAD_DELAY,
};
use crate::domain::wire;

#[derive(Default)]
pub(super) struct PaneSpring {
    /// Drop targets painted this frame during a drag, named by the folder
    /// each drops into.
    pub anchors: Rc<RefCell<Vec<HitItem>>>,
    /// Gaps of temporary peeks painted this frame (the Tiles tile-to-panel
    /// gap, a wrapped List card's `springWrapBridges`): inside their peek,
    /// and they take its drops (`[data-spring-bridge]`).
    pub bridges: Rc<RefCell<Vec<HitItem>>>,
    /// Details row gutters painted this frame during a drag (a layout's
    /// `--layout-row-inset`), each with the drop target of the row it
    /// frames: they resolve like that row for hover and drop
    /// (`spring-rows.ts`: a Details row wrapper resolves like the row).
    gutters: Rc<RefCell<Vec<Gutter>>>,
    /// The running delay: its folder, location epoch and timer.
    timer: Option<(String, u64, Task<()>)>,
    /// The drag the state belongs to (#1269): a hover from another drag
    /// ends the older one first.
    gesture: Option<usize>,
}

/// A row's gutter and the drop target of that row.
type Gutter = (HitItem, Option<String>);

fn covers(hit: &HitItem, x: f32, y: f32) -> bool {
    let (b, c) = (&hit.bounds, &hit.clip);
    x >= b.left.max(c.left)
        && x < b.right.min(c.right)
        && y >= b.top.max(c.top)
        && y < b.bottom.min(c.bottom)
}

fn rect_of(b: Bounds<Pixels>) -> crate::domain::marquee::Rect {
    crate::domain::marquee::Rect::new(
        f32::from(b.left()),
        f32::from(b.top()),
        f32::from(b.right()),
        f32::from(b.bottom()),
    )
}

impl PaneView {
    /// Records `el`'s painted bounds as a spring anchor for `folder` while a
    /// drag is active.
    pub(super) fn spring_anchor<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        folder: String,
        cx: &App,
    ) -> E {
        if !cx.has_active_drag() {
            return el;
        }
        let anchors = self.spring.anchors.clone();
        el.on_prepaint(move |bounds, window, _| Self::record_hit(&anchors, folder, bounds, window))
    }

    /// Records a bridge `reach` window px above and below `el` (a gap that
    /// belongs to no element) for temporary peek `folder`. It reaches
    /// outside the mask `el` clips its children to; the pane bounds it.
    pub(super) fn spring_bridge<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        folder: String,
        reach: f32,
    ) -> E {
        let bridges = self.spring.bridges.clone();
        el.on_prepaint(move |bounds, _, _| {
            let grown = Bounds::from_corners(
                point(bounds.left(), bounds.top() - px(reach)),
                point(bounds.right(), bounds.bottom() + px(reach)),
            );
            let rect = rect_of(grown);
            bridges.borrow_mut().push(HitItem {
                path: folder,
                bounds: rect,
                clip: rect,
            });
        })
    }

    /// Records `rects` (design px from `el`'s top-left: left, top, right,
    /// bottom) as bridges of temporary peek `folder`, clipped to the mask
    /// `el` paints in: a stacked panel's channel round its ribbon
    /// (`outline-channel-hit`), which follows no element's box.
    pub(super) fn spring_bridge_rects<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        folder: String,
        rects: Vec<(f32, f32, f32, f32)>,
        scale: f32,
    ) -> E {
        let bridges = self.spring.bridges.clone();
        el.on_prepaint(move |bounds, window, _| {
            let clip = rect_of(window.content_mask().bounds);
            let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
            bridges
                .borrow_mut()
                .extend(rects.iter().map(|&(l, t, r, b)| HitItem {
                    path: folder.clone(),
                    bounds: rect_of(Bounds::from_corners(at(l, t), at(r, b))),
                    clip,
                }));
        })
    }

    /// The temporary peek whose bridge lies under window point `at`.
    fn spring_bridge_at(&self, at: Point<Pixels>) -> Option<String> {
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        self.spring
            .bridges
            .borrow()
            .iter()
            .filter(|h| self.state.is_spring_open(&h.path))
            .find(|h| covers(h, x, y))
            .map(|h| h.path.clone())
    }

    /// Where a drop that reached the pane background at `at` lands, when
    /// not in the listed folder: a spring bridge's temporary peek folder,
    /// or the drop target of the row whose inset gutter is under it.
    pub(super) fn spring_drop_at(&self, at: Point<Pixels>) -> Option<String> {
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        self.spring_bridge_at(at).or_else(|| {
            self.spring
                .gutters
                .borrow()
                .iter()
                .find(|(h, _)| covers(h, x, y))
                .and_then(|(_, target)| target.clone())
        })
    }

    /// The gesture's own pane stops listing a dragged entry (deleted or
    /// renamed elsewhere, in its folder or an open peek, or the pane
    /// navigated to a folder that does not show it): the drag is cancelled,
    /// so the release attempts no move (`use-pointer-drag.svelte.ts`
    /// `sourceGone`, `folder-peek-spring-load.spec.ts` "a source deleted
    /// elsewhere mid-drag cancels the drag"). A navigation that still lists
    /// it (a peek of the folder left) keeps the drag. While a scan is
    /// pending the listing in hand is the old one, so it waits for the new.
    pub(super) fn cancel_vanished_drag(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() || self.state.is_loading() {
            return;
        }
        let Some(drag) = crate::ui::app_state::AppState::get(cx).app_drag.as_ref() else {
            return;
        };
        if drag.source.pane != cx.entity_id() {
            return;
        }
        let gone = drag.paths.iter().any(|p| {
            let path = wire::to_wire(p);
            if drag.source.miller {
                !self.miller_lists(&path)
            } else {
                self.state.position_of(&path).is_none()
            }
        });
        if gone {
            window.defer(cx, |window, cx| {
                crate::ui::mutations::cancel_drag(window, cx);
            });
        }
    }

    /// Where a drop on the inset gutter of the row at `pos` lands
    /// (`peekRowDropTarget`): while springs are open, the row's folder (a
    /// folder row's own, a file row's parent) when it is inside a temporary
    /// peek; else, with Folder Peek on, a permanent peek's folder below the
    /// top level; else nothing (the pane background, the listed folder).
    pub(super) fn gutter_drop_target(&self, pos: usize, cx: &App) -> Option<String> {
        let place = self.state.place(pos)?;
        let folder = if place.is_dir {
            place.path.clone()
        } else {
            place.parent.clone()
        };
        let parent_of = |p: &str| {
            self.state
                .place_of(p)
                .filter(|pl| pl.depth > 0)
                .map(|pl| pl.parent)
        };
        if let Some(target) = spring_drop_folder(&folder, &self.state.peek.spring.open, parent_of) {
            return Some(target);
        }
        let peek_on = cx
            .global::<crate::ui::app_state::AppState>()
            .settings
            .folder_peek;
        (peek_on && place.depth >= 1).then_some(folder)
    }

    /// Records `el` (a Details row's inset wrapper) while a drag is active
    /// as a gutter of row `row`, whose drops land in `target`.
    pub(super) fn spring_gutter<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        row: String,
        target: Option<String>,
        cx: &App,
    ) -> E {
        if !cx.has_active_drag() {
            return el;
        }
        let gutters = self.spring.gutters.clone();
        el.on_prepaint(move |bounds, window, _| {
            gutters.borrow_mut().push((
                HitItem {
                    path: row,
                    bounds: rect_of(bounds),
                    clip: rect_of(window.content_mask().bounds),
                },
                target,
            ));
        })
    }

    /// The observation for a drag at window point `at` (`inside`: the point
    /// lies over this pane's list). `dragged` is read only for the folder
    /// under the point.
    fn spring_observation(
        &self,
        at: Point<Pixels>,
        inside: bool,
        dragged: &[PathBuf],
    ) -> SpringObservation {
        if !inside {
            return SpringObservation::default();
        }
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let gutters = self.spring.gutters.borrow();
        let under = || gutters.iter().filter(|(h, _)| covers(h, x, y));
        let rows: Vec<String> = self
            .marquee
            .hits
            .borrow()
            .iter()
            .filter(|h| covers(h, x, y))
            .map(|h| h.path.clone())
            .chain(under().map(|(h, _)| h.path.clone()))
            .collect();
        let folder = rows.iter().find_map(|path| {
            let place = self.state.place_of(path)?;
            place.is_dir.then(|| {
                // A folder is a dragged item or inside one (whole
                // components, as `paths::is_within`).
                let native = wire::native(path);
                SpringFolder {
                    path: path.clone(),
                    depth: place.depth,
                    capability: self.state.capability(),
                    expanded: self.state.is_expanded(path),
                    dragged: dragged.iter().any(|source| native.starts_with(source)),
                }
            })
        });
        let mut anchors = rows;
        anchors.extend(
            self.spring
                .anchors
                .borrow()
                .iter()
                .chain(self.spring.bridges.borrow().iter())
                .filter(|h| covers(h, x, y))
                .map(|h| h.path.clone()),
        );
        anchors.extend(under().flat_map(|(_, target)| target.clone()));
        SpringObservation { anchors, folder }
    }

    /// A drag moved over the window (any pane's listener sees it: each pane
    /// steps its own peeks): an in-window drag, or files dragged in from
    /// the OS (`ExternalPaths`), which spring folders open too. `gesture`
    /// names the drag. Returns the event to step, if any.
    pub(super) fn spring_observe(
        &mut self,
        at: Point<Pixels>,
        pane: Bounds<Pixels>,
        gesture: usize,
        dragged: &[PathBuf],
    ) -> Option<SpringEvent> {
        let inside = pane.contains(&at);
        if !inside && self.state.peek.spring.is_idle() {
            return None;
        }
        if self.spring.gesture != Some(gesture) {
            // A newer drag: whatever an older one left open (a pane hidden
            // when it ended) closes first; this drag's hovers follow.
            self.spring.gesture = Some(gesture);
            if !self.state.peek.spring.is_idle() {
                return Some(SpringEvent::End);
            }
        }
        Some(SpringEvent::Hover(
            self.spring_observation(at, inside, dragged),
        ))
    }

    /// The drag ended (a drop anywhere, a cancel): every temporary peek
    /// closes.
    pub(super) fn end_spring(&mut self, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            self.spring.gesture = None;
        }
        if !self.state.peek.spring.is_idle() {
            self.step_spring(SpringEvent::End, cx);
        }
    }

    pub(super) fn step_spring(&mut self, event: SpringEvent, cx: &mut Context<Self>) {
        let opened = match &event {
            SpringEvent::Elapsed(path) => Some(path.clone()),
            _ => None,
        };
        let was_flat = self.state.tree().is_none();
        let before = self.state.peek.spring.open.clone();
        if opened.is_some() {
            self.before_peek_change();
        }
        let changed = self.state.spring(event);
        self.arm_spring(cx);
        if !changed {
            return;
        }
        // A temporary panel opens and closes with the user's motion, but is
        // never revealed: scrolling would move it from under the drag.
        let after = &self.state.peek.spring.open;
        let toggled = after
            .iter()
            .find(|p| !before.contains(p))
            .or_else(|| before.iter().find(|p| !after.contains(p)))
            .cloned();
        if let Some(path) = toggled {
            self.note_peek_change(&path, false);
        }
        // Forget what only temporary peeks used.
        let state = &self.state;
        self.peek
            .card_scroll
            .borrow_mut()
            .retain(|p, _| state.is_open(p));
        self.peek.panel_scroll.retain(|p, _| state.is_open(p));
        self.keep_tiles_scroll(was_flat);
        if let Some(path) = opened.filter(|_| self.state.view == ViewMode::List) {
            self.reveal_spring_card(&path);
        }
        self.pump_peeks(cx);
        cx.notify();
    }

    /// Tiles draws a plain grid without peeks and the panel layout with
    /// them, each with its own scroll: a spring that switches between them
    /// carries the offset across, so the hovered tile stays under the
    /// pointer.
    fn keep_tiles_scroll(&mut self, was_flat: bool) {
        if self.state.view != ViewMode::Tiles {
            return;
        }
        let flat = self.state.tree().is_none();
        let panels = self.peek.tiles_scroll.clone();
        let rows = self.rows_scroll.0.borrow().base_handle.clone();
        match (was_flat, flat) {
            (true, false) => panels.set_offset(rows.offset()),
            (false, true) => rows.set_offset(panels.offset()),
            _ => {}
        }
    }

    /// Keeps one timer for the folder whose delay runs.
    fn arm_spring(&mut self, cx: &mut Context<Self>) {
        let pending = self
            .state
            .spring_pending()
            .map(|(p, epoch)| (p.to_string(), epoch));
        let running = self
            .spring
            .timer
            .as_ref()
            .map(|(p, epoch, _)| (p.clone(), *epoch));
        if running == pending {
            return;
        }
        self.spring.timer = pending.map(|(path, epoch)| {
            let target = path.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SPRING_LOAD_DELAY).await;
                this.update(cx, |this, cx| {
                    this.spring.timer = None;
                    // A drag that ended unseen (this pane was hidden) opens
                    // nothing.
                    if cx.has_active_drag() {
                        this.step_spring(SpringEvent::Elapsed(target), cx);
                    } else {
                        this.end_spring(cx);
                    }
                })
                .ok();
            });
            (path, epoch, task)
        });
    }

    /// Window listeners while temporary peeks are open or pending: a release
    /// anywhere ends the drag after the drop's own handlers ran. Rows and
    /// surfaces captured their folder at paint, but a bridge's drop asks
    /// whether its peek is still open (`spring_bridge_at`), so ending in the
    /// capture phase would send a drop on a bridge to the pane's folder
    /// (`ui_peek::a_list_folder_whose_card_wraps_stays_open_and_takes_the_drop_in_its_old_slot`
    /// and the Tiles gap drop fail without the deferral). A drag that already ended
    /// without a release seen here ends now.
    pub(super) fn render_spring(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.spring.anchors.borrow_mut().clear();
        self.spring.bridges.borrow_mut().clear();
        self.spring.gutters.borrow_mut().clear();
        if self.state.peek.spring.is_idle() {
            return None;
        }
        if !cx.has_active_drag() {
            let weak = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |p, cx| p.end_spring(cx));
            });
        }
        let this = cx.entity().downgrade();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let weak = this.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |p, cx| p.end_spring(cx));
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}
