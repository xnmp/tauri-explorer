//! The shortcut cheatsheet (`ShortcutCheatsheet.svelte`, Ctrl+/ or
//! "Keyboard Shortcut Reference"): the live bindings, user overrides
//! included, grouped by category. The column flow is ported, but the
//! WebView's 480px modal card leaves room for one column, and its
//! `80vh` height is scaled by the app zoom (see `render`). Grouping is
//! `domain::keybindings::cheatsheet`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::domain::commands::{available, Availability};
use crate::domain::keybindings::{cheatsheet, CheatGroup};
use crate::ui::app_state::AppState;
use crate::ui::settings::{backdrop, card, DialogEvent};
use crate::ui::theme::Tokens;

/// `column-width: 250px`.
const COLUMN_WIDTH: f32 = 250.;
/// `.modal-card { max-width: 480px }`.
const MODAL_MAX_WIDTH: f32 = 480.;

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

    fn render_group(&self, ix: usize, group: &CheatGroup, tk: &Tokens) -> AnyElement {
        let upper = group.label.to_uppercase();
        div()
            .id(SharedString::from(format!("cheat-group-{ix}")))
            .test_support()
            .w_full()
            .mb(tk.px(16.))
            .flex()
            .flex_col()
            .child(
                // `h3`: 12px uppercase secondary
                div()
                    .mb(tk.px(6.))
                    .text_size(tk.text_px(12.))
                    // `h3 { letter-spacing: 0.06em }`.
                    .letter_spacing(tk.tracking(0.06, 12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(upper.test_text(group.label)),
            )
            .children(group.entries.iter().enumerate().map(|(i, (label, keys))| {
                // `li` + `kbd`
                div()
                    .id(SharedString::from(format!("cheat-{}-{i}", group.label)))
                    .test_support()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(12.))
                    .py(tk.px(3.))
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
                        // `kbd`: 1px borders, which WebKit snaps to the
                        // device pixel, round 1px padding and the li's
                        // 16.5px line, both zoomed unrounded (27.9px at
                        // 140%, where rounding the padding stepped rows
                        // 35px against 36.3, PIX-2(i)).
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .h(px(2. + 18.5 * tk.scale))
                            .px(tk.px(6.))
                            .rounded(tk.px(4.))
                            .border_1()
                            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                            .bg(tk.c(|t| t.pressed.over(t.background)))
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(keys.clone().test_text(keys.clone())),
                    )
            }))
            .into_any_element()
    }
}

/// Splits groups into `columns` stacks of similar height, keeping each
/// group whole (`break-inside: avoid`) and in order.
fn balance(groups: &[CheatGroup], columns: usize) -> Vec<Vec<usize>> {
    let columns = columns.max(1);
    let weight = |g: &CheatGroup| g.entries.len() + 2;
    let total: usize = groups.iter().map(weight).sum();
    let target = total.div_ceil(columns);
    let mut out: Vec<Vec<usize>> = vec![Vec::new()];
    let mut height = 0;
    for (i, g) in groups.iter().enumerate() {
        if height >= target && out.len() < columns {
            out.push(Vec::new());
            height = 0;
        }
        out.last_mut().expect("non-empty").push(i);
        height += weight(g);
    }
    out
}

impl Render for CheatsheetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        // `width: min(860px, 100vw - 48px)`, but the shared `.modal-card`
        // caps it at 480px (`modal.css`), so the WebView draws one 250px-
        // wide column flow in a 480px card. 24px side padding, 28px gaps.
        let width = (f32::from(window.viewport_size().width) / tk.scale - 48.)
            .min(860.)
            .min(MODAL_MAX_WIDTH);
        let inner = width - 48.;
        let columns = (((inner + 28.) / (COLUMN_WIDTH + 28.)).floor() as usize).max(1);
        let stacks = balance(&self.groups, columns);
        let hover = tk.c(|t| t.text_primary);
        backdrop("cheatsheet-backdrop", cx, |_, cx| {
            cx.emit(DialogEvent::Close)
        })
        .child(crate::ui::motion::reveal(
            card("cheatsheet", width, crate::ui::modal::Card::Panel, &tk)
                // `max-height: 80vh`, and the app zoom scales viewport
                // units too, so the WebView's card is 80% of the window
                // times the zoom. At 140% it is taller than the window:
                // centred, its title sits above the top edge and the
                // groups fill the window, which is how the WebView draws
                // it (parity report, #2022).
                .max_w(tk.px(width))
                .max_h(tk.px(0.8 * f32::from(window.viewport_size().height)))
                .flex_none()
                .test_support()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::key))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("cheatsheet-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .px(tk.px(24.))
                                .py(tk.px(20.))
                                .child(
                                    // `header`: h2 16px and the editor link
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(tk.px(12.))
                                        .mb(tk.px(14.))
                                        .child(
                                            div()
                                                .text_size(tk.text_px(16.))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(tk.c(|t| t.text_primary))
                                                .child(
                                                    "Keyboard Shortcuts"
                                                        .test_text("Keyboard Shortcuts"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("cheatsheet-edit")
                                                .test_support()
                                                .text_size(tk.text_px(12.))
                                                .letter_spacing(
                                                    crate::ui::theme::FORM_CONTROL_TRACKING,
                                                )
                                                .text_color(tk.c(|t| t.text_secondary))
                                                .cursor_pointer()
                                                .hover(move |s| s.text_color(hover))
                                                .on_click(cx.listener(|_, _, _, cx| {
                                                    cx.emit(DialogEvent::OpenKeybindings)
                                                }))
                                                .child(
                                                    "Edit Keyboard Shortcuts"
                                                        .test_text("Edit Keyboard Shortcuts"),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_start()
                                        .gap(tk.px(28.))
                                        .children(stacks.into_iter().enumerate().map(
                                            |(c, ixs)| {
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "cheat-column-{c}"
                                                    )))
                                                    .test_support()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .children(ixs.into_iter().map(|i| {
                                                        self.render_group(i, &self.groups[i], &tk)
                                                    }))
                                            },
                                        )),
                                ),
                        )
                        .child(crate::ui::scrollbar::vertical(
                            "cheatsheet-vbar",
                            &self.scroll,
                            &tk,
                        )),
                ),
            "cheatsheet-reveal",
            tk.px(1.),
            crate::ui::motion::MODAL_CARD_IN,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{balance, CheatGroup};

    fn group(n: usize) -> CheatGroup {
        CheatGroup {
            label: "G",
            entries: (0..n).map(|i| (format!("e{i}"), "K".into())).collect(),
        }
    }

    #[test]
    fn balance_keeps_order_and_spreads_groups() {
        let groups = vec![group(10), group(2), group(8), group(4)];
        let cols = balance(&groups, 3);
        assert_eq!(cols.len(), 3);
        let flat: Vec<usize> = cols.iter().flatten().copied().collect();
        assert_eq!(flat, [0, 1, 2, 3]);
        assert_eq!(balance(&groups, 1), vec![vec![0, 1, 2, 3]]);
        assert_eq!(balance(&[], 3), vec![Vec::<usize>::new()]);
        assert_eq!(balance(&groups, 0).len(), 1);
    }
}
