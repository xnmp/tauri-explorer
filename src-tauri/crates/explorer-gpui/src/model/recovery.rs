//! File recovery's view state (`FileRecoveryDialog.svelte`,
//! `file-recovery-session.svelte.ts`, `domain/file-recovery.ts`). The
//! records, their inspection and every Restore / Discard / Forget are the
//! platform recovery runtime's (`model::mutations`); this holds only what
//! the dialog and the status-bar notice show, and orders the snapshots
//! that arrive.

use explorer_platform::files::recovery::model::RecoveryStorage;

use crate::model::mutations::{RecoveryChoice, RecoveryItem, RecoverySnapshot};

/// A destructive choice's confirmation (`recoveryConfirmation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub title: &'static str,
    pub body: String,
    pub confirm: &'static str,
}

#[derive(Debug, Default)]
pub struct Recovery {
    snapshot: Option<RecoverySnapshot>,
    /// The last list, subscription or action error.
    pub error: Option<String>,
    /// The record (id, generation) whose inspection is shown.
    inspected: Option<(String, u64)>,
    /// An inspection that failed: (id, generation, message).
    inspection_error: Option<(String, u64, String)>,
    /// The record an inspection or resolution is running for.
    pub busy: Option<String>,
    /// A destructive choice awaiting confirmation, bound to the generation
    /// it was offered for.
    pending: Option<(String, u64, RecoveryChoice)>,
}

impl Recovery {
    /// Adopts `snapshot` unless a newer one is already shown: replies and
    /// subscription pushes can arrive out of order.
    pub fn apply(&mut self, snapshot: RecoverySnapshot) {
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.revision > snapshot.revision)
        {
            return;
        }
        self.error = snapshot.error.clone();
        // A confirmation for a record that changed or lost the action closes.
        if let Some((id, generation, choice)) = &self.pending {
            let still = snapshot.items.iter().any(|item| {
                &item.id == id && item.generation == *generation && item.actions.contains(choice)
            });
            if !still {
                self.pending = None;
            }
        }
        self.snapshot = Some(snapshot);
    }

    pub fn items(&self) -> &[RecoveryItem] {
        self.snapshot.as_ref().map_or(&[], |s| s.items.as_slice())
    }

    /// The retained files' storage, once a list landed.
    pub fn storage(&self) -> Option<StorageSummary> {
        self.snapshot.as_ref().map(|s| summarize(&s.storage))
    }

    pub fn is_loaded(&self) -> bool {
        self.snapshot.is_some()
    }

    /// The status-bar notice (`FileRecoveryNotice.svelte`): shown while
    /// records need attention or recovery itself failed.
    pub fn notice(&self) -> Option<String> {
        if self.error.is_some() {
            return Some("Recovery needs attention".into());
        }
        match self.items().len() {
            0 => None,
            n => Some(format!("{n} to recover")),
        }
    }

    pub fn begin(&mut self, id: &str) -> bool {
        if self.busy.is_some() {
            return false;
        }
        self.busy = Some(id.to_string());
        true
    }

    /// An inspection of (`id`, its generation when asked) finished.
    pub fn inspected(&mut self, id: &str, result: Result<RecoverySnapshot, String>) {
        self.busy = None;
        match result {
            Ok(snapshot) => {
                let generation = snapshot
                    .items
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.generation);
                self.inspection_error = None;
                self.inspected = generation.map(|g| (id.to_string(), g));
                self.apply(snapshot);
            }
            Err(error) => {
                let generation = self.item(id).map_or(0, |item| item.generation);
                self.inspection_error = Some((id.to_string(), generation, error));
            }
        }
    }

    /// A resolution finished.
    pub fn resolved(&mut self, result: Result<RecoverySnapshot, String>) {
        self.busy = None;
        self.pending = None;
        match result {
            Ok(snapshot) => self.apply(snapshot),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn item(&self, id: &str) -> Option<&RecoveryItem> {
        self.items().iter().find(|item| item.id == id)
    }

    /// The inspection shown for `item`: only for the generation inspected.
    pub fn inspection(&self, item: &RecoveryItem) -> Option<Vec<String>> {
        let (id, generation) = self.inspected.as_ref()?;
        (*id == item.id && *generation == item.generation).then(|| retained_folders(item))
    }

    pub fn inspection_error(&self, item: &RecoveryItem) -> Option<&str> {
        let (id, generation, error) = self.inspection_error.as_ref()?;
        (*id == item.id && *generation == item.generation).then_some(error.as_str())
    }

    /// Asks for confirmation of a destructive `choice`; Restore needs none.
    pub fn request(&mut self, item: &RecoveryItem, choice: RecoveryChoice) -> bool {
        if confirmation(choice, item).is_none() {
            return false;
        }
        self.pending = Some((item.id.clone(), item.generation, choice));
        true
    }

    pub fn cancel_request(&mut self) {
        self.pending = None;
    }

    /// The confirmation open for `item`, if any.
    pub fn pending(&self, item: &RecoveryItem) -> Option<RecoveryChoice> {
        let (id, generation, choice) = self.pending.as_ref()?;
        (*id == item.id && *generation == item.generation).then_some(*choice)
    }
}

/// How much of the retained file budget is in use (`RecoveryStorageSummary`).
#[derive(Debug, Clone, PartialEq)]
pub struct StorageSummary {
    /// "1.5 GB of 10 GB · 3 of 1000 records".
    pub usage: String,
    /// 0 to 100, of the fuller of the two budgets; 0 when neither is known.
    pub percent: f32,
    pub at_capacity: bool,
    /// Why less may be reclaimable than it looks.
    pub notes: Vec<String>,
}

/// `summarizeRecoveryStorage`.
pub fn summarize(storage: &RecoveryStorage) -> StorageSummary {
    let share = |used: f64, budget: f64| {
        if budget > 0. {
            used / budget * 100.
        } else {
            0.
        }
    };
    let percent = share(storage.used_bytes as f64, storage.budget_bytes as f64)
        .max(share(storage.records as f64, storage.record_budget as f64))
        .min(100.);
    let count = |n: usize, one: &str, many: &str, rest: &str| {
        (n > 0).then(|| format!("{n} {} {rest}", if n == 1 { one } else { many }))
    };
    let notes = [
        count(
            storage.unavailable,
            "record is",
            "records are",
            "on an unavailable location and cannot be discarded",
        ),
        count(
            storage.unmeasured,
            "record has",
            "records have",
            "not been measured yet",
        ),
        storage.at_capacity.then(|| {
            "New overwrites will not retain a recoverable copy until space is freed".to_string()
        }),
    ];
    StorageSummary {
        usage: format!(
            "{} of {} \u{b7} {} of {} records",
            format_bytes(Some(storage.used_bytes)),
            format_bytes(Some(storage.budget_bytes)),
            storage.records,
            storage.record_budget
        ),
        percent: percent as f32,
        at_capacity: storage.at_capacity,
        notes: notes.into_iter().flatten().collect(),
    }
}

/// `formatRecoveryBytes`: at most one decimal, "unknown" when not measured
/// (never zero, ADR 0023).
pub fn format_bytes(bytes: Option<u64>) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let Some(bytes) = bytes else {
        return "unknown".into();
    };
    let (mut scaled, mut unit) = (bytes as f64, 0);
    while scaled >= 1024. && unit < UNITS.len() - 1 {
        scaled /= 1024.;
        unit += 1;
    }
    format!("{} {}", (scaled * 10.).round() / 10., UNITS[unit])
}

