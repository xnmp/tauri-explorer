//! Sorting a folder by a package's column, and the lengths packages know
//! (#2279).

use super::*;
use crate::domain::meta_sort::PluginSort;

impl PluginColumn {
    /// What its header sorts by, if it does.
    fn meta_sort(&self) -> Option<MetaField> {
        match &self.cells {
            Cells::Backend(b) if b.sortable => Some(MetaField::Plugin(PluginSort::by(&self.key))),
            _ => None,
        }
    }
}

impl PaneView {
    /// The files' values, by path, that packages know for the sort by `field`:
    /// a shown column's own, or playback lengths.
    pub(super) fn plugin_sort_values(
        &self,
        field: MetaField,
        cx: &mut App,
    ) -> std::collections::HashMap<String, SortValue> {
        use crate::ui::plugin_columns as cells;
        let mut values = std::collections::HashMap::new();
        let column = match field {
            MetaField::Length => None,
            MetaField::Plugin(sort) => {
                let shown = self.shown_columns(cx).into_iter();
                let mut offered = shown.filter_map(|(_, c)| match c {
                    Column::Plugin(k) => self.plugin_columns.get(k),
                    _ => None,
                });
                match offered.find(|c| c.key == sort.key()).map(|c| &c.cells) {
                    Some(Cells::Backend(b)) if b.sortable => Some(b.clone()),
                    // Hidden or gone: by name.
                    _ => return values,
                }
            }
            MetaField::Opened | MetaField::Resolution => return values,
        };
        let Some(listing) = self.state.listing() else {
            return values;
        };
        let arena = listing.arena();
        let files = (listing.visible_order().iter())
            .filter_map(|&i| arena.row(i))
            .filter(|row| !row.is_dir())
            .map(|row| column_entry(&row))
            .collect();
        let folder = self.state.path();
        match &column {
            Some(column) => {
                let files = cells::sorted(files, |name| column.applies(name));
                let answers = cells::answers(column, &files, folder, cx);
                for (file, answer) in files.into_iter().zip(answers) {
                    if let Some(value) = answer.and_then(|a| a.sort_value()) {
                        values.insert(file.path, value);
                    }
                }
            }
            None => {
                let files =
                    cells::sorted(files, |name| !crate::domain::media_length::eligible(name));
                let lengths = cells::lengths(&files, folder, cx);
                for (file, length) in files.into_iter().zip(lengths) {
                    if let Some(length) = length {
                        values.insert(file.path, SortValue::Number(length));
                    }
                }
            }
        }
        values
    }

    /// What a header click on `column` sorts by, of what is read after listing.
    pub(super) fn meta_sort_of(&self, column: Column) -> Option<MetaField> {
        match column {
            Column::Plugin(k) => self.plugin_columns.get(k)?.meta_sort(),
            column => column.meta_sort(),
        }
    }

    /// The entries of the rows `range`.
    pub(super) fn entries_in(
        &self,
        range: &std::ops::Range<usize>,
    ) -> Vec<crate::domain::ai_column::Entry> {
        let creating = usize::from(self.is_creating());
        let entry = |ix: usize| match self.view_row(ix.checked_sub(creating)?)? {
            ViewRow::Entry { pos, .. } => self.state.row(pos).map(|r| column_entry(&r)),
            ViewRow::Note(_) => None,
        };
        range.clone().filter_map(entry).collect()
    }

    /// Asks packages how long the files of the drawn rows `range` play that the
    /// app cannot measure itself, while the Length column `shows`.
    pub(super) fn ask_lengths(
        &mut self,
        range: &std::ops::Range<usize>,
        shows: bool,
        cx: &mut App,
    ) {
        self.plugin_lengths.clear();
        if !shows {
            return;
        }
        let files: Vec<_> = (self.entries_in(range).into_iter())
            .filter(|e| !crate::domain::media_length::eligible(&e.name))
            .collect();
        let folder = self.state.path().to_string();
        let lengths = crate::ui::plugin_columns::lengths(&files, &folder, cx);
        let known = files.into_iter().zip(lengths);
        self.plugin_lengths = known.filter_map(|(f, l)| Some((f.path, l?))).collect();
    }

    /// The Length cell's text: a video's playback length once probed
    /// (`formatMediaDuration`), else empty.
    pub(super) fn length_of(&self, pos: usize, texts: &RowTexts, cx: &mut Context<Self>) -> String {
        if texts.is_dir {
            return String::new();
        }
        if !crate::domain::media_length::eligible(&texts.name) {
            let own = self.plugin_lengths.get(&texts.path).copied();
            return crate::domain::media_length::format(own);
        }
        let Some(row) = self.state.row(pos) else {
            return String::new();
        };
        let key = image_resolution::Key {
            path: texts.path.clone(),
            version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
        };
        match crate::ui::resolutions::media_length(&key, cx.entity_id(), cx) {
            image_resolution::Lookup::Ready(seconds) => {
                crate::domain::media_length::format(seconds)
            }
            image_resolution::Lookup::Pending => String::new(),
        }
    }
}
