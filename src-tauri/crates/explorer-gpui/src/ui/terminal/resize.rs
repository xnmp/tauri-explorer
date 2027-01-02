//! The strip that resizes the docked terminal.

use gpui_kit::component::resize_handle;

use super::*;

impl TerminalPanel {
    /// The separator's grab strip, on both sides of the panel's top edge: the
    /// dock lays it over the panel, whose own box clips what hangs out of it.
    pub fn resize_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tk = Tokens::in_window(window, cx);
        let lt = crate::ui::layout::tokens(window, cx);
        let scale = tk.scale;
        let border = lt.terminal.counter_zoomed(scale).border;
        let strip = resize_handle::<TerminalResize, ResizeGhost>("terminal-resize", Axis::Vertical)
            .with_reach(crate::ui::layout::edge_reach(&lt.resize, false, &tk))
            .with_appearance(crate::ui::layout::edge_handle(
                &lt.resize,
                &tk,
                false,
                crate::ui::pane::FocusRing::focus_visible(&self.separator, window, cx),
                self.resize_hover.lit(),
            ))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.resize_hover.set(*over, |p| &mut p.resize_hover, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    // The separator's own press leaves the keyboard
                    // where it was (`startResize` prevents the
                    // pointerdown's default).
                    cx.stop_propagation();
                    window.prevent_default();
                    if e.click_count > 1 {
                        return;
                    }
                    let source = dock_resize::terminal_source(&AppState::get(cx).settings);
                    this.resize_viewport = Some(window.viewport_size());
                    if let Some(commit) =
                        this.resize
                            .start(f32::from(e.position.y), scale, None, &source)
                    {
                        AppState::update_settings(cx, |s| commit.target.write(s, commit.value));
                    }
                    cx.notify();
                }),
            )
            .on_drag(TerminalResize, |_, _, _, cx| cx.new(|_| ResizeGhost));
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(crate::ui::layout::edge_inset(&lt.resize, border, &tk))
            .child(strip)
    }
}
