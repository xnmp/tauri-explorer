//! The shell's file mutation service (#2022 batch E): every rename, create,
//! delete, copy, move and Recycle Bin effect, and Undo/Redo over them.
//!
//! All history orchestration, admission, inverse execution and recovery
//! runtime wrappers live in `explorer_platform::file_history::service`.
//! This module adapts them for the GPUI shell (installing `model::platform`
//! on first construction, gating the test-only inverse hold, and formatting
//! shell labels and conflict facts).

use std::future::Future;
use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;

use explorer_platform::file_history::{service, MutationOutcome};
use explorer_platform::files::admission;
use explorer_platform::files::batch::FileBatchOutcome;
use explorer_platform::files::entry_plan::EntryPlan;
use explorer_platform::files::mutation::FileMutationReceipt;

pub use explorer_platform::file_history::model::{Action, ClientId, Direction, Summary};
pub use explorer_platform::file_history::service::{
    app_recovery_storage, runtime, transfer_outcome, ChangedDirs, Forward, HistoryReply, Transfer,
    TransferFailure, TransferMode, TransferOutcome,
};
pub use explorer_platform::files::copy_session::{
    Choice, Conflict, Control, Decision, Event, ItemOutcome, Outcome as SessionOutcome, Replaced,
};
pub use explorer_platform::files::recovery::model::{
    RecoveryChoice, RecoveryItem, RecoverySnapshot,
};

use crate::model::platform;

/// The WebView's toast label for a history action (`undoActionLabel`,
/// `src/lib/state/undo-helpers.ts`).
pub fn action_label(action: &Action) -> String {
    let base = |path: &str| crate::domain::wire::display(crate::domain::paths::basename(path));
    match action {
        Action::Rename { old_name, .. } => {
            format!("Renamed {}", crate::domain::wire::display(old_name))
        }
        Action::Move { dest_path, .. } => format!("Moved to {}", base(dest_path)),
        Action::Copy { copied_path, .. } => format!("Copied {}", base(copied_path)),
        Action::Replacement { path, .. } => format!("Replaced {}", base(path)),
        Action::Batch { label, .. } => label.clone(),
        Action::Delete { paths, .. } => format!(
            "Deleted {} item{}",
            paths.len(),
            if paths.len() > 1 { "s" } else { "" }
        ),
    }
}

#[cfg(any(test, feature = "test-support"))]
type InverseGate = (
    futures::channel::oneshot::Sender<u64>,
    futures::channel::oneshot::Receiver<()>,
);

/// The history service and the admission runtime every effect runs under.
pub struct Mutations {
    inner: Arc<service::MutationService>,
    /// Test seam: holds the next admitted Undo/Redo after `Histories::begin`
    /// and before disk execution (`file-history-lifetime.spec.ts`).
    #[cfg(any(test, feature = "test-support"))]
    inverse_gate: Mutex<Option<InverseGate>>,
}

impl Mutations {
    pub fn new(runtime: admission::Runtime) -> Arc<Self> {
        platform::install();
        Arc::new(Self {
            inner: service::MutationService::new(runtime),
            #[cfg(any(test, feature = "test-support"))]
            inverse_gate: Mutex::new(None),
        })
    }

