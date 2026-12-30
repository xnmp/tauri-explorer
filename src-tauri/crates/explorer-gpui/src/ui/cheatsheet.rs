//! The shortcut cheatsheet ("Keyboard Shortcut Reference", `?`): the live
//! bindings, user overrides included, each category a card as Settings draws
//! its own, in two columns where the window has room (#2618). Grouping is
//! `domain::keybindings::cheatsheet`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{available, Availability};
use crate::domain::keybindings::{cheatsheet, cheatsheet_columns, CheatGroup};
use crate::ui::app_state::AppState;
use crate::ui::keybindings::key_chips;
use crate::ui::modal::DialogFrame;
use crate::ui::settings::{text_button, DialogEvent};
use crate::ui::theme::Tokens;

/// The dialog's width, and the least with room for two columns.
const WIDTH: f32 = 860.;
const TWO_COLUMNS: f32 = 680.;
/// One shortcut's row.
const ROW: f32 = 30.;
/// Between the cards, both ways, and round them.
const GAP: f32 = 18.;
const PAD: f32 = 20.;

pub struct CheatsheetView {
    focus: FocusHandle,
    scroll: ScrollHandle,
    groups: Vec<CheatGroup>,
}

impl EventEmitter<DialogEvent> for CheatsheetView {}

impl Focusable for CheatsheetView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CheatsheetView {
    pub fn new(ctx: Availability, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let groups = cheatsheet(&AppState::get(cx).store.keybindings, |id| {
            available(id, ctx)
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            focus,
            scroll: ScrollHandle::new(),
            groups,
        }
    }

    pub fn groups(&self) -> &[CheatGroup] {
        &self.groups
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            cx.emit(DialogEvent::Close);
        }
    }
}

/// A category: its name over a card of its shortcuts.
fn render_group(group: &CheatGroup, tk: &Tokens) -> impl IntoElement {
    let rule = tk.c(|t| t.divider.over(t.background));
    let rows = group.entries.iter().enumerate().map(|(i, (label, keys))| {
        div()
            .id(SharedString::from(format!("cheat-{}-{i}", group.label)))
            .test_support()
            .w_full()
            .h(tk.px(ROW))
            .px(tk.px(12.))
            .flex()
            .items_center()
            .justify_between()
            .gap(tk.px(12.))
            .when(i > 0, |d| d.border_t_1().border_color(rule))
            .text_size(tk.text_px(13.))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(tk.c(|t| t.text_primary))
                    .child(label.clone().test_text(label.clone())),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(tk.px(2.))
                    .children(key_chips(keys, tk)),
            )
    });
    div()
        .id(SharedString::from(format!("cheat-group-{}", group.label)))
        .test_support()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .mb(tk.px(8.))
                .text_size(tk.text_px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tk.c(|t| t.text_secondary))
                .child(group.label.test_text(group.label)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .border_1()
                .border_color(rule)
                .rounded(tk.radius(12.))
                .bg(tk.c(|t| t.control_fill_tertiary.over(t.background)))
                .children(rows),
        )
}

impl Render for CheatsheetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let viewport = window.viewport_size();
        let two = f32::from(viewport.width) / tk.scale >= TWO_COLUMNS;
        let columns = cheatsheet_columns(&self.groups, two);
        let columns = columns.into_iter().enumerate().map(|(i, groups)| {
            div()
                .id(("cheat-column", i))
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(GAP))
                .children(groups.iter().map(|group| render_group(group, &tk)))
        });
        let gutter = match crate::ui::scrollbar::shows(&self.scroll, true) {
            true => tk.scrollbar().gutter,
            false => 0.,
        };
        let list = div()
            .id("cheatsheet-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(tk.px(PAD))
            .pr(tk.px(PAD + gutter))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(tk.px(GAP))
                    .children(columns),
            );
        let edit = text_button("cheatsheet-edit", "Edit Keyboard Shortcuts", &tk)
            .test_support()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::OpenKeybindings)));
        DialogFrame::new("cheatsheet", WIDTH)
            .title("Keyboard Shortcuts")
            .header_extra(edit)
            .inset(true)
            .scrollable_body(false)
            .focus(self.focus.clone())
            .body(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list)
                    .child(crate::ui::scrollbar::vertical(
                        "cheatsheet-vbar",
                        &self.scroll,
                        &tk,
                    )),
            )
            .build_with(
                window,
                cx,
                |_, cx| cx.emit(DialogEvent::Close),
                |card, cx| card.on_key_down(cx.listener(Self::key)),
            )
    }
}
