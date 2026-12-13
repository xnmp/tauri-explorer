//! The secondary option picker (`OptionPicker.svelte`): "Set List View
//! Column Count" and "Tile View: Set Size" open it from the palette. A
//! filter field titled with the question, the options below with the
//! current one tagged; Enter or a click chooses, Escape or a click outside
//! closes it unchanged. What a choice does is the opener's
//! ([`OptionPickerEvent::Chosen`]).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::option_picker::{OptionList, PickerOption};
use crate::domain::row_window::Rows;
use crate::ui::field::{prompt_placeholder, Prompt, NORMAL_LINE};
use crate::ui::frac_rows;
use crate::ui::theme::Tokens;

pub enum OptionPickerEvent {
    /// The user chose the option with this id; the picker has closed.
    Chosen(String),
    /// Closed without a choice.
    Closed,
}

impl EventEmitter<OptionPickerEvent> for OptionPicker {}

pub struct OptionPicker {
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
                    this.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.choose(window, cx),
                _ => {}
            },
        );
        let list = OptionList::new(options);
        let scroll = ScrollHandle::new();
        reveal_selected(&list, &scroll, Tokens::get(cx).scale);
        Self {
            input,
            list,
            scroll,
            pointer_moved: false,
            closed: false,
            _sub: sub,
        }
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
        reveal_selected(&self.list, &self.scroll, Tokens::get(cx).scale);
        cx.notify();
    }
}

/// `.option-picker-item`: 10px padding round 14px text on the page's 1.5.
const ROW: f32 = 41.;
/// `.options-list { padding: 8px }` in `.options-container { max-height:
/// 300px }`.
const LIST_PADDING: f32 = 8.;
const LIST_MAX: f32 = 300.;

/// `scrollIntoView({ block: "nearest" })` on the highlighted row.
fn reveal_selected(list: &OptionList, scroll: &ScrollHandle, zoom: f32) {
    let Some(i) = list.selected_index() else {
        return;
    };
    let content = list.visible().len() as f32 * ROW + 2. * LIST_PADDING;
    let view = content.min(LIST_MAX);
    let current = frac_rows::scroll_top(scroll, content, view, zoom);
    let top = LIST_PADDING + ROW * i as f32;
    frac_rows::reveal(scroll, current, view, top, top + ROW, zoom);
}

impl Render for OptionPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        prompt_placeholder(&self.input, Prompt::OptionPicker, &tk, cx);
        // `padding-top: 15vh` under the WebView's CSS zoom, which scales
        // viewport units too: the palette's offset (DV-P1).
        let top = window.viewport_size().height * crate::ui::picker::top_offset(tk.scale);
        let selected = self.list.selected_index();
        let on_accent = tk.c(|t| t.text_on_accent);
        // `.option-picker-item`: 10px padding round 14px text on the page's
        // 1.5, 41px rows at fractional pitches as WebKit steps them
        // (`ui::frac_rows`); rounding each row's padding and line put the
        // card's bottom 3px off at 125% and 140% (PIX-2(j)).
        let options = self.list.visible();
        let pitches = Rows::new(&vec![ROW; options.len()]);
        let rows = frac_rows::column(&pitches, 0..options.len(), &tk, |i, height| {
            let option = &options[i];
            {
                let is_selected = Some(i) == selected;
                let label = option.label.clone();
                div()
                    .id(("option-picker-item", i))
                    .test_support()
                    .flex_none()
                    .h(height)
                    .flex()
                    .items_center()
                    .gap(tk.px(12.))
                    .px(tk.px(12.))
                    .rounded(tk.px(8.))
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
                        // `.current-tag`: a 4px-round pill in the subtle
                        // fill and tertiary text; on the highlighted row
                        // white at 20% under the on-accent text.
                        let (fill, ink) = if is_selected {
                            (white().opacity(0.2), on_accent)
                        } else {
                            (tk.c(|t| t.hover), tk.c(|t| t.text_tertiary))
                        };
                        d.child(
                            div()
                                .id(("option-picker-current", i))
                                .test_support()
                                .flex_none()
                                .px(tk.px(6.))
                                .py(tk.px(2.))
                                .rounded(tk.px(4.))
                                .text_size(tk.text_px(10.))
                                // `.current-tag { letter-spacing: 0.05em }`.
                                .letter_spacing(tk.tracking(0.05, 10.))
                                .line_height(tk.px(12.))
                                .bg(fill)
                                .text_color(ink)
                                .child("CURRENT".test_text("current")),
                        )
                    })
                    .into_any_element()
            }
        });
        let empty = options.is_empty();
        div()
            .id("option-picker-backdrop")
            .test_support()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(top)
            .bg(black().opacity(0.4))
            .occlude()
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
                this.pointer_moved = true;
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.cancel(cx)),
            )
            .child(
                div()
                    .id("option-picker")
                    .test_support()
                    .w(tk.px(450.))
                    .max_w(relative(0.9))
                    .flex()
                    .flex_col()
                    .rounded(tk.px(16.))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::key))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .p(tk.px(16.))
                            .border_b_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            // `.search-prefix`: an accent ">".
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(tk.text_px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tk.c(|t| t.accent))
                                    .child(">"),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    // A 14px `<input>` at CSS `normal` line
                                    // height (the row is as tall as the
                                    // ">"'s 27px line), not gpui-component's
                                    // 32px box, which made the header 5px
                                    // taller (PIX-1213 d).
                                    Styled::h(
                                        Input::new(&self.input)
                                            .appearance(false)
                                            .text_size(tk.text_px(14.))
                                            .px(px(0.))
                                            .py(px(0.)),
                                        tk.px(14. * NORMAL_LINE),
                                    ),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("option-picker-list")
                            .test_support()
                            .max_h(tk.px(LIST_MAX))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .p(tk.px(LIST_PADDING))
                            .when(!empty, |d| d.child(rows))
                            .when(empty, |d| {
                                d.child(
                                    div()
                                        .p(tk.px(16.))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                        .child(
                                            "No matching options".test_text("No matching options"),
                                        ),
                                )
                            }),
                    ),
            )
    }
}
