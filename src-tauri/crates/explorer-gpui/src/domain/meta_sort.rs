//! Sorting by values that are not in the listing (`sortEntries` "length",
//! #1531, "opened", #1525, and "resolution", #2275): these values resolve
//! after the folder is listed, so the order is recomputed as they land.
//! Pure: the pane supplies each row's value.

use explorer_core::SortDirection;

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
}

/// One row to order: its listing index, whether it is a folder, its place
/// in the listing's name order (the tie-break, so ties follow the same name
/// collation as the Name sort) and its value, if known.
#[derive(Debug, Clone)]
pub struct Row {
    pub index: u32,
    pub is_dir: bool,
    pub name_rank: usize,
    pub value: Option<f64>,
}

/// The listing indices in display order: folders first, then by `field`.
pub fn order(mut rows: Vec<Row>, field: MetaField, direction: SortDirection) -> Vec<u32> {
    let ascending = direction == SortDirection::Asc;
    let known = |v: Option<f64>| v.filter(|v| v.is_finite() && *v >= 0.0);
    rows.sort_by(|a, b| {
        use std::cmp::Ordering;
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
            _ => (known(a.value), known(b.value)),
        };
        let by_name = || a.name_rank.cmp(&b.name_rank);
        let comparison = match (field, va, vb) {
            (MetaField::Opened | MetaField::Resolution, Some(_), None) => return Ordering::Less,
            (MetaField::Opened | MetaField::Resolution, None, Some(_)) => return Ordering::Greater,
            (_, Some(x), Some(y)) => x.total_cmp(&y).then_with(by_name),
            (_, Some(_), None) => Ordering::Less,
            (_, None, Some(_)) => Ordering::Greater,
            (_, None, None) => by_name(),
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
                value: *value,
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
