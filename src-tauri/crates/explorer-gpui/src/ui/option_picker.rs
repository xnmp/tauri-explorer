//! The secondary option picker (`OptionPicker.svelte`): "Set List View
//! Column Count" and "Tile View: Set Size" open it from the palette. A
//! filter field titled with the question, the options below with the
//! current one tagged; Enter or a click chooses, Escape or a click outside
//! closes it unchanged. What a choice does is the opener's
//! ([`OptionPickerEvent::Chosen`]).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::option_picker::{OptionList, PickerOption};
use crate::ui::field::{prompt_placeholder, Prompt};
use crate::ui::picker::{
    bare_input, current_badge, modal_backdrop, modal_card, reveal_scroll_item, top_offset,
};
use crate::ui::theme::Tokens;

pub enum OptionPickerEvent {
    /// The user chose the option with this id; the picker has closed.
    Chosen(String),
    /// Closed without a choice.
    Closed,
}

impl EventEmitter<OptionPickerEvent> for OptionPicker {}

/// `.option-picker-item`: 10px padding round 14px text on the page's 1.5.
const ROW: f32 = 41.;
/// `.options-list { padding: 8px }` in `.options-container { max-height: 300px }`.
const LIST_PADDING: f32 = 8.;
const LIST_MAX: f32 = 300.;

pub struct OptionPicker {
    title: SharedString,
    pub input: Entity<InputState>,
    list: OptionList,
    scroll: ScrollHandle,
    /// Hover selects only once the pointer has moved (`mouseMoved`), so a
    /// pointer resting where the dialog opens does not steal the current
    /// option.
    pointer_moved: bool,
    closed: bool,
    _sub: Subscription,
}

impl OptionPicker {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn new(
        title: &str,
        options: Vec<PickerOption>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(title.to_string()));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.list.set_query(&q);
                    reveal_scroll_item(&this.scroll, this.list.selected_index());
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.choose(window, cx),
                _ => {}
            },
        );
        let picker = Self {
            title: title.to_string().into(),
            input,
            list: OptionList::new(options),
            scroll: ScrollHandle::new(),
            pointer_moved: false,
            closed: false,
            _sub: sub,
        };
        reveal_scroll_item(&picker.scroll, picker.list.selected_index());
        picker
    }

    /// The labels shown, in order (tests).
    pub fn labels(&self) -> Vec<String> {
        self.list
            .visible()
            .iter()
            .map(|o| o.label.clone())
            .collect()
    }

    /// The highlighted option's id.
    pub fn selected_id(&self) -> Option<String> {
        self.list.selected().map(|o| o.id.clone())
    }

    /// Enter or a click: the highlighted option.
    pub fn choose(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let Some(id) = self.selected_id() else {
            return;
        };
        self.closed = true;
        cx.emit(OptionPickerEvent::Chosen(id));
    }

    /// Escape or a click outside.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        cx.emit(OptionPickerEvent::Closed);
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => self.cancel(cx),
            "down" => self.list.step(true),
            "up" => self.list.step(false),
            _ => return,
        }
        cx.stop_propagation();
        self.pointer_moved = false;
        reveal_scroll_item(&self.scroll, self.list.selected_index());
        cx.notify();
    }
}

impl Render for OptionPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        prompt_placeholder(&self.input, Prompt::OptionPicker, &tk, cx);
        let top = window.viewport_size().height * top_offset(tk.scale);
        let selected = self.list.selected_index();
        let on_accent = tk.c(|t| t.text_on_accent);
        let options = self.list.visible();
        let empty = options.is_empty();
        let rows: Vec<AnyElement> = options
            .iter()
            .enumerate()
            .map(|(i, option)| {
                let is_selected = Some(i) == selected;
                let label = option.label.clone();
                div()
                    .id(("option-picker-item", i))
                    .test_support()
                    .flex_none()
                    .h(tk.px(ROW))
                    .flex()
                    .items_center()
                    .gap(tk.px(12.))
                    .px(tk.px(12.))
                    .rounded(tk.radius(8.))
                    .cursor_pointer()
                    .when(is_selected, |d| {
                        d.bg(tk.c(|t| t.accent)).text_color(on_accent)
                    })
                    .when(!is_selected, |d| d.text_color(tk.c(|t| t.text_primary)))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.pointer_moved {
                            this.list.hover(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.list.hover(i);
                        this.choose(window, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .text_size(tk.text_px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(label.clone().test_text(label)),
                    )
                    .when(option.current, |d| {
                        d.child(current_badge(
                            ("option-picker-current", i),
                            is_selected,
                            &tk,
                        ))
                    })
                    .into_any_element()
            })
            .collect();
        modal_backdrop("option-picker-backdrop", top, cx, |this, _, cx| {
            this.cancel(cx)
        })
        .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
            this.pointer_moved = true;
        }))
        .child(
            modal_card("option-picker", self.title.clone(), tk.px(450.), &tk)
                .capture_key_down(cx.listener(Self::key))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(tk.px(8.))
                        .p(tk.px(16.))
                        .border_b_1()
                        .border_color(tk.c(|t| t.divider.over(t.background)))
                        .child(
                            div()
                                .flex_none()
                                .text_size(tk.text_px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.accent))
                                .child(">"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(bare_input(&self.input, 14., &tk)),
                        ),
                )
                .child(
                    div()
                        .id("option-picker-list")
                        .test_support()
                        .max_h(tk.px(LIST_MAX))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .flex()
                        .flex_col()
                        .p(tk.px(LIST_PADDING))
                        .when(!empty, |d| d.children(rows))
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .p(tk.px(16.))
                                    .text_color(tk.c(|t| t.text_tertiary))
                                    .child("No matching options".test_text("No matching options")),
                            )
                        }),
                ),
        )
    }
}
