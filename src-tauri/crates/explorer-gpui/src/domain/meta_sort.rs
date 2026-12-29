//! Sorting by values that are not in the listing (`sortEntries` "length",
//! #1531, "opened", #1525, and "resolution", #2275): these values resolve
//! after the folder is listed, so the order is recomputed as they land. A
//! package's column sorts the same way (#2279).
//! Pure: the pane supplies each row's value.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use explorer_core::SortDirection;
pub use explorer_platform::installed_plugins::ui_protocol::SortValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetaField {
    /// Playback seconds; unknown lengths sort after known ones ascending,
    /// and the whole order reverses descending.
    Length,
    /// Last opened (epoch ms); never-opened files sort last in both
    /// directions.
    Opened,
    /// Pixel count (#2275); entries without one sort last in both
    /// directions.
    Resolution,
    /// A package's column; files it has no value for sort last in both
    /// directions.
    Plugin(PluginSort),
}

/// A package's column a folder is sorted by, as a saved sort spells it:
/// `plugin:<package>:<column>`. Small to copy, since sorts are; the few
/// spellings a session meets are kept for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginSort(&'static str);

const PLUGIN_SORT: &str = "plugin:";

impl PluginSort {
    /// The sort by the column `key` (`<package>:<column>`).
    pub fn by(key: &str) -> Self {
        Self::keep(&format!("{PLUGIN_SORT}{key}"))
    }

    pub fn from_wire(wire: &str) -> Option<Self> {
        let key = wire.strip_prefix(PLUGIN_SORT)?;
        (!key.is_empty() && key.len() <= 512).then(|| Self::keep(wire))
    }

    pub fn wire(self) -> &'static str {
        self.0
    }

    pub fn key(self) -> &'static str {
        &self.0[PLUGIN_SORT.len()..]
    }

    fn keep(wire: &str) -> Self {
        static KEPT: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = kept.get_or_insert_default();
        if let Some(known) = kept.get(wire) {
            return Self(known);
        }
        let new: &'static str = Box::leak(wire.into());
        kept.insert(new);
        Self(new)
    }
}

