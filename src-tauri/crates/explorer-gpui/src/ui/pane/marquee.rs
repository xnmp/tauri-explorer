//! Marquee selection in the pane view (`use-marquee-selection.svelte.ts`):
//! a press on the list's background starts a band that selects what it
//! covers in Details, List and Tiles, Folder Peek rows, cards and panels
//! included. The geometry and the drag rules are `domain::marquee`; this
//! file records where entries were painted and routes the pointer.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::*;

use super::{PaneEvent, PaneView};
use crate::domain::marquee::{HitItem, Marquee, MoveOutcome, Rect};
use crate::domain::navigation::ViewMode;
use crate::ui::theme::Tokens;

#[derive(Default)]
pub(super) struct PaneMarquee {
    /// The drag in progress.
    pub drag: Option<Marquee>,
    /// Every entry painted in the last frame, with its visible area.
    pub hits: Rc<RefCell<Vec<HitItem>>>,
    /// The Details header as last painted (the band's floor).
    pub header: Rc<Cell<Option<Bounds<Pixels>>>>,
}

pub(crate) fn rect(b: Bounds<Pixels>) -> Rect {
    Rect::new(
        f32::from(b.left()),
        f32::from(b.top()),
        f32::from(b.right()),
        f32::from(b.bottom()),
    )
}

fn at(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y))
}

impl PaneView {
    pub fn marquee_active(&self) -> bool {
        self.marquee.drag.is_some()
    }

    /// The band in window pixels while a marquee drags.
    pub fn marquee_band(&self) -> Option<Rect> {
        self.marquee.drag.as_ref().map(Marquee::band)
    }

    /// Records `path`'s painted bounds for hit testing. Called from each
    /// entry's prepaint, inside the content masks of its scrollers.
    pub(super) fn record_hit(
        hits: &Rc<RefCell<Vec<HitItem>>>,
        path: String,
        bounds: Bounds<Pixels>,
        window: &Window,
    ) {
        hits.borrow_mut().push(HitItem {
            path,
            bounds: rect(bounds),
            clip: rect(window.content_mask().bounds),
        });
    }

    /// A left press on the background: starts a band (Ctrl/Cmd adds to the
    /// selection). Returns false when no band can start here (the Details
    /// header, a view without one), so the caller handles the press.
    pub(super) fn begin_marquee(&mut self, e: &MouseDownEvent) -> bool {
        if self.shows_placeholder() || self.single_select() {
            return false;
        }
        let container = rect(self.list_bounds.get());
        let floor = match (self.state.drawn_view(), self.marquee.header.get()) {
            (ViewMode::Details, Some(header)) => f32::from(header.bottom()),
            _ => container.top,
        };
        let additive = e.modifiers.control || e.modifiers.platform;
        let Some(drag) = Marquee::begin(at(e.position), container, floor, additive) else {
            return false;
        };
        self.marquee.drag = Some(drag);
        // Content loaders wait for the drag to settle (#1169).
        self.state.begin_selection_gesture();
        self.peek.hovered = None;
        true
    }

    /// A pointer move anywhere in the window while the band is held.
    fn marquee_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.marquee.drag.as_mut() else {
            return;
        };
        match drag.drag_to(at(e.position), e.pressed_button == Some(MouseButton::Left)) {
            MoveOutcome::Tracked => self.apply_marquee_hits(cx),
            MoveOutcome::Abandoned => self.end_marquee(cx),
        }
        cx.notify();
    }

    /// The release commits the band at the release point, wherever it is.
    fn marquee_release(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(drag) = self.marquee.drag.as_mut() {
            drag.drag_to(at(e.position), true);
            self.apply_marquee_hits(cx);
            self.end_marquee(cx);
        }
    }

    /// Ends the drag without applying anything further: the window lost
    /// focus, a context menu opened, the location changed.
    pub fn cancel_marquee(&mut self, cx: &mut Context<Self>) {
        if self.marquee.drag.is_some() {
            self.end_marquee(cx);
        }
    }

    fn end_marquee(&mut self, cx: &mut Context<Self>) {
        self.marquee.drag = None;
        self.state.end_selection_gesture();
        cx.notify();
    }

    /// Selects what the band covers in the last painted frame. Runs on every
    /// move and again after every frame of the drag, so a scroll under a
    /// still pointer re-selects too (#756).
    fn apply_marquee_hits(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.marquee.drag.as_mut() else {
            return;
        };
        let hits = drag.take_hits(&self.marquee.hits.borrow());
        if let Some(paths) = hits {
            let additive = drag.additive();
            if self.state.selection.apply_band(paths, additive) {
                cx.emit(PaneEvent::Activated);
                cx.notify();
            }
        }
    }

    /// The band while it is held, and window-level pointer listeners: the
    /// release ends the drag wherever it lands (f88faddeb), and nothing a
    /// child does with the event can swallow it. The listeners are there in
    /// every frame, idle without a drag, because a press and its release can
    /// both arrive before the next frame is drawn.
    pub(super) fn render_marquee(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let active = self.marquee.drag.is_some();
        let this = cx.entity().downgrade();
        let listeners = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let weak = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = weak.update(cx, |p, cx| p.marquee_move(e, cx));
                    }
                });
                let weak = this.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        let _ = weak.update(cx, |p, cx| p.marquee_release(e, cx));
                    }
                });
                let weak = this.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    // A context menu (or any other press) ends the drag.
                    if phase == DispatchPhase::Capture && e.button != MouseButton::Left {
                        let _ = weak.update(cx, |p, cx| p.cancel_marquee(cx));
                    }
                });
                // This frame's rows are recorded now: re-select against them.
                if active {
                    let weak = this.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |p, cx| p.apply_marquee_hits(cx));
                    });
                }
            },
        )
        .absolute()
        .size_0();
        let layer = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(listeners);
        let Some(band) = self.marquee_band() else {
            return layer.into_any_element();
        };
        let origin = self.list_bounds.get().origin;
        // `.marquee-rect`: accent at 15% inside a 1px accent edge; the edge
        // still marks a band that has not left its anchor.
        let band_el = div()
            .id("marquee-band")
            .test_support()
            .absolute()
            .left(px(band.left) - origin.x)
            .top(px(band.top) - origin.y)
            .w(px(band.width().max(1.0)))
            .h(px(band.height().max(1.0)))
            .bg(tk.c(|t| t.accent.mix_transparent(15.0)))
            .border_1()
            .border_color(tk.c(|t| t.accent));
        layer.child(band_el).into_any_element()
    }
}