/// Every retained artifact folder of `item` (`retainedFolders`).
pub fn retained_folders(item: &RecoveryItem) -> Vec<String> {
    let mut folders = item.retained_paths.clone();
    if let Some(first) = &item.retained_path {
        if !folders.contains(first) {
            folders.insert(0, first.clone());
        }
    }
    folders
}

/// The WebView's confirmation texts (`recoveryConfirmation`).
pub fn confirmation(choice: RecoveryChoice, item: &RecoveryItem) -> Option<Confirmation> {
    match choice {
        RecoveryChoice::Restore => None,
        RecoveryChoice::Discard => Some(Confirmation {
            title: "Discard this recovery record?",
            body: "This permanently deletes any retained files and removes recovery and Undo for this operation. Files at their visible locations, including any you changed since, are kept as they are. It cannot be undone.".into(),
            confirm: "Discard recovery data",
        }),
        RecoveryChoice::Release => {
            let folders = retained_folders(item);
            let kept = if folders.is_empty() {
                "Any remaining recovery files stay where they are for you to review or delete."
                    .to_string()
            } else {
                format!(
                    "Any remaining recovery files stay in {} for you to review or delete.",
                    list_folders(&folders)
                )
            };
            Some(Confirmation {
                title: "Forget this recovery record?",
                body: format!("Nothing is deleted. File Recovery stops tracking this move and releases its locks; Undo is no longer available for it. {kept}"),
                confirm: "Forget record",
            })
        }
    }
}

