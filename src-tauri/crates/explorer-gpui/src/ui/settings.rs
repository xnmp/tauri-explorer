//! The Settings dialog (`SettingsDialog.svelte`): a filter field, sections
//! of rows whose controls write straight to the shared settings, and a link
//! to the Keyboard Shortcuts editor. Rows and search are
//! `domain/settings.rs`; the window applies each change
//! (`WorkspaceView::settings_changed`).

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::CommandId;
use crate::domain::settings::{
    visible_sections_for, Control, RowContext, Section, SettingKey, SettingRow, SettingValue,
    Settings, LAYOUT_OPTIONS, ROWS, SYSTEM_THEME,
};
use crate::ui::actions::Run;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::slider::{Range, SliderEvent, SliderState};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// What a dialog asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogEvent {
    Close,
    /// Open the Keyboard Shortcuts editor in its place.
    OpenKeybindings,
    /// Open Settings in its place (a feature that needs a language model).
    OpenSettings,
    /// Open the Plugins dialog in its place.
    OpenPlugins,
    /// Close, and go to the layouts folder (made if missing).
    OpenLayoutsFolder,
}

pub(crate) use crate::ui::modal::{backdrop, card, RADIUS_LG, RADIUS_SM};

/// `.settings-button`: control fill, control stroke, small radius, 13px
/// medium text; hover takes the secondary fill at once.
pub(crate) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tk: &Tokens,
) -> Stateful<Div> {
    // Translucent, as CSS paints them: the card shows through and the
    // stroke lies over the button's own fill.
    let hover = tk.c(|t| t.control_fill_secondary);
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .px(tk.px(12.))
        .py(tk.px(6.))
        .rounded(tk.px(RADIUS_SM))
        .border_1()
        .border_color(tk.c(|t| t.control_stroke))
        .bg(tk.c(|t| t.control_fill))
        .text_size(tk.text_px(13.))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .line_height(tk.px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tk.c(|t| t.text_primary))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.clone().test_text(label))
}

