//! The Settings dialog (`SettingsDialog.svelte`): a filter field, sections
//! of rows whose controls write straight to the shared settings, the
//! plugins, and the Keyboard Shortcuts editor. Rows and search are
//! `domain/settings.rs`; the window applies each change
//! (`WorkspaceView::settings_changed`).

use explorer_platform::user_report_github::ReportTokenState;
use futures::future::LocalBoxFuture;
use gpui_kit::assets::IconName;
use gpui_kit::base::{ObservedElement, TestTextExt as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::app_icon::AppIcon;
use crate::domain::commands::CommandId;
use crate::domain::settings::{
    visible_sections_for, Control, RowContext, Section, SettingKey, SettingRow, SettingValue,
    Settings, LAYOUT_OPTIONS, ROWS, SYSTEM_THEME,
};
use crate::ui::actions::Run;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::field::{Field, TextField};
use crate::ui::keybindings::KeybindingsView;
use crate::ui::plugins_dialog::PluginsView;
use crate::ui::slider::{Range, SliderEvent, SliderState};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// The dialog's height where the window has room, in design px.
pub(crate) const HEIGHT: f32 = 710.;

/// Less room than this and Settings scrolls the shortcuts, search and all.
const SHORTCUTS_MIN: f32 = 280.;

/// What a dialog asks of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum DialogEvent {
    Close,
    /// Open Settings at its Keyboard Shortcuts in its place.
    OpenKeybindings,
    /// Open Settings in its place (a feature that needs a language model).
    OpenSettings,
    /// Close, and go to the layouts folder (made if missing).
    OpenLayoutsFolder,
    /// Run a declarative SDK v4 action emitted from a plugin settings row.
    RunPluginAction {
        package_id: String,
        action: explorer_platform::installed_plugins::ui_protocol::CommandAction,
    },
    /// Execute side effects returned by an interactive SDK v4 plugin surface.
    PluginEffects {
        package_id: String,
        effects: Vec<explorer_platform::installed_plugins::ui_protocol::UiEffect>,
    },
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
    let button = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .px(tk.px(12.))
        .py(tk.px(6.))
        .rounded(tk.radius(RADIUS_SM))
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
        .child(label.clone().test_text(label));
    match &tk.bevel {
        Some(b) => bevel::button(button, true, b, tk).border_color(transparent_black()),
        None => button,
    }
}

/// `.shortcuts-link`: a [`text_button`] 8px deep at normal weight.
fn link_button(
    id: &'static str,
    label: &'static str,
    tk: &Tokens,
) -> ObservedElement<Stateful<Div>> {
    text_button(id, label, tk)
        .test_support()
        .py(tk.px(8.))
        .font_weight(FontWeight::NORMAL)
}

/// The box round a row's own control: small radius, control fill, and the
/// control stroke, or the accent while `active` (focused, recording).
fn control_box<E: Styled>(el: E, active: bool, tk: &Tokens) -> E {
    el.rounded(tk.radius(RADIUS_SM))
        .border_1()
        .border_color(if active {
            tk.c(|t| t.accent)
        } else {
            tk.c(|t| t.control_stroke.over(t.background))
        })
        .bg(tk.c(|t| t.control_fill.over(t.background)))
}

