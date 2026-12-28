//! The navigation history popup (`NavigationHistoryMenu.svelte`): a
//! right-click on a pane's Back or Forward button lists that pane's whole
//! history, newest first, the current slot checked; a row jumps straight
//! there (`goToHistoryIndex`). It hangs 4px below the button, kept 8px
//! inside the window's right edge at its 240px minimum width.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use crate::domain::commands::CommandId;
use crate::domain::paths;
use crate::model::workspace::PaneId;
use crate::ui::icons::{artwork_image, entry_icon, glyph};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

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
    /// The mouse's Back and Forward buttons (#2494). A window-wide listener,
    /// as `pointer_modality`'s: the large preview and its card each hide
    /// what is under them from a press.
    pub(super) fn history_buttons(this: WeakEntity<Self>) -> impl IntoElement {
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    let MouseButton::Navigate(to) = e.button else {
                        return;
                    };
                    if phase == DispatchPhase::Bubble {
                        // The pane it goes to has the keyboard.
                        window.prevent_default();
                        let _ = this.update(cx, |this, cx| {
                            this.history_button(to, e.position, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Goes through the history of the pane under the pointer, which becomes
    /// the active one. Back closes a large preview.
    fn history_button(
        &mut self,
        to: NavigationDirection,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = to == NavigationDirection::Back;
        if self.modal_open(cx) {
            return;
        }
        if self.preview.read(cx).is_fullscreen() {
            if back {
                (self.preview).update(cx, |p, cx| p.set_fullscreen(false, window, cx));
            }
            return;
        }
        let under = self.pane_drop.pane_at((at.x.into(), at.y.into()), 0.);
        let Some((id, _)) = under.filter(|(id, _)| self.dialog_pane(cx) != Some(*id)) else {
            return;
        };
        let state = &self.panes[&id].read(cx).state;
        let (command, leads) = match back {
            true => (CommandId::GoBack, state.can_go_back()),
            false => (CommandId::GoForward, state.can_go_forward()),
        };
        if leads {
            self.activate_pane(id, window, cx);
            if self.admits(command, cx) {
                self.run(command, window, cx);
            }
        }
    }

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
                _ if item.home => "Home screen".to_string(),
                "" => item.path.clone(),
                name => name.to_string(),
            };
            let parent = (paths::parent(&item.path).filter(|_| !item.home)).unwrap_or_default();
            let tip = match item.home {
                true => name.clone(),
                false => crate::domain::wire::display(&item.path),
            };
            let icon = match item.home {
                true => {
                    let ink = tk.t.text_tertiary;
                    artwork_image(glyph("anchor-home", ink), f32::from(tk.px(14.)))
                        .into_any_element()
                }
                false => entry_icon(tk, &name, true, false, false, 14., cx).into_any_element(),
            };
            let index = item.index;
            div()
                .id(("history-item", index))
                .menu_tooltip(tip, &menu._tooltips)
                .test_support()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .w_full()
                .px(tk.px(8.))
                .py(tk.px(5.))
                .rounded(tk.radius(4.))
                .text_size(tk.text_px(12.))
                // `.history-item` is a `<button>`.
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .text_color(tk.c(|t| t.text_primary))
                .cursor_pointer()
                .when(item.current, |d| d.bg(current_fill))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, w, cx| this.choose_history(index, w, cx)))
                .child(icon)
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
        Some(
            deferred(
                anchored().position(point(px(left), top)).child(
                    crate::ui::menus::menu_card(
                        "history-menu",
                        crate::ui::menus::MenuStyle::Caret,
                        tk,
                        cx,
                    )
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
                    .min_w(tk.px(MENU_MIN_WIDTH))
                    .max_w(tk.px(420.))
                    .max_h(tk.px(360.))
                    .overflow_y_scroll()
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
