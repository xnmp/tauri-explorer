//! Delete, the Recycle Bin and restore, over `explorer-platform` (#2022).
//!
//! Every effect is the platform's (`files::trash`, `files::trash_inventory`,
//! #2024, #2028), the same code the WebView runs:
//!
//! - **Permanent delete** captures each selected entry and checks its
//!   identity before removing it, and never descends into another
//!   filesystem (L:739).
//! - **Move to trash** follows ADR 0019: the home trash or a private
//!   per-volume trash, never a cross-device copy into the home trash. A
//!   volume without a usable trash (GVfs Google Drive, some FUSE mounts)
//!   refuses the item and reports it in `trash_unavailable`, for which the
//!   caller offers a confirmed permanent delete (L:1508, L:1550).
//! - **The Recycle Bin** lists the real trash with each item's original
//!   location ([`list`]), and restores (refusing an occupied destination or
//!   a missing original folder) or permanently deletes listed items by
//!   their opaque IDs only (L:863).
//!
//! The effects themselves run in `model::mutations`, admitted through the
//! recovery runtime and recorded in the window's Undo history; this module
//! lists the trash and words the reports.

use std::collections::HashSet;

pub use explorer_platform::files::batch::{FileBatchOutcome, FileFailure};
use explorer_platform::files::trash_inventory;
pub use explorer_platform::files::trash_inventory::{TrashEntry, TrashIssue, TrashListing};

use crate::domain::selection::Selection;
use crate::domain::status::KindCounts;
use crate::domain::{paths, trash_label, wire};
use crate::model::platform;

/// The pane location that shows the Recycle Bin (the WebView's `trash://`).
pub const LOCATION: &str = "trash://";

pub fn is_location(path: &str) -> bool {
    path.trim_end_matches('/') == "trash:"
}

/// Lists every trash source. Each listing replaces the platform's ID
/// registry, so restore and purge accept only IDs from the latest listing.
pub async fn list() -> Result<TrashListing, String> {
    platform::spawn(async move { trash_inventory::list().await.map_err(|e| e.to_string()) }).await
}

/// What a finished delete, restore or purge tells the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Shown as a success toast, when something was done and nothing failed.
    pub success: Option<String>,
    /// Shown as an error toast.
    pub error: Option<String>,
    /// Trash refused these (wire paths); offer a confirmed permanent delete.
    pub trash_unavailable: Vec<String>,
}

/// A delete from the file list: `label` names the selection ("notes.txt" or
/// "3 items").
pub fn delete_report(outcome: &FileBatchOutcome, permanent: bool, label: &str) -> Report {
    let error = outcome.error().map(|e| format!("Delete failed: {e}"));
    let success = (error.is_none() && !outcome.succeeded.is_empty()).then(|| {
        let verb = if permanent {
            "Deleted".to_string()
        } else {
            // "Recycle Bin" on Windows (#1919).
            trash_label::platform_trash_text("Moved to trash")
        };
        format!("{verb}: {label}")
    });
    Report {
        success,
        error,
        trash_unavailable: outcome.trash_unavailable.clone(),
    }
}

/// A restore from the Recycle Bin (`restoreSummary`, `domain/trash.ts`).
/// Outcomes are keyed by the original path, or by ID when the item was
/// refused before one was chosen.
pub fn restore_report(outcome: &FileBatchOutcome, requested: &[TrashEntry]) -> Report {
    restore_summary(outcome, |key| {
        requested
            .iter()
            .find(|e| e.original_path.as_deref() == Some(key) || e.id == key)
            .map_or_else(|| key.to_string(), |e| e.name.clone())
    })
}

/// Trash items dropped on `destination` (#1554, `restoreDroppedTrash`):
/// several restored at once name the folder.
pub fn restore_to_report(
    outcome: &FileBatchOutcome,
    requested: &[TrashEntry],
    destination: &str,
) -> Report {
    let mut report = restore_summary(outcome, |key| {
        requested
            .iter()
            .find(|e| e.id == key)
            .map_or_else(|| wire::display(paths::basename(key)), |e| e.name.clone())
    });
    if outcome.succeeded.len() > 1 && report.error.is_none() {
        report.success = Some(format!(
            "Restored {} items to {}",
            outcome.succeeded.len(),
            wire::display(destination)
        ));
    }
    report
}

