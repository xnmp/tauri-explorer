//! An entry's name on one line, cut where `domain::distinct_name` says once
//! its room is known.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::domain::distinct_name;
use crate::ui::preview::fit::fit_to_bounds;

/// `name`, for a parent that cuts what is too long at its end. Tests see the
/// whole name.
pub(super) fn name(name: &str, diff_at: usize) -> AnyElement {
    let whole = SharedString::from(name.to_string());
    if diff_at == 0 {
        return whole.clone().test_text(whole).into_any_element();
    }
    let text = whole.clone();
    let shown = fit_to_bounds(move |bounds, window, _| {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let fits = |text: &str| {
            let run = style.to_run(text.len());
            let system = window.text_system();
            let line =
                system.layout_line_with_spacing(text, size, &[run], None, style.letter_spacing);
            line.width <= bounds.size.width
        };
        let shown = distinct_name::shorten(&text, diff_at, &fits).into_owned();
        let line = (div().w_full().truncate()).child(shown.clone().test_text(shown));
        (bounds.origin, line.into_any_element())
    });
    // The whole name takes the room it would, unseen.
    div()
        .relative()
        .child(div().invisible().truncate().child(whole.clone()))
        .child(shown.absolute().inset_0())
        .test_text(whole)
        .into_any_element()
}
