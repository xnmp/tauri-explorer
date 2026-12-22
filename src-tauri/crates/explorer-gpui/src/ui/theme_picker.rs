//! "Switch Theme...", "Switch Icon Theme..." and "Switch Layout..."
//! (`ThemePicker.svelte`, #251, #164, #585, layouts #1306): the colour
//! themes, icon packs or layouts with a filter; moving the selection previews
//! the choice live, Enter (or a click) commits it to `settings.json`, Escape
//! (or a click outside) restores the saved one.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::file_icons::{pack_for, IconPack};
use crate::domain::theme_picker::{Choice, ThemeList};
use crate::ui::app_state::AppState;
use crate::ui::field::{prompt_placeholder, Prompt};
use crate::ui::picker::{
    bare_input, current_badge, modal_backdrop, modal_card, reveal_scroll_item, top_offset,
};
use crate::ui::theme::{self, hsla, Tokens};

pub enum ThemePickerEvent {
    Closed,
}

/// `.search-prefix`: the palette emoji before the query (the layout picker
/// shares the component, so it shows it too).
pub const PREFIX: &str = "\u{1f3a8}";

/// `.themes-list { padding: 8px }`.
const LIST_PADDING: f32 = 8.;
/// `.themes-container { max-height: 400px }`.
const LIST_MAX: f32 = 400.;

/// What the picker chooses (`ThemePicker.svelte`'s `kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Color,
    Icon,
    Layout,
}

/// `examples`: the files an icon row shows in its pack.
const ICON_EXAMPLES: [&str; 4] = ["main.ts", "script.py", "files.zip", "notes.txt"];

impl EventEmitter<ThemePickerEvent> for ThemePicker {}

pub struct ThemePicker {
    pub input: Entity<InputState>,
    kind: Kind,
    list: ThemeList,
    scroll: ScrollHandle,
    /// Hover selects (and so previews) only once the pointer has moved since
    /// the picker opened or the keyboard last moved the selection.
    pointer_moved: bool,
    closed: bool,
    /// The icon pack previewed in this window: it is drawn only while the
    /// picker holds it ([`theme::preview_icon_pack`]).
    icon_preview: Option<std::rc::Rc<IconPack>>,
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
        let choice = |id: &str, name: &str, description: &str| Choice {
            id: id.into(),
            name: name.into(),
            description: description.into(),
        };
        let (choices, saved, title): (Vec<Choice>, String, &str) = match kind {
            Kind::Color => (
                state
                    .themes
                    .themes()
                    .iter()
                    .map(|t| choice(&t.id, &t.name, &t.description))
                    .collect(),
                state
                    .themes
                    .resolve(&state.settings.theme, theme::system_dark(window))
                    .id
                    .clone(),
                "Select Color Theme",
            ),
            Kind::Icon => (
                crate::domain::file_icons::ICON_THEMES
                    .iter()
                    .map(|(id, name, desc)| choice(id, name, desc))
                    .collect(),
                state.settings.icon_theme.clone(),
                "Select Icon Theme",
            ),
            Kind::Layout => (
                state
                    .layouts
                    .layouts()
                    .iter()
                    .map(|l| choice(&l.id, &l.name, &l.description))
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
        let picker = Self {
            input,
            kind,
            list: ThemeList::new(choices, &saved),
            scroll: ScrollHandle::new(),
            pointer_moved: false,
            closed: false,
            icon_preview: None,
            _sub: sub,
        };
        reveal_scroll_item(&picker.scroll, picker.list.selected_index());
        picker
    }

    /// The rows shown, in order (tests).
    pub fn names(&self) -> Vec<String> {
        self.list.visible().iter().map(|c| c.name.clone()).collect()
    }

    pub fn selected_id(&self) -> Option<String> {
        self.list.selected().map(|c| c.id.clone())
    }

    /// Previews the selection and scrolls it into view (keyboard or filter).
    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_selected(window, cx);
        reveal_scroll_item(&self.scroll, self.list.selected_index());
    }

    /// The live preview of the selection (`ThemePicker.svelte:88-92`).
    fn preview_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            match self.kind {
                Kind::Color => theme::preview(&id, window, cx),
                Kind::Icon => {
                    let pack = pack_for(&id, Tokens::get(cx).t.icons.suggestion);
                    self.icon_preview = Some(theme::preview_icon_pack(pack, window, cx));
                }
                Kind::Layout => crate::ui::layout::preview(Some(id), cx),
            }
            window.refresh();
        }
        cx.notify();
    }

    /// The pointer entered visible row `index`: once it has moved, the row
    /// becomes the selection and previews.
    fn hover_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.pointer_moved && !self.closed && self.list.selected_index() != Some(index) {
            self.list.hover(index);
            self.preview_selected(window, cx);
        }
    }

    /// Enter or a click: saves the highlighted theme.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            match self.kind {
                Kind::Color => AppState::update_settings(cx, |s| s.theme = id.clone()),
                Kind::Icon => AppState::update_settings(cx, |s| s.icon_theme = id.clone()),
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
            Kind::Icon => self.icon_preview = None,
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
        self.pointer_moved = false;
        cx.stop_propagation();
        if !self.closed {
            self.preview(window, cx);
        }
    }
}