fn list_folders(folders: &[String]) -> String {
    match folders {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, generation: u64, actions: Vec<RecoveryChoice>) -> RecoveryItem {
        RecoveryItem {
            id: id.into(),
            generation,
            original_path: "/home/u/report.txt".into(),
            retained_path: Some("/home/u/.r1".into()),
            retained_paths: vec!["/home/u/.r1".into(), "/mnt/x/.r2".into()],
            retained_bytes: None,
            status: "ready",
            message: "m".into(),
            actions,
        }
    }

    fn snap(revision: u64, items: Vec<RecoveryItem>) -> RecoverySnapshot {
        RecoverySnapshot {
            revision,
            items,
            storage: Default::default(),
            error: None,
        }
    }

    #[test]
    fn sizes_have_one_decimal_and_an_unmeasured_one_is_never_zero() {
        assert_eq!(format_bytes(None), "unknown");
        assert_eq!(format_bytes(Some(0)), "0 B");
        assert_eq!(format_bytes(Some(1023)), "1023 B");
        assert_eq!(format_bytes(Some(1536)), "1.5 KB");
        assert_eq!(format_bytes(Some(2 << 30)), "2 GB");
        assert_eq!(format_bytes(Some(u64::MAX)), "16777216 TB");
    }

    #[test]
    fn storage_reports_the_fuller_budget_and_explains_what_is_not_reclaimable() {
        let empty = summarize(&RecoveryStorage::default());
        assert_eq!(
            (empty.percent, empty.notes.len()),
            (0., 0),
            "no budget known"
        );
        let full = summarize(&RecoveryStorage {
            used_bytes: 1 << 20,
            budget_bytes: 4 << 20,
            records: 12,
            record_budget: 10,
            unmeasured: 2,
            unavailable: 1,
            at_capacity: true,
            ..Default::default()
        });
        assert_eq!(full.usage, "1 MB of 4 MB \u{b7} 12 of 10 records");
        assert_eq!(full.percent, 100., "records are the fuller budget, clamped");
        assert_eq!(
            full.notes,
            [
                "1 record is on an unavailable location and cannot be discarded",
                "2 records have not been measured yet",
                "New overwrites will not retain a recoverable copy until space is freed",
            ]
        );
    }

    #[test]
    fn an_older_snapshot_never_replaces_a_newer_one() {
        let mut r = Recovery::default();
        r.apply(snap(5, vec![item("a", 1, vec![])]));
        r.apply(snap(4, vec![]));
        assert_eq!(r.items().len(), 1, "a late reply is ignored");
        r.apply(snap(6, vec![]));
        assert!(r.items().is_empty());
    }

    #[test]
    fn the_notice_counts_records_and_flags_errors() {
        let mut r = Recovery::default();
        assert_eq!(r.notice(), None);
        r.apply(snap(1, vec![item("a", 1, vec![]), item("b", 1, vec![])]));
        assert_eq!(r.notice().as_deref(), Some("2 to recover"));
        r.error = Some("storage".into());
        assert_eq!(r.notice().as_deref(), Some("Recovery needs attention"));
    }

    #[test]
    fn an_inspection_belongs_to_the_generation_it_saw() {
        let mut r = Recovery::default();
        r.apply(snap(1, vec![item("a", 1, vec![])]));
        assert!(r.begin("a"));
        assert!(!r.begin("a"), "one action at a time");
        r.inspected(
            "a",
            Ok(snap(2, vec![item("a", 2, vec![RecoveryChoice::Restore])])),
        );
        let shown = r.item("a").cloned().unwrap();
        assert_eq!(
            r.inspection(&shown),
            Some(vec!["/home/u/.r1".into(), "/mnt/x/.r2".into()])
        );
        // The record moved on: the old inspection no longer describes it.
        r.apply(snap(3, vec![item("a", 3, vec![])]));
        let now = r.item("a").cloned().unwrap();
        assert_eq!(r.inspection(&now), None);
    }

    #[test]
    fn a_confirmation_closes_when_its_record_changes() {
        let mut r = Recovery::default();
        let a = item("a", 1, vec![RecoveryChoice::Discard]);
        r.apply(snap(1, vec![a.clone()]));
        assert!(
            !r.request(&a, RecoveryChoice::Restore),
            "restore needs no confirmation"
        );
        assert!(r.request(&a, RecoveryChoice::Discard));
        assert_eq!(r.pending(&a), Some(RecoveryChoice::Discard));
        r.apply(snap(2, vec![item("a", 2, vec![RecoveryChoice::Discard])]));
        assert_eq!(
            r.pending(r.item("a").unwrap()),
            None,
            "a stale confirmation closes"
        );
    }

    /// L:1582: a busy flag is settled by the operation that set it. Reclaim
    /// and per-item actions exclude each other, and each one's completion
    /// leaves the dialog idle.
    #[test]
    fn reclaim_and_item_actions_are_exclusive() {
        let mut r = Recovery::default();
        r.apply(snap(1, vec![item("a", 1, vec![RecoveryChoice::Restore])]));
        assert!(r.begin(""), "reclaim starts");
        assert!(!r.begin("a"), "an item action waits for the reclaim");
        r.resolved(Ok(snap(
            2,
            vec![item("a", 2, vec![RecoveryChoice::Restore])],
        )));
        assert!(r.busy.is_none(), "the reclaim settled its own flag");
        assert!(r.begin("a"));
        assert!(!r.begin(""), "a reclaim waits for the item action");
        r.inspected("a", Err("gone".into()));
        assert!(r.busy.is_none());
    }

    #[test]
    fn release_names_the_folders_it_keeps() {
        let c = confirmation(RecoveryChoice::Release, &item("a", 1, vec![])).unwrap();
        assert!(c.body.ends_with(
            "Any remaining recovery files stay in /home/u/.r1 and /mnt/x/.r2 for you to review or delete."
        ));
        assert_eq!(c.confirm, "Forget record");
        assert!(confirmation(RecoveryChoice::Restore, &item("a", 1, vec![])).is_none());
    }
}