/// Numbers before text; text without regard to case.
fn compare(a: &SortValue, b: &SortValue) -> Ordering {
    match (a, b) {
        (SortValue::Number(a), SortValue::Number(b)) => a.total_cmp(b),
        (SortValue::Number(_), SortValue::Text(_)) => Ordering::Less,
        (SortValue::Text(_), SortValue::Number(_)) => Ordering::Greater,
        (SortValue::Text(a), SortValue::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// One row to order: its listing index, whether it is a folder, its place
/// in the listing's name order (the tie-break, so ties follow the same name
/// collation as the Name sort) and its value, if known.
#[derive(Debug, Clone)]
pub struct Row {
    pub index: u32,
    pub is_dir: bool,
    pub name_rank: usize,
    pub value: Option<SortValue>,
}

/// The listing indices in display order: folders first, then by `field`.
pub fn order(mut rows: Vec<Row>, field: MetaField, direction: SortDirection) -> Vec<u32> {
    let ascending = direction == SortDirection::Asc;
    fn known(value: &Option<SortValue>, field: MetaField) -> Option<&SortValue> {
        value.as_ref().filter(|value| match value {
            SortValue::Number(v) => {
                v.is_finite() && (*v >= 0.0 || matches!(field, MetaField::Plugin(_)))
            }
            SortValue::Text(_) => true,
        })
    }
    let unknown_last = field != MetaField::Length;
    rows.sort_by(|a, b| {
        // Folders always first.
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let (va, vb) = match field {
            // A folder has no length (`kind === "file"`).
            MetaField::Length if a.is_dir => (None, None),
            _ => (known(&a.value, field), known(&b.value, field)),
        };
        let by_name = || a.name_rank.cmp(&b.name_rank);
        let comparison = match (va, vb) {
            (Some(_), None) if unknown_last => return Ordering::Less,
            (None, Some(_)) if unknown_last => return Ordering::Greater,
            (Some(x), Some(y)) => compare(x, y).then_with(by_name),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => by_name(),
        };
        if ascending {
            comparison
        } else {
            comparison.reverse()
        }
    });
    rows.into_iter().map(|r| r.index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(spec: &[(&str, bool, Option<f64>)]) -> Vec<Row> {
        spec.iter()
            .enumerate()
            .map(|(i, (name, is_dir, value))| Row {
                index: i as u32,
                is_dir: *is_dir,
                // Plain lower-cased order stands in for the listing's.
                name_rank: {
                    let mut sorted: Vec<String> =
                        spec.iter().map(|(n, _, _)| n.to_lowercase()).collect();
                    sorted.sort();
                    sorted
                        .iter()
                        .position(|n| *n == name.to_lowercase())
                        .unwrap()
                },
                value: value.map(SortValue::Number),
            })
            .collect()
    }

    fn names(
        spec: &[(&str, bool, Option<f64>)],
        field: MetaField,
        dir: SortDirection,
    ) -> Vec<String> {
        order(rows(spec), field, dir)
            .into_iter()
            .map(|i| spec[i as usize].0.to_string())
            .collect()
    }

    /// `details-sort-by-length.spec.ts`: 12:34, 1:02:05, then unknown
    /// lengths by name; descending reverses the whole order.
    #[test]
    fn length_orders_known_lengths_then_unknown_by_name() {
        let videos = [
            ("unreadable.avi", false, None),
            ("tutorial.mkv", false, Some(3725.0)),
            ("soundtrack.mp3", false, None),
            ("recording.mp4", false, Some(754.0)),
        ];
        assert_eq!(
            names(&videos, MetaField::Length, SortDirection::Asc),
            [
                "recording.mp4",
                "tutorial.mkv",
                "soundtrack.mp3",
                "unreadable.avi"
            ]
        );
        assert_eq!(
            names(&videos, MetaField::Length, SortDirection::Desc),
            [
                "unreadable.avi",
                "soundtrack.mp3",
                "tutorial.mkv",
                "recording.mp4"
            ]
        );
    }

    /// `details-opened-column.spec.ts`: opened files first (oldest first
    /// ascending, newest first descending), never-opened files last either
    /// way (among themselves by name, reversed descending, as
    /// `sortEntries` does), folders first.
    #[test]
    fn opened_keeps_never_opened_files_last_both_ways() {
        let docs = [
            ("report.pdf", false, None),
            ("presentation.pptx", false, Some(2000.0)),
            ("project", true, None),
            ("budget.xlsx", false, Some(1000.0)),
            ("notes.md", false, None),
        ];
        assert_eq!(
            names(&docs, MetaField::Opened, SortDirection::Asc),
            [
                "project",
                "budget.xlsx",
                "presentation.pptx",
                "notes.md",
                "report.pdf"
            ]
        );
        assert_eq!(
            names(&docs, MetaField::Opened, SortDirection::Desc),
            [
                "project",
                "presentation.pptx",
                "budget.xlsx",
                "report.pdf",
                "notes.md"
            ]
        );
    }

    /// Numbers (also negative ones) before text, text without regard to case,
    /// and files without a value last both ways.
    #[test]
    fn a_plugins_values_are_numbers_or_text() {
        let number = |v| Some(SortValue::Number(v));
        let text = |v: &str| Some(SortValue::Text(v.into()));
        let values = [
            text("Lost Temple"),
            None,
            number(12.0),
            text("fighting spirit"),
            number(-3.0),
        ];
        let rows = || {
            let rows = values.iter().enumerate();
            rows.map(|(i, value)| Row {
                index: i as u32,
                is_dir: false,
                name_rank: i,
                value: value.clone(),
            })
            .collect()
        };
        let field = MetaField::Plugin(PluginSort::by("test.replays:map"));
        assert_eq!(order(rows(), field, SortDirection::Asc), [4, 2, 3, 0, 1]);
        assert_eq!(order(rows(), field, SortDirection::Desc), [0, 3, 2, 4, 1]);
    }

    #[test]
    fn a_plugin_sort_keeps_its_spelling() {
        let sort = PluginSort::by("test.replays:map");
        assert_eq!(sort.wire(), "plugin:test.replays:map");
        assert_eq!(sort.key(), "test.replays:map");
        assert_eq!(PluginSort::from_wire(sort.wire()), Some(sort));
        assert_eq!(PluginSort::from_wire("plugin:"), None);
        assert_eq!(PluginSort::from_wire("size"), None);
    }

    #[test]
    fn malformed_values_count_as_unknown() {
        let odd = [
            ("b", false, Some(f64::NAN)),
            ("a", false, Some(-3.0)),
            ("c", false, Some(5.0)),
        ];
        assert_eq!(
            names(&odd, MetaField::Length, SortDirection::Asc),
            ["c", "a", "b"]
        );
    }

    /// Ties keep the listing's name order (the Name sort's collation), not
    /// a code-point order of their own: here the listing ranks the second
    /// row first.
    #[test]
    fn ties_follow_the_listing_name_order() {
        let tied = vec![
            Row {
                index: 0,
                is_dir: false,
                name_rank: 1,
                value: None,
            },
            Row {
                index: 1,
                is_dir: false,
                name_rank: 0,
                value: None,
            },
        ];
        assert_eq!(
            order(tied.clone(), MetaField::Length, SortDirection::Asc),
            [1, 0]
        );
        assert_eq!(order(tied, MetaField::Opened, SortDirection::Asc), [1, 0]);
    }
}
