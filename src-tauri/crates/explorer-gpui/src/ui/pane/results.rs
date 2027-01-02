//! The filter's results view (#2684): the pane shows only the matches, each
//! in Details beside the folder that holds it.

use super::*;

impl PaneView {
    pub fn show_results(&mut self, on: bool, cx: &mut Context<Self>) {
        self.state.show_results(on);
        self.pump_peeks(cx);
        self.reveal_cursor();
        cx.notify();
    }
}

/// The result's folder, in the room its name leaves.
pub(super) fn folder_label(
    folder: &str,
    ink: Option<crate::domain::theme::Rgba>,
    tk: &Tokens,
) -> AnyElement {
    div()
        .id("result-folder")
        .test_support()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_size(tk.text_px(12.))
        .text_color(tk.c(|t| ink.unwrap_or(t.text_tertiary)))
        .child(folder.to_string().test_text(folder.to_string()))
        .into_any_element()
}