/// A one-line field in a [`control_box`], `size`px text on its `normal`
/// line; the caller sets its width and side padding.
fn input_box(
    id: impl Into<ElementId>,
    input: &Entity<InputState>,
    size: f32,
    tk: &Tokens,
    window: &Window,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    control_box(div().id(id), focused, tk)
        .test_support()
        // An `<input>`'s I-beam over its padding too (AUD-6).
        .cursor_text()
        .py(tk.px(6.))
        .child(Styled::h(
            Input::new(input)
                .appearance(false)
                .px(px(0.))
                .py(px(0.))
                .text_size(tk.text_px(size)),
            tk.px(13. * crate::ui::field::NORMAL_LINE),
        ))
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
        .rounded(tk.radius(RADIUS_SM))
        .text_color(tk.c(|t| t.text_secondary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(primary))
        .on_click(on_click)
        .child(Icon::new(IconName::X).with_size(tk.px(16.)))
}

/// A dialog's 18px `<h2>`, bold as the UA's `h2` rule leaves it where the
/// dialog sets only its size (`KeybindingsDialog.svelte:46`,
/// `PluginsDialog.svelte:48`; TEXT-O4).
pub(crate) fn dialog_title(title: impl Into<String>, tk: &Tokens) -> Div {
    let title = title.into();
    div()
        .flex_none()
        .text_size(tk.text_px(18.))
        .font_weight(FontWeight::BOLD)
        .text_color(tk.c(|t| t.text_primary))
        .child(title.clone().test_text(title))
}

/// A dialog's 212px sidebar, or a strip above its content when `narrow`. The
/// card clips to a rectangle, so the fill follows its corners itself.
pub(crate) fn dialog_sidebar(id: &'static str, narrow: bool, tk: &Tokens) -> Stateful<Div> {
    let corner = card_corner(tk);
    div()
        .id(id)
        .flex_none()
        .flex()
        .flex_col()
        .gap(tk.px(10.))
        .bg(tk.c(|t| t.pressed.over(t.background)))
        .border_color(tk.c(|t| t.divider.over(t.background)))
        .when(!narrow, |d| {
            d.w(tk.px(212.))
                .px(tk.px(10.))
                .py(tk.px(14.))
                .border_r_1()
                .rounded_l(corner)
        })
        .when(narrow, |d| {
            d.w_full()
                .px(tk.px(12.))
                .py(tk.px(10.))
                .border_b_1()
                .rounded_t(corner)
        })
}

/// The radius inside a dialog card's 1px border.
fn card_corner(tk: &Tokens) -> Pixels {
    (tk.radius(RADIUS_LG) - px(1.)).max(px(0.))
}

/// One entry of a dialog's sidebar.
pub(crate) fn sidebar_link(
    id: SharedString,
    label: impl Into<String>,
    icon: Option<AnyElement>,
    active: bool,
    narrow: bool,
    tk: &Tokens,
) -> Stateful<Div> {
    let label = label.into();
    let hover = tk.c(|t| t.hover.over(t.background));
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(tk.px(if narrow { 6. } else { 10. }))
        .h(tk.px(if narrow { 28. } else { 34. }))
        .px(tk.px(if narrow { 8. } else { 10. }))
        .rounded(tk.radius(RADIUS_SM))
        .text_size(tk.text_px(13.))
        .text_color(tk.c(|t| t.text_primary))
        .whitespace_nowrap()
        .cursor_pointer()
        .when(active, |d| {
            d.bg(tk.c(|t| t.control_fill_secondary.over(t.background)))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!active, |d| d.hover(move |s| s.bg(hover)))
        .children(icon)
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(label.clone().test_text(label)),
        )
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
    /// The section on show when the search query is empty (`SettingsDialog.svelte`, #2271).
    active_section: Section,
    _sub: Subscription,
    /// Settings → AI → Language models.
    language_models: Entity<crate::ui::ai::language_models::LanguageModelsView>,
    plugins: Entity<PluginsView>,
    shortcuts: Entity<KeybindingsView>,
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
    /// Set while the line-shortcut recorder handles a keystroke so GPUI's
    /// synchronous key-down pass does not also run Escape on the filter.
    line_consumed: bool,
    /// Settings → Issue Reports → GitHub Token for Reports (`ST-R1`, #1455).
    report_token_input: Entity<InputState>,
    report_token_state: ReportTokenState,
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
    /// Every plugin, under the Plugins entry of the sidebar.
    fn render_plugin_links(
        &self,
        page: Option<&str>,
        narrow: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = tk.c(|t| t.text_tertiary);
        let entries = self.plugins.read(cx).entries(cx);
        div()
            .id("plugins-nav")
            .test_support()
            .flex_none()
            .flex()
            .gap(tk.px(2.))
            .when(!narrow, |d| d.flex_col().pl(tk.px(26.)))
            .when(narrow, |d| d.w_full().flex_wrap())
            .children(entries.into_iter().map(|(id, name, on)| {
                let link = SharedString::from(format!("plugins-nav-{id}"));
                sidebar_link(link, name, None, page == Some(id.as_str()), narrow, tk)
                    .test_support()
                    .when(!on, |d| d.text_color(muted))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_plugin(id.clone(), window, cx)
                    }))
            }))
            .into_any_element()
    }

    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.search
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        // Focus the filter on open so typing narrows the rows at once.
        search.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                this.query_changed(input.read(cx).value().to_string(), cx);
            }
        });
        let client = crate::ui::mutations::session(window, cx).client;
        let caller = crate::model::ai::settings_caller(client);
        let language_models = cx
            .new(|cx| crate::ui::ai::language_models::LanguageModelsView::new(caller, window, cx));
        let current = AppState::get(cx).settings.clone();
        let plugins = cx.new(|cx| PluginsView::new(window, cx));
        let shortcuts = cx.new(|cx| KeybindingsView::new(window, cx));
        let mut controls = vec![
            // A plugin's button: the window runs its action.
            cx.subscribe(&plugins, |_, _, ev: &DialogEvent, cx| cx.emit(ev.clone())),
            // Its packages are in the sidebar.
            cx.observe(&plugins, |_, _, cx| cx.notify()),
        ];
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
            active_section: Section::Ai,
            _sub: sub,
            language_models,
            plugins,
            shortcuts,
            open_select: None,
            sliders,
            texts,
            terminals: Vec::new(),
            shown: current,
            line_recording: None,
            line_intercept: None,
            line_consumed: false,
            report_token_input,
            report_token_state: ReportTokenState::Absent,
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
                this.open_select = (this.open_select != Some(key)).then_some(key);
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
        // `.text-input` (the wallpaper field is `.wallpaper-input`: 200px,
        // 12px text).
        let wallpaper = key == SettingKey::BackgroundImage;
        let (width, size) = if wallpaper { (200., 12.) } else { (160., 13.) };
        let field_id = SharedString::from(format!("setting-text-{id}"));
        let field = input_box(field_id, input, size, tk, window, cx)
            .w(tk.px(width))
            .flex_none()
            .px(tk.px(12.));
        // `.clear-btn`: clears the wallpaper and its blur.
        let clear = (wallpaper && !current.is_empty()).then(|| {
            let critical = tk.c(|t| t.critical);
            control_box(div().id("setting-clear-background-image"), false, tk)
                .gtk_tooltip("Clear wallpaper")
                .test_support()
                .flex_none()
                .size(tk.px(28.))
                .flex()
                .items_center()
                .justify_center()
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
        self.query_changed(query.to_string(), cx);
    }

    fn query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        self.plugins
            .update(cx, |plugins, cx| plugins.set_query(query.clone(), cx));
        self.query = query;
        cx.notify();
    }

    /// Switches to `section`, clearing any search query and scrolling back to
    /// the top (`showSection`, #2271). Plugins opens at all of them, and the
    /// keyboard goes to the section's search: what held it may be gone.
    pub fn select_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.query.is_empty() {
            self.set_query("", window, cx);
        }
        self.active_section = section;
        self.plugins.update(cx, |v, cx| v.select_page(None, cx));
        self.shortcuts.update(cx, |v, cx| v.cancel(cx));
        self.section_search(cx)
            .update(cx, |st, cx| st.focus(window, cx));
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Shows one plugin's page.
    pub fn select_plugin(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.select_section(Section::Plugins, window, cx);
        self.plugins
            .update(cx, |plugins, cx| plugins.select_page(Some(id), cx));
    }

    pub fn plugins(&self) -> &Entity<PluginsView> {
        &self.plugins
    }

    pub fn shortcuts(&self) -> &Entity<KeybindingsView> {
        &self.shortcuts
    }

    fn shows_shortcuts(&self) -> bool {
        self.active_section == Section::Shortcuts && self.query.trim().is_empty()
    }

    /// The field that searches what is on show: the shortcuts have their own.
    fn section_search(&self, cx: &App) -> Entity<InputState> {
        if self.shows_shortcuts() {
            self.shortcuts.read(cx).prompt_input().clone()
        } else {
            self.search.clone()
        }
    }

    pub fn active_section(&self) -> Section {
        self.active_section
    }

    fn set(
        &mut self,
        key: SettingKey,
        value: SettingValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The sidebar is this window's (#2372).
        match (
            key,
            value,
            crate::ui::workspace_of(window.window_handle(), cx),
        ) {
            (SettingKey::ShowSidebar, SettingValue::Bool(shown), Some(workspace)) => {
                workspace.update(cx, |ws, cx| ws.set_sidebar(shown, cx))
            }
            (key, value, _) => AppState::update_settings(cx, |s| *s = s.with(key, value)),
        }
        cx.notify();
    }

    /// Focuses the filter with its text selected, as the WebView's Ctrl+F
    /// does inside the dialog (`1e4fe6791`).
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.section_search(cx);
        let len = search.read(cx).value().len();
        search.update(cx, |st, cx| {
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
                this.update(cx, |v, cx| {
                    v.line_consumed = true;
                    v.record_line_key(&keystroke, cx);
                });
                let this = this.downgrade();
                cx.defer(move |cx| {
                    this.update(cx, |v, _| v.line_consumed = false).ok();
                });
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
            let (text, color) = if recording {
                ("Press keys\u{2026}".to_string(), tk.c(|t| t.accent))
            } else if binding.is_empty() {
                ("unbound".to_string(), tk.c(|t| t.text_tertiary))
            } else {
                let suffix = if is_default { " (default)" } else { "" };
                let text = format!("{}{suffix}", line_binding_label(&binding));
                (text, tk.c(|t| t.text_primary))
            };
            let hover = tk.c(|t| t.control_fill_secondary.over(t.background));
            let record_id = SharedString::from(format!("terminal-shortcut-{id}"));
            let record = control_box(div().id(record_id), recording, tk)
                .test_support()
                .w(tk.px(160.))
                .flex_none()
                .px(tk.px(8.))
                .py(tk.px(3.))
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
                    .rounded(tk.radius(RADIUS_SM))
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
        state: ReportTokenState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.report_token_state = state;
        let placeholder = if state == ReportTokenState::Configured {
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
        let save = (AppState::get(cx).report_token_save)(draft);
        self.run_report_token_op(save, true, window, cx);
    }

    fn clear_report_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.report_token_busy || self.report_token_state != ReportTokenState::Configured {
            return;
        }
        self.report_token_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        let clear = (AppState::get(cx).report_token_clear)();
        self.run_report_token_op(clear, false, window, cx);
    }

    /// Runs a change to the stored token, then shows the state it left or
    /// its error. A save `takes_draft` once it succeeds; a failed one keeps
    /// it for a retry.
    fn run_report_token_op(
        &mut self,
        op: LocalBoxFuture<'static, Result<(), String>>,
        takes_draft: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.report_token_busy = true;
        self.report_token_error = None;
        cx.notify();
        let probe = AppState::get(cx).report_token.clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match op.await {
                Ok(()) => Ok(probe().await),
                Err(error) => Err(error),
            };
            this.update_in(cx, |this, window, cx| {
                this.report_token_busy = false;
                match outcome {
                    Ok(state) => {
                        if takes_draft {
                            this.report_token_input
                                .update(cx, |st, cx| st.set_value("", window, cx));
                        }
                        this.set_report_token_state(state, window, cx);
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
        let configured = self.report_token_state == ReportTokenState::Configured;
        let status = match self.report_token_state {
            ReportTokenState::Configured => {
                "A token is saved. Text-only reports are created by your GitHub account."
            }
            ReportTokenState::Unavailable => {
                "OS credential storage is unavailable or locked, so reports are sent anonymously."
            }
            ReportTokenState::Absent => {
                "No token saved. Reports are sent anonymously through the Tauri Explorer report service."
            }
        };
        let input = &self.report_token_input;
        let has_draft = !input.read(cx).value().trim().is_empty();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let save_label = if configured { "Replace" } else { "Save" };
        let field_id = "setting-github-report-token-input";
        let field = input_box(field_id, input, 13., tk, window, cx)
            .flex_1()
            .min_w_0()
            .px(tk.px(10.))
            .when(!focused, |d| {
                d.border_color(tk.c(|t| t.surface_stroke.over(t.background)))
            });
        let can_save = !self.report_token_busy && has_draft;
        let can_remove = !self.report_token_busy && configured;
        let button = |id: &'static str, label: &'static str, enabled: bool| {
            text_button(id, label, tk)
                .test_support()
                .font_weight(FontWeight::NORMAL)
                .when(!enabled, |d| d.opacity(0.5).cursor_default())
        };
        let save_btn = button("setting-github-report-token-save", save_label, can_save)
            .when(can_save, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.save_report_token(window, cx)))
            });
        let remove_btn = button("setting-github-report-token-remove", "Remove", can_remove)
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
        if std::mem::take(&mut self.line_consumed) {
            cx.stop_propagation();
            return;
        }
        if self.shows_shortcuts() && self.shortcuts.update(cx, |v, cx| v.take_key(e, window, cx)) {
            cx.stop_propagation();
            return;
        }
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
        let own = (key == SettingKey::ShowSidebar)
            .then(|| crate::ui::workspace_of(window.window_handle(), cx))
            .flatten();
        let value = match own {
            Some(workspace) => workspace.read(cx).effective_settings(cx).get(key),
            None => AppState::get(cx).settings.get(key),
        };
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
            (Control::AppIcon, _) => render_app_icons(tk, window, cx),
            (Control::Slider { .. }, SettingValue::Number(_)) => {
                let slider = self.sliders.iter().find(|(k, _)| *k == key);
                div()
                    .id(SharedString::from(format!("setting-slider-{id}")))
                    .test_support()
                    // `.range-input`: 140px wide.
                    .w(tk.px(140.))
                    .flex_none()
                    .children(slider.map(|(_, state)| state.clone()))
                    .into_any_element()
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
                    let step_id = SharedString::from(format!("setting-{dir}-{id}"));
                    control_box(div().id(step_id), false, tk)
                        .test_support()
                        .size(tk.px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(tk.c(|t| t.text_secondary))
                        .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                        .when(!enabled, |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set(key, SettingValue::Number(n + delta as f64), window, cx)
                        }))
                        .child(Icon::new(glyph).with_size(tk.px(14.)))
                };
                let value_id = SharedString::from(format!("setting-value-{id}"));
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(tk.px(4.))
                    .child(stepper("dec", IconName::Minus, n > min as f64, -step, cx))
                    .child(
                        control_box(div().id(value_id), false, tk)
                            .test_support()
                            .w(tk.px(60.))
                            .py(tk.px(4.))
                            .px(tk.px(8.))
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

    /// `row`'s description with the value its control does not show.
    fn description(&self, row: &SettingRow, cx: &App) -> String {
        let state = AppState::get(cx);
        let s = &state.settings;
        let shortcut = row.shortcut.and_then(|id| {
            crate::domain::keybindings::effective(&state.store.keybindings, id)
                .map(|keys| crate::domain::commands::display_shortcut(&keys))
        });
        let text = crate::domain::settings::shown_description(row, shortcut.as_deref());
        let current = |name: &str| format!("current: \u{201c}{name}\u{201d}");
        let note = match row.key {
            // A WebView theme this shell does not offer by name still draws
            // as the light or dark set its scheme matches.
            SettingKey::Theme if !self.options_for(row, cx).iter().any(|(v, _)| *v == s.theme) => {
                current(&state.themes.resolve(&s.theme, false).name)
            }
            // A user layout (from the layouts folder) is chosen by Switch
            // Layout...; the row names it, and says why a broken one falls
            // back (`LayoutThemeSetting.svelte`).
            SettingKey::Layout if !LAYOUT_OPTIONS.iter().any(|(v, _)| *v == s.layout_theme) => {
                match state.layouts.fallback_reason(&s.layout_theme) {
                    Some(why) => format!("Using Default: {why}."),
                    None => current(&state.layouts.resolve(&s.layout_theme).name),
                }
            }
            SettingKey::BackgroundOpacity => format!("{}%", s.background_opacity),
            SettingKey::WallpaperBlur => format!("{}px", s.background_blur),
            SettingKey::PreviewFontSize => format!("{}px", s.preview_font_size),
            SettingKey::Translucency => {
                if AppState::get(cx).window_os.is_mac() {
                    return format!("{text} (applies to new windows)");
                }
                return text;
            }
            SettingKey::TranslucencyOpacity => {
                let pct = s.translucency_opacity;
                return text.replace("(lower", &format!("({pct}%, lower"));
            }
            _ => return text,
        };
        format!("{text} ({note})")
    }

    fn render_row(
        &self,
        row: &SettingRow,
        last: bool,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let description = self.description(row, cx);
        let id = row.id();
        let row_id = SharedString::from(format!("setting-{id}"));
        let info = match row.control {
            Control::LineShortcuts => Some(self.render_line_shortcuts(tk, cx)),
            Control::ReportToken => Some(self.render_report_token(tk, window, cx)),
            _ => None,
        };
        if info.is_some() {
            return setting_row_with(row_id, row.label, description, last, tk, info)
                .test_support()
                .into_any_element();
        }
        // The control at its own width (`SettingRow`'s children: no column of
        // their own), at the row's right end.
        let control = div()
            .id(SharedString::from(format!("setting-control-{id}")))
            .test_support()
            .flex_none()
            .flex()
            .child(self.render_control(row, tk, window, cx));
        // `.layout-theme-setting`: the control, then its actions under it,
        // right-aligned.
        let control = if row.key == SettingKey::Layout {
            control
                .flex_col()
                .items_end()
                .gap(tk.px(6.))
                .child(self.render_layout_actions(tk, cx))
        } else {
            control.items_center().justify_end()
        };
        setting_row(row_id, row.label, description, last, tk)
            .test_support()
            .child(control)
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
                    .gtk_tooltip("Open the layouts folder")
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
        show_heading: bool,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let heading = show_heading.then(|| {
            div()
                .w_full()
                .mb(tk.px(10.))
                .text_size(tk.text_px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tk.c(|t| t.text_primary))
                .child(section.label().test_text(section.label()))
        });
        let body: Vec<AnyElement> = match section {
            Section::Ai => vec![self.language_models.clone().into_any_element()],
            Section::Shortcuts => vec![self.shortcuts.clone().into_any_element()],
            Section::Plugins => vec![self.plugins.clone().into_any_element()],
            _ => {
                // Partition rows into consecutive `SettingsGroup` cards (#2271).
                let mut groups: Vec<(Option<&'static str>, Vec<&'static SettingRow>)> = Vec::new();
                for &r in rows {
                    if let Some((last_group, list)) = groups.last_mut() {
                        if *last_group == r.group {
                            list.push(r);
                            continue;
                        }
                    }
                    groups.push((r.group, vec![r]));
                }
                groups
                    .into_iter()
                    .enumerate()
                    .map(|(gi, (title, group_rows))| {
                        let count = group_rows.len();
                        let card_rows: Vec<AnyElement> = group_rows
                            .into_iter()
                            .enumerate()
                            .map(|(ri, r)| self.render_row(r, ri + 1 == count, tk, window, cx))
                            .collect();
                        let title_el = title.filter(|t| !t.is_empty()).map(|t| {
                            div()
                                .mb(tk.px(8.))
                                .text_size(tk.text_px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(t.test_text(t))
                        });
                        div()
                            .w_full()
                            .when(gi > 0, |d| d.mt(tk.px(18.)))
                            .flex()
                            .flex_col()
                            .children(title_el)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .border_1()
                                    .border_color(tk.c(|t| t.divider.over(t.background)))
                                    .rounded(tk.radius(12.))
                                    .bg(tk.c(|t| t.control_fill_tertiary.over(t.background)))
                                    .children(card_rows),
                            )
                            .into_any_element()
                    })
                    .collect()
            }
        };
        div()
            .id(SharedString::from(format!(
                "settings-section-{}",
                section.id()
            )))
            .test_support()
            .w_full()
            .when(section.fills(), |d| d.flex_1())
            .when(section == Section::Shortcuts, |d| d.min_h_0())
            .flex()
            .flex_col()
            .items_start()
            .children(heading)
            .children(body)
            .into_any_element()
    }
}

/// The colored 16px sidebar icon for each Settings section (`SettingsSidebar.svelte`, #2271).
fn section_sidebar_icon(section: Section, tk: &Tokens) -> AnyElement {
    let (color, path) = match section {
        Section::Ai => (
            "#c678b8",
            "M8 2l1.3 3.7L13 7 9.3 8.3 8 12 6.7 8.3 3 7l3.7-1.3zM12.5 11v3M11 12.5h3",
        ),
        Section::Appearance => (
            "#e08345",
            "M2.5 13.5c2.2 0 3.7-.6 3.7-2.6a1.85 1.85 0 0 0-3.7 0c0 1.5-.8 2.1-.8 2.1zM6 9.5l6.8-7.3 1 .9L7 10.2",
        ),
        Section::NavBar => ("#3b9fc4", "M2 3.5h12v9H2zM10.5 8h-5M7.5 6l-2 2 2 2"),
        Section::Behavior => (
            "#5fa855",
            "M2 5h6M11 5h3M2 11h3M8 11h6M9.5 3.5v3M6.5 9.5v3",
        ),
        Section::Terminal => ("#2aa58c", "M2 3h12v10H2zM4.5 6l2 2-2 2M8.5 10H11"),
        Section::Experimental => (
            "#c9a227",
            "M6 2h4M6.7 2v4.3L3.2 13.5h9.6L9.3 6.3V2M5 10.5h6",
        ),
        Section::IssueReports => ("#dc6464", "M3.5 14V2.5h8L10.2 5.5l1.3 3h-8"),
        Section::Plugins => (
            "#8f7fd6",
            "M6 2v3.5M10 2v3.5M4 5.5h8v2a4 4 0 0 1-8 0zM8 11.5V14",
        ),
        Section::Shortcuts => (
            "#7d8ba0",
            "M2 4.5h12v7H2zM4.5 7h.01M7 7h.01M9.5 7h.01M11.7 7h.01M5.5 9.3h5",
        ),
    };
    let art = crate::ui::icons::Artwork::Markup {
        key: format!("settings-nav-icon:{}", section.id()),
        svg: format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="{path}" stroke="{color}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        ),
    };
    crate::ui::icons::artwork_image(art, f32::from(tk.px(16.))).into_any_element()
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
        .gap(tk.px(20.))
        .justify_between()
        .px(tk.px(16.))
        .py(tk.px(11.))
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
                        .text_size(tk.text_px(13.))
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

/// The App Icon row's pictures, the chosen one ringed in the accent.
fn render_app_icons(tk: &Tokens, window: &Window, cx: &mut Context<SettingsView>) -> AnyElement {
    let side = tk.px(40.);
    let device = (f32::from(side) * window.scale_factor()).round() as u32;
    let chosen = crate::ui::app_icon::chosen(cx);
    div()
        .flex()
        .flex_none()
        .gap(tk.px(8.))
        .children(AppIcon::ALL.map(|icon| {
            let on = icon == chosen;
            let accent = tk.c(|t| t.accent);
            let hover = tk.c(|t| t.control_fill_secondary);
            let picture = Image::from_bytes(
                ImageFormat::Png,
                crate::model::app_icon::png(icon, device).to_vec(),
            );
            div()
                .id(SharedString::from(format!(
                    "setting-app-icon-{}",
                    icon.id()
                )))
                .test_support()
                .aria_label(icon.label())
                .flex()
                .flex_col()
                .items_center()
                .gap(tk.px(4.))
                .w(tk.px(68.))
                .py(tk.px(6.))
                .rounded(tk.radius(RADIUS_SM))
                .border_1()
                .border_color(if on { accent } else { transparent_black() })
                .cursor_pointer()
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let value = SettingValue::Choice(icon.id().into());
                    this.set(SettingKey::AppIcon, value, window, cx)
                }))
                .child(img(std::sync::Arc::new(picture)).flex_none().size(side))
                .child(
                    div()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| if on { t.text_primary } else { t.text_secondary }))
                        .child(icon.label().test_text(icon.label())),
                )
        }))
        .into_any_element()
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
        .rounded(tk.radius(RADIUS_SM))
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
                    .rounded(tk.radius(RADIUS_SM))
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
                                .rounded(tk.radius(4.))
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