/// `.close-btn`: a 32px borderless square with the close glyph.
pub(crate) fn close_button(
    id: &'static str,
    tk: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = tk.c(|t| t.hover.over(t.background));
    let primary = tk.c(|t| t.text_primary);
    div()
        .id(id)
        .flex_none()
        .size(tk.px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(tk.px(RADIUS_SM))
        .text_color(tk.c(|t| t.text_secondary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(primary))
        .on_click(on_click)
        .child(Icon::new(IconName::X).with_size(tk.px(16.)))
}

/// A dialog's 18px `<h2>`, bold as the UA's `h2` rule leaves it where the
/// dialog sets only its size (`KeybindingsDialog.svelte:46`,
/// `PluginsDialog.svelte:48`; TEXT-O4).
pub(crate) fn dialog_title(title: &'static str, tk: &Tokens) -> Div {
    div()
        .flex_none()
        .text_size(tk.text_px(18.))
        .font_weight(FontWeight::BOLD)
        .text_color(tk.c(|t| t.text_primary))
        .child(title.test_text(title))
}

/// A config file the dialog cannot use, under its header.
pub(crate) fn error_banner(id: &'static str, text: String, tk: &Tokens) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .px(tk.px(20.))
        .py(tk.px(8.))
        .text_size(tk.text_px(12.))
        .text_color(tk.c(|t| t.critical))
        .child(text.clone().test_text(text))
}

pub struct SettingsView {
    focus: FocusHandle,
    scroll: ScrollHandle,
    search: Entity<InputState>,
    query: String,
    _sub: Subscription,
    /// Settings → AI → Language models.
    language_models: Entity<crate::ui::ai::language_models::LanguageModelsView>,
    /// The dropdown whose list is open (`.settings-select`).
    open_select: Option<SettingKey>,
    /// One slider per range row (`.range-input`).
    sliders: Vec<(SettingKey, Entity<SliderState>)>,
    /// One field per text row (`.text-input`), saved on Enter or blur.
    texts: Vec<(SettingKey, Entity<InputState>)>,
    /// Installed terminal emulators for the Terminal Application dropdown,
    /// probed once when the dialog opens (`listInstalledTerminals`).
    terminals: Vec<String>,
    /// The settings the sliders and fields last showed: they follow a
    /// change made elsewhere (a reset, the other shell), never one of their
    /// own still in flight.
    shown: Settings,
    /// The terminal line-editing action whose binding is being recorded
    /// (`TerminalShortcutSettings.svelte`, #404), with the keystroke
    /// interceptor that takes the next press before any binding.
    line_recording: Option<&'static str>,
    line_intercept: Option<Subscription>,
    /// Settings → Issue Reports → GitHub Token for Reports (`ST-R1`, #1455).
    report_token_input: Entity<InputState>,
    report_token_state: explorer_platform::user_report_github::ReportTokenState,
    report_token_busy: bool,
    report_token_error: Option<String>,
    _controls: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SettingsView {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.search
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter settings..."));
        // Focus the filter on open so typing narrows the rows at once.
        search.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                this.query = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let client = crate::ui::mutations::session(window, cx).client;
        let caller = crate::model::ai::settings_caller(client);
        let language_models = cx
            .new(|cx| crate::ui::ai::language_models::LanguageModelsView::new(caller, window, cx));
        let current = AppState::get(cx).settings.clone();
        let mut controls = Vec::new();
        let mut sliders = Vec::new();
        let mut texts = Vec::new();
        for row in ROWS {
            let key = row.key;
            match (row.control, current.get(key)) {
                (Control::Slider { min, max, step }, SettingValue::Number(n)) => {
                    let range = Range::new(min as f32, max as f32, step as f32);
                    let state = cx.new(|cx| SliderState::new(range, n as f32, cx));
                    controls.push(cx.subscribe_in(
                        &state,
                        window,
                        move |_, _, ev: &SliderEvent, _, cx| {
                            let SliderEvent::Change(v) = ev;
                            let n = SettingValue::Number(*v as f64);
                            if AppState::get(cx).settings.get(key) != n {
                                // A drag steps many times a second: the file
                                // is written off the UI thread, latest value
                                // winning (`writeConfigQueued`).
                                AppState::update_settings_soon(cx, |s| *s = s.with(key, n));
                                cx.notify();
                            }
                        },
                    ));
                    sliders.push((key, state));
                }
                (Control::Text { placeholder }, SettingValue::Text(t)) => {
                    let input = cx.new(|cx| {
                        let mut st = InputState::new(window, cx).placeholder(placeholder);
                        st.set_value(t, window, cx);
                        st
                    });
                    // `onchange`: a text row saves when the field commits,
                    // on Enter or when focus leaves it.
                    controls.push(cx.subscribe_in(
                        &input,
                        window,
                        move |this, input, ev: &InputEvent, window, cx| {
                            if matches!(ev, InputEvent::PressEnter { .. }) {
                                let value = input.read(cx).value().to_string();
                                this.set(key, SettingValue::Text(value), window, cx);
                            }
                        },
                    ));
                    let handle = input.read(cx).focus_handle(cx);
                    let field = input.downgrade();
                    controls.push(cx.on_blur(&handle, window, move |this, window, cx| {
                        if let Some(field) = field.upgrade() {
                            let value = field.read(cx).value().to_string();
                            this.set(key, SettingValue::Text(value), window, cx);
                        }
                    }));
                    texts.push((key, input));
                }
                _ => {}
            }
        }
        // Recording ends when the window loses focus (`blur`).
        controls.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.stop_line_recording(cx);
            }
        }));
        let report_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("github_pat_\u{2026} or ghp_\u{2026}")
        });
        controls.push(cx.subscribe_in(
            &report_token_input,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.save_report_token(window, cx),
                _ => {}
            },
        ));
        let token_probe = (AppState::get(cx).report_token)();
        cx.spawn_in(window, async move |this, cx| {
            let state = token_probe.await;
            this.update_in(cx, |this, window, cx| {
                this.set_report_token_state(state, window, cx);
            })
            .ok();
        })
        .detach();
        let probe = crate::model::platform::spawn(
            explorer_platform::files::external_apps::list_installed_terminals(),
        );
        cx.spawn(async move |this, cx| {
            if let Ok(found) = probe.await {
                this.update(cx, |this, cx| {
                    this.terminals = found;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            search,
            query: String::new(),
            _sub: sub,
            language_models,
            open_select: None,
            sliders,
            texts,
            terminals: Vec::new(),
            shown: current,
            line_recording: None,
            line_intercept: None,
            report_token_input,
            report_token_state: explorer_platform::user_report_github::ReportTokenState::Absent,
            report_token_busy: false,
            report_token_error: None,
            _controls: controls,
        }
    }

    /// `(value, label)` choices of a dropdown row, in the WebView's order.
    pub fn options_for(&self, row: &SettingRow, cx: &App) -> Vec<(String, String)> {
        let owned = |opts: &[(&str, &str)]| -> Vec<(String, String)> {
            opts.iter()
                .map(|(v, l)| (v.to_string(), l.to_string()))
                .collect()
        };
        match row.control {
            Control::Select(opts) => owned(opts),
            Control::ThemeSelect => AppState::get(cx)
                .themes
                .themes()
                .iter()
                .map(|t| (t.id.clone(), t.name.clone()))
                .chain(std::iter::once((
                    SYSTEM_THEME.0.to_string(),
                    SYSTEM_THEME.1.to_string(),
                )))
                .collect(),
            Control::TerminalSelect => {
                // Auto-detect, then a saved custom command the probe did not
                // find (so it is not lost from the list), then the probe's.
                let current = AppState::get(cx).settings.terminal_app.clone();
                let mut out = vec![(String::new(), "Auto-detect".to_string())];
                if !current.is_empty() && !self.terminals.contains(&current) {
                    out.push((current.clone(), current));
                }
                out.extend(self.terminals.iter().map(|t| (t.clone(), t.clone())));
                out
            }
            _ => Vec::new(),
        }
    }

    /// Whether `key`'s dropdown list is open.
    pub fn select_open(&self) -> Option<SettingKey> {
        self.open_select
    }

    /// Reset All Settings (`RM-27`): every setting back to its default,
    /// after a confirmation whose default is Cancel. Keyboard shortcuts are
    /// kept (the shortcut editor's Reset All restores those).
    fn confirm_reset_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        // No WebView counterpart (RM-27): the standard `.modal-card` look.
        crate::ui::dialogs::confirm_cancel_first(
            crate::ui::modal::Card::Modal,
            "Reset all settings?".into(),
            vec![crate::domain::dialog::Span::plain(
                "Every setting returns to its default. Keyboard shortcuts are kept.",
            )],
            "Reset All Settings".into(),
            window,
            cx,
            move |window, cx| {
                AppState::reset_settings(cx);
                me.update(cx, |this, cx| {
                    this.sync_controls(window, cx);
                    cx.notify();
                })
                .ok();
            },
        );
    }

    /// Sliders and text fields show the stored values (after a reset or an
    /// outside edit); a field being typed in keeps its text.
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = AppState::get(cx).settings.clone();
        if settings == self.shown {
            return;
        }
        self.shown = settings.clone();
        for (key, state) in &self.sliders {
            if let SettingValue::Number(n) = settings.get(*key) {
                if state.read(cx).value() != n as f32 {
                    state.update(cx, |st, cx| st.set_value(n as f32, cx));
                }
            }
        }
        for (key, input) in &self.texts {
            if let SettingValue::Text(t) = settings.get(*key) {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                if !focused && input.read(cx).value() != t.as_str() {
                    input.update(cx, |st, cx| st.set_value(t, window, cx));
                }
            }
        }
    }

    fn render_select(
        &self,
        row: &SettingRow,
        current: &str,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = row.key;
        let id = row.id();
        let options = self.options_for(row, cx);
        let label = options
            .iter()
            .find(|(v, _)| v == current)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| current.to_string());
        let open = self.open_select == Some(key);
        let values: Vec<String> = options.iter().map(|(v, _)| v.clone()).collect();
        dropdown(
            Dropdown {
                trigger: SharedString::from(format!("setting-select-{id}")).into(),
                list: SharedString::from(format!("setting-options-{id}")).into(),
                options: options
                    .iter()
                    .map(|(value, label)| {
                        (
                            SharedString::from(format!("setting-opt-{id}-{value}")).into(),
                            label.clone(),
                            value == current,
                        )
                    })
                    .collect(),
                label,
                open,
                max_width: None,
                fit_options: true,
                width: None,
                height: None,
            },
            tk,
            window,
            cx,
            move |this: &mut Self, cx| {
                this.open_select = if this.open_select == Some(key) {
                    None
                } else {
                    Some(key)
                };
                cx.notify();
            },
            move |this: &mut Self, ix, window, cx| {
                this.open_select = None;
                if let Some(value) = values.get(ix) {
                    this.set(key, SettingValue::Choice(value.clone()), window, cx);
                }
                cx.notify();
            },
        )
    }

    fn render_text(
        &self,
        row: &SettingRow,
        current: &str,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = row.key;
        let id = row.id();
        let Some((_, input)) = self.texts.iter().find(|(k, _)| *k == key) else {
            return div().into_any_element();
        };
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        // `.text-input` (the wallpaper field is `.wallpaper-input`: 200px,
        // 12px text).
        let wallpaper = key == SettingKey::BackgroundImage;
        let field = div()
            .id(SharedString::from(format!("setting-text-{id}")))
            // An `<input>`'s I-beam over its padding too (AUD-6).
            .cursor_text()
            .test_support()
            .w(tk.px(if wallpaper { 200. } else { 160. }))
            .flex_none()
            .px(tk.px(12.))
            .py(tk.px(6.))
            .rounded(tk.px(RADIUS_SM))
            .border_1()
            .border_color(if focused {
                tk.c(|t| t.accent)
            } else {
                tk.c(|t| t.control_stroke.over(t.background))
            })
            .bg(tk.c(|t| t.control_fill.over(t.background)))
            .child(Styled::h(
                Input::new(input)
                    .appearance(false)
                    .px(px(0.))
                    .py(px(0.))
                    .text_size(tk.text_px(if wallpaper { 12. } else { 13. })),
                tk.px(13. * crate::ui::field::NORMAL_LINE),
            ));
        // `.clear-btn`: clears the wallpaper and its blur.
        let clear = (wallpaper && !current.is_empty()).then(|| {
            let critical = tk.c(|t| t.critical);
            div()
                .id("setting-clear-background-image")
                .test_support()
                .flex_none()
                .size(tk.px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(tk.px(RADIUS_SM))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                .bg(tk.c(|t| t.control_fill.over(t.background)))
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_secondary))
                .cursor_pointer()
                .hover(move |s| s.bg(critical).text_color(white()).border_color(critical))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set(key, SettingValue::Text(String::new()), window, cx);
                    this.sync_controls(window, cx);
                }))
                .child("\u{2715}")
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(4.))
            .child(field)
            .children(clear)
            .into_any_element()
    }

    pub fn language_models(&self) -> &Entity<crate::ui::ai::language_models::LanguageModelsView> {
        &self.language_models
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Sets the filter text (as typing would).
    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |st, cx| st.set_value(query.to_string(), window, cx));
        self.query = query.to_string();
        cx.notify();
    }

    fn set(
        &mut self,
        key: SettingKey,
        value: SettingValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_translucency = AppState::get(cx).settings.translucency;
        AppState::update_settings(cx, |s| *s = s.with(key, value));
        if key == SettingKey::Translucency
            && AppState::get(cx).settings.translucency != was_translucency
        {
            window.dispatch_action(
                Box::new(crate::ui::workspace::ShowToast(
                    crate::domain::toast::ToastKind::Info,
                    "Translucency changes apply to new windows.".into(),
                )),
                cx,
            );
        }
        cx.notify();
    }

    /// Focuses the filter with its text selected, as the WebView's Ctrl+F
    /// does inside the dialog (`1e4fe6791`).
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.search.read(cx).value().len();
        self.search.update(cx, |st, cx| {
            st.focus(window, cx);
            st.set_selected_range(0..len, cx);
        });
    }

    /// The Filter command (Ctrl+F by default) finds within Settings: it
    /// must not reach the file list behind the dialog. Key bindings
    /// dispatch before key listeners, so this is where Ctrl+F lands.
    fn on_run(&mut self, run: &Run, window: &mut Window, cx: &mut Context<Self>) {
        if run.0 == CommandId::FilterCurrentDir {
            self.focus_search(window, cx);
        } else {
            cx.propagate();
        }
    }

    /// The line-editing action being recorded, if any.
    pub fn line_recording(&self) -> Option<&'static str> {
        self.line_recording
    }

    /// Clicking an action's binding starts recording it; clicking it again
    /// stops (`recordingActionId === action.id ? null : action.id`).
    pub fn toggle_line_recording(
        &mut self,
        action: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.line_recording == Some(action) {
            self.stop_line_recording(cx);
            return;
        }
        self.line_recording = Some(action);
        if self.line_intercept.is_none() {
            let handle = window.window_handle();
            let this = cx.entity().downgrade();
            self.line_intercept = Some(cx.intercept_keystrokes(move |ev, window, cx| {
                if window.window_handle() != handle {
                    return;
                }
                let Some(this) = this.upgrade() else {
                    return;
                };
                // The press is the recording's alone: no binding, field or
                // dialog key handler sees it (Escape cancels the recording,
                // not Settings).
                cx.stop_propagation();
                let keystroke = ev.keystroke.clone();
                this.update(cx, |v, cx| v.record_line_key(&keystroke, cx));
            }));
        }
        cx.notify();
    }

    fn stop_line_recording(&mut self, cx: &mut Context<Self>) {
        if self.line_recording.take().is_some() {
            self.line_intercept = None;
            cx.notify();
        }
    }

    fn record_line_key(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let Some(action) = self.line_recording else {
            return;
        };
        let m = keystroke.modifiers;
        let press = crate::domain::terminal_keys::KeyPress {
            key: &keystroke.key,
            key_char: keystroke.key_char.as_deref(),
            ctrl: m.control,
            alt: m.alt,
            shift: m.shift,
            cmd: m.platform,
        };
        use crate::domain::terminal_keys::LineRecord;
        let binding = match crate::domain::terminal_keys::record_line_key(
            &press,
            crate::domain::terminal_keys::PLATFORM_META,
        ) {
            LineRecord::Continue => return,
            LineRecord::Cancel => None,
            LineRecord::Clear => Some(String::new()),
            LineRecord::Bind(b) => Some(b),
        };
        if let Some(b) = binding {
            AppState::update_settings(cx, |s| *s = s.with_terminal_shortcut(action, Some(&b)));
        }
        self.stop_line_recording(cx);
    }

    /// The per-action recorders under "Line-Editing Shortcuts"
    /// (`.terminal-shortcut-list`): the label, a 160px recorder button and,
    /// for a user binding, a reset.
    fn render_line_shortcuts(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        use crate::domain::terminal_keys::{line_binding_for, line_binding_label, LINE_ACTIONS};
        let mac = cfg!(target_os = "macos");
        let user = AppState::get(cx).settings.terminal_shortcuts.clone();
        let defaults = crate::domain::terminal_keys::default_line_shortcuts(mac);
        let rows = LINE_ACTIONS.iter().map(|action| {
            let id = action.id;
            let (binding, is_default) = line_binding_for(id, &user, mac);
            let recording = self.line_recording == Some(id);
            let text = if recording {
                "Press keys\u{2026}".to_string()
            } else if !binding.is_empty() {
                format!(
                    "{}{}",
                    line_binding_label(&binding),
                    if is_default { " (default)" } else { "" }
                )
            } else {
                "unbound".to_string()
            };
            let color = if recording {
                tk.c(|t| t.accent)
            } else if binding.is_empty() {
                tk.c(|t| t.text_tertiary)
            } else {
                tk.c(|t| t.text_primary)
            };
            let hover = tk.c(|t| t.control_fill_secondary.over(t.background));
            let record = div()
                .id(SharedString::from(format!("terminal-shortcut-{id}")))
                .test_support()
                .w(tk.px(160.))
                .flex_none()
                .px(tk.px(8.))
                .py(tk.px(3.))
                .border_1()
                .border_color(if recording {
                    tk.c(|t| t.accent)
                } else {
                    tk.c(|t| t.control_stroke.over(t.background))
                })
                .rounded(tk.px(RADIUS_SM))
                .bg(tk.c(|t| t.control_fill.over(t.background)))
                .text_color(color)
                .text_size(tk.text_px(12.))
                .font_family(crate::ui::theme::css_monospace(cx))
                .text_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .gtk_tooltip("Click, then press the new key combo")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_line_recording(id, window, cx)
                }))
                .child(text.clone().test_text(text));
            let reset = (!is_default).then(|| {
                let title = if defaults.contains_key(id) {
                    "Reset to default"
                } else {
                    "Remove binding"
                };
                let hover = tk.c(|t| t.hover.over(t.background));
                div()
                    .id(SharedString::from(format!("terminal-shortcut-reset-{id}")))
                    .test_support()
                    .px(tk.px(4.))
                    .py(tk.px(2.))
                    .rounded(tk.px(RADIUS_SM))
                    .text_size(tk.text_px(13.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .gtk_tooltip(title)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        AppState::update_settings(cx, |s| *s = s.with_terminal_shortcut(id, None));
                        cx.notify();
                    }))
                    .child("\u{21ba}".test_text("Reset binding"))
            });
            div()
                .id(SharedString::from(format!("terminal-shortcut-row-{id}")))
                .test_support()
                .w_full()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(action.label.test_text(action.label)),
                )
                .child(record)
                .children(reset)
        });
        div()
            .id("terminal-shortcut-list")
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .mt(tk.px(8.))
            .children(rows)
            .into_any_element()
    }

    fn set_report_token_state(
        &mut self,
        state: explorer_platform::user_report_github::ReportTokenState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.report_token_state = state;
        let placeholder =
            if state == explorer_platform::user_report_github::ReportTokenState::Configured {
                "Paste a new token to replace it"
            } else {
                "github_pat_\u{2026} or ghp_\u{2026}"
            };
        self.report_token_input
            .update(cx, |st, cx| st.set_placeholder(placeholder, window, cx));
        cx.notify();
    }

    fn save_report_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.report_token_busy {
            return;
        }
        let draft = self.report_token_input.read(cx).value().trim().to_string();
        if draft.is_empty() {
            return;
        }
        self.report_token_busy = true;
        self.report_token_error = None;
        cx.notify();
        let save = (AppState::get(cx).report_token_save)(draft);
        let probe = AppState::get(cx).report_token.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = save.await;
            let next_state = match &res {
                Ok(()) => Some((probe)().await),
                Err(_) => None,
            };
            this.update_in(cx, |this, window, cx| {
                this.report_token_busy = false;
                match res {
                    Ok(()) => {
                        this.report_token_input
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        if let Some(state) = next_state {
                            this.set_report_token_state(state, window, cx);
                        }
                    }
                    Err(error) => {
                        this.report_token_error = Some(error);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn clear_report_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.report_token_busy
            || self.report_token_state
                != explorer_platform::user_report_github::ReportTokenState::Configured
        {
            return;
        }
        self.report_token_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.report_token_busy = true;
        self.report_token_error = None;
        cx.notify();
        let clear = (AppState::get(cx).report_token_clear)();
        let probe = AppState::get(cx).report_token.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = clear.await;
            let next_state = match &res {
                Ok(()) => Some((probe)().await),
                Err(_) => None,
            };
            this.update_in(cx, |this, window, cx| {
                this.report_token_busy = false;
                match res {
                    Ok(()) => {
                        if let Some(state) = next_state {
                            this.set_report_token_state(state, window, cx);
                        }
                    }
                    Err(error) => {
                        this.report_token_error = Some(error);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// `GitHubReportTokenSetting.svelte` (`ST-R1`, #1455): status line, masked
    /// token input, Save/Replace and Remove buttons, and error banner.
    fn render_report_token(
        &self,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use explorer_platform::user_report_github::ReportTokenState as S;
        let configured = self.report_token_state == S::Configured;
        let status = match self.report_token_state {
            S::Configured => {
                "A token is saved. Text-only reports are created by your GitHub account."
            }
            S::Unavailable => {
                "OS credential storage is unavailable or locked, so reports are sent anonymously."
            }
            S::Absent => {
                "No token saved. Reports are sent anonymously through the Tauri Explorer report service."
            }
        };
        let has_draft = !self.report_token_input.read(cx).value().trim().is_empty();
        let can_save = !self.report_token_busy && has_draft;
        let can_remove = !self.report_token_busy && configured;
        let focused = self
            .report_token_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let save_label = if configured { "Replace" } else { "Save" };
        let field = div()
            .id("setting-github-report-token-input")
            .test_support()
            .cursor_text()
            .flex_1()
            .min_w_0()
            .px(tk.px(10.))
            .py(tk.px(6.))
            .rounded(tk.px(RADIUS_SM))
            .border_1()
            .border_color(if focused {
                tk.c(|t| t.accent)
            } else {
                tk.c(|t| t.surface_stroke.over(t.background))
            })
            .bg(tk.c(|t| t.control_fill.over(t.background)))
            .child(Styled::h(
                Input::new(&self.report_token_input)
                    .appearance(false)
                    .px(px(0.))
                    .py(px(0.))
                    .text_size(tk.text_px(13.)),
                tk.px(13. * crate::ui::field::NORMAL_LINE),
            ));
        let save_btn = text_button("setting-github-report-token-save", save_label, tk)
            .test_support()
            .px(tk.px(12.))
            .py(tk.px(6.))
            .font_weight(FontWeight::NORMAL)
            .when(!can_save, |d| d.opacity(0.5).cursor_default())
            .when(can_save, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.save_report_token(window, cx)))
            });
        let remove_btn = text_button("setting-github-report-token-remove", "Remove", tk)
            .test_support()
            .px(tk.px(12.))
            .py(tk.px(6.))
            .font_weight(FontWeight::NORMAL)
            .when(!can_remove, |d| d.opacity(0.5).cursor_default())
            .when(can_remove, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.clear_report_token(window, cx)))
            });
        div()
            .id("setting-github-report-token-controls")
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(8.))
            .mt(tk.px(8.))
            .child(
                div()
                    .id("setting-github-report-token-status")
                    .test_support()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(status.test_text(status)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .child(field)
                    .child(save_btn)
                    .child(remove_btn),
            )
            .children(self.report_token_error.clone().map(|error| {
                div()
                    .id("setting-github-report-token-error")
                    .test_support()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.critical))
                    .child(error.clone().test_text(error))
            }))
            .into_any_element()
    }

    /// Escape clears the filter first, then closes (`SettingsDialog.svelte`).
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key != "escape" {
            return;
        }
        cx.stop_propagation();
        // An open dropdown closes first, as a native select does.
        let closed_dropdown = self.open_select.take().is_some()
            || self
                .language_models
                .update(cx, |lm, cx| lm.close_choice(cx));
        if closed_dropdown {
            cx.notify();
        } else if self.query.is_empty() {
            cx.emit(DialogEvent::Close);
        } else {
            self.set_query("", window, cx);
        }
    }

    fn render_control(
        &self,
        row: &SettingRow,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = row.key;
        let id = row.id();
        let value = AppState::get(cx).settings.get(key);
        match (row.control, value) {
            (Control::Toggle, SettingValue::Bool(on)) => {
                toggle(SharedString::from(format!("setting-toggle-{id}")), on, tk)
                    .test_support()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set(key, SettingValue::Bool(!on), window, cx)
                    }))
                    .into_any_element()
            }
            (
                Control::Select(_) | Control::ThemeSelect | Control::TerminalSelect,
                SettingValue::Choice(current),
            ) => self.render_select(row, &current, tk, window, cx),
            (Control::Slider { .. }, SettingValue::Number(_)) => {
                match self.sliders.iter().find(|(k, _)| *k == key) {
                    Some((_, state)) => div()
                        .id(SharedString::from(format!("setting-slider-{id}")))
                        .test_support()
                        // `.range-input`: 140px wide.
                        .w(tk.px(140.))
                        .flex_none()
                        .child(state.clone())
                        .into_any_element(),
                    None => div().into_any_element(),
                }
            }
            (Control::Text { .. }, SettingValue::Text(current)) => {
                self.render_text(row, &current, tk, window, cx)
            }
            (Control::Number { min, max, step }, SettingValue::Number(n)) => {
                // `.setting-number` with stepper buttons either side.
                let shown = format!("{n}");
                let stepper = |dir: &str,
                               glyph: IconName,
                               enabled: bool,
                               delta: i64,
                               cx: &mut Context<Self>| {
                    let hover = tk.c(|t| t.control_fill_secondary.over(t.background));
                    div()
                        .id(SharedString::from(format!("setting-{dir}-{id}")))
                        .test_support()
                        .size(tk.px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(tk.px(RADIUS_SM))
                        .border_1()
                        .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                        .bg(tk.c(|t| t.control_fill.over(t.background)))
                        .text_color(tk.c(|t| t.text_secondary))
                        .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                        .when(!enabled, |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set(key, SettingValue::Number(n + delta as f64), window, cx)
                        }))
                        .child(Icon::new(glyph).with_size(tk.px(14.)))
                };
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(tk.px(4.))
                    .child(stepper("dec", IconName::Minus, n > min as f64, -step, cx))
                    .child(
                        div()
                            .id(SharedString::from(format!("setting-value-{id}")))
                            .test_support()
                            .w(tk.px(60.))
                            .py(tk.px(4.))
                            .px(tk.px(8.))
                            .rounded(tk.px(RADIUS_SM))
                            .border_1()
                            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                            .bg(tk.c(|t| t.control_fill.over(t.background)))
                            .text_center()
                            .text_size(tk.text_px(13.))
                            .text_color(tk.c(|t| t.text_primary))
                            .child(shown.clone().test_text(shown)),
                    )
                    .child(stepper("inc", IconName::Plus, n < max as f64, step, cx))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn render_row(
        &self,
        row: &SettingRow,
        last: bool,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shortcut = row.shortcut.and_then(|id| {
            crate::domain::keybindings::effective(&AppState::get(cx).store.keybindings, id)
                .map(|keys| crate::domain::commands::display_shortcut(&keys))
        });
        let mut description = crate::domain::settings::shown_description(row, shortcut.as_deref());
        // A WebView theme this shell does not offer by name still draws as
        // the light or dark set its scheme matches.
        if row.key == SettingKey::Theme {
            let theme = AppState::get(cx).settings.theme.clone();
            if !self.options_for(row, cx).iter().any(|(v, _)| *v == theme) {
                let name = AppState::get(cx).themes.resolve(&theme, false).name.clone();
                description = format!("{description} (current: \u{201c}{name}\u{201d})");
            }
        }
        if row.key == SettingKey::BackgroundOpacity {
            let pct = AppState::get(cx).settings.background_opacity;
            description = format!("{description} ({pct}%)");
        }
        if row.key == SettingKey::WallpaperBlur {
            let blur = AppState::get(cx).settings.background_blur;
            description = format!("{description} ({blur}px)");
        }
        // A user layout (from the layouts folder) is chosen by Switch
        // Layout...; the row names it, and says why a broken one falls back
        // (`LayoutThemeSetting.svelte`).
        if row.key == SettingKey::Layout {
            let state = AppState::get(cx);
            let layout = state.settings.layout_theme.clone();
            if !LAYOUT_OPTIONS.iter().any(|(v, _)| *v == layout) {
                if let Some(why) = state.layouts.fallback_reason(&layout) {
                    description = format!("{description} (Using Default: {why}.)");
                } else {
                    let name = state.layouts.resolve(&layout).name.clone();
                    description = format!("{description} (current: \u{201c}{name}\u{201d})");
                }
            }
        }
        if row.key == SettingKey::PreviewFontSize {
            let size = AppState::get(cx).settings.preview_font_size;
            description = format!("{description} ({size}px)");
        }
        if row.key == SettingKey::TranslucencyOpacity {
            let pct = AppState::get(cx).settings.translucency_opacity;
            description = format!(
                "How much of the frosted-glass material the panels hide ({pct}%, lower = more see-through)"
            );
        }
        let id = row.id();
        if row.control == Control::LineShortcuts {
            return setting_row_with(
                SharedString::from(format!("setting-{id}")),
                row.label,
                description,
                last,
                tk,
                Some(self.render_line_shortcuts(tk, cx)),
            )
            .test_support()
            .into_any_element();
        }
        if row.control == Control::ReportToken {
            return setting_row_with(
                SharedString::from(format!("setting-{id}")),
                row.label,
                description,
                last,
                tk,
                Some(self.render_report_token(tk, window, cx)),
            )
            .test_support()
            .into_any_element();
        }
        setting_row(
            SharedString::from(format!("setting-{id}")),
            row.label,
            description,
            last,
            tk,
        )
        .test_support()
        .child(
            // The control at its own width (`SettingRow`'s children: no
            // column of their own), at the row's right end.
            div()
                .id(SharedString::from(format!("setting-control-{id}")))
                .test_support()
                .flex_none()
                .flex()
                // `.layout-theme-setting`: the control, then its actions
                // under it, right-aligned.
                .when(row.key == SettingKey::Layout, |d| {
                    d.flex_col().items_end().gap(tk.px(6.))
                })
                .when(row.key != SettingKey::Layout, |d| {
                    d.items_center().justify_end()
                })
                .child(self.render_control(row, tk, window, cx))
                .when(row.key == SettingKey::Layout, |d| {
                    d.child(self.render_layout_actions(tk, cx))
                }),
        )
        .into_any_element()
    }

    /// `.layout-actions`: "Open folder", and "Reset to Default", disabled
    /// on Default; each `.layout-action` an 11px caption at normal weight
    /// on the page's 1.5 line (`font: inherit`).
    fn render_layout_actions(&self, tk: &Tokens, cx: &mut Context<Self>) -> Div {
        let default = crate::domain::layout::DEFAULT_ID;
        let on_default = AppState::get(cx).settings.layout_theme == default;
        let action = |id: &'static str, label: &'static str| {
            text_button(id, label, tk)
                .test_support()
                .px(tk.px(10.))
                .text_size(tk.text_px(11.))
                .font_weight(FontWeight::NORMAL)
                // `padding: 4px 10px` round the 16.5px line and the 1px
                // border, rounded once as one height.
                .h(tk.px(4. * 2. + 11. * 1.5 + 2.))
        };
        div()
            .flex()
            .gap(tk.px(6.))
            .child(
                action("setting-layout-open-folder", "Open folder")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::OpenLayoutsFolder))),
            )
            .child(
                action("setting-layout-reset", "Reset to Default")
                    .when(on_default, |d| d.opacity(0.5))
                    .when(!on_default, |d| {
                        d.on_click(cx.listener(move |this, _, window, cx| {
                            this.set(
                                SettingKey::Layout,
                                SettingValue::Choice(default.into()),
                                window,
                                cx,
                            );
                        }))
                    }),
            )
    }

    fn render_section(
        &self,
        section: Section,
        rows: &[&'static SettingRow],
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = section.label();
        let body: Vec<AnyElement> = if section == Section::Ai {
            // `LanguageModelsSettings.svelte`: the heading (`h4`: 14px at
            // 600), its help, then the editor over the host text service,
            // in the section's column with no inset (TEXT-O5).
            let help = crate::domain::text_connections::HELP;
            vec![
                div()
                    .text_size(tk.text_px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| t.text_primary))
                    .child("Language models".test_text("Language models"))
                    .into_any_element(),
                div()
                    .pt(tk.px(4.))
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(help.test_text(help))
                    .into_any_element(),
                self.language_models.clone().into_any_element(),
            ]
        } else if section == Section::Shortcuts {
            // `.shortcuts-link`
            vec![
                text_button("settings-open-keybindings", "Open Keyboard Shortcuts", tk)
                    .test_support()
                    .px(tk.px(12.))
                    .py(tk.px(8.))
                    .font_weight(FontWeight::NORMAL)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::OpenKeybindings)))
                    .into_any_element(),
            ]
        } else if section == Section::Plugins {
            vec![text_button("settings-open-plugins", "Open Plugins", tk)
                .test_support()
                .px(tk.px(12.))
                .py(tk.px(8.))
                .font_weight(FontWeight::NORMAL)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::OpenPlugins)))
                .into_any_element()]
        } else {
            let n = rows.len();
            rows.iter()
                .enumerate()
                .map(|(i, r)| self.render_row(r, i + 1 == n, tk, window, cx))
                .collect()
        };
        div()
            .id(SharedString::from(format!(
                "settings-section-{}",
                section.id()
            )))
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .child(section_title(title, tk))
            .children(body)
            .into_any_element()
    }
}