    /// Test seam: holds the next admitted Undo/Redo right after
    /// `Histories::begin` and before disk execution. The returned receiver
    /// fires with the admitted entry ID; send on (or drop) the sender to
    /// release execution.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_next_inverse(
        &self,
    ) -> (
        futures::channel::oneshot::Receiver<u64>,
        futures::channel::oneshot::Sender<()>,
    ) {
        let (admitted_tx, admitted_rx) = futures::channel::oneshot::channel();
        let (release_tx, release_rx) = futures::channel::oneshot::channel();
        *self.inverse_gate.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((admitted_tx, release_rx));
        (admitted_rx, release_tx)
    }

    pub fn register(&self, client: ClientId) {
        self.inner.register(client);
    }

    pub fn retire(&self, client: ClientId) {
        self.inner.retire(client);
    }

    pub fn summary(&self, client: ClientId) -> Summary {
        self.inner.summary(client)
    }

    pub fn runtime(&self) -> &admission::Runtime {
        self.inner.runtime()
    }

    pub fn forward<T, F>(
        self: &Arc<Self>,
        client: ClientId,
        shared: bool,
        potential: Vec<String>,
        work: F,
    ) -> impl Future<Output = Forward<T>> + Send + 'static
    where
        T: Send + 'static,
        F: Future<Output = MutationOutcome<T>> + Send + 'static,
    {
        self.inner.forward(client, shared, potential, work)
    }

    pub fn execute(
        self: &Arc<Self>,
        client: ClientId,
        direction: Direction,
    ) -> impl Future<Output = HistoryReply> + Send + 'static {
        #[cfg(any(test, feature = "test-support"))]
        {
            let this = self.clone();
            self.inner
                .execute_with_hook(client, direction, move |entry_id| {
                    let gate = this
                        .inverse_gate
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    async move {
                        if let Some((admitted_tx, release_rx)) = gate {
                            let _ = admitted_tx.send(entry_id);
                            let _ = release_rx.await;
                        }
                    }
                })
        }
        #[cfg(not(any(test, feature = "test-support")))]
        self.inner.execute(client, direction)
    }

    pub fn entry(
        self: &Arc<Self>,
        client: ClientId,
        plan: EntryPlan,
    ) -> impl Future<Output = Forward<FileMutationReceipt>> + Send + 'static {
        self.inner.entry(client, plan)
    }

    pub fn archive(
        self: &Arc<Self>,
        client: ClientId,
        owner: explorer_platform::lifetime::Owner,
        events: Option<explorer_platform::archive::ProgressEvents>,
        job_id: u64,
        job: explorer_platform::archive::Job,
        potential: Vec<String>,
    ) -> impl Future<Output = Forward<String>> + Send + 'static {
        self.inner
            .archive(client, owner, events, job_id, job, potential)
    }

    pub fn delete(
        self: &Arc<Self>,
        client: ClientId,
        paths: Vec<String>,
        permanent: bool,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        self.inner.delete(client, paths, permanent)
    }

    pub fn restore_trash(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        self.inner.restore_trash(client, ids)
    }

    pub fn restore_trash_to(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
        destination: String,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        self.inner.restore_trash_to(client, ids, destination)
    }

    pub fn purge_trash(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        self.inner.purge_trash(client, ids)
    }

    pub fn transfer(
        self: &Arc<Self>,
        client: ClientId,
        transfer: Transfer,
        control: Arc<Control>,
        emit: impl Fn(Event) -> bool + Send + Sync + 'static,
    ) -> impl Future<Output = Forward<SessionOutcome>> + Send + 'static {
        self.inner.transfer(client, transfer, control, emit)
    }

    pub fn recovery_list(&self) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        self.inner.recovery_list()
    }

    pub fn recovery_subscribe(
        &self,
        owner: explorer_platform::lifetime::Owner,
        receive: impl Fn(&RecoverySnapshot) -> bool + Send + Sync + 'static,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        self.inner.recovery_subscribe(owner, receive)
    }

    pub fn recovery_retire_eligible(
        &self,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        self.inner.recovery_retire_eligible()
    }

    pub fn recovery_inspect(
        &self,
        id: String,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        self.inner.recovery_inspect(id)
    }

    pub fn recovery_resolve(
        &self,
        id: String,
        generation: u64,
        choice: RecoveryChoice,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        self.inner.recovery_resolve(id, generation, choice)
    }
}

/// The dragged `sources` a drop on folder `dest` acts on
/// (`dropIntoDirectory`, `isNoOpDropPath`): a folder cannot go into itself
/// or below itself, so it is left out silently and the rest of the drop
/// goes ahead. With `skip_resident`, an item already in `dest` is left out
/// too; otherwise it stays in, and the platform copies it beside itself
/// or, for a move, changes nothing. Empty: the drop does nothing there.
pub fn drop_sources(
    sources: &[std::path::PathBuf],
    dest: &std::path::Path,
    skip_resident: bool,
) -> Vec<std::path::PathBuf> {
    sources
        .iter()
        .filter(|source| !dest.starts_with(source))
        .filter(|source| !skip_resident || source.parent() != Some(dest))
        .cloned()
        .collect()
}

/// The user's answer to a conflict prompt. Dismissing the dialog in any way
/// (Esc, the close button, the backdrop) is `Cancel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The choice, and whether it goes for every such conflict left.
    Choose(Choice, bool),
    Cancel,
}

impl Answer {
    pub fn decision(self) -> Decision {
        let (choice, apply_to_all) = match self {
            Answer::Choose(choice, all) => (choice, all),
            Answer::Cancel => (Choice::Cancel, false),
        };
        Decision {
            choice,
            apply_to_all,
        }
    }
}

/// How many failed items a job's row names.
const NAMED: usize = 50;

/// What a copy or move of `sources` that did not wholly succeed says until
/// it is dismissed: "488 copied, 3 skipped, 9 failed", and each failed item
/// with its reason. `None` when nothing failed (#2485).
pub fn transfer_report(
    outcome: &TransferOutcome,
    sources: &[String],
    mode: TransferMode,
) -> Option<(String, Vec<(String, String)>)> {
    if let Some(error) = &outcome.error {
        return Some((error.clone(), Vec::new()));
    }
    let failures = &outcome.failures;
    match (sources, failures.as_slice()) {
        (_, []) => return None,
        // The row already names it.
        ([only], [failure]) if *only == failure.source => {
            return Some((failure.error.clone(), Vec::new()))
        }
        _ => {}
    }
    let done = match mode {
        TransferMode::Copy => "copied",
        TransferMode::Move => "moved",
    };
    let counts = [
        (outcome.done, done),
        (outcome.skipped, "skipped"),
        (failures.len(), "failed"),
    ];
    let summary: Vec<String> = counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    let mut named: Vec<(String, String)> = failures
        .iter()
        .take(NAMED)
        .map(|failure| {
            let name = crate::domain::paths::basename(&failure.source);
            (crate::domain::wire::display(name), failure.error.clone())
        })
        .collect();
    if let Some(more) = failures.len().checked_sub(NAMED).filter(|more| *more > 0) {
        named.push((format!("and {more} more"), String::new()));
    }
    Some((summary.join(", "), named))
}

