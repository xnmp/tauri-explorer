//! The tab strip's search (`WindowTabPicker.svelte`, #1705): a popover under
//! the strip's search button listing the window's tabs by title and path.
//! Typing filters (`domain::tab_strip::filter_open_tabs`), arrows move the
//! highlight, Enter or a click activates, Escape closes.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::tab_strip::{filter_open_tabs, SearchableTab};
use crate::ui::theme::Tokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabSearchEvent {
    /// Activate the tab at this index.
    Select(usize),
    /// Closed without a choice; `restore_focus` returns focus to the pane
    /// (Escape, the close button) rather than leaving it where a click put it.
    Dismissed { restore_focus: bool },
}

pub struct TabSearch {
    input: Entity<InputState>,
    tabs: Vec<SearchableTab>,
    current: usize,
    highlighted: usize,
    _sub: Subscription,
}

impl EventEmitter<TabSearchEvent> for TabSearch {}

impl TabSearch {
    pub fn new(
        tabs: Vec<SearchableTab>,
        current: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search open tabs…"));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => {
                this.highlighted = 0;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => {}
        });
        Self {
            input,
            tabs,
            current,
            highlighted: 0,
            _sub: sub,
        }
    }

    fn matches(&self, cx: &App) -> Vec<SearchableTab> {
        let query = self.input.read(cx).value().to_string();
        filter_open_tabs(&self.tabs, &query)
            .into_iter()
            .cloned()
            .collect()
    }

    fn selected(&self, count: usize) -> usize {
        self.highlighted.min(count.saturating_sub(1))
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let matches = self.matches(cx);
        if let Some(tab) = matches.get(self.selected(matches.len())) {
            cx.emit(TabSearchEvent::Select(tab.index));
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.matches(cx).len();
        match e.keystroke.key.as_str() {
            "escape" => cx.emit(TabSearchEvent::Dismissed {
                restore_focus: true,
            }),
            "down" | "up" if count > 0 => {
                let step = if e.keystroke.key == "down" { 1 } else { -1 };
                self.highlighted =
                    (self.selected(count) as isize + step).rem_euclid(count as isize) as usize;
                cx.notify();
            }
            "down" | "up" => {}
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for TabSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let matches = self.matches(cx);
        let selected = self.selected(matches.len());
        let vp = window.viewport_size();
        let width = tk.px(360.).min(vp.width - px(16.));
        let max_h = tk.px(420.).min(vp.height - px(16.));
        let hover = tk.c(|t| t.hover.over(t.background));
        let flyout = BoxShadow {
            color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
            offset: point(px(0.), tk.px(8.)),
            blur_radius: tk.px(16.),
            spread_radius: px(0.),
            inset: false,
        };
        let count = matches.len();
        let count_text = format!("{count} {}", if count == 1 { "tab" } else { "tabs" });
        // `.window-tab-picker`: the solid background, a surface stroke, an
        // 8px radius, a 360px column.
        div()
            .id("tab-search")
            .test_support()
            .occlude()
            .w(width)
            .max_h(max_h)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(tk.px(8.))
            .bg(tk.c(|t| t.background))
            .border_1()
            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
            .shadow(vec![flyout])
            .font_family(crate::ui::theme::ui_font_family(cx))
            .line_height(relative(1.25))
            .text_color(tk.c(|t| t.text_primary))
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .px(tk.px(10.))
                    .py(tk.px(8.))
                    .border_b_1()
                    .border_color(tk.c(|t| t.divider.over(t.background)))
                    .child(
                        Icon::new(IconName::Search)
                            .with_size(tk.px(16.))
                            .text_color(tk.c(|t| t.text_secondary)),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .appearance(false)
                                .cleanable(false)
                                .px(px(0.))
                                .py(px(0.))
                                .text_size(tk.text_px(13.)),
                        ),
                    )
                    .child(
                        div()
                            .id("tab-search-close")
                            .test_support()
                            .flex_none()
                            .size(tk.px(26.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(tk.px(4.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .hover(|s| s.bg(hover))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(TabSearchEvent::Dismissed {
                                    restore_focus: true,
                                })
                            }))
                            .child(Icon::new(IconName::X).with_size(tk.px(14.))),
                    ),
            )
            .child(
                div()
                    .px(tk.px(12.))
                    .pt(tk.px(8.))
                    .pb(tk.px(4.))
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(count_text.clone().test_text(count_text)),
            )
            .child(
                div()
                    .id("tab-search-results")
                    .test_support()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(tk.px(4.))
                    .children(matches.into_iter().enumerate().map(|(i, tab)| {
                        let index = tab.index;
                        let current = index == self.current;
                        let title = tab.title.clone();
                        let path = tab.path.replace('\n', " · ");
                        div()
                            .id(("tab-search-result", index))
                            .test_support()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(tk.px(8.))
                            .w_full()
                            .p(tk.px(8.))
                            .rounded(tk.px(4.))
                            .text_size(tk.text_px(12.))
                            // `.tab-search-result` is a `<button>`.
                            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                            .cursor_pointer()
                            .when(i == selected, |d| d.bg(hover))
                            .hover(|s| s.bg(hover))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(TabSearchEvent::Select(index))
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(title.clone().test_text(title)),
                                    )
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(tk.text_px(11.))
                                            .text_color(tk.c(|t| t.text_secondary))
                                            .child(path.clone().test_text(path)),
                                    ),
                            )
                            .when(current, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_color(tk.c(|t| t.accent))
                                        .child("✓".test_text("✓")),
                                )
                            })
                    })),
            )
            .when(count == 0, |d| {
                d.child(
                    div()
                        .px(tk.px(12.))
                        .py(tk.px(10.))
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child("No matching tabs".test_text("No matching tabs")),
                )
            })
    }
}