/// `.section-title`: 14px semibold over a divider.
pub(crate) fn section_title(title: &'static str, tk: &Tokens) -> Div {
    div()
        .w_full()
        .mb(tk.px(8.))
        .pb(tk.px(8.))
        .border_b_1()
        .border_color(tk.c(|t| t.divider.over(t.background)))
        .text_size(tk.text_px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tk.c(|t| t.text_primary))
        .child(title.test_text(title))
}

/// `SettingRow.svelte`: label (14px medium) and description (12px tertiary)
/// on the left, the control (added by the caller) on the right, a divider
/// under every row but the last.
pub(crate) fn setting_row(
    id: SharedString,
    label: &'static str,
    description: String,
    last: bool,
    tk: &Tokens,
) -> Stateful<Div> {
    setting_row_with(id, label, description, last, tk, None)
}

/// [`setting_row`] with `info` under the description (`SettingRow`'s
/// `info` snippet).
pub(crate) fn setting_row_with(
    id: SharedString,
    label: &'static str,
    description: String,
    last: bool,
    tk: &Tokens,
    info: Option<AnyElement>,
) -> Stateful<Div> {
    let info_id = SharedString::from(format!("{id}-info"));
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        // No gap: the description runs up to the control.
        .justify_between()
        .py(tk.px(12.))
        .when(!last, |d| {
            d.border_b_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
        })
        .child(
            div()
                .id(info_id)
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(2.))
                .child(
                    div()
                        .text_size(tk.text_px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tk.c(|t| t.text_primary))
                        .child(label.test_text(label)),
                )
                .child(
                    div()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child({
                            let description = SharedString::from(description);
                            description.clone().test_text(description)
                        }),
                )
                .children(info),
        )
}