/// The failed items of `outcome` that can run again, by the folder they were
/// to go into.
pub fn retries(outcome: &TransferOutcome) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for failure in outcome.failures.iter().filter(|f| f.retryable) {
        match groups.iter_mut().find(|(to, _)| *to == failure.destination) {
            Some((_, sources)) => sources.push(failure.source.clone()),
            None => groups.push((failure.destination.clone(), vec![failure.source.clone()])),
        }
    }
    groups
}

/// What the conflict prompt shows about one side of a conflict, so Replace
/// is not a blind choice (A:118, `af31067cc`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryFacts {
    /// Files with content only; a folder's size is not known without a walk.
    pub size: Option<u64>,
    /// Milliseconds since the Unix epoch.
    pub modified_ms: Option<i64>,
}

/// Epoch milliseconds of a platform time: RFC 3339 with its offset, or a
/// local `%Y-%m-%dT%H:%M:%S` (the listing's, an XDG trash record's) read as
/// local time, as the WebView's `new Date(iso)` reads it.
pub fn iso_millis(text: &str) -> Option<i64> {
    use chrono::TimeZone as _;
    chrono::DateTime::parse_from_rfc3339(text)
        .map(|t| t.timestamp_millis())
        .ok()
        .or_else(|| {
            let naive = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").ok()?;
            chrono::Local
                .from_local_datetime(&naive)
                .earliest()
                .map(|t| t.timestamp_millis())
        })
}

/// The (source, existing) facts of a platform conflict, whose times are
/// the listing's local `%Y-%m-%dT%H:%M:%S` (no offset), read as local time
/// as the WebView's `new Date(iso)` reads them (PIX-2(r): the age was
/// missing); an RFC 3339 time is read with its offset.
pub fn conflict_facts(conflict: &Conflict) -> (EntryFacts, EntryFacts) {
    let facts = |size: u64, modified: &str| EntryFacts {
        size: (size > 0).then_some(size),
        modified_ms: iso_millis(modified),
    };
    (
        facts(conflict.source_size, &conflict.source_modified),
        facts(conflict.dest_size, &conflict.dest_modified),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(source: &str, destination: &str, retryable: bool) -> TransferFailure {
        TransferFailure {
            source: source.into(),
            destination: destination.into(),
            error: format!("no {source}"),
            retryable,
        }
    }

    #[test]
    fn a_partly_failed_transfer_counts_and_names_what_happened() {
        let sources = ["/a/1".to_string(), "/a/2".into()];
        let outcome = TransferOutcome {
            done: 488,
            skipped: 3,
            failures: (0..60)
                .map(|n| failure(&format!("/a/{n}"), "/to", true))
                .collect(),
            ..Default::default()
        };
        let (summary, named) = transfer_report(&outcome, &sources, TransferMode::Copy).unwrap();
        assert_eq!(summary, "488 copied, 3 skipped, 60 failed");
        assert_eq!(named[0], ("0".into(), "no /a/0".into()));
        assert_eq!(named.len(), 51);
        assert_eq!(named[50].0, "and 10 more");
        let all_well = TransferOutcome {
            skipped: 1,
            ..Default::default()
        };
        assert_eq!(
            transfer_report(&all_well, &sources, TransferMode::Move),
            None
        );
    }

    #[test]
    fn one_failed_item_gives_its_reason_alone() {
        let outcome = TransferOutcome {
            failures: vec![failure("/a/1", "/to", true)],
            ..Default::default()
        };
        assert_eq!(
            transfer_report(&outcome, &["/a/1".into()], TransferMode::Copy),
            Some(("no /a/1".into(), Vec::new()))
        );
        // A file in a merged folder is not what the row names.
        let (summary, named) =
            transfer_report(&outcome, &["/a".into()], TransferMode::Move).unwrap();
        assert_eq!((summary.as_str(), named.len()), ("1 failed", 1));
    }

    #[test]
    fn a_retry_leaves_out_what_may_have_changed_files() {
        let outcome = TransferOutcome {
            failures: vec![
                failure("/a/1", "/to", true),
                failure("/a/album/2", "/to/album", true),
                failure("/a/3", "/to", false),
                failure("/a/4", "/to", true),
            ],
            ..Default::default()
        };
        assert_eq!(
            retries(&outcome),
            [
                ("/to".to_string(), vec!["/a/1".to_string(), "/a/4".into()]),
                ("/to/album".into(), vec!["/a/album/2".into()]),
            ]
        );
    }
}
