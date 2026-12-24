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
//! and Home/End jump to the bounds while it has focus. It is a Tab stop
//! with `:focus-visible`'s ring; a press leaves the keyboard where it was
//! (`startResize` prevents the pointerdown's default, NV2-PR1-1).

use gpui_kit::*;

use crate::domain::panel_resize::{ResizeKey, SIDEBAR};
use crate::ui::app_state::AppState;
use crate::ui::layout::DelayedHover;
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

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
    hover: DelayedHover,
    /// Focused for the delay (`:focus-visible`'s bar waits as hover's does).
    focus_lit: DelayedHover,
    _focus_subs: [Subscription; 2],
}

impl SidebarResize {
    pub fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        // `ResizeHandle.svelte`: `role="separator" tabindex="0"`.
        let focus = cx.focus_handle().tab_stop(true);
        let focus_subs = [
            cx.on_focus(&focus, window, |this, _, cx| {
                this.sidebar_resize
                    .focus_lit
                    .set(true, |ws| &mut ws.sidebar_resize.focus_lit, cx)
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.sidebar_resize
                    .focus_lit
                    .set(false, |ws| &mut ws.sidebar_resize.focus_lit, cx)
            }),
        ];
        Self {
            focus,
            origin: None,
            draft: None,
            hover: DelayedHover::default(),
            focus_lit: DelayedHover::default(),
            _focus_subs: focus_subs,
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

    /// `:focus-visible`: the keyboard focused the handle.
    fn ringed(&self, window: &Window, cx: &App) -> bool {
        crate::ui::pane::FocusRing::focus_visible(&self.focus, window, cx)
    }

    fn hot(&self, window: &Window, cx: &App) -> bool {
        self.dragging() || self.hover.lit() || (self.focus_lit.lit() && self.ringed(window, cx))
    }

    /// The handle's Tab stop, then the handle. The handle paints above
    /// the pane beside it, so it is deferred, which would also put its stop
    /// last in the window's order; the stop is drawn where the page has it,
    /// after the sidebar's views (`Sidebar.svelte`), and takes its keys.
    pub(crate) fn handle(
        &self,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<WorkspaceView>,
    ) -> [AnyElement; 2] {
        let hot = self.hot(window, cx);
        // `.resize-handle:focus-visible`: a 2px `--focus-stroke-outer`
        // outline at offset -2px, on the handle's own box, at once.
        let ring = self.ringed(window, cx).then(|| {
            div()
                .id("sidebar-resize-ring")
                .test_support()
                .absolute()
                .inset_0()
                .border(tk.px(2.))
                .border_color(tk.c(|t| t.focus_stroke))
        });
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
                            .rounded(tk.radius(grip.girth))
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
        let stop = div()
            .id("sidebar-resize-stop")
            .absolute()
            .size_0()
            .key_context("SidebarResize")
            .track_focus(&self.focus)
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
        let handle = div()
            .id("sidebar-resize")
            .test_support()
            .absolute()
            .top(tk.px(r.end_inset))
            .bottom(tk.px(r.end_inset))
            .right(-outward)
            .w(tk.px(crate::ui::layout::RESIZE_HIT))
            .occlude()
            .cursor(CursorStyle::ResizeColumn)
            .child(line.id("sidebar-resize-line").test_support())
            .children(ring)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.sidebar_resize
                    .hover
                    .set(*over, |ws| &mut ws.sidebar_resize.hover, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let stored = AppState::get(cx).settings.sidebar_width;
                    let r = &mut this.sidebar_resize;
                    r.origin = Some((f32::from(e.position.x), r.width(stored)));
                    // The press leaves the keyboard where it was.
                    window.prevent_default();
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
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::commit));
        // Above the pane beside it, for both paint and the 3px it reaches
        // over the list.
        [stop.into_any_element(), deferred(handle).into_any_element()]
    }

    /// The press ended: a drag saves its width once.
    fn commit(
        this: &mut WorkspaceView,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) {
        this.sidebar_resize.retire(cx);
    }

    /// Ends the gesture where it is, saving a moved width (`owner.cancel`):
    /// the release, a window blur or a zoom change (whose pixels per design
    /// pixel the drag's origin no longer matches).
    pub fn retire(&mut self, cx: &mut Context<WorkspaceView>) {
        self.origin = None;
        if let Some(width) = self.draft.take() {
            AppState::update_settings(cx, |s| s.sidebar_width = width);
            cx.notify();
        }
    }
}
