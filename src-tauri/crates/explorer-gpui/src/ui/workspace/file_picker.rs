//! A workspace window in file picker mode (`FilePicker.svelte`,
//! `PickerPane.svelte`; #2087, #2090, #2102, #2103): the Explorer's own
//! sidebar, navigation bar (address autocomplete, Ctrl+F filter) and file
//! list over one pane, with an optional one-layer Miller column, under a
//! header of panel and view switches and over a footer that names the
//! choice. Nothing it does is saved to the window session, it takes no
//! launches or tabs, and it runs only the picker's commands
//! (`commands::runs_in_picker`).
//!
//! The requester gets one answer through the channel
//! [`crate::ui::open_file_picker`] returns: the chosen wire paths, or
//! `None` when the picker is cancelled or its window closes.

use futures::channel::oneshot;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{OptionPurpose, WorkspaceView};
use crate::domain::commands::CommandId;
use crate::domain::file_picker::{PickerMode, PickerPrefs, PickerRequest};
use crate::domain::navigation::ViewMode;
use crate::domain::option_picker::PickerOption;
use crate::domain::paths;
use crate::domain::toast::ToastKind;
use crate::model::history;
use crate::model::pane::PaneState;
use crate::ui::app_state::AppState;
use crate::ui::button::Unavailable as _;
use crate::ui::field;
use crate::ui::modal::{dialog_button, ButtonSize, Kind};
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;

/// What a picker answers: the chosen wire paths, or `None` (cancelled).
pub type Answer = Option<Vec<String>>;

/// The picker half of a picker window.
pub(crate) struct FilePicker {
    pub(super) request: PickerRequest,
    pub(super) prefs: PickerPrefs,
    /// Save mode's file name field.
    name: Option<(Entity<InputState>, Subscription)>,
    /// The requester's end; taken by the one answer, so a later attempt
    /// (a second confirm, a check landing after Cancel) answers nothing.
    answer: Option<oneshot::Sender<Answer>>,
    /// An answer being checked: each navigation, selection and answer
    /// attempt drops it, so it answers nothing (`intentRevision`, #1003).
    check: Option<Task<()>>,
    /// Where the picker started: Quick Open searches from here
    /// (`searchRoot`).
    pub(super) root: String,
    _closed: Subscription,
}

/// `respond`'s existence check (`check_paths_exist`): each path is still
/// a file (a folder in directory mode), following symlinks.
fn still_there(paths: &[String], directory: bool) -> bool {
    paths.iter().all(|path| {
        explorer_platform::files::file_ops::path_matches_kind(
            &crate::domain::wire::native(path),
            Some(directory),
        )
    })
}

/// The pane a picker lists in: List view (`setViewMode("list")`), the
/// remembered Miller column, and only what the request can choose.
pub(super) fn picker_pane(
    mut state: PaneState,
    request: &PickerRequest,
    prefs: PickerPrefs,
) -> PaneState {
    state.view = ViewMode::List;
    state.miller = Some(u8::from(prefs.show_miller));
    state.set_picking(request.clone());
    state
}

impl WorkspaceView {
    /// The request this window picks for, when it is a picker.
    pub fn picking(&self) -> Option<&PickerRequest> {
        self.file_picker.as_ref().map(|p| &p.request)
    }

    /// The settings this window draws and loads by: a picker has its own
    /// sidebar switch, always its address bar, and no status bar or
    /// preview (`FilePicker.svelte`).
    pub(crate) fn effective_settings(&self, cx: &App) -> crate::domain::settings::Settings {
        let mut settings = AppState::get(cx).settings.clone();
        if let Some(prefs) = self.picker_prefs() {
            settings.show_sidebar = prefs.show_sidebar;
            settings.show_address_bar = true;
            settings.show_status_bar = false;
            settings.show_preview_pane = false;
        } else if let Some(shown) = self.preview_pin {
            settings.show_preview_pane = shown;
        }
        settings
    }

    /// The picker's panel switches as drawn.
    pub fn picker_prefs(&self) -> Option<PickerPrefs> {
        self.file_picker.as_ref().map(|p| p.prefs)
    }

    /// Save mode's file name field.
    pub fn picker_name_field(&self) -> Option<&Entity<InputState>> {
        self.file_picker
            .as_ref()?
            .name
            .as_ref()
            .map(|(input, _)| input)
    }

