//! The strip that resizes the docked preview.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::resize_handle;

use super::*;

impl PreviewView {
    /// Where a resize of the dock at `position` is, along its axis.
    pub(super) fn resize_at(position: DockPosition, p: Point<Pixels>) -> f32 {
        f32::from(match position {
            DockPosition::Right => p.x,
            DockPosition::Bottom | DockPosition::Top => p.y,
        })
    }

    /// The separator's grab strip, on both sides of the dock's edge
    /// (#2671): the workspace lays it over the dock, whose own box clips what
    /// hangs out of it.
    pub fn resize_strip(
        &mut self,
        position: DockPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tk = Tokens::in_window(window, cx);
        let lt = crate::ui::layout::tokens(window, cx);
        let axis = match position {
            DockPosition::Right => Axis::Horizontal,
            DockPosition::Bottom | DockPosition::Top => Axis::Vertical,
        };
        let border = crate::ui::layout::edge_inset(&lt.resize, lt.preview.border, &tk);
        let dock = Rc::new(Cell::new(Size::default()));
        let pressed = dock.clone();
        let trailing = position == DockPosition::Top;
        let strip = resize_handle::<PreviewResize, EmptyDrag>("preview-resize", axis)
            .with_reach(crate::ui::layout::edge_reach(&lt.resize, trailing, &tk))
            .with_appearance(crate::ui::layout::edge_handle(
                &lt.resize,
                &tk,
                trailing,
                crate::ui::pane::FocusRing::focus_visible(&self.resize_focus, window, cx),
                self.resize_hover.lit(),
            ))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.resize_hover.set(*over, |p| &mut p.resize_hover, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    // The separator's own press: never the pane's
                    // double-click fullscreen gesture, and it leaves
                    // the keyboard where it was (`startResize`
                    // prevents the pointerdown's default, so the
                    // browser does not focus the separator).
                    cx.stop_propagation();
                    window.prevent_default();
                    if e.click_count > 1 {
                        return;
                    }
                    let scale = Tokens::get(cx).scale;
                    let rendered = match position {
                        DockPosition::Right => pressed.get().width,
                        _ => pressed.get().height,
                    };
                    let rendered = Some(f32::from(rendered) / scale);
                    let source = dock_source(&AppState::get(cx).settings, position);
                    this.resize_viewport = Some(window.viewport_size());
                    if let Some(commit) = this.resize.start(
                        Self::resize_at(position, e.position),
                        scale,
                        rendered,
                        &source,
                    ) {
                        save_dock_size(commit, cx);
                    }
                    cx.notify();
                }),
            )
            .on_drag(PreviewResize, |_, _, _, cx| cx.new(|_| EmptyDrag));
        let at = div().absolute();
        let strip = match position {
            DockPosition::Right => at.top_0().bottom_0().left(border),
            DockPosition::Bottom => at.left_0().right_0().top(border),
            // The line is the dock's last pixel.
            DockPosition::Top => at.left_0().right_0().bottom(border + px(1.)),
        }
        .child(strip);
        // Over the whole dock, whose size a press starts from.
        let over = div().absolute().inset_0();
        over.on_prepaint(move |b, _, _| dock.set(b.size))
            .child(strip)
    }
}