/// A switch's (fill, stroke, knob): off, the translucent secondary control
/// fill and stroke, left translucent so they composite over whatever card
/// they sit on as CSS does (the stroke over the fill: `background-clip:
/// border-box`), with a `--text-secondary` knob; on, accent with an
/// on-accent knob.
pub fn toggle_colors(
    on: bool,
    t: &crate::domain::theme::ThemeTokens,
) -> (
    crate::domain::theme::Rgba,
    crate::domain::theme::Rgba,
    crate::domain::theme::Rgba,
) {
    if on {
        (t.accent, t.accent, t.text_on_accent)
    } else {
        (t.control_fill_secondary, t.control_stroke, t.text_secondary)
    }
}

/// A dropdown's contents: the trigger and list ids, each option's id,
/// label and whether it is the current one, the trigger's label, and
/// whether the list is open.
pub(crate) struct Dropdown {
    pub trigger: ElementId,
    pub list: ElementId,
    pub options: Vec<(ElementId, String, bool)>,
    pub label: String,
    pub open: bool,
    pub max_width: Option<f32>,
    /// As wide as the widest option, whichever is chosen (a `<select>`'s
    /// intrinsic width), rather than the chosen one's.
    pub fit_options: bool,
    /// A fixed border-box width and height (`.settings-form .settings-select
    /// { height: 32px }`); `None` sizes to the label, and to the 16px line
    /// and padding.
    pub width: Option<f32>,
    pub height: Option<f32>,
}