/// The palette's, small enough for its rows.
pub(crate) fn small_switch(id: SharedString, on: bool, tk: &Tokens) -> Stateful<Div> {
    // With no setting's row round it, the track's edge must show by itself.
    switch_edged(id, on, (28., 16., 10.), tk.t.text_tertiary, tk)
}

/// A switch `(width, height, knob)` in design px, its knob 3px in from
/// the edge (2px inside the 1px border), travelling the rest.
fn switch(id: SharedString, on: bool, size: (f32, f32, f32), tk: &Tokens) -> Stateful<Div> {
    switch_edged(id, on, size, toggle_colors(false, &tk.t).1, tk)
}

/// [`switch`], its track edged in `off_stroke` while off.
fn switch_edged(
    id: SharedString,
    on: bool,
    (w, h, k): (f32, f32, f32),
    off_stroke: crate::domain::theme::Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    let knob = SharedString::from(format!("{id}-knob"));
    let (off_fill, ..) = toggle_colors(false, &tk.t);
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
            div()
                .absolute()
                .inset_0()
                .rounded(tk.radius(h / 2.))
                .border_1(),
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
        let row_ctx = RowContext {
            is_mac: state.window_os.is_mac(),
            translucency_available: state.platform_material.is_some(),
            translucency_on: state.settings.translucency,
            has_wallpaper: !state.settings.background_image.is_empty(),
            plugin_terms: crate::ui::plugins::settings_terms(),
        };
        let mut matched = visible_sections_for(&self.query, row_ctx);
        let searching = !self.query.trim().is_empty();
        // An installed plugin's words are not among the sections' own.
        let in_plugins = searching && self.plugins.read(cx).has_results(cx);
        if in_plugins && !matched.iter().any(|(s, _)| *s == Section::Plugins) {
            let last = matched.iter().position(|(s, _)| *s == Section::Shortcuts);
            matched.insert(
                last.unwrap_or(matched.len()),
                (Section::Plugins, Vec::new()),
            );
        }
        let error = state.settings_error.clone();

        // `.settings-dialog`: 900x710px capped at 90vw x 85vh; narrow below 640px (#2271).
        let vp = window.viewport_size();
        let card_w = (f32::from(vp.width) * 0.90 / tk.scale).min(900.0);
        let card_h = (f32::from(vp.height) * 0.85 / tk.scale).min(HEIGHT);
        let narrow = card_w <= 640.0;

        let shown_sections: Vec<(Section, Vec<&'static SettingRow>)> = if searching {
            // The shortcuts have a search of their own; the sidebar leads there.
            matched
                .iter()
                .filter(|(s, _)| match s {
                    Section::Shortcuts => false,
                    Section::Plugins => in_plugins,
                    _ => true,
                })
                .cloned()
                .collect()
        } else {
            matched
                .iter()
                .filter(|(s, _)| *s == self.active_section)
                .cloned()
                .collect()
        };
        let n = shown_sections.len();
        let empty = searching && n == 0;
        let reset_all = !searching && self.active_section == Section::Appearance;
        let pad_x = if narrow { 16.0 } else { 24.0 };
        // The shortcut list scrolls itself.
        let shortcuts = self.shows_shortcuts();
        let sections_body: Vec<Div> = shown_sections
            .iter()
            .enumerate()
            .map(|(i, (section, rows))| {
                div()
                    .w_full()
                    .when(section.fills() && !searching, |d| {
                        d.flex_1().flex().flex_col()
                    })
                    .when(shortcuts, |d| d.min_h(tk.px(SHORTCUTS_MIN)))
                    .when(*section != Section::Ai || searching, |d| d.pb(tk.px(24.)))
                    .when(i + 1 < n, |d| d.mb(tk.px(8.)))
                    .child(self.render_section(*section, rows, searching, &tk, window, cx))
            })
            .collect();

        let body = div()
            .id("settings-body")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .pt(tk.px(4.))
            .pl(tk.px(pad_x))
            // Room for the scrollbar whether it shows or not, so the rows
            // stay put from one section to the next (#2373).
            .pr(tk.px(if shortcuts {
                pad_x
            } else {
                pad_x + tk.scrollbar().gutter
            }))
            .children(sections_body)
            .when(reset_all, |d| {
                d.child(div().pb(tk.px(24.)).flex().child(
                    link_button("settings-reset-all", "Reset All Settings", &tk).on_click(
                        cx.listener(|this, _, window, cx| this.confirm_reset_all(window, cx)),
                    ),
                ))
            })
            .when(empty, |d| {
                let msg = if !matched.is_empty() {
                    "No settings match here. The sidebar lists where else to look."
                } else {
                    "No settings match"
                };
                d.child(
                    div()
                        .my(tk.px(24.))
                        .text_center()
                        .text_size(tk.text_px(13.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(msg.test_text(msg)),
                )
            });

        let page = self.plugins.read(cx).shown_page().map(str::to_string);
        let mut links: Vec<AnyElement> = Vec::new();
        for (section, _) in &matched {
            let section = *section;
            let open = !searching && self.active_section == section;
            let on_plugin = section == Section::Plugins && page.is_some();
            let id = SharedString::from(format!("settings-nav-{}", section.id()));
            let icon = (!narrow).then(|| section_sidebar_icon(section, &tk));
            links.push(
                sidebar_link(id, section.label(), icon, open && !on_plugin, narrow, &tk)
                    .test_support()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_section(section, window, cx)
                    }))
                    .into_any_element(),
            );
            if open && section == Section::Plugins {
                links.push(self.render_plugin_links(page.as_deref(), narrow, &tk, cx));
            }
        }

        let sidebar = dialog_sidebar("settings-sidebar", narrow, &tk)
            .test_support()
            .child(TextField::new("settings-filter", Field::SettingsSearch, &self.search).w_full())
            .child(
                div()
                    .id("settings-nav")
                    .test_support()
                    .flex()
                    .gap(tk.px(2.))
                    .overflow_y_scroll()
                    .when(!narrow, |d| d.flex_1().min_h_0().flex_col())
                    .when(narrow, |d| d.flex_wrap().max_h(tk.px(62.)))
                    .children(links),
            );

        let ai_shown = shown_sections.iter().any(|(s, _)| *s == Section::Ai);
        let lm = self.language_models.read(cx);
        let save_bar = (ai_shown && lm.dirty()).then(|| {
            let saving = lm.is_saving();
            let conflict = lm.has_conflict();
            let can_save = !saving && !conflict;
            let save_label = if saving { "Saving\u{2026}" } else { "Save" };
            let divider = tk.c(|t| t.divider.over(t.background));
            let bar_bg = tk.c(|t| t.text_primary.mix(t.background, 8.0));
            let lm_entity = self.language_models.clone();
            let lm_save = lm_entity.clone();
            div()
                .id("lm-save-bar")
                .test_support()
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .pl(tk.px(pad_x))
                .pr(tk.px(16.))
                .py(tk.px(10.))
                .border_t_1()
                .border_color(divider)
                .bg(bar_bg)
                .rounded_br(card_corner(&tk))
                .when(narrow, |d| d.rounded_bl(card_corner(&tk)))
                .child(
                    div()
                        .flex_none()
                        .size(tk.px(7.))
                        .rounded_full()
                        .bg(tk.c(|t| t.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(tk.text_px(13.))
                        .text_color(tk.c(|t| t.text_primary))
                        .child("Unsaved changes".test_text("Unsaved changes")),
                )
                .child(
                    text_button("lm-reload", "Discard", &tk)
                        .test_support()
                        .when(saving, |d| d.opacity(0.5))
                        .when(!saving, |d| {
                            d.on_click(move |_, w, cx| {
                                lm_entity.update(cx, |v, cx| v.discard(w, cx));
                            })
                        }),
                )
                .child(
                    text_button("lm-save", save_label, &tk)
                        .test_support()
                        .bg(tk.c(|t| t.accent))
                        .border_color(tk.c(|t| t.accent))
                        .text_color(tk.c(|t| t.text_on_accent))
                        .when(!can_save, |d| d.opacity(0.5))
                        .when(can_save, |d| {
                            d.on_click(move |_, w, cx| {
                                lm_save.update(cx, |v, cx| v.save(w, cx));
                            })
                        }),
                )
        });

        let main = div()
            .id("settings-main")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("settings-header")
                    .test_support()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .when(!narrow, |d| {
                        d.pt(tk.px(14.)).pr(tk.px(14.)).pb(tk.px(8.)).pl(tk.px(24.))
                    })
                    .when(narrow, |d| {
                        d.pt(tk.px(10.)).pr(tk.px(10.)).pb(tk.px(6.)).pl(tk.px(16.))
                    })
                    // The sidebar names the open section; only a search needs a title.
                    .when(searching, |d| {
                        d.justify_between().child(
                            dialog_title("Search results", &tk).font_weight(FontWeight::SEMIBOLD),
                        )
                    })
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
            )
            .children(save_bar);

        backdrop("settings-backdrop", cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            crate::ui::motion::reveal(
                card("settings", card_w, crate::ui::modal::Card::Settings, &tk)
                    .h(tk.px(card_h))
                    .max_h(tk.px(card_h))
                    .overflow_hidden()
                    .test_support()
                    .track_focus(&self.focus)
                    .capture_key_down(cx.listener(Self::key))
                    .on_action(cx.listener(Self::on_run))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .when(narrow, |d| d.flex_col())
                            .child(sidebar)
                            .child(main),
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