/// `restoreSummary`: what restored, and every refusal by item.
fn restore_summary(outcome: &FileBatchOutcome, label: impl Fn(&str) -> String) -> Report {
    let mut problems: Vec<String> = outcome
        .failed
        .iter()
        .map(|f| format!("{}: {}", label(&f.path), f.error))
        .collect();
    problems.extend(outcome.uncertain.iter().map(|f| {
        format!(
            "{}: the outcome is uncertain; check {} before retrying ({})",
            label(&f.path),
            f.path,
            f.error
        )
    }));
    problems.extend(
        outcome
            .warnings
            .iter()
            .map(|f| format!("{}: {}", label(&f.path), f.error)),
    );
    if let Some(e) = &outcome.worker_error {
        problems.push(format!("The restore did not finish cleanly: {e}"));
    }
    let restored = &outcome.succeeded;
    let done = match restored.len() {
        0 => String::new(),
        1 => format!("Restored {} to {}", label(&restored[0]), restored[0]),
        n => format!("Restored {n} items"),
    };
    if problems.is_empty() {
        return Report {
            success: (!done.is_empty()).then_some(done),
            error: None,
            trash_unavailable: Vec::new(),
        };
    }
    let prefix = if done.is_empty() {
        String::new()
    } else {
        format!("{done}. ")
    };
    let noun = if problems.len() == 1 { "item" } else { "items" };
    Report {
        success: None,
        error: Some(format!(
            "{prefix}Could not restore {} {noun}: {}",
            problems.len(),
            problems.join("; ")
        )),
        trash_unavailable: Vec::new(),
    }
}

/// A permanent delete from the Recycle Bin; outcomes are keyed by ID.
pub fn purge_report(outcome: &FileBatchOutcome, requested: &[TrashEntry]) -> Report {
    let name = |id: &str| {
        requested
            .iter()
            .find(|e| e.id == id)
            .map_or_else(|| id.to_string(), |e| e.name.clone())
    };
    let named = |f: &FileFailure| FileFailure {
        path: name(&f.path),
        error: f.error.clone(),
    };
    let readable = FileBatchOutcome {
        succeeded: outcome.succeeded.iter().map(|id| name(id)).collect(),
        failed: outcome.failed.iter().map(named).collect(),
        uncertain: outcome.uncertain.iter().map(named).collect(),
        warnings: outcome.warnings.iter().map(named).collect(),
        worker_error: outcome.worker_error.clone(),
        unstarted: outcome.unstarted.iter().map(|id| name(id)).collect(),
        ..Default::default()
    };
    let label = match readable.succeeded.as_slice() {
        [one] => one.clone(),
        many => format!("{} items", many.len()),
    };
    delete_report(&readable, true, &label)
}

/// One message for unreadable trash sources (`trashIssuesMessage`).
pub fn issues_message(issues: &[TrashIssue]) -> Option<String> {
    let details = issues
        .iter()
        .map(|i| format!("{}: {}", i.source, i.error))
        .collect::<Vec<_>>()
        .join("; ");
    match issues.len() {
        0 => None,
        1 => Some(format!("Some trash items could not be shown. {details}")),
        n => Some(format!(
            "{n} trash locations could not be fully read. {details}"
        )),
    }
}

/// The folder an item was deleted from, for the "Original location" column
/// (`originalFolder`, `domain/trash.ts`).
pub fn original_folder(original_path: Option<&str>) -> Option<String> {
    let trimmed = original_path?.trim_end_matches(['/', '\\']);
    let cut = trimmed.rfind(['/', '\\'])?;
    if cut == 0 || trimmed[..cut].ends_with(':') {
        Some(trimmed[..=cut].to_string())
    } else {
        Some(trimmed[..cut].to_string())
    }
}

/// Recycle Bin columns, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    OriginalLocation,
    Deleted,
    Size,
}

/// The Recycle Bin view's state: the latest listing, its order, the
/// selection (keyed by entry ID) and the load in flight.
#[derive(Debug, Default)]
pub struct RecycleBin {
    entries: Vec<TrashEntry>,
    /// Entry IDs in display order.
    order: Vec<String>,
    sort: Option<(Column, bool)>,
    pub selection: Selection,
    /// The keyboard is on the list itself, not on a row: the WebView's
    /// `.file-list` takes the focus of a press off the rows (its
    /// `clearSelection` keeps the cursor), and a row takes it back on a
    /// press or an arrow key. Shift+F10 opens at whichever has it.
    pub keys_on_list: bool,
    loaded: bool,
    error: Option<String>,
    ticket: u64,
}

impl RecycleBin {
    /// Starts a listing; [`RecycleBin::apply`] accepts only the latest.
    pub fn begin_load(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }

