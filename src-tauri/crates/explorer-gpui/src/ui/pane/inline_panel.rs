//! The resize handle of a pane's inline panels, Miller columns and the SCM
//! panel (`ResizeHandle.svelte` with `edge="right" inset`, `usePersisted
//! PanelWidth`). One implementation serves both: a Tab stop that steps the
//! width with Left/Right/Home/End, the layout's handle drawn on the panel's
//! right edge, and a drag that follows the pointer from the panel's left
//! edge and saves the width once it ends. The width is a preference
//! (`domain::inline_panels` says what a narrow pane renders of it).

use gpui_kit::base::HandleEdge;
use gpui_kit::component::resize_handle;
use gpui_kit::*;

use super::{EmptyDrag, PaneView};
use crate::domain::inline_panels::SCM_WIDTH;
use crate::domain::miller;
use crate::domain::panel_resize::{ResizeKey, ResizeSize};
use crate::ui::app_state::AppState;
use crate::ui::layout::DelayedHover;
use crate::ui::theme::Tokens;

/// Payload while dragging the SCM panel's right edge.
#[derive(Clone)]
pub struct ScmResize;

/// An inline panel's handle state.
pub(super) struct PanelResize {
    /// The width while its edge is dragged (saved on release).
    pub draft: Option<f32>,
    /// The separator's Tab stop (`role="separator" tabindex="0"`).
    pub focus: FocusHandle,
    /// The pointer has rested on the handle for the delay.
    pub hover: DelayedHover,
}

impl PanelResize {
    pub fn new(cx: &mut App) -> Self {
        Self {
            draft: None,
            focus: cx.focus_handle().tab_stop(true),
            hover: DelayedHover::default(),
        }
    }
}

/// Which panel a handle resizes.
#[derive(Clone, Copy)]
pub(super) enum Panel {
    Miller,
    Scm,
}

impl Panel {
    fn size(self) -> ResizeSize {
        match self {
            Panel::Miller => miller::WIDTH,
            Panel::Scm => SCM_WIDTH,
        }
    }

    fn stored(self, cx: &App) -> f32 {
        let s = &AppState::get(cx).settings;
        match self {
            Panel::Miller => s.miller_width,
            Panel::Scm => s.scm_panel_width,
        }
    }

    fn save(self, width: f32, cx: &mut App) {
        let width = self.size().clamp(width);
        AppState::update_settings(cx, |s| match self {
            Panel::Miller => s.miller_width = width,
            Panel::Scm => s.scm_panel_width = width,
        });
    }

    fn state(self) -> fn(&mut PaneView) -> &mut PanelResize {
        match self {
            Panel::Miller => |p| &mut p.miller.resize,
            Panel::Scm => |p| &mut p.scm_resize,
        }
    }

    fn hover(self) -> fn(&mut PaneView) -> &mut DelayedHover {
        match self {
            Panel::Miller => |p| &mut p.miller.resize.hover,
            Panel::Scm => |p| &mut p.scm_resize.hover,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Panel::Miller => "miller",
            Panel::Scm => "scm",
        }
    }
}

impl PaneView {
    fn panel_state(&self, which: Panel) -> &PanelResize {
        match which {
            Panel::Miller => &self.miller.resize,
            Panel::Scm => &self.scm_resize,
        }
    }

    /// The panel's width preference in design pixels: a drag in progress,
    /// else the saved one.
    pub(super) fn panel_width(&self, which: Panel, cx: &App) -> f32 {
        which
            .size()
            .clamp(self.panel_state(which).draft.unwrap_or(which.stored(cx)))
    }

    /// The panels' separators' focus handles (the pane's focus regions).
    pub fn scm_resize_focus(&self) -> FocusHandle {
        self.scm_resize.focus.clone()
    }

    /// Ends both panels' drags where they are, saving what moved
    /// (`owner.cancel`: a window blur, a zoom change).
    pub fn end_panel_resizes(&mut self, cx: &mut Context<Self>) {
        for which in [Panel::Miller, Panel::Scm] {
            if let Some(width) = (which.state())(self).draft.take() {
                which.save(width, cx);
                cx.notify();
            }
        }
    }

    /// `el` (the panel's box) with its separator: the Tab stop, the handle
    /// on its right edge and the drag listeners.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn with_panel_handle<T: Clone + 'static>(
        &self,
        el: Stateful<Div>,
        which: Panel,
        drag: T,
        tk: &Tokens,
        lt: &crate::domain::layout::LayoutTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = self.id;
        let name = which.id();
        let state = which.state();
        let hover = which.hover();
        let scale = tk.scale;
        let ringed =
            crate::ui::pane::FocusRing::focus_visible(&self.panel_state(which).focus, window, cx);
        let hover_lit = self.panel_state(which).hover.lit();
        let commit = move |this: &mut PaneView,
                           _: &MouseUpEvent,
                           _: &mut Window,
                           cx: &mut Context<PaneView>| {
            if let Some(width) = state(this).draft.take() {
                which.save(width, cx);
                cx.notify();
            }
        };
        el
            // The separator's Tab stop after the content: Left and Right
            // step 10px, Home and End jump to the bounds
            // (`resizeSizeFromKey`); its ring and hot bar under it.
            .child(
                div()
                    .id(SharedString::from(format!("{name}-resize-stop-{id}")))
                    .absolute()
                    .size_0()
                    .track_focus(&self.panel_state(which).focus)
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                        let m = &e.keystroke.modifiers;
                        if m.control || m.alt || m.platform {
                            return;
                        }
                        let Some(key) = ResizeKey::from_key(&e.keystroke.key) else {
                            return;
                        };
                        let next = which.size().after_key(this.panel_width(which, cx), key);
                        state(this).draft = None;
                        which.save(next, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(
                resize_handle::<T, EmptyDrag>(
                    SharedString::from(format!("{name}-resize-{id}")),
                    Axis::Horizontal,
                )
                .inside(HandleEdge::Trailing)
                .with_appearance(crate::ui::layout::edge_handle(
                    &lt.resize, tk, true, ringed, hover_lit,
                ))
                .on_hover(
                    cx.listener(move |this, over: &bool, _, cx| hover(this).set(*over, hover, cx)),
                )
                .on_drag(drag, |_, _, _, cx| cx.new(|_| EmptyDrag)),
            )
            .on_drag_move::<T>(cx.listener(move |this, e: &DragMoveEvent<T>, _, cx| {
                let width = f32::from(e.event.position.x - e.bounds.left()) / scale;
                state(this).draft = Some(which.size().clamp(width));
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(commit))
            .on_mouse_up_out(MouseButton::Left, cx.listener(commit))
    }
}
