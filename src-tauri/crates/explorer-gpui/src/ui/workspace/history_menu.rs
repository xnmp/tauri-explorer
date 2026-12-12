//! The navigation history popup (`NavigationHistoryMenu.svelte`): a
//! right-click on a pane's Back or Forward button lists that pane's whole
//! history, newest first, the current slot checked; a row jumps straight
//! there (`goToHistoryIndex`). It hangs 4px below the button, kept 8px
//! inside the window's right edge at its 240px minimum width.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use crate::domain::paths;
use crate::model::workspace::PaneId;
use crate::ui::icons::{artwork_image, entry_icon, glyph};
use crate::ui::theme::Tokens;

/// `.history-menu`'s `min-width`, and its margin from the window's edge.
const MENU_MIN_WIDTH: f32 = 240.0;
const VIEWPORT_PAD: f32 = 8.0;

pub(super) struct HistoryMenu {
    pane: PaneId,
    /// The pressed button's bounds, in window pixels.
    anchor: Bounds<Pixels>,
    focus: FocusHandle,
    /// No tooltip while it is open.
    _tooltips: crate::ui::tooltip::MenuGuard,
}

impl WorkspaceView {
    pub(super) fn open_history_menu(
        &mut self,
        pane: PaneId,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.history_menu = Some(HistoryMenu {
            pane,
            anchor,
            focus,
            _tooltips: crate::ui::tooltip::MenuGuard::new(window, cx),
        });
        cx.notify();
    }

    pub(super) fn close_history_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_menu.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Whether the history popup is open.
    pub fn history_menu_open(&self) -> bool {
        self.history_menu.is_some()
    }

    fn choose_history(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.history_menu.take() else {
            return;
        };
        self.focus_active(window, cx);
        if let Some(pane) = self.panes.get(&menu.pane).cloned() {
            pane.update(cx, |p, cx| p.go_to_history(index, cx));
        }
        cx.notify();
    }

    pub(super) fn render_history_menu(
        &self,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.history_menu.as_ref()?;
        let items = self.panes.get(&menu.pane)?.read(cx).state.history_menu();
        let viewport = f32::from(window.viewport_size().width);
        let (min_width, pad) = (MENU_MIN_WIDTH * tk.scale, VIEWPORT_PAD * tk.scale);
        let left = f32::from(menu.anchor.left())
            .min(viewport - min_width - pad)
            .max(pad);
        let top = menu.anchor.bottom() + tk.px(4.);
        let hover = tk.c(|t| t.hover);
        let current_fill = tk.c(|t| t.pressed);
        let check = tk.t.status_text.accent;
        let rows = items.into_iter().map(|item| {
            let name = match paths::basename(&item.path) {
                "" => item.path.clone(),
                name => name.to_string(),
            };
            let parent = paths::parent(&item.path).unwrap_or_default();
            let index = item.index;
            div()
                .id(("history-item", index))
                .test_support()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .w_full()
                .px(tk.px(8.))
                .py(tk.px(5.))
                .rounded(tk.px(4.))
                .text_size(tk.text_px(12.))
                // `.history-item` is a `<button>`.
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .text_color(tk.c(|t| t.text_primary))
                .cursor_pointer()
                .when(item.current, |d| d.bg(current_fill))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, w, cx| this.choose_history(index, w, cx)))
                .child(entry_icon(tk, &name, true, false, false, 14.))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .child(name.clone().test_text(name)),
                )
                // `.history-parent`: the tail of a long parent shows
                // (`direction: rtl`), so it is cut from the left.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .flex()
                        .justify_end()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(parent.clone().test_text(parent)),
                )
                .when(item.current, |d| {
                    d.child(
                        div()
                            .id("history-check")
                            .test_support()
                            .flex_none()
                            .child(artwork_image(glyph("check", check), f32::from(tk.px(12.)))),
                    )
                })
        });
        let flyout = |y: f32, blur: f32, alpha: f32| BoxShadow {
            color: gpui_kit::hsla(0., 0., 0., alpha),
            offset: point(px(0.), tk.px(y)),
            blur_radius: tk.px(blur),
            spread_radius: px(0.),
            inset: false,
        };
        let dark = tk.t.dark;
        Some(
            deferred(
                anchored().position(point(px(left), top)).child(
                    div()
                        .id("history-menu")
                        .test_support()
                        .track_focus(&menu.focus)
                        .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                            if e.keystroke.key == "escape" {
                                this.close_history_menu(w, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .on_mouse_down_out(crate::ui::modal::outside_press(
                            cx.listener(|this, _, w, cx| this.close_history_menu(w, cx)),
                        ))
                        .occlude()
                        .flex()
                        .flex_col()
                        .min_w(tk.px(MENU_MIN_WIDTH))
                        .max_w(tk.px(420.))
                        .max_h(tk.px(360.))
                        .overflow_y_scroll()
                        .p(tk.px(4.))
                        .rounded(tk.px(12.))
                        .bg(tk.c(|t| t.background))
                        .border_1()
                        .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                        .shadow(if dark {
                            vec![flyout(8., 24., 0.5), flyout(2., 8., 0.3)]
                        } else {
                            vec![flyout(8., 24., 0.12), flyout(2., 8., 0.06)]
                        })
                        .font_family(crate::ui::theme::UI_FONT)
                        // `.history-label`: 10px semibold tertiary capitals.
                        .child(
                            div()
                                .px(tk.px(10.))
                                .pt(tk.px(6.))
                                .pb(tk.px(4.))
                                .text_size(tk.text_px(10.))
                                // `.history-label { letter-spacing: 0.06em }`.
                                .letter_spacing(tk.tracking(0.06, 10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child("HISTORY".test_text("HISTORY")),
                        )
                        .children(rows),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
