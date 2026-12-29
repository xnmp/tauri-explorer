//! The secondary option picker (`OptionPicker.svelte`,
//! `dialogStore.openPicker`): a titled list of choices with a filter, the
//! current one tagged. It opens on the current choice; typing filters by
//! label (case-insensitive) and selects the first match; Up and Down wrap.

use crate::domain::thumbnails::ThumbnailSize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerOption {
    pub id: String,
    pub label: String,
    pub current: bool,
    pub glyph: Option<OptionGlyph>,
}

impl PickerOption {
    /// One that is not the current choice, with its name alone.
    pub fn plain(id: &str, label: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            current: false,
            glyph: None,
        }
    }
}

/// A small picture of what an option does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionGlyph {
    /// This many columns; 0 is as many as fit.
    Columns(usize),
    Tile(ThumbnailSize),
}

impl PickerOption {
    fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        current: bool,
        glyph: OptionGlyph,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            current,
            glyph: Some(glyph),
        }
    }
}

/// The options with the filter and the highlighted row.
#[derive(Debug, Clone)]
pub struct OptionList {
    options: Vec<PickerOption>,
    query: String,
    selected: usize,
}

impl OptionList {
    /// Opens on the current option, else the first.
    pub fn new(options: Vec<PickerOption>) -> Self {
        let selected = options.iter().position(|o| o.current).unwrap_or(0);
        Self {
            options,
            query: String::new(),
            selected,
        }
    }

    /// The options the filter keeps, in order.
    pub fn visible(&self) -> Vec<&PickerOption> {
        let q = self.query.trim().to_lowercase();
        self.options
            .iter()
            .filter(|o| q.is_empty() || o.label.to_lowercase().contains(&q))
            .collect()
    }

    /// A new filter selects its first match.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        self.selected = 0;
    }

    /// Up or Down, wrapping at either end; nothing to move through is a
    /// no-op.
    pub fn step(&mut self, down: bool) {
        let n = self.visible().len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1) % n
        } else {
            (self.selected + n - 1) % n
        };
    }

    /// The pointer moved onto row `i`.
    pub fn hover(&mut self, i: usize) {
        if i < self.visible().len() {
            self.selected = i;
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        (self.selected < self.visible().len()).then_some(self.selected)
    }

    /// The option Enter would choose.
    pub fn selected(&self) -> Option<&PickerOption> {
        self.visible().get(self.selected).copied()
    }
}

/// "Set List View Column Count" (`view.setListColumns`): Auto or 1–4.
pub fn list_column_options(current: usize) -> Vec<PickerOption> {
    (0..=4)
        .map(|n| {
            let label = match n {
                0 => "Auto".to_string(),
                1 => "1 Column".to_string(),
                n => format!("{n} Columns"),
            };
            PickerOption::new(n.to_string(), label, current == n, OptionGlyph::Columns(n))
        })
        .collect()
}

/// "Tile View: Set Size" (`view.setTileSize`): the four tile sizes, ids
/// as stored.
pub fn tile_size_options(current: ThumbnailSize) -> Vec<PickerOption> {
    ThumbnailSize::ALL
        .into_iter()
        .map(|size| {
            PickerOption::new(
                size.as_str(),
                crate::domain::thumbnails::tile_size_label(size),
                size == current,
                OptionGlyph::Tile(size),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(list: &OptionList) -> Vec<&str> {
        list.visible().iter().map(|o| o.label.as_str()).collect()
    }

    #[test]
    fn it_opens_on_the_current_option_and_steps_with_wrapping() {
        let mut list = OptionList::new(tile_size_options(ThumbnailSize::Large));
        assert_eq!(list.selected().unwrap().id, "large");
        list.step(true);
        assert_eq!(list.selected().unwrap().id, "xlarge");
        list.step(true);
        assert_eq!(
            list.selected().unwrap().id,
            "small",
            "Down wraps to the top"
        );
        list.step(false);
        assert_eq!(
            list.selected().unwrap().id,
            "xlarge",
            "Up wraps to the bottom"
        );
    }

    #[test]
    fn a_filter_keeps_matching_labels_and_selects_the_first() {
        let mut list = OptionList::new(list_column_options(3));
        assert_eq!(
            labels(&list),
            ["Auto", "1 Column", "2 Columns", "3 Columns", "4 Columns"]
        );
        list.set_query("  COLUMNS ");
        assert_eq!(labels(&list), ["2 Columns", "3 Columns", "4 Columns"]);
        assert_eq!(list.selected().unwrap().id, "2");
        list.set_query("nothing");
        assert!(list.selected().is_none());
        list.step(true);
        assert!(list.selected().is_none(), "no rows: no movement, no panic");
    }

    #[test]
    fn without_a_current_option_the_first_is_selected() {
        let list = OptionList::new(list_column_options(9));
        assert_eq!(list.selected().unwrap().label, "Auto");
        assert!(list.visible().iter().all(|o| !o.current));
        let mut empty = OptionList::new(Vec::new());
        empty.step(false);
        assert!(empty.selected().is_none());
    }
}
