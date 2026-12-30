//! A shortcut as the row of keys to press.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::ui::theme::Tokens;

/// `display`, a shortcut as shown, with each key a `kbd` chip, `+` between
/// the keys of a step and "then" between chord steps. All of it is tagged
/// for tests, out of sight.
pub(crate) fn key_chips(display: &str, tk: &Tokens) -> Vec<AnyElement> {
    let chip = |part: String| {
        div()
            .min_w(tk.px(20.))
            .h(tk.px(20.))
            .px(tk.px(6.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.radius(3.))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .bg(tk.c(|t| t.background))
            .text_size(tk.text_px(11.))
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.text_secondary))
            .child(part)
    };
    let sep = |text: &'static str| {
        div()
            .text_size(tk.text_px(10.))
            .text_color(tk.c(|t| t.text_tertiary))
            .child(text)
    };
    let mut parts: Vec<AnyElement> = Vec::new();
    for (step_ix, step) in display.split(' ').enumerate() {
        if step_ix > 0 {
            parts.push(sep("then").into_any_element());
        }
        // "Ctrl++" ends in the plus key itself.
        let keys: Vec<String> = match step.strip_suffix("++") {
            Some(mods) => mods
                .split('+')
                .map(str::to_string)
                .chain(["+".to_string()])
                .collect(),
            None => step.split('+').map(str::to_string).collect(),
        };
        for (i, k) in keys.into_iter().enumerate() {
            if i > 0 {
                parts.push(sep("+").into_any_element());
            }
            parts.push(chip(k).into_any_element());
        }
    }
    parts.push(unseen_text(display.to_string()));
    parts
}

/// Text that tests read where the eye has the chips.
pub(crate) fn unseen_text(text: String) -> AnyElement {
    div()
        .absolute()
        .size_0()
        .overflow_hidden()
        .child(text.clone().test_text(text))
        .into_any_element()
}
