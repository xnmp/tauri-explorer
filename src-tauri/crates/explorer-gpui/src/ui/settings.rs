//! The Settings dialog (`SettingsDialog.svelte`): a filter field, sections
//! of rows whose controls write straight to the shared settings, and a link
//! to the Keyboard Shortcuts editor. Rows and search are
//! `domain/settings.rs`; the window applies each change
//! (`WorkspaceView::settings_changed`).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::settings::{
    visible_sections, Control, Section, SettingKey, SettingRow, SettingValue, THEME_OPTIONS,
};
use crate::domain::theme::theme_is_dark;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

/// What a dialog asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogEvent {
    Close,
    /// Open the Keyboard Shortcuts editor in its place.
    OpenKeybindings,
}

/// The dimmed full-window layer every dialog sits on; a click on it closes.
pub(crate) fn backdrop<V: 'static>(
    id: &'static str,
    tk: &Tokens,
    cx: &mut Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .flex()
        .justify_center()
        .items_start()
        .pt(tk.px(56.))
        .bg(black().opacity(0.25))
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| close(this, cx)),
        )
}

/// The dialog card: stops clicks from reaching the backdrop.
pub(crate) fn card(id: &'static str, width: f32, tk: &Tokens) -> Stateful<Div> {
    div()
        .id(id)
        .test_support()
        .w(tk.px(width))
        .max_w(relative(0.95))
        .max_h(relative(0.85))
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(tk.c(|t| t.acrylic.over(t.background)))
        .border_1()
        .border_color(tk.c(|t| t.divider))
        .shadow_xl()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A small text button.
pub(crate) fn text_button(id: impl Into<ElementId>, label: impl Into<SharedString>, tk: &Tokens) -> Stateful<Div> {
    let hover = tk.c(|t| t.hover);
    let label: SharedString = label.into();
    div()
        .id(id)
        .test_support()
        .flex_none()
        .px(tk.px(10.))
        .py(tk.px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(tk.c(|t| t.control_stroke))
        .bg(tk.c(|t| t.card.over(t.background)))
        .text_size(tk.px(12.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.clone().test_text(label))
}

/// The dialog header: title, optional extra controls, and a close button.
pub(crate) fn header(
    title: &'static str,
    close_id: &'static str,
    tk: &Tokens,
    extra: impl IntoElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(tk.px(8.))
        .px(tk.px(16.))
        .py(tk.px(12.))
        .border_b_1()
        .border_color(tk.c(|t| t.divider))
        .child(
            div()
                .flex_none()
                .text_size(tk.px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.test_text(title)),
        )
        .child(div().flex_1().min_w_0().child(extra))
        .child(text_button(close_id, "\u{2715}", tk).on_click(on_close))
}

pub struct SettingsView {
    focus: FocusHandle,
    search: Entity<InputState>,
    query: String,
    _sub: Subscription,
}

impl EventEmitter<DialogEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Width of the control column, so every row's control lines up.
const CONTROL_WIDTH: f32 = 230.;

impl SettingsView {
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
        Self {
            focus: cx.focus_handle(),
            search,
            query: String::new(),
            _sub: sub,
        }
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

    fn set(&mut self, key: SettingKey, value: SettingValue, cx: &mut Context<Self>) {
        AppState::update_settings(cx, |s| *s = s.with(key, value));
        cx.notify();
    }

    /// Escape clears the filter first, then closes (`SettingsDialog.svelte`).
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key != "escape" {
            return;
        }
        cx.stop_propagation();
        if self.query.is_empty() {
            cx.emit(DialogEvent::Close);
        } else {
            self.set_query("", window, cx);
        }
    }

    fn render_control(&self, row: &SettingRow, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let key = row.key;
        let id = row.id();
        let value = AppState::get(cx).settings.get(key);
        let accent = tk.c(|t| t.accent);
        match (row.control, value) {
            (Control::Toggle, SettingValue::Bool(on)) => div()
                .id(SharedString::from(format!("setting-toggle-{id}")))
                .test_support()
                .w(tk.px(36.))
                .h(tk.px(20.))
                .flex_none()
                .flex()
                .items_center()
                .p(tk.px(2.))
                .rounded_full()
                .cursor_pointer()
                .bg(if on {
                    accent
                } else {
                    tk.c(|t| t.control_stroke.over(t.background))
                })
                .when(on, |d| d.justify_end())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(key, SettingValue::Bool(!on), cx)
                }))
                .child(
                    div()
                        .size(tk.px(16.))
                        .rounded_full()
                        .bg(tk.c(|t| t.text_on_accent)),
                )
                .into_any_element(),
            (Control::Select(options), SettingValue::Choice(current)) => div()
                .flex()
                .flex_none()
                .rounded(px(6.))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke))
                .overflow_hidden()
                .children(options.iter().map(|(value, label)| {
                    let selected = current == *value;
                    let value = value.to_string();
                    div()
                        .id(SharedString::from(format!("setting-opt-{id}-{value}")))
                        .test_support()
                        .px(tk.px(8.))
                        .py(tk.px(3.))
                        .text_size(tk.px(12.))
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(accent).text_color(tk.c(|t| t.text_on_accent))
                        })
                        .when(!selected, |d| d.hover(|s| s.bg(tk.c(|t| t.hover))))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set(key, SettingValue::Choice(value.clone()), cx)
                        }))
                        .child(label.test_text(*label))
                }))
                .into_any_element(),
            (Control::Number { min, max, step }, SettingValue::Number(n)) => {
                let shown = format!("{n}");
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(tk.px(4.))
                    .child(
                        text_button(SharedString::from(format!("setting-dec-{id}")), "\u{2212}", tk)
                            .when(n <= min, |d| d.opacity(0.4))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set(key, SettingValue::Number(n - step), cx)
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("setting-value-{id}")))
                            .test_support()
                            .w(tk.px(40.))
                            .text_center()
                            .text_size(tk.px(13.))
                            .child(shown.clone().test_text(shown)),
                    )
                    .child(
                        text_button(SharedString::from(format!("setting-inc-{id}")), "+", tk)
                            .when(n >= max, |d| d.opacity(0.4))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set(key, SettingValue::Number(n + step), cx)
                            })),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn render_row(&self, row: &SettingRow, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let mut description = row.description.to_string();
        // A WebView theme this shell does not offer by name still draws as
        // the light or dark set its scheme matches.
        if row.key == SettingKey::Theme {
            let theme = AppState::get(cx).settings.theme.clone();
            if !THEME_OPTIONS.iter().any(|(v, _)| *v == theme) {
                let drawn = if theme_is_dark(&theme, false) { "dark" } else { "light" };
                description = format!("{description} (current: \u{201c}{theme}\u{201d}, drawn {drawn})");
            }
        }
        div()
            .id(SharedString::from(format!("setting-{}", row.id())))
            .test_support()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(tk.px(16.))
            .px(tk.px(12.))
            .py(tk.px(8.))
            .rounded(px(6.))
            .hover(|s| s.bg(tk.c(|t| t.hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(tk.px(2.))
                    .child(
                        div()
                            .text_size(tk.px(13.))
                            .child(row.label.test_text(row.label)),
                    )
                    .child(
                        div()
                            .text_size(tk.px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(description),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("setting-control-{}", row.id())))
                    .test_support()
                    .w(tk.px(CONTROL_WIDTH))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(self.render_control(row, tk, cx)),
            )
            .into_any_element()
    }

    fn render_section(
        &self,
        section: Section,
        rows: &[&'static SettingRow],
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = section.label();
        let body: Vec<AnyElement> = if section == Section::Shortcuts {
            vec![div()
                .id("setting-keyboard-shortcuts")
                .test_support()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(tk.px(12.))
                .py(tk.px(8.))
                .child(
                    div()
                        .text_size(tk.px(12.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child("Click on a shortcut to change it"),
                )
                .child(
                    text_button("settings-open-keybindings", "Edit Keyboard Shortcuts", tk)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::OpenKeybindings))),
                )
                .into_any_element()]
        } else {
            rows.iter().map(|r| self.render_row(r, tk, cx)).collect()
        };
        div()
            .id(SharedString::from(format!("settings-section-{}", section.id())))
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(2.))
            .child(
                div()
                    .px(tk.px(12.))
                    .pt(tk.px(12.))
                    .pb(tk.px(4.))
                    .text_size(tk.px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(title.test_text(title)),
            )
            .children(body)
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let sections = visible_sections(&self.query);
        let error = AppState::get(cx).settings_error.clone();
        let body: Vec<AnyElement> = sections
            .iter()
            .map(|(section, rows)| self.render_section(*section, rows, &tk, cx))
            .collect();
        let empty = body.is_empty();
        backdrop("settings-backdrop", &tk, cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            card("settings", 680., &tk)
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key))
                .child(header(
                    "Settings",
                    "settings-close",
                    &tk,
                    div()
                        .flex()
                        .justify_end()
                        .child(div().w(tk.px(260.)).child(Input::new(&self.search).small())),
                    cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)),
                ))
                .children(error.map(|e| {
                    let text = format!("Settings could not be saved: {e}");
                    div()
                        .id("settings-error")
                        .test_support()
                        .px(tk.px(16.))
                        .py(tk.px(6.))
                        .text_size(tk.px(12.))
                        .text_color(tk.c(|t| t.critical))
                        .child(text.clone().test_text(text))
                }))
                .child(
                    div()
                        .id("settings-body")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .px(tk.px(8.))
                        .pb(tk.px(12.))
                        .children(body)
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .p(tk.px(16.))
                                    .text_size(tk.px(13.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child("No settings match".test_text("No settings match")),
                            )
                        }),
                ),
        )
    }
}
