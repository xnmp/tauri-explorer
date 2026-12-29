//! What a pane takes along to another window (#2591).

use super::*;

/// What a pane moving to another window takes along besides its folder and
/// view: [`PaneState::moved`], how far its lists are scrolled and how wide its
/// columns are, and whether it shows Source Control.
#[derive(Clone)]
pub struct Luggage {
    pub(crate) state: PaneState,
    rows_scroll: UniformListScrollHandle,
    flow_scroll: ScrollHandle,
    details_hscroll: ScrollHandle,
    column_widths: [f32; COLUMN_COUNT],
    plugin_widths: std::collections::HashMap<String, f32>,
    scm_choice: Option<bool>,
}

impl PaneView {
    pub(crate) fn luggage(&self) -> Luggage {
        Luggage {
            state: self.state.moved(),
            rows_scroll: self.rows_scroll.clone(),
            flow_scroll: self.flow_scroll.clone(),
            details_hscroll: self.details_hscroll.clone(),
            column_widths: self.column_widths,
            plugin_widths: self.plugin_widths.clone(),
            scm_choice: self.git.scm_choice,
        }
    }

    /// Takes on the rest of what this pane, new here, brought along.
    pub(crate) fn unpack(&mut self, luggage: Luggage) {
        self.rows_scroll = luggage.rows_scroll;
        self.flow_scroll = luggage.flow_scroll;
        self.details_hscroll = luggage.details_hscroll;
        self.column_widths = luggage.column_widths;
        self.plugin_widths = luggage.plugin_widths;
        self.git.scm_choice = luggage.scm_choice;
    }
}
