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

use std::time::Duration;

use gpui_kit::*;

use crate::domain::panel_resize::{ResizeKey, SIDEBAR};
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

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
    /// Focused for the delay (`:focus-visible`'s bar waits as hover's does).
    focus_lit: bool,
    focus_task: Option<Task<()>>,
    _focus_subs: [Subscription; 2],
}

/// A delayed light on the handle: hover's, or keyboard focus's.
#[derive(Clone, Copy)]
enum Light {
    Hover,
    Focus,
}

/// Lights `which` after the hover delay, or (`on` false) puts it out at
/// once, dropping a pending delay.
fn light(this: &mut WorkspaceView, which: Light, on: bool, cx: &mut Context<WorkspaceView>) {
    let executor = cx.background_executor().clone();
    let task = on.then(|| {
        cx.spawn(async move |this, cx| {
            executor.timer(HOVER_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                *this.sidebar_resize.slot(which).0 = true;
                cx.notify();
            });
        })
    });
    let (lit, pending) = this.sidebar_resize.slot(which);
    *lit = false;
    *pending = task;
    cx.notify();
}

impl SidebarResize {
    pub fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        // `ResizeHandle.svelte`: `role="separator" tabindex="0"`.
        let focus = cx.focus_handle().tab_stop(true);
        let focus_subs = [
            cx.on_focus(&focus, window, |this, _, cx| {
                light(this, Light::Focus, true, cx)
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                light(this, Light::Focus, false, cx)
            }),
        ];
        Self {
            focus,
            origin: None,
            draft: None,
            hovered: false,
            hover_task: None,
            focus_lit: false,
            focus_task: None,
            _focus_subs: focus_subs,
        }
    }

    fn slot(&mut self, which: Light) -> (&mut bool, &mut Option<Task<()>>) {
        match which {
            Light::Hover => (&mut self.hovered, &mut self.hover_task),
            Light::Focus => (&mut self.focus_lit, &mut self.focus_task),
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
        self.dragging() || self.hovered || (self.focus_lit && self.ringed(window, cx))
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
            .on_hover(cx.listener(|this, over: &bool, _, cx| light(this, Light::Hover, *over, cx)))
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
        let r = &mut this.sidebar_resize;
        r.origin = None;
        if let Some(width) = r.draft.take() {
            AppState::update_settings(cx, |s| s.sidebar_width = width);
            cx.notify();
        }
    }
}