impl Render for ThemePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        prompt_placeholder(&self.input, Prompt::ThemePicker, &tk, cx);
        let catalog = AppState::get(cx).themes.clone();
        let top = window.viewport_size().height * top_offset(tk.scale);
        let original = self.list.original().to_string();
        let selected = self.list.selected_index();
        let on_accent = tk.c(|t| t.text_on_accent);
        let gutter = if crate::ui::scrollbar::shows(&self.scroll, true) {
            tk.t.scrollbar().gutter
        } else {
            0.
        };
        let visible = self.list.visible();
        let empty = visible.is_empty();
        let rows: Vec<AnyElement> = visible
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
                let desc_color = if is_selected {
                    on_accent.opacity(0.8)
                } else {
                    tk.c(|t| t.text_tertiary)
                };
                div()
                    .id(row_id)
                    .test_support()
                    .w_full()
                    .flex_none()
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
                    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        if *hovered {
                            this.hover_row(i, window, cx);
                        }
                    }))
                    .when(self.kind == Kind::Icon, |d| {
                        let mut sample = tk;
                        sample.icon_pack = pack_for(&choice.id, tk.t.icons.suggestion);
                        d.child(
                            div()
                                .id(("icon-samples", i))
                                .test_support()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(tk.px(10.))
                                .children(ICON_EXAMPLES.iter().enumerate().map(|(k, name)| {
                                    div().id(("icon-sample", k)).child(
                                        crate::ui::icons::entry_icon(
                                            &sample, name, false, false, false, 16., cx,
                                        ),
                                    )
                                })),
                        )
                    })
                    .children(swatch.map(|t| {
                        div()
                            .id(("theme-swatch", i))
                            .test_support()
                            .flex_none()
                            .size(tk.px(20.))
                            .rounded_full()
                            .bg(hsla(t.accent))
                            .border_1()
                            .border_color(hsla(t.divider))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(tk.px(2.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(tk.px(6.))
                                    .text_size(tk.text_px(14.))
                                    .line_height(relative(1.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name.clone().test_text(name))
                                    .when(choice.id == original, |d| {
                                        d.child(current_badge(
                                            ("theme-current", i),
                                            is_selected,
                                            &tk,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(tk.text_px(12.))
                                    .line_height(relative(1.5))
                                    .text_color(desc_color)
                                    .when(!choice.description.trim().is_empty(), |d| {
                                        d.child(
                                            choice
                                                .description
                                                .clone()
                                                .test_text(choice.description.clone()),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        modal_backdrop("theme-picker-backdrop", top, cx, |this, window, cx| {
            this.cancel(window, cx)
        })
        .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
            this.pointer_moved = true;
        }))
        .child(
            modal_card("theme-picker", tk.px(600.), &tk)
                .capture_key_down(cx.listener(Self::key))
                .child(
                    div()
                        .id("theme-picker-header")
                        .test_support()
                        .flex()
                        .items_center()
                        .gap(tk.px(8.))
                        .h(tk.px(2. * 16. + 18. * 1.5) + px(1.))
                        .px(tk.px(16.))
                        .border_b_1()
                        .border_color(tk.c(|t| t.divider.over(t.background)))
                        .child(
                            div()
                                .id("theme-picker-prefix")
                                .test_support()
                                .flex_none()
                                .text_size(tk.text_px(18.))
                                .child(PREFIX.test_text(PREFIX)),
                        )
                        .child(
                            div()
                                .id("theme-picker-input")
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .child(bare_input(&self.input, 14., &tk)),
                        ),
                )
                .when(!empty, |d| {
                    d.child(
                        div()
                            .relative()
                            .w_full()
                            .max_h(tk.px(LIST_MAX))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("theme-picker-list")
                                    .test_support()
                                    .w_full()
                                    .max_h(tk.px(LIST_MAX))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .flex()
                                    .flex_col()
                                    .p(tk.px(LIST_PADDING))
                                    .pr(tk.px(LIST_PADDING + gutter))
                                    .children(rows),
                            )
                            .child(crate::ui::scrollbar::vertical(
                                "theme-picker-vbar",
                                &self.scroll,
                                &tk,
                            )),
                    )
                })
                .when(empty, |d| {
                    d.child(
                        div().p(tk.px(LIST_PADDING)).child(
                            div()
                                .id("theme-picker-empty")
                                .test_support()
                                .p(tk.px(16.))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(
                                    "No themes match your filter"
                                        .test_text("No themes match your filter"),
                                ),
                        ),
                    )
                }),
        )
    }
}