/// `.settings-select` (`settings-select.css`): the WebView's `<select>`
/// chrome as a trigger, and its open list under it, kept inside the
/// window. `toggle` opens or closes it (a press outside closes it too);
/// `pick` gets the chosen option's index. Settings rows and the language
/// model form share it.
pub(crate) fn dropdown<V: 'static>(
    d: Dropdown,
    tk: &Tokens,
    window: &Window,
    cx: &mut Context<V>,
    toggle: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    pick: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + Clone + 'static,
) -> AnyElement {
    let Dropdown {
        trigger: trigger_id,
        list: list_id,
        options,
        label,
        open,
        max_width,
        fit_options,
        width,
        height,
    } = d;
    // Every option's label, laid out in no height under the chosen one, so
    // the trigger takes the widest one's width.
    let widths = fit_options.then(|| {
        div().h_0().overflow_hidden().flex().flex_col().children(
            options
                .iter()
                .map(|(_, label, _)| div().whitespace_nowrap().child(label.clone())),
        )
    });
    let hover = tk.c(|t| t.control_fill_secondary);
    // 6px 28px 6px 12px, control chrome (translucent, as `text_button`),
    // the chevron 8px from the right; accent border while open (focus).
    let on_toggle = toggle.clone();
    let trigger = div()
        .id(trigger_id)
        .test_support()
        .relative()
        .flex()
        .items_center()
        .when_some(max_width, |d, w| d.max_w(tk.px(w)))
        .when_some(width, |d, w| d.w(tk.px(w)))
        .when_some(height, |d, h| d.h(tk.px(h)))
        .pl(tk.px(12.))
        .pr(tk.px(28.))
        .py(tk.px(6.))
        .rounded(tk.px(RADIUS_SM))
        .border_1()
        .border_color(if open {
            tk.c(|t| t.accent)
        } else {
            tk.c(|t| t.control_stroke)
        })
        .bg(tk.c(|t| t.control_fill))
        .text_size(tk.text_px(13.))
        .line_height(tk.px(16.))
        // A `<select>`: `letter-spacing: normal` (UA stylesheet).
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .text_color(tk.c(|t| t.text_primary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| on_toggle(this, cx)))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label.clone().test_text(label)),
                )
                .children(widths),
        )
        .child(
            div()
                .absolute()
                .right(tk.px(8.))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .text_color(tk.c(|t| t.text_secondary))
                .child(Icon::new(IconName::ChevronDown).with_size(tk.px(12.))),
        );
    let list = open.then(|| {
        let selection = tk.c(|t| t.selection().over(t.background));
        let row_hover = tk.c(|t| t.hover.over(t.background));
        // Under the trigger, kept inside the window (it shifts up over
        // the trigger when the window is too short below it).
        let room = window.viewport_size().height - px(16.);
        let close = toggle.clone();
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                div()
                    .id(list_id)
                    .test_support()
                    .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                    .occlude()
                    .mt(tk.px(4.))
                    .min_w(tk.px(160.))
                    .max_h(tk.px(440.).min(room))
                    .overflow_y_scroll()
                    .p(tk.px(4.))
                    .rounded(tk.px(RADIUS_SM))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .shadow_lg()
                    .on_mouse_down_out(crate::ui::modal::outside_press(
                        cx.listener(move |this, _, _, cx| close(this, cx)),
                    ))
                    .children(options.into_iter().enumerate().map(
                        |(ix, (id, label, selected))| {
                            let pick = pick.clone();
                            div()
                                .id(id)
                                .test_support()
                                .flex()
                                .items_center()
                                .gap(tk.px(8.))
                                .px(tk.px(10.))
                                .py(tk.px(5.))
                                .rounded(tk.px(4.))
                                .text_size(tk.text_px(13.))
                                .text_color(tk.c(|t| t.text_primary))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .when(selected, |d| {
                                    d.bg(selection).font_weight(FontWeight::MEDIUM)
                                })
                                .when(!selected, |d| d.hover(move |s| s.bg(row_hover)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    pick(this, ix, window, cx)
                                }))
                                .child(label.clone().test_text(label))
                        },
                    )),
            ),
        )
        .with_priority(1)
    });
    div()
        .flex()
        .flex_col()
        .flex_none()
        .child(trigger)
        .children(list)
        .into_any_element()
}

