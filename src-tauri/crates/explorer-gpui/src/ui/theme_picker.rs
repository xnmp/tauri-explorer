//! "Switch Theme..." and "Switch Layout..." (`ThemePicker.svelte`, #251,
//! #164, #585, layouts #1306): the colour themes or the layouts in their
//! catalog with a filter; moving the selection previews the choice live,
//! Enter (or a click) commits it to `settings.json`, Escape (or a click
//! outside) restores the saved one.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme_picker::{Choice, ThemeList};
use crate::ui::app_state::AppState;
use crate::ui::field::{prompt_placeholder, Prompt, NORMAL_LINE};
use crate::ui::theme::{self, hsla, Tokens};

pub enum ThemePickerEvent {
    Closed,
}

/// `.search-prefix`: the palette emoji before the query (the layout picker
/// shares the component, so it shows it too).
pub const PREFIX: &str = "\u{1f3a8}";

/// What the picker chooses (`ThemePicker.svelte`'s `kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Color,
    Layout,
}

impl EventEmitter<ThemePickerEvent> for ThemePicker {}

pub struct ThemePicker {
    pub input: Entity<InputState>,
    kind: Kind,
    list: ThemeList,
    scroll: ScrollHandle,
    scroll_pending: bool,
    closed: bool,
    _sub: Subscription,
}

impl ThemePicker {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_kind(Kind::Color, window, cx)
    }

    pub fn with_kind(kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::get(cx);
        let (choices, saved, title): (Vec<Choice>, String, &str) = match kind {
            Kind::Color => (
                state
                    .themes
                    .themes()
                    .iter()
                    .map(|t| Choice {
                        id: t.id.clone(),
                        name: t.name.clone(),
                        description: t.description.clone(),
                    })
                    .collect(),
                state
                    .themes
                    .resolve(&state.settings.theme, theme::system_dark(window))
                    .id
                    .clone(),
                "Select Color Theme",
            ),
            Kind::Layout => (
                state
                    .layouts
                    .layouts()
                    .iter()
                    .map(|l| Choice {
                        id: l.id.clone(),
                        name: l.name.clone(),
                        description: l.description.clone(),
                    })
                    .collect(),
                state
                    .layouts
                    .resolve(&state.settings.layout_theme)
                    .id
                    .clone(),
                "Select Layout",
            ),
        };
        let placeholder =
            format!("{title} (\u{2191}\u{2193} preview, Enter to apply, Esc to revert)");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.list.set_query(&q);
                    this.preview(window, cx);
                }
                InputEvent::PressEnter { .. } => this.commit(window, cx),
                _ => {}
            },
        );
        let list = ThemeList::new(choices, &saved);
        let scroll = ScrollHandle::new();
        if let Some(i) = list.selected_index() {
            scroll.scroll_to_item(i);
        }
        Self {
            input,
            kind,
            list,
            scroll,
            scroll_pending: true,
            closed: false,
            _sub: sub,
        }
    }

    /// The rows shown, in order (tests).
    pub fn names(&self) -> Vec<String> {
        self.list.visible().iter().map(|c| c.name.clone()).collect()
    }

    pub fn selected_id(&self) -> Option<String> {
        self.list.selected().map(|c| c.id.clone())
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            match self.kind {
                Kind::Color => theme::preview(&id, window, cx),
                Kind::Layout => crate::ui::layout::preview(Some(id), cx),
            }
            window.refresh();
        }
        if let Some(i) = self.list.selected_index() {
            self.scroll.scroll_to_item(i);
        }
        cx.notify();
    }

    /// Enter or a click: saves the highlighted theme.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            match self.kind {
                Kind::Color => AppState::update_settings(cx, |s| s.theme = id.clone()),
                Kind::Layout => AppState::update_settings(cx, |s| s.layout_theme = id.clone()),
            }
            self.close(window, cx);
        }
    }

    /// Escape or a click outside: the saved theme draws again.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        // Every close path re-applies the saved theme: after a commit that
        // is the new one, so a commit is never reverted (#251, #164).
        match self.kind {
            Kind::Color => {
                let settings = AppState::get(cx).settings.clone();
                theme::apply_settings(&settings, window, cx);
            }
            Kind::Layout => crate::ui::layout::preview(None, cx),
        }
        window.refresh();
        cx.emit(ThemePickerEvent::Closed);
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "down" => self.list.step(true),
            "up" => self.list.step(false),
            "pagedown" => self.list.page(true),
            "pageup" => self.list.page(false),
            _ => return,
        }
        cx.stop_propagation();
        if !self.closed {
            self.preview(window, cx);
        }
    }
}

