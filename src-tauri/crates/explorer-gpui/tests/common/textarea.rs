//! A `<textarea>`'s hanging spaces (`TXT-R1`, `TXT-R6`): the UA's
//! `white-space: pre-wrap` hangs the spaces that end a row past its edge,
//! so a space typed after a word that fills the row leaves the word there
//! and the next row starts with the next word, never with spaces.
#![allow(dead_code)]

use gpui_kit::component::input::TextareaState;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use explorer_gpui::ui::field::wrapped_rows;

fn rows_for(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    state: &Entity<TextareaState>,
    text: &str,
) -> Vec<String> {
    let text = text.to_string();
    cx.update_window(handle, |_, w, cx| {
        state.update(cx, |s, cx| s.set_value(text, w, cx));
    })
    .unwrap();
    super::settle(cx, handle, 2);
    cx.read(|cx| wrapped_rows(state.read(cx)))
}

/// Fills `state`'s first row to within one 'i' with "summer iii…", then
/// checks that a space after it hangs and that three before "next" hang
/// with the next word starting the second row. `what` names the field.
pub fn assert_spaces_hang(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    state: &Entity<TextareaState>,
    what: &str,
) {
    let text = |n: usize| format!("summer {}", "i".repeat(n));
    // The most i's that fit beside "summer " on one row.
    let (mut fits, mut wraps) = (0usize, 1usize);
    while rows_for(cx, handle, state, &text(wraps)).len() == 1 {
        fits = wraps;
        wraps *= 2;
        assert!(wraps < 4096, "{what}: the word never wrapped");
    }
    while wraps - fits > 1 {
        let mid = (fits + wraps) / 2;
        if rows_for(cx, handle, state, &text(mid)).len() == 1 {
            fits = mid;
        } else {
            wraps = mid;
        }
    }
    let full = text(fits);
    assert_eq!(
        rows_for(cx, handle, state, &full),
        std::slice::from_ref(&full),
        "{what}"
    );
    assert_eq!(
        rows_for(cx, handle, state, &format!("{full} ")),
        [format!("{full} ")],
        "{what}: the space hangs; the word stays on its row"
    );
    assert_eq!(
        rows_for(cx, handle, state, &format!("{full}   next")),
        [format!("{full}   "), "next".to_string()],
        "{what}: the spaces hang; the next row starts with the word"
    );
}