    /// Applies a finished listing. Selected items that are gone drop out.
    pub fn apply(&mut self, ticket: u64, result: Result<Vec<TrashEntry>, String>) -> bool {
        if ticket != self.ticket {
            return false;
        }
        self.loaded = true;
        match result {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(e);
            }
        }
        self.reorder();
        let order = self.order.clone();
        self.selection.retain_listed(order.as_slice());
        true
    }

    /// Entering the bin selects its first entry, as entering a folder does
    /// (`navigateInternal`): any earlier choice in it is dropped, and an
    /// empty bin selects nothing.
    pub fn select_first(&mut self) {
        self.selection.reset();
        if let Some(first) = self.order.first().cloned() {
            self.selection.select_only(first);
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Entry IDs in display order (the selection's rows).
    pub fn order(&self) -> &[String] {
        &self.order
    }

    pub fn entry(&self, id: &str) -> Option<&TrashEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Entries in display order.
    pub fn rows(&self) -> impl Iterator<Item = &TrashEntry> {
        self.order.iter().filter_map(|id| self.entry(id))
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// The selected entries, in display order.
    pub fn selected(&self) -> Vec<TrashEntry> {
        self.selection
            .ordered(self.order.as_slice())
            .iter()
            .filter_map(|id| self.entry(id).cloned())
            .collect()
    }

    pub fn sort(&self) -> Option<(Column, bool)> {
        self.sort
    }

    /// A header click: sort by `column`, flipping direction on a repeat.
    pub fn click_sort(&mut self, column: Column) {
        self.sort = Some(match self.sort {
            Some((c, asc)) if c == column => (c, !asc),
            _ => (column, true),
        });
        self.reorder();
    }

    /// Newest deletion first by default, as a trash usually reads.
    fn reorder(&mut self) {
        let mut rows: Vec<&TrashEntry> = self.entries.iter().collect();
        // The listing's Name order (`explorer_core::collation`, #2073).
        let by_name = |a: &TrashEntry, b: &TrashEntry| {
            explorer_core::collation::cmp_wire_names(&a.name, &b.name)
        };
        match self.sort {
            None => {
                rows.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then_with(|| by_name(a, b)))
            }
            Some((column, asc)) => {
                rows.sort_by(|a, b| {
                    let ord = match column {
                        Column::Name => by_name(a, b),
                        Column::OriginalLocation => original_folder(a.original_path.as_deref())
                            .cmp(&original_folder(b.original_path.as_deref())),
                        Column::Deleted => a.deleted_at.cmp(&b.deleted_at),
                        Column::Size => a.size.cmp(&b.size),
                    }
                    .then_with(|| by_name(a, b));
                    if asc {
                        ord
                    } else {
                        ord.reverse()
                    }
                });
            }
        }
        let mut seen = HashSet::new();
        self.order = rows
            .into_iter()
            .filter(|e| seen.insert(e.id.clone()))
            .map(|e| e.id.clone())
            .collect();
    }
}

/// Status-bar counts for bin entries: folders, files and the files' bytes.
pub fn counts<'a>(entries: impl IntoIterator<Item = &'a TrashEntry>) -> KindCounts {
    entries.into_iter().fold(KindCounts::default(), |mut c, e| {
        if e.kind == "directory" {
            c.folders += 1;
        } else {
            c.files += 1;
            c.file_bytes += e.size;
        }
        c
    })
}

/// The "Original location" cell text.
pub fn location_text(entry: &TrashEntry) -> String {
    original_folder(entry.original_path.as_deref())
        .map(|f| wire::display(&f))
        .unwrap_or_default()
}

/// The label a delete toast uses for `entries` (wire paths).
pub fn selection_label(entries: &[String]) -> String {
    match entries {
        [one] => wire::display(paths::basename(one)),
        many => format!("{} items", many.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str, from: Option<&str>, deleted: Option<&str>) -> TrashEntry {
        TrashEntry {
            id: id.into(),
            name: name.into(),
            original_path: from.map(Into::into),
            deleted_at: deleted.map(Into::into),
            kind: "file",
            size: 1,
            is_symlink: false,
        }
    }

    #[test]
    fn original_folder_keeps_a_root_separator() {
        assert_eq!(original_folder(Some("/a/b.txt")).as_deref(), Some("/a"));
        assert_eq!(original_folder(Some("/b.txt")).as_deref(), Some("/"));
        assert_eq!(original_folder(Some("C:\\b.txt")).as_deref(), Some("C:\\"));
        assert_eq!(original_folder(Some("b.txt")), None);
        assert_eq!(original_folder(None), None);
    }

    #[test]
    fn listing_orders_newest_first_and_keeps_same_named_items_apart() {
        let mut bin = RecycleBin::default();
        let t = bin.begin_load();
        let rows = vec![
            entry("1", "a.txt", Some("/x/a.txt"), Some("2026-01-01T00:00:00Z")),
            entry("2", "a.txt", Some("/y/a.txt"), Some("2026-03-01T00:00:00Z")),
        ];
        assert!(bin.apply(t, Ok(rows)));
        assert_eq!(bin.order(), ["2", "1"]);
        bin.click_sort(Column::OriginalLocation);
        assert_eq!(bin.order(), ["1", "2"]);
        bin.click_sort(Column::OriginalLocation);
        assert_eq!(bin.order(), ["2", "1"]);
    }

    #[test]
    fn the_name_sort_follows_the_listings_collation() {
        let mut bin = RecycleBin::default();
        let t = bin.begin_load();
        let rows = vec![
            entry("1", "zed", None, None),
            entry("2", "Éclair", None, None),
        ];
        assert!(bin.apply(t, Ok(rows)));
        bin.click_sort(Column::Name);
        assert_eq!(bin.order(), ["2", "1"]);
    }

    #[test]
    fn entering_the_bin_selects_its_first_entry() {
        let mut bin = RecycleBin::default();
        let t = bin.begin_load();
        bin.apply(
            t,
            Ok(vec![
                entry("1", "a", None, None),
                entry("2", "b", None, None),
            ]),
        );
        bin.selection.select_only("2".into());
        bin.select_first();
        assert_eq!(
            bin.selection.cursor(),
            bin.order().first().map(String::as_str)
        );
        assert_eq!(bin.selected().len(), 1, "an earlier choice is dropped");
        let t = bin.begin_load();
        bin.apply(t, Ok(Vec::new()));
        bin.select_first();
        assert!(bin.selection.is_empty(), "an empty bin selects nothing");
    }

    #[test]
    fn a_stale_listing_is_ignored_and_vanished_items_leave_the_selection() {
        let mut bin = RecycleBin::default();
        let first = bin.begin_load();
        let second = bin.begin_load();
        assert!(!bin.apply(first, Ok(vec![entry("1", "a", None, None)])));
        assert!(bin.apply(
            second,
            Ok(vec![
                entry("1", "a", None, None),
                entry("2", "b", None, None)
            ])
        ));
        bin.selection
            .select_paths(["1".to_string(), "2".to_string()]);
        let third = bin.begin_load();
        bin.apply(third, Ok(vec![entry("2", "b", None, None)]));
        assert_eq!(
            bin.selected()
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["2"]
        );
    }

    #[test]
    fn restore_report_names_items_and_lists_every_refusal() {
        let requested = [
            entry("1", "a.txt", Some("/x/a.txt"), None),
            entry("2", "b.txt", Some("/x/b.txt"), None),
        ];
        let ok = FileBatchOutcome {
            succeeded: vec!["/x/a.txt".into()],
            ..Default::default()
        };
        assert_eq!(
            restore_report(&ok, &requested).success.as_deref(),
            Some("Restored a.txt to /x/a.txt")
        );
        let partial = FileBatchOutcome {
            succeeded: vec!["/x/a.txt".into()],
            failed: vec![FileFailure {
                path: "/x/b.txt".into(),
                error: "already exists".into(),
            }],
            ..Default::default()
        };
        let report = restore_report(&partial, &requested);
        assert_eq!(report.success, None);
        assert_eq!(
            report.error.as_deref(),
            Some("Restored a.txt to /x/a.txt. Could not restore 1 item: b.txt: already exists")
        );
    }

    #[test]
    fn delete_report_offers_permanent_delete_only_for_refused_items() {
        let outcome = FileBatchOutcome {
            succeeded: vec!["/a".into()],
            failed: vec![FileFailure {
                path: "/gvfs/b".into(),
                error: "no usable trash".into(),
            }],
            trash_unavailable: vec!["/gvfs/b".into()],
            ..Default::default()
        };
        let report = delete_report(&outcome, false, "2 items");
        assert_eq!(report.trash_unavailable, ["/gvfs/b"]);
        assert!(report.success.is_none());
        assert!(report.error.unwrap().contains("/gvfs/b: no usable trash"));
    }

    #[test]
    fn counts_split_folders_from_files_and_sum_file_bytes() {
        let mut folder = entry("1", "d", None, None);
        folder.kind = "directory";
        folder.size = 4096;
        let mut file = entry("2", "f", None, None);
        file.size = 10;
        let c = counts([&folder, &file]);
        assert_eq!((c.folders, c.files, c.file_bytes), (1, 1, 10));
        assert_eq!(counts([]), KindCounts::default());
    }

    #[test]
    fn issues_join_into_one_message() {
        assert_eq!(issues_message(&[]), None);
        let one = [TrashIssue {
            source: "/mnt/x".into(),
            error: "denied".into(),
        }];
        assert_eq!(
            issues_message(&one).as_deref(),
            Some("Some trash items could not be shown. /mnt/x: denied")
        );
    }
}
