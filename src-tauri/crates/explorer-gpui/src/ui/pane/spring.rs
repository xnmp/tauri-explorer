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
//! point. A drop resolves against the frame the user saw: the peeks close
//! only once a frame draws with the drag over (#1269).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::*;

use super::marquee::rect;
use super::PaneView;
use crate::domain::marquee::HitItem;
use crate::domain::navigation::ViewMode;
use crate::domain::paths;
use crate::domain::spring_load::{SpringEvent, SpringFolder, SpringObservation, SPRING_LOAD_DELAY};
use crate::domain::wire;

#[derive(Default)]
pub(super) struct PaneSpring {
    /// What a drag can be over besides the entries (`PaneMarquee::hits`),
    /// as painted this frame.
    zones: Rc<RefCell<Vec<(HitItem, Zone)>>>,
    /// The running delay: its folder and location epoch, and the timer.
    timer: Option<((String, u64), Task<()>)>,
}

/// What a painted area is to a drag over it. Its [`HitItem`] names the path
/// the point is then on.
pub(super) enum Zone {
    /// A drop target of its own, named by the folder it drops into.
    Target,
    /// A gap of a temporary peek (the Tiles tile-to-panel gap, a wrapped
    /// List card's `springWrapBridges`): inside its peek, whose folder takes
    /// its drops (`[data-spring-bridge]`).
    Bridge,
    /// A Details row's inset gutter (a layout's `--layout-row-inset`), with
    /// the row's drop target: it resolves like the row for hover and drop
    /// (`spring-rows.ts`).
    Gutter(Option<String>),
    /// The outer edge of the first Miller column's space, under its entries:
    /// a dragged folder opens in a new pane there, not in the column's
    /// folder, which it is recorded by.
    Edge,
}

fn covers(hit: &HitItem, at: Point<Pixels>) -> bool {
    let (x, y) = (f32::from(at.x), f32::from(at.y));
    let (b, c) = (&hit.bounds, &hit.clip);
    x >= b.left.max(c.left)
        && x < b.right.min(c.right)
        && y >= b.top.max(c.top)
        && y < b.bottom.min(c.bottom)
}

impl PaneView {
    /// Records `el`'s painted bounds as a `zone` of `path` while a drag is
    /// active.
    pub(super) fn spring_zone<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        path: String,
        zone: Zone,
        cx: &App,
    ) -> E {
        if !cx.has_active_drag() {
            return el;
        }
        let zones = self.spring.zones.clone();
        el.on_prepaint(move |bounds, window, _| {
            let hit = HitItem {
                path,
                bounds: rect(bounds),
                clip: rect(window.content_mask().bounds),
            };
            zones.borrow_mut().push((hit, zone));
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
        let zones = self.spring.zones.clone();
        el.on_prepaint(move |bounds, window, _| {
            let clip = rect(window.content_mask().bounds);
            let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
            zones.borrow_mut().extend(rects.iter().map(|&(l, t, r, b)| {
                let hit = HitItem {
                    path: folder.clone(),
                    bounds: rect(Bounds::from_corners(at(l, t), at(r, b))),
                    clip,
                };
                (hit, Zone::Bridge)
            }));
        })
    }

    /// Where a drop that reached the pane background at `at` lands, when
    /// not in the listed folder: a spring bridge's temporary peek folder,
    /// or the drop target of the row whose inset gutter is under it.
    pub(super) fn spring_drop_at(&self, at: Point<Pixels>) -> Option<String> {
        let zones = self.spring.zones.borrow();
        zones
            .iter()
            .filter(|(hit, _)| covers(hit, at))
            .find_map(|(hit, zone)| match zone {
                Zone::Bridge if self.state.is_spring_open(&hit.path) => Some(hit.path.clone()),
                Zone::Gutter(target) => target.clone(),
                _ => None,
            })
    }

    /// Whether a drop of entries at `at` has a target of its own in this
    /// pane: a folder's row, tile, card or Miller entry, whether or not it
    /// would accept them.
    pub(crate) fn has_drop_target(&self, at: Point<Pixels>) -> bool {
        let zones = self.spring.zones.borrow();
        let under = || zones.iter().filter(|(hit, _)| covers(hit, at));
        let edge = under().find(|(_, zone)| matches!(zone, Zone::Edge));
        self.spring_drop_at(at).is_some()
            || under().any(|(hit, zone)| {
                matches!(zone, Zone::Target) && edge.is_none_or(|(e, _)| e.path != hit.path)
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
        let springs = &self.state.peek.spring.open;
        let sprung = springs.iter().any(|t| paths::is_within(&folder, t));
        let peek_on = cx
            .global::<crate::ui::app_state::AppState>()
            .settings
            .folder_peek;
        (sprung || peek_on && place.depth >= 1).then_some(folder)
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
        let zones = self.spring.zones.borrow();
        let under: Vec<_> = zones.iter().filter(|(hit, _)| covers(hit, at)).collect();
        let gutters = under
            .iter()
            .filter(|(_, zone)| matches!(zone, Zone::Gutter(_)))
            .map(|(hit, _)| hit);
        let rows: Vec<String> = self
            .marquee
            .hits
            .borrow()
            .iter()
            .filter(|hit| covers(hit, at))
            .chain(gutters)
            .map(|hit| hit.path.clone())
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
        anchors.extend(under.iter().map(|(hit, _)| hit.path.clone()));
        SpringObservation { anchors, folder }
    }

    /// A drag moved over the window (any pane's listener sees it: each pane
    /// steps its own peeks): an in-window drag, or files dragged in from
    /// the OS (`ExternalPaths`), which spring folders open too. `dragged`
    /// reads the entries it carries.
    pub(super) fn spring_hover<T: 'static>(
        &mut self,
        e: &DragMoveEvent<T>,
        dragged: impl FnOnce(&T) -> &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        let at = e.event.position;
        let inside = e.bounds.contains(&at);
        if inside || !self.state.peek.spring.is_idle() {
            let seen = self.spring_observation(at, inside, dragged(e.drag(cx)));
            self.step_spring(SpringEvent::Hover(seen), cx);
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
        // A temporary panel is never revealed: scrolling would move it from
        // under the drag.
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
        if let Some(path) = opened.filter(|_| self.state.drawn_view() == ViewMode::List) {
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
        if self.state.drawn_view() != ViewMode::Tiles {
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
        if self.spring.timer.as_ref().map(|(running, _)| running) == pending.as_ref() {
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
                    let event = if cx.has_active_drag() {
                        SpringEvent::Elapsed(target)
                    } else {
                        SpringEvent::End
                    };
                    this.step_spring(event, cx);
                })
                .ok();
            });
            ((path, epoch), task)
        });
    }

    /// Starts a frame: forgets the zones of the last one, and closes the
    /// temporary peeks once their drag is over. Every release, cancel and
    /// exit of a drag draws the window again, after the drop's own handlers
    /// ran against the frame the user saw: a bridge's drop asks whether its
    /// peek is still open ([`Self::spring_drop_at`]). Deferred, so that the
    /// pane's observers hear of the change.
    pub(super) fn begin_spring_frame(&mut self, cx: &mut Context<Self>) {
        self.spring.zones.borrow_mut().clear();
        if !cx.has_active_drag() && !self.state.peek.spring.is_idle() {
            let weak = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |p, cx| p.step_spring(SpringEvent::End, cx));
            });
        }
    }
}