    /// Save mode's typed file name.
    pub fn picker_name(&self, cx: &App) -> Option<String> {
        Some(self.picker_name_field()?.read(cx).value().to_string())
    }

    /// Makes this window a picker answering on `answer`.
    pub(super) fn start_picker(
        &mut self,
        root: String,
        request: PickerRequest,
        prefs: PickerPrefs,
        answer: oneshot::Sender<Answer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Drops of tabs and launches never land here (`LN:window-transfer-
        // rejection`'s non-explorer target).
        AppState::register_non_explorer_window(self.client, window.window_handle(), true, cx);
        let window_id = window.window_handle().window_id();
        let me = cx.entity().downgrade();
        // Closing the window without choosing cancels, even while a strong
        // handle elsewhere keeps this view alive.
        cx.global_mut::<AppState>().open_pickers += 1;
        let closed = cx.on_window_closed(move |cx, closed| {
            if closed == window_id {
                let state = cx.global_mut::<AppState>();
                state.open_pickers = state.open_pickers.saturating_sub(1);
                me.update(cx, |ws, _| {
                    if let Some(tx) = ws.file_picker.as_mut().and_then(|p| p.answer.take()) {
                        let _ = tx.send(None);
                    }
                })
                .ok();
            }
        });
        let name = (request.mode == PickerMode::Save).then(|| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("File name")
                    .default_value(request.name.clone())
            });
            let sub =
                cx.subscribe_in(
                    &input,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        InputEvent::PressEnter { .. } => this.picker_confirm(window, cx),
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    },
                );
            (input, sub)
        });
        window.set_window_title(request.heading());
        self.file_picker = Some(FilePicker {
            request,
            prefs,
            name,
            answer: Some(answer),
            check: None,
            root,
            _closed: closed,
        });
    }

    /// What the picker would answer now (`canConfirm`), if anything.
    pub fn picker_choice(&self, cx: &App) -> Option<Vec<String>> {
        let picker = self.file_picker.as_ref()?;
        let state = &self.active_pane().read(cx).state;
        let name = self.picker_name(cx).unwrap_or_default();
        picker
            .request
            .answer(state.path(), &state.selected_entries(), &name)
    }

    /// Select / Save, Enter in the name field (`confirm`).
    pub(super) fn picker_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(paths) = self.picker_choice(cx) {
            self.picker_respond(paths, window, cx);
        }
    }

    /// Answers with `paths` once an open request's choice is checked to
    /// still exist as that kind (`respond`).
    fn picker_respond(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_mut() else {
            return;
        };
        picker.check = None;
        if picker.request.mode == PickerMode::Save {
            return self.picker_finish(Some(paths), window, cx);
        }
        let directory = picker.request.directory;
        let check =
            AppState::spawn_blocking(cx, move || still_there(&paths, directory).then_some(paths));
        picker.check = Some(cx.spawn_in(window, async move |this, cx| {
            let present = check.await;
            this.update_in(cx, |this, window, cx| match present {
                Some(paths) => this.picker_finish(Some(paths), window, cx),
                None => this.show_toast(
                    ToastKind::Error,
                    "The selected file or folder no longer exists or has changed type.".into(),
                    cx,
                ),
            })
            .ok();
        }));
    }

    /// `noteUserIntent`: the user moved on; a choice still being checked
    /// answers nothing.
    pub(super) fn picker_intent(&mut self) {
        if let Some(picker) = self.file_picker.as_mut() {
            picker.check = None;
        }
    }

    /// Cancel, Escape and the close button.
    pub(super) fn picker_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_finish(None, window, cx);
    }

    /// Records a choice as recent (`recentFilesStore.add`, frecency), sends
    /// the answer and closes the window.
    fn picker_finish(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_mut() else {
            return;
        };
        let directory = picker.request.directory;
        let Some(tx) = picker.answer.take() else {
            return;
        };
        // An answer nobody waits for any more is no use of the file.
        if let Some(paths) = answer.as_ref().filter(|_| !tx.is_canceled()) {
            let ops = paths
                .iter()
                .flat_map(|path| history::opened(path, directory));
            AppState::update_history(cx, ops.collect::<Vec<_>>());
        }
        let _ = tx.send(answer);
        window.remove_window();
    }

    /// The list opened `path` (`onActivateFile`, Quick Open's pick): open
    /// mode answers with it (with the rest of a multiple selection it is
    /// part of); save mode takes its name, from its folder.
    pub(super) fn picker_choose(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.picking().cloned() else {
            return;
        };
        if request.directory {
            return;
        }
        if request.mode == PickerMode::Save {
            let here = self.active_pane().read(cx).state.path().to_string();
            if let Some(folder) = paths::parent(&path).filter(|f| *f != here) {
                self.navigate_active(&folder, cx);
            }
            let name = self.file_picker.as_ref().and_then(|p| p.name.as_ref());
            if let Some((input, _)) = name {
                let name = paths::basename(&path).to_string();
                input.update(cx, |s, cx| s.set_value(name, window, cx));
            }
            return cx.notify();
        }
        let selected = self.active_pane().read(cx).state.selected_entries();
        let chosen = request.chosen_files(&selected);
        let paths = if chosen.contains(&path) {
            chosen
        } else {
            vec![path]
        };
        if request.answers_with(&paths) {
            self.picker_respond(paths, window, cx);
        }
    }

    /// `handleUserSelect`: the user selected a row. Save mode takes a
    /// file's name.
    pub(super) fn picker_selected(
        &mut self,
        path: &str,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker_intent();
        let name = self.file_picker.as_ref().and_then(|p| p.name.as_ref());
        if let (Some((input, _)), false) = (name, is_dir) {
            let name = paths::basename(path).to_string();
            input.update(cx, |s, cx| s.set_value(name, window, cx));
            cx.notify();
        }
    }

    /// Enter in the list (`PickerPane.svelte`'s keydown): the folder under
    /// the cursor opens, else the picker confirms its choice.
    pub(super) fn picker_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.active_pane().read(cx).state;
        let folder = state
            .selection
            .cursor()
            .filter(|c| state.place_of(c).is_some_and(|p| p.is_dir))
            .map(str::to_string);
        match folder {
            Some(folder) => self.navigate_active(&folder, cx),
            None => self.picker_confirm(window, cx),
        }
    }

    /// Escape: closes the filter first, else cancels (`handleKeydown`).
    pub(super) fn picker_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.is_some() {
            self.close_filter(cx);
            self.focus_active(window, cx);
        } else {
            self.picker_cancel(window, cx);
        }
    }

    /// Saves the picker's switches apart from the Explorer's settings.
    fn set_picker_prefs(&mut self, prefs: PickerPrefs, cx: &mut Context<Self>) {
        if let Some(picker) = self.file_picker.as_mut() {
            picker.prefs = prefs;
            AppState::update_store(cx, |s| s.file_picker = prefs);
            cx.notify();
        }
    }

    fn picker_toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if let Some(prefs) = self.picker_prefs() {
            let next = PickerPrefs {
                show_sidebar: !prefs.show_sidebar,
                ..prefs
            };
            self.set_picker_prefs(next, cx);
        }
    }

    fn picker_toggle_miller(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prefs) = self.picker_prefs() {
            let show_miller = !prefs.show_miller;
            let id = if show_miller {
                CommandId::MillerLayers1
            } else {
                CommandId::MillerLayers0
            };
            self.active_pane().update(cx, |p, cx| p.run(id, window, cx));
            self.set_picker_prefs(
                PickerPrefs {
                    show_miller,
                    ..prefs
                },
                cx,
            );
        }
    }

    /// Lists the request's files of the type at `index`.
    pub(super) fn picker_filter(&mut self, index: usize, cx: &mut Context<Self>) {
        self.picker_intent();
        let Some(picker) = self.file_picker.as_mut() else {
            return;
        };
        picker.request = picker.request.clone().with_filter(index);
        let request = picker.request.clone();
        self.active_pane().update(cx, |pane, cx| {
            pane.state.set_picking(request);
            cx.notify();
        });
        cx.notify();
    }

    /// The file type list, when the requester offers more than one.
    fn render_picker_filter(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let request = self.picking()?;
        let filter = request.filters.get(request.filter)?;
        if request.filters.len() < 2 || request.directory {
            return None;
        }
        let name = filter.name.clone();
        Some(
            dialog_button("picker-filter", Kind::Secondary, ButtonSize::Regular, tk)
                .test_support()
                .max_w(tk.px(260.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .gtk_tooltip("File type")
                .child(name.clone().test_text(name))
                .on_click(cx.listener(|this, _, window, cx| {
                    let Some(request) = this.picking() else {
                        return;
                    };
                    let options = request
                        .filters
                        .iter()
                        .enumerate()
                        .map(|(i, f)| PickerOption {
                            id: i.to_string(),
                            label: f.name.clone(),
                            current: i == request.filter,
                        })
                        .collect();
                    this.open_option_picker(
                        OptionPurpose::PickerFilter,
                        "Select file type",
                        options,
                        window,
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }

    fn picker_view(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        self.active_pane().update(cx, |p, cx| p.run(id, window, cx));
        cx.notify();
    }

    /// `.picker-header`: panel switches and the title on the left, the view
    /// switcher, Quick Open and the close button on the right.
    pub(super) fn render_picker_header(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.file_picker.as_ref()?;
        let view = self.active_pane().read(cx).state.view;
        let toggle = |id: &'static str, title: &'static str, icon: IconName, on: bool| {
            div()
                .id(id)
                .gtk_tooltip(title)
                .test_support()
                .flex()
                .items_center()
                .justify_center()
                .w(tk.px(24.))
                .h(tk.px(22.))
                .rounded(tk.px(4.))
                .text_color(if on {
                    tk.c(|t| t.accent)
                } else {
                    tk.c(|t| t.text_secondary)
                })
                .when(on, |d| d.bg(hsla(tk.t.accent.mix_transparent(22.))))
                .hover(|d| d.bg(hsla(tk.t.hover)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(Icon::new(icon).with_size(tk.px(14.)))
        };
        let group = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(tk.px(2.))
                .p(tk.px(2.))
                .rounded(tk.px(6.))
                .bg(tk.c(|t| t.control_fill))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke))
        };
        let panels = group("picker-panels")
            .child(
                toggle(
                    "picker-toggle-sidebar",
                    if picker.prefs.show_sidebar {
                        "Collapse sidebar"
                    } else {
                        "Expand sidebar"
                    },
                    IconName::PanelLeft,
                    picker.prefs.show_sidebar,
                )
                .on_click(cx.listener(|this, _, _, cx| this.picker_toggle_sidebar(cx))),
            )
            .child(
                toggle(
                    "picker-toggle-miller",
                    if picker.prefs.show_miller {
                        "Collapse Miller column"
                    } else {
                        "Expand Miller column"
                    },
                    IconName::Columns3,
                    picker.prefs.show_miller,
                )
                .on_click(cx.listener(|this, _, w, cx| this.picker_toggle_miller(w, cx))),
            );
        let views = group("picker-views")
            .child(
                toggle(
                    "picker-view-list",
                    "List view",
                    IconName::List,
                    view == ViewMode::List,
                )
                .on_click(
                    cx.listener(|this, _, w, cx| this.picker_view(CommandId::ViewList, w, cx)),
                ),
            )
            .child(
                toggle(
                    "picker-view-details",
                    "Details view",
                    IconName::Table,
                    view == ViewMode::Details,
                )
                .on_click(
                    cx.listener(|this, _, w, cx| this.picker_view(CommandId::ViewDetails, w, cx)),
                ),
            )
            .child(
                toggle(
                    "picker-view-tiles",
                    "Tiles view",
                    IconName::LayoutGrid,
                    view == ViewMode::Tiles,
                )
                .on_click(
                    cx.listener(|this, _, w, cx| this.picker_view(CommandId::ViewTiles, w, cx)),
                ),
            );
        let heading = picker.request.heading().to_string();
        // The shell's title row: a press there and a drag moves the window
        // (`startWindowDrag`); its buttons prevent that.
        let header =
            crate::ui::window_chrome::title_row(tk.px(38.), transparent_black(), false, window, cx)
                .test_support()
                .items_center()
                .justify_between()
                .gap(tk.px(12.))
                .px(tk.px(12.))
                .border_b_1()
                .border_color(tk.c(|t| t.divider))
                .child(
                    div()
                        .id("picker-header")
                        .test_support()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(tk.px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(tk.px(10.))
                                .min_w_0()
                                .child(panels)
                                .child(
                                    div()
                                        .id("picker-title")
                                        .test_support()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(tk.text_px(13.))
                                        .child(heading.clone().test_text(heading)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(tk.px(8.))
                                .child(views)
                                .child(
                                    // `.quick-open-trigger`.
                                    div()
                                        .id("picker-quick-open")
                                        .test_support()
                                        .flex()
                                        .items_center()
                                        .gap(tk.px(6.))
                                        .h(tk.px(24.))
                                        .px(tk.px(8.))
                                        .rounded(tk.px(6.))
                                        .border_1()
                                        .border_color(tk.c(|t| t.control_stroke))
                                        .bg(tk.c(|t| t.control_fill))
                                        .text_size(tk.text_px(12.))
                                        .text_color(tk.c(|t| t.text_secondary))
                                        .hover(|d| {
                                            d.bg(hsla(tk.t.control_fill_secondary))
                                                .text_color(hsla(tk.t.text_primary))
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                                            window.prevent_default()
                                        })
                                        .gtk_tooltip("Quick Open (Ctrl+P)")
                                        .child("Quick Open".test_text("Quick Open"))
                                        .child(
                                            div()
                                                .text_size(tk.text_px(11.))
                                                .opacity(0.75)
                                                .child("Ctrl+P"),
                                        )
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.run(CommandId::QuickOpen, w, cx)
                                        })),
                                )
                                .child(
                                    div()
                                        .id("picker-close")
                                        .gtk_tooltip("Cancel (Esc)")
                                        .test_support()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(tk.px(26.))
                                        .rounded(tk.px(6.))
                                        .text_color(tk.c(|t| t.text_secondary))
                                        .hover(|d| d.bg(hsla(tk.t.hover)))
                                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                                            window.prevent_default()
                                        })
                                        .child(Icon::new(IconName::X).with_size(tk.px(12.)))
                                        .on_click(
                                            cx.listener(|this, _, w, cx| this.picker_cancel(w, cx)),
                                        ),
                                ),
                        ),
                );
        Some(header.into_any_element())
    }

    /// `.picker-actions`: the file name (save), the current folder
    /// (directory) or the chosen files (open), then Cancel and the
    /// confirm button, available only when there is a choice.
    pub(super) fn render_picker_footer(
        &self,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.file_picker.as_ref()?;
        let can_confirm = self.picker_choice(cx).is_some();
        let state = &self.active_pane().read(cx).state;
        let lead: AnyElement = match &picker.name {
            Some((input, _)) => {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                field::pill(
                    "picker-name",
                    field::PillBox {
                        height: 30.,
                        radius: 6.,
                        pad_x: 10.,
                    },
                    field::pill_chrome((tk.t.control_fill, tk.t.control_stroke), focused, &tk.t),
                    tk,
                )
                .test_support()
                .flex_1()
                .child(field::pill_input(input, tk, cx))
                .into_any_element()
            }
            None => {
                let hint = if picker.request.directory {
                    crate::domain::wire::display(state.path())
                } else {
                    let names: Vec<String> = picker
                        .request
                        .chosen_files(&state.selected_entries())
                        .iter()
                        .map(|p| paths::basename(p).to_string())
                        .collect();
                    if names.is_empty() {
                        "No file selected".to_string()
                    } else {
                        crate::domain::wire::display(&names.join(", "))
                    }
                };
                div()
                    .id("picker-hint")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(hint.clone().test_text(hint))
                    .into_any_element()
            }
        };
        let label = picker.request.confirm_label();
        let footer = div()
            .id("picker-actions")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(12.))
            .px(tk.px(12.))
            .py(tk.px(8.))
            .border_t_1()
            .border_color(tk.c(|t| t.divider))
            .child(lead)
            .children(self.render_picker_filter(tk, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(tk.px(8.))
                    .child(
                        dialog_button("picker-cancel", Kind::Secondary, ButtonSize::Regular, tk)
                            .test_support()
                            .child("Cancel".test_text("Cancel"))
                            .on_click(cx.listener(|this, _, w, cx| this.picker_cancel(w, cx))),
                    )
                    .child(
                        dialog_button("picker-confirm", Kind::Primary, ButtonSize::Regular, tk)
                            .test_support()
                            .child(label.test_text(label))
                            .unavailable(!can_confirm, 0.5)
                            .when(can_confirm, |b| {
                                b.on_click(cx.listener(|this, _, w, cx| this.picker_confirm(w, cx)))
                            }),
                    ),
            );
        Some(footer.into_any_element())
    }
}