impl Render for ThemePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.scroll_pending {
            self.scroll_pending = false;
            if let Some(i) = self.list.selected_index() {
                self.scroll.scroll_to_item(i);
            }
        }
        let tk = Tokens::get(cx);
        prompt_placeholder(&self.input, Prompt::ThemePicker, &tk, cx);
        let catalog = AppState::get(cx).themes.clone();
        // `.theme-picker-overlay { padding-top: 15vh }` and the card's
        // `max-width: 90vw`: viewport units the WebView's zoom scales too
        // (`domain::dialog::webkit_vh`, `PX2-N17`: y210 of 1000 at 140%).
        let viewport = window.viewport_size();
        let webkit = |len: Pixels, share: f32| {
            px(crate::domain::dialog::webkit_vh(
                f32::from(len),
                share,
                0.,
                tk.scale,
                false,
            ))
        };
        let top = webkit(viewport.height, 15.);
        let max_w = webkit(viewport.width, 90.);
        let original = self.list.original().to_string();
        let selected = self.list.selected_index();
        let rows: Vec<AnyElement> = self
            .list
            .visible()
            .iter()
            .enumerate()
            .map(|(i, choice)| {
                let is_selected = Some(i) == selected;
                let swatch = (self.kind == Kind::Color).then(|| {
                    let def = catalog.resolve(&choice.id, false);
                    catalog.tokens(&def.id, false)
                });
                let id = choice.id.clone();
                let name = choice.name.clone();
                let row_id = if is_selected {
                    ElementId::Name("theme-option-selected".into())
                } else {
                    ElementId::NamedInteger("theme-option".into(), i as u64)
                };
                let on_accent = tk.c(|t| t.text_on_accent);
                let desc_color = if is_selected {
                    on_accent.opacity(0.8)
                } else {
                    tk.c(|t| t.text_tertiary)
                };
                div()
                    .id(row_id)
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(tk.px(12.))
                    .px(tk.px(12.))
                    .py(tk.px(10.))
                    .rounded(tk.px(8.))
                    .cursor_pointer()
                    .when(is_selected, |d| {
                        d.bg(tk.c(|t| t.accent)).text_color(on_accent)
                    })
                    .when(!is_selected, |d| {
                        d.text_color(tk.c(|t| t.text_primary))
                            .hover(|s| s.bg(tk.c(|t| t.hover)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(i) = this.list.visible().iter().position(|c| c.id == id) {
                            this.list.hover(i);
                        }
                        this.commit(window, cx);
                    }))
                    // The swatch: the theme's accent ringed by its divider
                    // (layouts have none).
                    .children(swatch.map(|t| {
                        div()
                            .flex_none()
                            .size(tk.px(20.))
                            .rounded_full()
                            .bg(hsla(t.accent))
                            .border_1()
                            .border_color(hsla(t.divider.over(t.background)))
                    }))
                    // `.theme-info { gap: 2px }`.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(tk.px(2.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(tk.px(6.))
                                    .text_size(tk.px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name.clone().test_text(name))
                                    .when(choice.id == original, |d| {
                                        d.child(
                                            div()
                                                .px(tk.px(6.))
                                                .py(tk.px(2.))
                                                .rounded(tk.px(4.))
                                                .text_size(tk.px(10.))
                                                .bg(if is_selected {
                                                    white().opacity(0.2)
                                                } else {
                                                    tk.c(|t| t.hover)
                                                })
                                                .text_color(if is_selected {
                                                    on_accent
                                                } else {
                                                    tk.c(|t| t.text_tertiary)
                                                })
                                                .child("CURRENT".test_text("current")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(tk.px(12.))
                                    .text_color(desc_color)
                                    .child(choice.description.clone()),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .id("theme-picker-backdrop")
            .test_support()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(top)
            .bg(black().opacity(0.4))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.cancel(window, cx)),
            )
            .child(
                div()
                    .id("theme-picker")
                    .test_support()
                    .w(tk.px(600.))
                    .max_w(max_w)
                    .flex()
                    .flex_col()
                    .rounded(tk.px(16.))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::key))
                    // `.search-container` (`ThemePicker.svelte:169-187`,
                    // `:251-272`): the palette emoji (`.search-prefix`,
                    // 18px on the page's 1.5 line), 8px, then the 14px
                    // input on a CSS `normal` line (`PX2-N17`).
                    .child(
                        div()
                            .id("theme-picker-header")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .p(tk.px(16.))
                            .border_b_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            .child(
                                div()
                                    .id("theme-picker-prefix")
                                    .test_support()
                                    .flex_none()
                                    .text_size(tk.px(18.))
                                    .child(PREFIX.test_text(PREFIX)),
                            )
                            .child(
                                div()
                                    .id("theme-picker-input")
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Styled::h(
                                        Input::new(&self.input)
                                            .appearance(false)
                                            .text_size(tk.px(14.))
                                            .px(px(0.))
                                            .py(px(0.)),
                                        tk.px(14. * NORMAL_LINE),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("theme-picker-list")
                            .test_support()
                            .max_h(tk.px(400.))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .p(tk.px(8.))
                            .children(rows)
                            .when(empty, |d| {
                                d.child(
                                    div()
                                        .id("theme-picker-empty")
                                        .test_support()
                                        .p(tk.px(16.))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                        .child(
                                            "No themes match your filter"
                                                .test_text("No themes match your filter"),
                                        ),
                                )
                            }),
                    ),
            )
    }
}
