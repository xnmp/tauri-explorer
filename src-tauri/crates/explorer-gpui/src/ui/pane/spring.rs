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
use std::rc::Rc;

use gpui_kit::*;

use super::PaneView;
use crate::domain::marquee::HitItem;
use crate::domain::spring_load::{SpringEvent, SpringFolder, SpringObservation, SPRING_LOAD_DELAY};
use crate::domain::wire;

#[derive(Default)]
pub(super) struct PaneSpring {
    /// Drop targets painted this frame during a drag, named by the folder
    /// each drops into.
    pub anchors: Rc<RefCell<Vec<HitItem>>>,
    /// The running delay: its folder and the timer.
    timer: Option<(String, Task<()>)>,
}

fn covers(hit: &HitItem, x: f32, y: f32) -> bool {
    let (b, c) = (&hit.bounds, &hit.clip);
    x >= b.left.max(c.left)
        && x < b.right.min(c.right)
        && y >= b.top.max(c.top)
        && y < b.bottom.min(c.bottom)
}

impl PaneView {
    /// Records `el`'s painted bounds as a spring anchor for `folder` while a
    /// drag is active; `bridge` (window px) widens it vertically to cover
    /// a gap that belongs to no element (the Tiles tile-to-panel gap).
    pub(super) fn spring_anchor<E: gpui_kit::base::ElementExt>(
        &self,
        el: E,
        folder: String,
        bridge: f32,
        cx: &App,
    ) -> E {
        if !cx.has_active_drag() {
            return el;
        }
        let anchors = self.spring.anchors.clone();
        el.on_prepaint(move |bounds, window, _| {
            if bridge <= 0.0 {
                return Self::record_hit(&anchors, folder, bounds, window);
            }
            // A bridge reaches outside its element, so outside the mask the
            // element clips its own children to; the pane bounds the point.
            let grown = Bounds::from_corners(
                point(bounds.left(), bounds.top() - px(bridge)),
                point(bounds.right(), bounds.bottom() + px(bridge)),
            );
            let rect = crate::domain::marquee::Rect::new(
                f32::from(grown.left()),
                f32::from(grown.top()),
                f32::from(grown.right()),
                f32::from(grown.bottom()),
            );
            anchors.borrow_mut().push(HitItem {
                path: folder,
                bounds: rect,
                clip: rect,
            });
        })
    }

    /// The observation for a drag at window point `at` (`inside`: the point
    /// lies over this pane's list).
    fn spring_observation(
        &self,
        at: Point<Pixels>,
        inside: bool,
        dragged: &[std::path::PathBuf],
    ) -> SpringObservation {
        let dragged = dragged.iter().map(|p| wire::to_wire(p)).collect();
        if !inside {
            return SpringObservation {
                anchors: Vec::new(),
                folder: None,
                dragged,
            };
        }
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let rows: Vec<String> = self
            .marquee
            .hits
            .borrow()
            .iter()
            .filter(|h| covers(h, x, y))
            .map(|h| h.path.clone())
            .collect();
        let folder = rows.iter().find_map(|path| {
            let place = self.state.place_of(path)?;
            place.is_dir.then(|| SpringFolder {
                path: path.clone(),
                depth: place.depth,
                capability: self.state.capability(),
                expanded: self.state.is_expanded(path),
            })
        });
        let mut anchors = rows;
        anchors.extend(
            self.spring
                .anchors
                .borrow()
                .iter()
                .filter(|h| covers(h, x, y))
                .map(|h| h.path.clone()),
        );
        SpringObservation {
            anchors,
            folder,
            dragged,
        }
    }

    /// A drag moved over the window (any pane's listener sees it: each pane
    /// steps its own peeks): an in-window drag, or files dragged in from
    /// the OS (`ExternalPaths`), which spring folders open too.
    pub(super) fn spring_drag_move(
        &mut self,
        at: Point<Pixels>,
        pane: Bounds<Pixels>,
        dragged: &[std::path::PathBuf],
        cx: &mut Context<Self>,
    ) {
        let inside = pane.contains(&at);
        if !inside && self.state.peek.spring.is_idle() {
            return;
        }
        let observation = self.spring_observation(at, inside, dragged);
        self.step_spring(SpringEvent::Hover(observation), cx);
    }

    /// The drag ended (a drop anywhere, a cancel): every temporary peek
    /// closes.
    pub(super) fn end_spring(&mut self, cx: &mut Context<Self>) {
        if !self.state.peek.spring.is_idle() {
            self.step_spring(SpringEvent::End, cx);
        }
    }

    fn step_spring(&mut self, event: SpringEvent, cx: &mut Context<Self>) {
        let changed = self.state.spring(event);
        self.arm_spring(cx);
        if changed {
            self.pump_peeks(cx);
            cx.notify();
        }
    }

    /// Keeps one timer for the folder whose delay runs.
    fn arm_spring(&mut self, cx: &mut Context<Self>) {
        let pending = self.state.spring_pending().map(str::to_string);
        if self.spring.timer.as_ref().map(|(p, _)| p) == pending.as_ref() {
            return;
        }
        self.spring.timer = pending.map(|path| {
            let target = path.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SPRING_LOAD_DELAY).await;
                this.update(cx, |this, cx| {
                    this.spring.timer = None;
                    this.step_spring(SpringEvent::Elapsed(target), cx);
                })
                .ok();
            });
            (path, task)
        });
    }

    /// Window listeners while temporary peeks are open or pending: a release
    /// anywhere ends the drag after the drop's own handlers ran (they
    /// resolved their folder from this frame). A drag that already ended
    /// without a release seen here ends now.
    pub(super) fn render_spring(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.spring.anchors.borrow_mut().clear();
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
