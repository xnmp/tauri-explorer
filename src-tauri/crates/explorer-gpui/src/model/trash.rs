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

use std::collections::HashMap;

use explorer_core::dir_arena::{DirArena, DirArenaBuilder};

pub use explorer_platform::files::batch::{FileBatchOutcome, FileFailure};
use explorer_platform::files::trash_inventory;
pub use explorer_platform::files::trash_inventory::{TrashEntry, TrashIssue, TrashListing};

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
    /// Shown as an info toast instead of `success`: everything was done, with
    /// something to know about it (no Undo for a network share, say).
    pub notice: Option<String>,
    /// Shown as an error toast.
    pub error: Option<String>,
    /// Trash refused these (wire paths); offer a confirmed permanent delete.
    pub trash_unavailable: Vec<String>,
}

/// A delete from the file list: `label` names the selection ("notes.txt" or
/// "3 items").
pub fn delete_report(outcome: &FileBatchOutcome, permanent: bool, label: &str) -> Report {
    let notice = warning_notice(outcome);
    // One toast shows at a time, so a failure carries the notice with it.
    let error = outcome.failure_message().map(|e| match &notice {
        Some(notice) => format!("Delete failed: {e}; {notice}"),
        None => format!("Delete failed: {e}"),
    });
    let notice = notice.filter(|_| error.is_none());
    let done = error.is_none() && notice.is_none() && !outcome.succeeded.is_empty();
    let success = done.then(|| {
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
        notice,
        error,
        trash_unavailable: outcome.trash_unavailable.clone(),
    }
}

/// The items deleted with a warning, and each distinct warning once.
fn warning_notice(outcome: &FileBatchOutcome) -> Option<String> {
    let paths: Vec<String> = outcome.warnings.iter().map(|w| w.path.clone()).collect();
    let mut messages: Vec<&str> = outcome.warnings.iter().map(|w| w.error.as_str()).collect();
    messages.sort_unstable();
    messages.dedup();
    (!paths.is_empty()).then(|| format!("{}: {}", selection_label(&paths), messages.join("; ")))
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
            notice: None,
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
        notice: None,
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

/// A trash listing as the pane lists it (`toTrashListing`,
/// `domain/trash.ts`): one row per item, named by its opaque ID so its path
/// is `trash://<id>` (`trashEntryPath`), with its kind, size and deletion
/// time in the listing's modified column; and the items by ID, which hold
/// the display names, origins and what restore and purge are given.
pub struct BinListing {
    pub arena: DirArena,
    pub entries: HashMap<String, TrashEntry>,
}

/// Builds the pane's listing of `entries` under [`LOCATION`]. An ID listed
/// twice is listed once.
pub fn bin_listing(entries: Vec<TrashEntry>) -> BinListing {
    let mut arena = DirArenaBuilder::with_capacity(LOCATION.to_string(), entries.len());
    let mut by_id = HashMap::with_capacity(entries.len());
    for entry in entries {
        if by_id.contains_key(&entry.id) {
            continue;
        }
        let deleted = entry
            .deleted_at
            .as_deref()
            .and_then(crate::model::mutations::iso_millis)
            .map(|ms| ms.div_euclid(1000));
        arena.push(
            entry.id.as_bytes(),
            entry.kind == "directory",
            entry.is_symlink,
            false,
            true,
            None,
            entry.size,
            deleted,
            0,
            None,
        );
        by_id.insert(entry.id.clone(), entry);
    }
    BinListing {
        arena: arena.build(),
        entries: by_id,
    }
}

/// The ID behind a bin row's path (`trash://<id>`).
pub fn entry_id(path: &str) -> Option<&str> {
    path.strip_prefix(LOCATION).filter(|id| !id.is_empty())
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

    /// `toTrashListing`: same-named items stay apart as `trash://<id>`
    /// rows, folders and links keep their kind, file sizes stay, and the
    /// deletion time (RFC 3339, or the XDG record's local time) is the
    /// row's date; an ID listed twice is listed once.
    #[test]
    fn the_bin_lists_each_item_by_id_with_its_kind_size_and_deletion_time() {
        let mut folder = entry("2", "a.txt", Some("/y/a.txt"), Some("2026-03-01T00:00:00Z"));
        folder.kind = "directory";
        let mut file = entry("1", "a.txt", Some("/x/a.txt"), None);
        file.size = 42;
        let listing = bin_listing(vec![file.clone(), folder, file]);
        let rows: Vec<_> = (0..listing.arena.len() as u32)
            .map(|i| {
                let r = listing.arena.row(i).unwrap();
                (r.path_wire(), r.is_dir(), r.size(), r.mtime_secs())
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("trash://1".to_string(), false, 42, None),
                ("trash://2".to_string(), true, 0, Some(1_772_323_200)),
            ]
        );
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.entries["2"].name, "a.txt");
        assert_eq!(entry_id("trash://2"), Some("2"));
        assert_eq!(entry_id(LOCATION), None);
        assert_eq!(entry_id("/home/a"), None);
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

    /// Deleting from `\\wsl.localhost` said "Delete failed" for a file that
    /// was gone: a network share has no Recycle Bin, which is a warning.
    #[test]
    fn a_delete_that_completed_with_a_warning_is_a_notice_not_a_failure() {
        let warned = |path: &str| FileFailure {
            path: path.into(),
            error: "Permanently deleted from a network share".into(),
        };
        let one = FileBatchOutcome {
            succeeded: vec!["/share/a.png".into()],
            warnings: vec![warned("/share/a.png")],
            ..Default::default()
        };
        let report = delete_report(&one, false, "a.png");
        assert_eq!(report.error, None);
        assert_eq!(report.success, None, "it did not go to the trash");
        assert_eq!(
            report.notice.as_deref(),
            Some("a.png: Permanently deleted from a network share")
        );

        let two = FileBatchOutcome {
            succeeded: vec!["/share/a.png".into(), "/share/b.png".into()],
            warnings: vec![warned("/share/a.png"), warned("/share/b.png")],
            ..Default::default()
        };
        assert_eq!(
            delete_report(&two, false, "2 items").notice.as_deref(),
            Some("2 items: Permanently deleted from a network share")
        );

        let partial = FileBatchOutcome {
            failed: vec![FileFailure {
                path: "/share/c.png".into(),
                error: "in use".into(),
            }],
            ..one
        };
        let report = delete_report(&partial, false, "2 items");
        assert_eq!(report.notice, None);
        assert_eq!(
            report.error.as_deref(),
            Some("Delete failed: /share/c.png: in use; a.png: Permanently deleted from a network share")
        );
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
