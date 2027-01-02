//! "Manage Pane Layouts..." and "Save Pane Layout..."
//! (`WorkspaceDialog.svelte`, NV-R1): the saved layouts, newest first,
//! each opened by a click on its name and renamed or deleted from its
//! row, and Save Current Layout, which names the active tab as a new
//! layout (or updates the one of that name). The sidebar lists them too. The list is the store's
//! `workspaces` (`gpui-state.json`, `domain::window_session`): the
//! WebView keeps its own in localStorage, which the shell cannot read, so
//! the two shells' lists are separate (LB:pane-tabs).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::window_session::{
    remove_workspace, rename_workspace, save_workspace, workspace_meta, SavedWindow,
};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::button;
use crate::ui::field::{Field, TextField};
use crate::ui::modal::{Card, DialogFrame, RADIUS_SM};
use crate::ui::settings::DialogEvent;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;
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
    /// Opened only to save: it closes when that is done.
    saving: bool,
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
        saving: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Layout name"));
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
        let mut this = Self {
            window_view,
            focus,
            mode: Mode::List,
            saving,
            name,
            rename,
            editing: None,
            _subs: subs,
        };
        if saving {
            this.show_save(window, cx);
        }
        this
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

    /// Done with the save form.
    fn leave_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return cx.emit(DialogEvent::Close);
        }
        self.mode = Mode::List;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// `handleSave`: the active tab under the typed name.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.typed_name(cx);
        let Some(ws) = self.window_view.upgrade() else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let ws = ws.read(cx);
        let Some((tab, _)) = ws.capture_tab(ws.workspace().active_index(), cx) else {
            return;
        };
        let state = SavedWindow::single(tab);
        let now = AppState::now_ms();
        AppState::update_store(cx, |s| {
            save_workspace(&mut s.workspaces, &name, state, now);
        });
        self.leave_save(window, cx);
    }

    /// Opens the layout in a tab.
    fn restore(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ws) = self.window_view.upgrade() {
            ws.update(cx, |ws, cx| ws.open_layout(id, window, cx));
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
            self.leave_save(window, cx);
        } else {
            cx.emit(DialogEvent::Close);
        }
    }

    fn button(
        id: &'static str,
        label: &'static str,
        primary: bool,
        enabled: bool,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let kind = if primary {
            button::Kind::Primary
        } else {
            button::Kind::Secondary
        };
        button::sized_frame_enabled(
            id,
            button::Family::Modal,
            kind,
            button::Size::Regular,
            enabled,
            tk.t.background,
            tk,
        )
        .child(label.test_text(label))
        .test_support()
    }

    /// `.icon-btn`: a 28px square glyph, tertiary until hovered.
    fn icon_button(
        id: (&'static str, usize),
        glyph: &'static str,
        title: &'static str,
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
            .gtk_tooltip(title)
            .flex_none()
            .size(tk.px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.radius(RADIUS_SM))
            .text_size(tk.text_px(14.))
            .text_color(tk.c(|t| t.text_tertiary))
            .cursor_pointer()
            .hover(move |s| s.bg(fill).text_color(lit))
            .child(glyph.test_text(glyph))
    }

    fn list(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let saved = AppState::get(cx).store.workspaces.clone();
        if saved.is_empty() {
            let empty = "No saved layouts yet";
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
                Self::icon_button(("workspace-confirm", ix), "\u{2713}", "Confirm", false, tk)
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_rename(w, cx)))
            } else {
                let (id, name) = (id.clone(), w.name.clone());
                Self::icon_button(
                    ("workspace-rename-button", ix),
                    "\u{270e}",
                    "Rename",
                    false,
                    tk,
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.start_rename(id.clone(), name.clone(), w, cx)
                }))
            };
            div()
                .id(("workspace-item", ix))
                .test_support()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .px(tk.px(12.))
                .py(tk.px(8.))
                .rounded(tk.radius(RADIUS_SM))
                .hover(move |s| s.bg(hover))
                .child(info)
                .child(
                    div().flex().flex_none().gap(tk.px(4.)).child(edit).child(
                        Self::icon_button(("workspace-delete", ix), "\u{d7}", "Delete", true, tk)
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
                        Self::button("workspace-save-cancel", "Cancel", false, true, tk)
                            .on_click(cx.listener(|this, _, w, cx| this.leave_save(w, cx))),
                    )
                    .child(
                        Self::button("workspace-save", "Save", true, ready, tk)
                            .on_click(cx.listener(|this, _, w, cx| this.save(w, cx))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for WorkspacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let title = match self.mode {
            Mode::Save => "Save Pane Layout",
            Mode::List => "Pane Layouts",
        };
        let content = match self.mode {
            Mode::Save => self.save_form(&tk, cx),
            Mode::List => div()
                .flex()
                .flex_col()
                .gap(tk.px(12.))
                .child(
                    Self::button("workspace-save-new", "Save Current Layout", true, true, &tk)
                        .w_full()
                        .on_click(cx.listener(|this, _, w, cx| this.show_save(w, cx))),
                )
                .child(self.list(&tk, cx))
                .into_any_element(),
        };
        let close_hover = tk.c(|t| t.hover);
        let primary = tk.c(|t| t.text_primary);
        let header = div()
            // `.dialog-header`: 16px 20px over a divider.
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
            .map(|d| bevel::header(d, &tk))
            .child(
                div()
                    .id("workspaces-title")
                    .test_support()
                    .text_size(tk.text_px(if tk.bevel.is_some() { 13. } else { 16. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| tk.bevel.map_or(t.text_primary, |b| b.caption_ink)))
                    .child(title.test_text(title)),
            )
            .child(
                // `.close-btn`: a 20px "×", 4px 8px, native button line height.
                div()
                    .id("workspaces-close")
                    .test_support()
                    .px(tk.px(8.))
                    .py(tk.px(4.))
                    .rounded(tk.radius(RADIUS_SM))
                    .text_size(tk.text_px(20.))
                    .line_height(tk.px(crate::domain::dialog::webkit_normal_line(20., tk.scale)))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(close_hover).text_color(primary))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)))
                    .map(|d| match &tk.bevel {
                        Some(b) => bevel::caption_button(d, b, &tk),
                        None => d,
                    })
                    .child("\u{d7}".test_text("\u{d7}")),
            );
        let body = div()
            // `.dialog-content`: 16px 20px, scrolling past 500px.
            .id("workspaces-content")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(tk.px(20.))
            .py(tk.px(16.))
            .child(content);
        DialogFrame::new("workspaces-dialog", 400.)
            .card(Card::Workspace)
            .max_height(500.)
            .focus(self.focus.clone())
            .animate(false)
            .build_with(
                window,
                cx,
                |_, cx| cx.emit(DialogEvent::Close),
                |c, cx| {
                    c.capture_key_down(cx.listener(Self::key_down))
                        .child(header)
                        .child(body)
                },
            )
    }
}
