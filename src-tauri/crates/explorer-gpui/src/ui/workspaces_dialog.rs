//! "Workspaces: Manage..." and "Workspaces: Save Current Layout"
//! (`WorkspaceDialog.svelte`, NV-R1): the saved workspaces, newest first,
//! each restored by a click on its name and renamed or deleted from its
//! row, and Save Current Layout, which names the window's tabs as a new
//! workspace (or updates the one of that name). The list is the store's
//! `workspaces` (`gpui-state.json`, `domain::window_session`): the
//! WebView keeps its own in localStorage, which the shell cannot read, so
//! the two shells' lists are separate (LB:pane-tabs).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::window_session::{
    remove_workspace, rename_workspace, save_workspace, workspace_meta,
};
use crate::ui::app_state::AppState;
use crate::ui::button::Unavailable as _;
use crate::ui::field::{Field, TextField};
use crate::ui::settings::{backdrop, card, text_button, DialogEvent, RADIUS_SM};
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Save,
}

pub struct WorkspacesView {
    window_view: WeakEntity<WorkspaceView>,
    focus: FocusHandle,
    mode: Mode,
    name: Entity<InputState>,
    rename: Entity<InputState>,
    /// The workspace whose row is being renamed.
    editing: Option<String>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for WorkspacesView {}

impl Focusable for WorkspacesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl WorkspacesView {
    pub fn new(
        window_view: WeakEntity<WorkspaceView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Workspace name..."));
        let rename = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, ev, w, cx| match ev {
                InputEvent::PressEnter { .. } => this.save(w, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&rename, window, |this, _, ev, w, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.confirm_rename(w, cx)
                }
            }),
        ];
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            window_view,
            focus,
            mode: Mode::List,
            name,
            rename,
            editing: None,
            _subs: subs,
        }
    }

    fn typed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_string()
    }

    fn show_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::Save;
        self.editing = None;
        self.name.update(cx, |n, cx| {
            n.set_value("", window, cx);
            n.focus(window, cx);
        });
        cx.notify();
    }

    fn show_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::List;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// `handleSave`: the window's tabs under the typed name.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.typed_name(cx);
        let Some(ws) = self.window_view.upgrade() else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let state = ws.read(cx).capture_window(cx);
        let now = AppState::now_ms();
        AppState::update_store(cx, |s| {
            save_workspace(&mut s.workspaces, &name, state, now);
        });
        self.show_list(window, cx);
    }

    /// `handleRestore`: the window's tabs become the workspace's.
    fn restore(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ws) = self.window_view.upgrade() {
            ws.update(cx, |ws, cx| ws.restore_workspace(id, window, cx));
        }
        cx.emit(DialogEvent::Close);
    }

    fn start_rename(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing = Some(id);
        self.rename.update(cx, |r, cx| {
            r.set_value(name, window, cx);
            r.focus(window, cx);
        });
        cx.notify();
    }

    /// `confirmRename`: a blank name leaves the workspace as it was.
    fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.editing.take() {
            let name = self.rename.read(cx).value().to_string();
            let now = AppState::now_ms();
            AppState::update_store(cx, |s| rename_workspace(&mut s.workspaces, &id, &name, now));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.editing.as_deref() == Some(id) {
            self.editing = None;
        }
        AppState::update_store(cx, |s| remove_workspace(&mut s.workspaces, id));
        cx.notify();
    }

    /// Escape steps back: a rename, then the save form, then the dialog.
    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key != "escape" {
            return;
        }
        cx.stop_propagation();
        if self.editing.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        } else if self.mode == Mode::Save {
            self.show_list(window, cx);
        } else {
            cx.emit(DialogEvent::Close);
        }
    }

    /// `.btn` (8px 16px, the caption size 11px), `.btn-primary` in the accent.
    fn button(
        id: &'static str,
        label: &'static str,
        primary: bool,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let line = crate::domain::dialog::webkit_normal_line(11., tk.scale);
        text_button(id, label, tk)
            .test_support()
            .px(tk.px(16.))
            .py(tk.px(8.))
            .text_size(tk.text_px(11.))
            .line_height(tk.px(line))
            .font_weight(FontWeight::NORMAL)
            .when(primary, |b| {
                b.border_color(tk.c(|t| t.accent))
                    .bg(tk.c(|t| t.accent))
                    .text_color(tk.c(|t| t.text_on_accent))
            })
            .when(!primary, |b| b.text_color(tk.c(|t| t.text_secondary)))
    }

    /// `.icon-btn`: a 28px square glyph, tertiary until hovered.
    fn icon_button(
        id: (&'static str, usize),
        glyph: &'static str,
        danger: bool,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let lit = if danger {
            tk.c(|t| t.status_text.critical)
        } else {
            tk.c(|t| t.text_primary)
        };
        let fill = tk.c(|t| t.pressed);
        div()
            .id(id)
            .test_support()
            .flex_none()
            .size(tk.px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.px(RADIUS_SM))
            .text_size(tk.text_px(14.))
            .text_color(tk.c(|t| t.text_tertiary))
            .cursor_pointer()
            .hover(move |s| s.bg(fill).text_color(lit))
            .child(glyph.test_text(glyph))
    }

    fn list(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let saved = AppState::get(cx).store.workspaces.clone();
        if saved.is_empty() {
            let empty = "No saved workspaces yet";
            return div()
                .id("workspaces-empty")
                .test_support()
                .p(tk.px(24.))
                .flex()
                .justify_center()
                .text_size(tk.text_px(11.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child(empty.test_text(empty))
                .into_any_element();
        }
        let hover = tk.c(|t| t.hover);
        let rows = saved.into_iter().enumerate().map(|(ix, w)| {
            let editing = self.editing.as_deref() == Some(w.id.as_str());
            let updated = chrono::DateTime::from_timestamp_millis(w.updated_at)
                .map(|d| d.with_timezone(&chrono::Local).naive_local())
                .unwrap_or_default();
            let meta = workspace_meta(&w, updated);
            let id = w.id.clone();
            let info = div()
                .id(("workspace-info", ix))
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(2.))
                .cursor_pointer()
                .map(|d| {
                    if editing {
                        d.child(
                            TextField::new(
                                ("workspace-rename", ix),
                                Field::WorkspaceRename,
                                &self.rename,
                            )
                            .w_full(),
                        )
                    } else {
                        d.child(
                            div()
                                .id(("workspace-name", ix))
                                .test_support()
                                .text_size(tk.text_px(14.))
                                .text_color(tk.c(|t| t.text_primary))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(w.name.clone().test_text(w.name.clone())),
                        )
                        .child(
                            div()
                                .id(("workspace-meta", ix))
                                .test_support()
                                .text_size(tk.text_px(11.))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(meta.clone().test_text(meta)),
                        )
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, w, cx| this.restore(&id, w, cx)
                        }))
                    }
                });
            let edit = if editing {
                Self::icon_button(("workspace-confirm", ix), "\u{2713}", false, tk)
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_rename(w, cx)))
            } else {
                let (id, name) = (id.clone(), w.name.clone());
                Self::icon_button(("workspace-rename-button", ix), "\u{270e}", false, tk).on_click(
                    cx.listener(move |this, _, w, cx| {
                        this.start_rename(id.clone(), name.clone(), w, cx)
                    }),
                )
            };
            div()
                .id(("workspace-item", ix))
                .test_support()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .px(tk.px(12.))
                .py(tk.px(8.))
                .rounded(tk.px(RADIUS_SM))
                .hover(move |s| s.bg(hover))
                .child(info)
                .child(
                    div().flex().flex_none().gap(tk.px(4.)).child(edit).child(
                        Self::icon_button(("workspace-delete", ix), "\u{d7}", true, tk)
                            .on_click(cx.listener(move |this, _, _, cx| this.delete(&id, cx))),
                    ),
                )
        });
        div()
            .id("workspace-list")
            .test_support()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .children(rows)
            .into_any_element()
    }

    fn save_form(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let ready = !self.typed_name(cx).is_empty();
        div()
            .id("workspace-save-form")
            .test_support()
            .flex()
            .flex_col()
            .gap(tk.px(12.))
            .child(
                TextField::new("workspace-name-input", Field::WorkspaceName, &self.name).w_full(),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(tk.px(8.))
                    .child(
                        Self::button("workspace-save-cancel", "Cancel", false, tk)
                            .on_click(cx.listener(|this, _, w, cx| this.show_list(w, cx))),
                    )
                    .child(
                        Self::button("workspace-save", "Save", true, tk)
                            .unavailable_over(!ready, 0.5, tk.t.background)
                            .on_click(cx.listener(|this, _, w, cx| this.save(w, cx))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for WorkspacesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let title = match self.mode {
            Mode::Save => "Save Workspace",
            Mode::List => "Workspaces",
        };
        let content = match self.mode {
            Mode::Save => self.save_form(&tk, cx),
            Mode::List => div()
                .flex()
                .flex_col()
                .gap(tk.px(12.))
                .child(
                    Self::button("workspace-save-new", "Save Current Layout", true, &tk)
                        .w_full()
                        .on_click(cx.listener(|this, _, w, cx| this.show_save(w, cx))),
                )
                .child(self.list(&tk, cx))
                .into_any_element(),
        };
        let close_hover = tk.c(|t| t.hover);
        let primary = tk.c(|t| t.text_primary);
        backdrop("workspaces-backdrop", cx, |_, cx| {
            cx.emit(DialogEvent::Close)
        })
        .child(
            card(
                "workspaces-dialog",
                400.,
                crate::ui::modal::Card::Workspace,
                &tk,
            )
            .test_support()
            .max_h(tk.px(500.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key_down))
            .child(
                // `.dialog-header`: 16px 20px over a divider.
                div()
                    .id("workspaces-header")
                    .test_support()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px(tk.px(20.))
                    .py(tk.px(16.))
                    .border_b_1()
                    .border_color(tk.c(|t| t.divider))
                    .child(
                        div()
                            .id("workspaces-title")
                            .test_support()
                            .text_size(tk.text_px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(title.test_text(title)),
                    )
                    .child(
                        // `.close-btn`: a 20px "×", 4px 8px, native button line height.
                        div()
                            .id("workspaces-close")
                            .test_support()
                            .px(tk.px(8.))
                            .py(tk.px(4.))
                            .rounded(tk.px(RADIUS_SM))
                            .text_size(tk.text_px(20.))
                            .line_height(
                                tk.px(crate::domain::dialog::webkit_normal_line(20., tk.scale)),
                            )
                            .text_color(tk.c(|t| t.text_tertiary))
                            .cursor_pointer()
                            .hover(move |s| s.bg(close_hover).text_color(primary))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)))
                            .child("\u{d7}".test_text("\u{d7}")),
                    ),
            )
            .child(
                // `.dialog-content`: 16px 20px, scrolling past 500px.
                div()
                    .id("workspaces-content")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(tk.px(20.))
                    .py(tk.px(16.))
                    .child(content),
            ),
        )
    }
}