/// `SettingToggle.svelte`: a 44×24 switch; off is the secondary control
/// fill with an 18px secondary-text knob at the left, on is accent with an
/// on-accent knob at the right. A flip slides the knob the 20px and blends
/// the track's fill and stroke over `--transition-fast`; the knob's colour
/// changes at once (only its `transform` transitions).
pub(crate) fn toggle(id: SharedString, on: bool, tk: &Tokens) -> Stateful<Div> {
    switch(id, on, (44., 24., 18.), tk)
}

/// `.settings-switch` (`settings-form.css`): the language-model form's
/// switch, the same paint as [`toggle`] at 40x22 with a 16px knob.
pub(crate) fn form_switch(id: SharedString, on: bool, tk: &Tokens) -> Stateful<Div> {
    switch(id, on, (40., 22., 16.), tk)
}

/// A switch `(width, height, knob)` in design px, its knob 3px in from
/// the edge (2px inside the 1px border), travelling the rest.
fn switch(id: SharedString, on: bool, (w, h, k): (f32, f32, f32), tk: &Tokens) -> Stateful<Div> {
    let knob = SharedString::from(format!("{id}-knob"));
    let (off_fill, off_stroke, _) = toggle_colors(false, &tk.t);
    let (on_fill, on_stroke, _) = toggle_colors(true, &tk.t);
    let blend =
        |on: crate::domain::theme::Rgba, off, t: f32| crate::ui::theme::hsla(on.mix(off, t * 100.));
    let travel = tk.px(w - 6. - k);
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(tk.px(w))
        .h(tk.px(h))
        .flex()
        .items_center()
        .px(tk.px(3.))
        .cursor_pointer()
        .child(crate::ui::motion::transition(
            div().absolute().inset_0().rounded(tk.px(h / 2.)).border_1(),
            "toggle-track",
            on,
            move |track, t| {
                track
                    .bg(blend(on_fill, off_fill, t))
                    .border_color(blend(on_stroke, off_stroke, t))
            },
        ))
        .child(crate::ui::motion::transition(
            div()
                .id(knob)
                .test_support()
                .size(tk.px(k))
                .rounded_full()
                .bg(crate::ui::theme::hsla(toggle_colors(on, &tk.t).2)),
            "toggle-knob",
            on,
            move |knob, t| knob.ml(travel * t),
        ))
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_controls(window, cx);
        let tk = Tokens::get(cx);
        let state = AppState::get(cx);
        let sections = visible_sections_for(
            &self.query,
            RowContext {
                is_mac: state.window_os.is_mac(),
                translucency_available: state.platform_material.is_some(),
                translucency_on: state.settings.translucency,
                has_wallpaper: !state.settings.background_image.is_empty(),
                plugin_terms: crate::ui::plugins::settings_terms(),
            },
        );
        let error = state.settings_error.clone();
        let n = sections.len();
        let empty = n == 0;
        let reset_all = self.query.trim().is_empty();
        // `.dialog-content { overflow: auto; padding: 20px }`: an overflowing
        // body keeps its 8px scrollbar gutter inside the padding, so the
        // rows end 28px short of the card's edge. Built with and without the
        // gutter; the scroller lays out the one its overflow calls for
        // (`ui::scrollbar::auto_gutter`, PIX-1213 i: the toggles sat 8px
        // too far right).
        let build_body = |gutter: bool, window: &mut Window, cx: &mut Context<Self>| {
            let body: Vec<AnyElement> = sections
                .iter()
                .enumerate()
                .map(|(i, (section, rows))| {
                    div()
                        .w_full()
                        .when(i + 1 < n, |d| d.mb(tk.px(24.)))
                        .child(self.render_section(*section, rows, &tk, window, cx))
                        .into_any_element()
                })
                .collect();
            div()
                .id("settings-body")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .p(tk.px(20.))
                .when(gutter, |d| d.pr(tk.px(20. + tk.t.scrollbar().gutter)))
                .children(body)
                // Reset All Settings (`RM-27`, the shell's own: the WebView
                // has none), after the last section as one more (`.settings-
                // section` 24px apart), scrolling with the rows: the
                // WebView's card has no footer.
                .when(reset_all, |d| {
                    d.child(
                        div().mt(tk.px(24.)).flex().child(
                            text_button("settings-reset-all", "Reset All Settings", &tk)
                                .test_support()
                                .px(tk.px(12.))
                                .py(tk.px(8.))
                                .font_weight(FontWeight::NORMAL)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_reset_all(window, cx)
                                })),
                        ),
                    )
                })
                .when(empty, |d| {
                    d.child(
                        div()
                            .text_size(tk.text_px(13.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child("No settings match".test_text("No settings match")),
                    )
                })
        };
        let body = crate::ui::scrollbar::auto_gutter(
            &self.scroll,
            build_body(false, window, cx),
            build_body(true, window, cx),
        );
        backdrop("settings-backdrop", cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            crate::ui::motion::reveal(
                card("settings", 600., crate::ui::modal::Card::Settings, &tk)
                    .test_support()
                    .track_focus(&self.focus)
                    .capture_key_down(cx.listener(Self::key))
                    .on_action(cx.listener(Self::on_run))
                    // `.dialog-header` (`SettingsDialog.svelte:593-628`): the
                    // title, the filter (`flex: 1; max-width: 200px; margin: 0
                    // 12px`) and the close button, the space left over split
                    // between them (`justify-content: space-between`), so the
                    // filter sits between the two, not against the button.
                    .child(
                        div()
                            .id("settings-header")
                            .test_support()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .px(tk.px(20.))
                            .py(tk.px(16.))
                            .border_b_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            // `.dialog-header h2 { font-weight: 600 }`.
                            .child(dialog_title("Settings", &tk).font_weight(FontWeight::SEMIBOLD))
                            .child(
                                TextField::new(
                                    "settings-filter",
                                    Field::SettingsSearch,
                                    &self.search,
                                )
                                .flex_1()
                                .max_w(tk.px(200.))
                                .mx(tk.px(12.)),
                            )
                            .child(
                                close_button(
                                    "settings-close",
                                    &tk,
                                    cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)),
                                )
                                .test_support(),
                            ),
                    )
                    .children(error.map(|e| {
                        error_banner(
                            "settings-error",
                            format!("Settings could not be saved: {e}"),
                            &tk,
                        )
                    }))
                    // `.dialog-content`
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(body)
                            .child(crate::ui::scrollbar::vertical(
                                "settings-vbar",
                                &self.scroll,
                                &tk,
                            )),
                    ),
                "settings-reveal",
                tk.px(1.),
                crate::ui::motion::MODAL_CARD_QUICK,
            ),
        )
    }
}

#[cfg(test)]
mod toggle_tests {
    use super::toggle_colors;
    use crate::domain::theme::{DARK, LIGHT};

    /// Off, the switch is visible on its dialog card in both themes: its
    /// stroke and knob differ from the card it sits on.
    #[test]
    fn an_off_switch_reads_on_its_card_in_both_themes() {
        for t in [LIGHT, DARK] {
            let card = t.acrylic.over(t.background);
            let (fill, stroke, knob) = toggle_colors(false, &t);
            let fill = fill.over(card);
            assert!(
                stroke.over(fill).contrast(card) > 1.05,
                "dark {}: a visible outline",
                t.dark
            );
            assert!(knob.contrast(fill) > 3.0, "dark {}: a legible knob", t.dark);
            assert_eq!(
                toggle_colors(true, &t),
                (t.accent, t.accent, t.text_on_accent)
            );
        }
    }
}
