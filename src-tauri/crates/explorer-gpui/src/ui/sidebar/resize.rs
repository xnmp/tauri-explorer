//! The sidebar's resize handle (`ResizeHandle.svelte`, #1925; the width
//! rules are `domain::panel_resize`, persisted as `sidebarWidth`).
//!
//! The hit area is a 10px strip reaching 3px past the sidebar's edge
//! (`--resize-hit`, `--resize-outward`), so a press 5px into the file list
//! is still the list's (#756). At rest it draws a 1px divider on the edge's
//! inner pixel; hovered for 250ms, keyboard-focused or dragged it grows to a
//! 3px accent bar centred on that pixel (a drag at once). The layout decides
//! these (`LayoutTokens::resize`): Floating Islands reaches across the gap,
//! draws nothing at rest and a capsule grip in the gap when hot. It paints and
//! hit-tests above the pane beside it (`z-index: 10`). A drag follows the
//! pointer in design pixels and is saved when it ends; Left/Right step 10px
//! and Home/End jump to the bounds while it has focus.

use std::time::Duration;

use gpui_kit::*;

use crate::domain::panel_resize::{ResizeKey, SIDEBAR};
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

/// `--resize-hit`: the strip's width.
pub const HIT: f32 = 10.0;
/// `--resize-hover-delay`.
const HOVER_DELAY: Duration = Duration::from_millis(250);

/// The drag payload.
#[derive(Clone, Copy)]
pub struct SidebarDrag;

struct NoGhost;
impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub struct SidebarResize {
    focus: FocusHandle,
    /// The pointer's x (window pixels) and the width when the press began.
    origin: Option<(f32, f32)>,
    /// The width while a drag is under way; saved when it ends.
    draft: Option<f32>,
    /// Hovered for the delay.
    hovered: bool,
    hover_task: Option<Task<()>>,
}

impl SidebarResize {
    pub fn new(cx: &mut App) -> Self {
        Self {
            // `ResizeHandle.svelte`: `role="separator" tabindex="0"`.
            focus: cx.focus_handle().tab_stop(true),
            origin: None,
            draft: None,
            hovered: false,
            hover_task: None,
        }
    }

    /// The handle's Tab stop.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The width to lay out: the drag's, else the stored one.
    pub fn width(&self, stored: f32) -> f32 {
        SIDEBAR.clamp(self.draft.unwrap_or(stored))
    }

    pub fn dragging(&self) -> bool {
        self.draft.is_some()
    }

    fn hot(&self, window: &Window, cx: &App) -> bool {
        // `:focus-visible`: a press focuses the handle too, but only
        // keyboard focus shows the bar.
        self.dragging()
            || self.hovered
            || crate::ui::pane::FocusRing::focus_visible(&self.focus, window, cx)
    }

    pub(crate) fn handle(
        &self,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let hot = self.hot(window, cx);
        let dragging = self.dragging();
        let scale = tk.scale;
        // The layout's handle (`[data-region="resize-handle"]`): Default's
        // line on the edge's inner pixel, or Floating Islands' capsule in
        // the gutter (#1925).
        let lt = crate::ui::layout::tokens(window, cx);
        let r = &lt.resize;
        let outward = tk.px(r.outward);
        let colour = if dragging {
            r.dragging
        } else if hot {
            r.hot
        } else {
            r.rest
        };
        let line = match &r.grip {
            Some(grip) => {
                let len = if dragging { grip.drag_len } else { grip.len };
                // A column the capsule's girth wide, centring it vertically.
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(tk.px(grip.girth))
                    .right(tk.px(grip.at))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .h(tk.px(len))
                            .rounded(tk.px(grip.girth))
                            .bg(crate::ui::theme::hsla(colour)),
                    )
            }
            None => {
                // Centred on the rest line's pixel, the sidebar's last.
                let width = if hot { r.active_width } else { r.rest_width };
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(tk.px(width))
                    .right(outward - (tk.px(width) - tk.px(r.rest_width)) / 2.)
                    .bg(crate::ui::theme::hsla(colour))
            }
        };
        let handle = div()
            .id("sidebar-resize")
            .test_support()
            .key_context("SidebarResize")
            .track_focus(&self.focus)
            .absolute()
            .top(tk.px(r.end_inset))
            .bottom(tk.px(r.end_inset))
            .right(-outward)
            .w(tk.px(HIT))
            .occlude()
            .cursor(CursorStyle::ResizeColumn)
            .child(line.id("sidebar-resize-line").test_support())
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                let r = &mut this.sidebar_resize;
                if *over {
                    let executor = cx.background_executor().clone();
                    r.hover_task = Some(cx.spawn(async move |this, cx| {
                        executor.timer(HOVER_DELAY).await;
                        let _ = this.update(cx, |this, cx| {
                            this.sidebar_resize.hovered = true;
                            cx.notify();
                        });
                    }));
                } else {
                    r.hover_task = None;
                    r.hovered = false;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let stored = AppState::get(cx).settings.sidebar_width;
                    let r = &mut this.sidebar_resize;
                    r.origin = Some((f32::from(e.position.x), r.width(stored)));
                    r.focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_drag(SidebarDrag, |_, _, _, cx| cx.new(|_| NoGhost))
            .on_drag_move::<SidebarDrag>(cx.listener(
                move |this, e: &DragMoveEvent<SidebarDrag>, _, cx| {
                    let r = &mut this.sidebar_resize;
                    if let Some((x0, w0)) = r.origin {
                        let delta = f32::from(e.event.position.x) - x0;
                        r.draft = Some(SIDEBAR.dragged(w0, delta, scale));
                        cx.notify();
                    }
                },
            ))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::commit))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::commit))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let m = &e.keystroke.modifiers;
                if m.control || m.alt || m.shift || m.platform {
                    return;
                }
                let Some(key) = ResizeKey::from_key(&e.keystroke.key) else {
                    return;
                };
                let stored = AppState::get(cx).settings.sidebar_width;
                let next = SIDEBAR.after_key(this.sidebar_resize.width(stored), key);
                AppState::update_settings(cx, |s| s.sidebar_width = next);
                cx.stop_propagation();
                cx.notify();
            }));
        // Above the pane beside it, for both paint and the 3px it reaches
        // over the list.
        deferred(handle).into_any_element()
    }

    /// The press ended: a drag saves its width once.
    fn commit(
        this: &mut WorkspaceView,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) {
        let r = &mut this.sidebar_resize;
        r.origin = None;
        if let Some(width) = r.draft.take() {
            AppState::update_settings(cx, |s| s.sidebar_width = width);
            cx.notify();
        }
    }
}
