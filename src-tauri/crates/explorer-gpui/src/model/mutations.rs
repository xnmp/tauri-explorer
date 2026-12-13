//! The shell's file mutation service (#2022 batch E): every rename, create,
//! delete, copy, move and Recycle Bin effect, and Undo/Redo over them.
//!
//! Nothing here touches the filesystem itself. The effects, their admission
//! and their receipts are `explorer-platform`'s (`files::entry_execution`,
//! `files::trash`, `files::trash_inventory`, the `files::copy_session`
//! transfer engine with `NativeWork` / `move_session::MoveWork`), admitted
//! through the recovery runtime on Linux (`files::admission::Runtime`), the
//! code the Tauri app runs. History is the platform's `file_history` model:
//! this module is only the service around it, the counterpart of the app's
//! `src-tauri/src/file_history/mod.rs` (whose window registrations and IPC
//! are Tauri's), so its rules are the app's:
//!
//! - One reservation covers a whole forward operation (`begin_forward`), so
//!   Undo cannot start while it runs, and the receipt it settles into
//!   history (`file_mutation::*_outcome`, `action::prepare_forward`) is the
//!   only source of an inverse. A multi-item copy or move is one `Batch`
//!   entry: one Undo reverts the whole drop (#163).
//! - A committed effect without a safe inverse still invalidates Redo.
//! - Work runs as its own task on the platform runtime and settles even if
//!   the window that started it closes; a panic settles as an uncertain
//!   effect over every directory it could have touched.
//! - Undo/Redo name the entry they expect (`Histories::begin`), and a
//!   partial result stays in history as a fresh entry for what is left.
//!
//! Clients are windows (`ui::mutations`). `shared` entries appear in every
//! client's history, for drags between windows.

use std::future::Future;
use std::sync::{Arc, Mutex};

use explorer_platform::error::AppError;
use explorer_platform::file_history::model::{Execution, ForwardEffect, Histories};
use explorer_platform::file_history::{action, execution, plan, MutationOutcome};
use explorer_platform::file_mutation;
use explorer_platform::files::batch::{BatchPlan, FileBatchOutcome};
use explorer_platform::files::copy_session::{self, Request};
use explorer_platform::files::entry_plan::EntryPlan;
use explorer_platform::files::mutation::FileMutationReceipt;
use explorer_platform::files::{admission, entry_execution, move_execution, move_plan, trash};
use explorer_platform::files::{move_session, trash_artifact, trash_inventory};
use explorer_platform::platform::TrashRestore;

pub use explorer_platform::file_history::model::{Action, ClientId, Direction, Summary};
pub use explorer_platform::files::copy_session::{
    Choice, Conflict, Control, Decision, Event, ItemOutcome, Outcome as SessionOutcome,
};
pub use explorer_platform::files::recovery::model::{
    RecoveryChoice, RecoveryItem, RecoverySnapshot,
};

use crate::model::platform;

/// What a forward operation reports once history has settled it.
#[derive(Debug)]
pub struct Forward<T> {
    pub result: Result<T, String>,
    /// Completed work's diagnostics (and a history that could not record an
    /// inverse); never an error.
    pub warning: Option<String>,
    /// Directories whose listings the effect changed (wire paths).
    pub affected: Vec<String>,
}

/// What an Undo or Redo reports.
#[derive(Debug, Default)]
pub struct HistoryReply {
    /// The action that ran, for the toast ("Undo: Renamed notes.md").
    pub action: Option<Action>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    /// Directories it changed, or could have changed.
    pub affected: Vec<String>,
}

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

type InverseGate = (
    futures::channel::oneshot::Sender<u64>,
    futures::channel::oneshot::Receiver<()>,
);

/// The history service and the admission runtime every effect runs under.
pub struct Mutations {
    histories: Mutex<Histories>,
    runtime: admission::Runtime,
    /// Test seam: holds the next admitted Undo/Redo after `Histories::begin`
    /// and before disk execution (`file-history-lifetime.spec.ts`).
    inverse_gate: Mutex<Option<InverseGate>>,
}

/// An inverse reservation taken when Undo/Redo is asked for
/// ([`Mutations::execute`]). A future dropped before it runs finishes with an
/// unchanged error instead of stranding `busy`.
struct PendingInverse {
    mutations: Arc<Mutations>,
    reservation: Option<explorer_platform::file_history::model::Reservation>,
}

impl Drop for PendingInverse {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take() {
            self.mutations.histories().finish(
                reservation,
                &Execution {
                    error: Some("Undo cancelled before execution".into()),
                    ..Execution::default()
                },
            );
        }
    }
}

/// A forward reservation taken when the effect is asked for
/// ([`Mutations::forward`]). A future dropped before it settles (never
/// polled, or cancelled) releases its slot as unchanged, so no pending
/// entry is stranded.
struct Reserved {
    mutations: Arc<Mutations>,
    reservation: Option<explorer_platform::file_history::model::ForwardReservation>,
}

impl Drop for Reserved {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take() {
            self.mutations
                .histories()
                .finish_forward(reservation, ForwardEffect::Unchanged);
        }
    }
}

impl Mutations {
    pub fn new(runtime: admission::Runtime) -> Arc<Self> {
        Arc::new(Self {
            histories: Mutex::new(Histories::default()),
            runtime,
            inverse_gate: Mutex::new(None),
        })
    }

    /// Test seam: holds the next admitted Undo/Redo right after
    /// `Histories::begin` and before disk execution. The returned receiver
    /// fires with the admitted entry ID; send on (or drop) the sender to
    /// release execution.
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

    fn histories(&self) -> std::sync::MutexGuard<'_, Histories> {
        self.histories.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register(&self, client: ClientId) {
        self.histories().register(client);
    }

    /// The window closed: its history goes. Accepted work keeps its own
    /// reservation and still settles (into the other clients' histories).
    pub fn retire(&self, client: ClientId) {
        self.histories().retire(client);
    }

    pub fn summary(&self, client: ClientId) -> Summary {
        self.histories().summary(client)
    }

    pub fn runtime(&self) -> &admission::Runtime {
        &self.runtime
    }

    /// Runs one forward effect under a history reservation and settles it
    /// (the app's `file_history::run_forward`). `potential` names every
    /// directory the work could change, refreshed if it panics.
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
        let this = self.clone();
        // Reserved now, when the effect is asked for (the app reserves when
        // its command arrives), not when the future first runs: a window
        // that closes right after asking retires its history client, and
        // the work it already asked for must still run and settle.
        let reserved = this
            .histories()
            .begin_forward(client, shared)
            .map(|reservation| Reserved {
                mutations: this.clone(),
                reservation: Some(reservation),
            });
        async move {
            let mut reserved = match reserved {
                Ok(reserved) => reserved,
                Err(error) => {
                    return Forward {
                        result: Err(error),
                        warning: None,
                        affected: Vec::new(),
                    }
                }
            };
            let outcome = match platform::spawn_supervised(work).await {
                Ok(outcome) => outcome,
                Err(error) => MutationOutcome {
                    result: Err(AppError::Other(format!(
                        "The file operation was interrupted; inspect the affected files: {error}"
                    ))),
                    effect: ForwardEffect::Changed(None),
                    warning: None,
                    affected: potential,
                },
            };
            let (effect, history_warning) = match outcome.effect {
                ForwardEffect::Changed(Some(action)) => {
                    match action::prepare_forward(action, TrashRestore::HOST) {
                        Ok(retained) => (ForwardEffect::Changed(retained.action), retained.warning),
                        Err(error) => (
                            ForwardEffect::Changed(None),
                            Some(format!(
                                "File operation completed, but its Undo history could not be recorded: {error}"
                            )),
                        ),
                    }
                }
                effect => (effect, None),
            };
            if let Some(reservation) = reserved.reservation.take() {
                this.histories().finish_forward(reservation, effect);
            }
            let warnings: Vec<String> = [outcome.warning, history_warning]
                .into_iter()
                .flatten()
                .collect();
            Forward {
                result: outcome.result.map_err(|e| e.to_string()),
                warning: (!warnings.is_empty()).then(|| warnings.join("\n")),
                affected: outcome.affected,
            }
        }
    }

    /// Undo or Redo the client's newest entry (the app's
    /// `file_history_execute`; the WebView's `undoStore.perform`).
    /// Admits synchronously when asked so a window closing right after
    /// invoking Undo still settles its accepted work.
    pub fn execute(
        self: &Arc<Self>,
        client: ClientId,
        direction: Direction,
    ) -> impl Future<Output = HistoryReply> + Send + 'static {
        let this = self.clone();
        let admitted: Result<(PendingInverse, u64), String> = {
            let mut histories = this.histories();
            let summary = histories.summary(client);
            let expected = match direction {
                Direction::Undo => summary.undo_id,
                Direction::Redo => summary.redo_id,
            };
            match expected {
                None => Err(if summary.busy {
                    "File operations are still in progress".into()
                } else if direction == Direction::Undo {
                    "Nothing to undo".into()
                } else {
                    "Nothing to redo".into()
                }),
                Some(expected) => histories.begin(client, direction, expected).map(|res| {
                    (
                        PendingInverse {
                            mutations: this.clone(),
                            reservation: Some(res),
                        },
                        expected,
                    )
                }),
            }
        };
        let gate = if admitted.is_ok() {
            this.inverse_gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
        } else {
            None
        };
        async move {
            let (mut pending, entry_id) = match admitted {
                Ok(pair) => pair,
                Err(error) => {
                    return HistoryReply {
                        error: Some(error),
                        ..Default::default()
                    }
                }
            };
            if let Some((admitted_tx, release_rx)) = gate {
                let _ = admitted_tx.send(entry_id);
                let _ = release_rx.await;
            }
            let action = pending
                .reservation
                .as_ref()
                .expect("reservation held until finish")
                .action
                .clone();
            let prepared = plan::Prepared::new(action, direction);
            let potential = prepared.affected_dirs();
            let operations = ShellOperations {
                runtime: this.runtime.clone(),
            };
            let run = platform::spawn_supervised(async move {
                execution::execute_prepared(prepared, &operations).await
            })
            .await;
            let (result, affected) = match run {
                Ok(result) => {
                    let affected = execution_affected(&result);
                    (result, affected)
                }
                Err(error) => (
                    Execution {
                        error: Some(format!(
                            "Undo was interrupted; inspect the affected files before continuing: {error}"
                        )),
                        ..Execution::default()
                    },
                    potential,
                ),
            };
            if let Some(reservation) = pending.reservation.take() {
                this.histories().finish(reservation, &result);
            }
            HistoryReply {
                action: result.completed,
                error: result.error,
                warnings: result.warnings,
                affected,
            }
        }
    }

    /// Rename, new folder or new file.
    pub fn entry(
        self: &Arc<Self>,
        client: ClientId,
        plan: EntryPlan,
    ) -> impl Future<Output = Forward<FileMutationReceipt>> + Send + 'static {
        let potential = plan.affected_dirs();
        let runtime = self.runtime.clone();
        self.forward(client, false, potential, async move {
            settle_entry(entry_execution::execute(plan, &runtime).await)
        })
    }

    /// Compress to ZIP or extract one (`explorer_platform::archive::run`),
    /// settled as one forward history entry like the app's `archive.rs`:
    /// it holds the history while it runs, and its effect (no inverse)
    /// clears Redo. `job_id` keys progress and `archive::cancel_*`;
    /// `owner`'s retirement cancels it.
    pub fn archive(
        self: &Arc<Self>,
        client: ClientId,
        owner: explorer_platform::lifetime::Owner,
        events: Option<explorer_platform::archive::ProgressEvents>,
        job_id: u64,
        job: explorer_platform::archive::Job,
        potential: Vec<String>,
    ) -> impl Future<Output = Forward<String>> + Send + 'static {
        let runtime = self.runtime.clone();
        self.forward(
            client,
            false,
            potential,
            explorer_platform::archive::run(owner, runtime, events, Some(job_id), job),
        )
    }

    /// Move to trash, or delete permanently.
    pub fn delete(
        self: &Arc<Self>,
        client: ClientId,
        paths: Vec<String>,
        permanent: bool,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        let mut potential: Vec<String> = paths
            .iter()
            .flat_map(|p| file_mutation::parent(p))
            .collect();
        potential.sort_unstable();
        potential.dedup();
        let runtime = self.runtime.clone();
        self.forward(client, false, potential, async move {
            let plan = match BatchPlan::new(paths) {
                Ok(plan) => plan,
                Err(error) => return unchanged(AppError::InvalidPath(error)),
            };
            match trash::delete(plan, &runtime, permanent).await {
                Ok(result) => file_mutation::delete_outcome(result, permanent),
                Err(error) => unchanged(error),
            }
        })
    }

    /// Restores Recycle Bin items (listed IDs) to where they came from. Not
    /// undoable, but it supersedes Redo (the app's `restore_trash_items`).
    pub fn restore_trash(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        let runtime = self.runtime.clone();
        self.forward(client, false, Vec::new(), async move {
            file_mutation::restore_outcome(trash_inventory::restore(ids, &runtime).await)
        })
    }

    /// Restores Recycle Bin items into `destination` (a drop, #1554).
    pub fn restore_trash_to(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
        destination: String,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        let runtime = self.runtime.clone();
        self.forward(client, false, vec![destination.clone()], async move {
            let native = match explorer_platform::wire_path::decode(&destination) {
                Ok(native) => native.into_owned(),
                Err(error) => return unchanged(error),
            };
            let mut outcome = file_mutation::restore_outcome(
                trash_inventory::restore_to(ids, native, &runtime).await,
            );
            if outcome
                .result
                .as_ref()
                .is_ok_and(|r| !r.succeeded.is_empty())
            {
                outcome.affected.push(destination);
            }
            outcome
        })
    }

    /// Permanently deletes Recycle Bin items. Never undoable.
    pub fn purge_trash(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        let runtime = self.runtime.clone();
        self.forward(client, false, Vec::new(), async move {
            match trash_inventory::delete(ids, &runtime).await {
                Ok(result) => {
                    let changed = !result.succeeded.is_empty()
                        || !result.uncertain.is_empty()
                        || result.worker_error.is_some();
                    MutationOutcome {
                        result: Ok(result),
                        warning: None,
                        effect: if changed {
                            ForwardEffect::Changed(None)
                        } else {
                            ForwardEffect::Unchanged
                        },
                        affected: Vec::new(),
                    }
                }
                Err(error) => unchanged(error),
            }
        })
    }

    /// One ordered copy or move session (the app's `copy_entries` /
    /// `move_entries`). `emit` receives the session's events (conflicts,
    /// progress, completions) from a worker thread; a conflict waits for
    /// `control.resolve`, and `control` cancels.
    pub fn transfer(
        self: &Arc<Self>,
        client: ClientId,
        transfer: Transfer,
        control: Arc<Control>,
        emit: impl Fn(Event) -> bool + Send + Sync + 'static,
    ) -> impl Future<Output = Forward<SessionOutcome>> + Send + 'static {
        let Transfer {
            mode,
            sources,
            destination,
            shared,
        } = transfer;
        let request = Request::new(sources.clone(), destination.clone());
        let runtime = self.runtime.clone();
        let mut potential = vec![destination.clone()];
        if mode == TransferMode::Move {
            potential.extend(sources.iter().flat_map(|s| file_mutation::parent(s)));
            potential.sort_unstable();
            potential.dedup();
        }
        self.forward(client, shared, potential, async move {
            let request = match request {
                Ok(request) => request,
                Err(error) => return unchanged(error),
            };
            let job_id = 0;
            match mode {
                TransferMode::Copy => {
                    let work = copy_session::NativeWork {
                        job_id,
                        #[cfg(target_os = "linux")]
                        runtime,
                    };
                    #[cfg(not(target_os = "linux"))]
                    let _ = runtime;
                    let result = copy_session::run(request, control, work, emit).await;
                    file_mutation::copy_session_outcome(result, destination)
                }
                TransferMode::Move => {
                    let work = move_session::MoveWork { job_id, runtime };
                    let result = copy_session::run(request, control, work, emit).await;
                    file_mutation::move_session_outcome(result, &sources, destination)
                }
            }
        })
    }

    /// The interrupted operations recovery can restore or discard.
    pub fn recovery_list(&self) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            platform::spawn(async move { runtime.list().await.map_err(|e| e.to_string()) })
        }
        #[cfg(not(target_os = "linux"))]
        std::future::ready(Ok(empty_snapshot()))
    }

    /// Lists the records now and calls `receive` with every later change
    /// until `owner` retires (the app's `file_recovery_subscribe`).
    pub fn recovery_subscribe(
        &self,
        owner: explorer_platform::lifetime::Owner,
        receive: impl Fn(&RecoverySnapshot) -> bool + Send + Sync + 'static,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        #[cfg(target_os = "linux")]
        {
            static NEXT_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let token = NEXT_TOKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let runtime = self.runtime.clone();
            platform::spawn(async move {
                runtime
                    .subscribe(owner, token, receive)
                    .await
                    .map_err(|e| e.to_string())
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (owner, receive);
            std::future::ready(Ok(empty_snapshot()))
        }
    }

    /// Runs one bounded retention pass ("Reclaim space").
    pub fn recovery_retire_eligible(
        &self,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            platform::spawn(
                async move { runtime.retire_eligible().await.map_err(|e| e.to_string()) },
            )
        }
        #[cfg(not(target_os = "linux"))]
        std::future::ready(Ok(empty_snapshot()))
    }

    /// Inspects one record: what restoring or discarding it would do.
    pub fn recovery_inspect(
        &self,
        id: String,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            platform::spawn(async move { runtime.inspect(id).await.map_err(|e| e.to_string()) })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = id;
            std::future::ready(Err(UNSUPPORTED.to_string()))
        }
    }

    /// Restores, discards or releases one record at the generation the user saw.
    pub fn recovery_resolve(
        &self,
        id: String,
        generation: u64,
        choice: RecoveryChoice,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            platform::spawn(async move {
                runtime
                    .resolve(id, generation, choice)
                    .await
                    .map_err(|e| e.to_string())
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (id, generation, choice);
            std::future::ready(Err(UNSUPPORTED.to_string()))
        }
    }
}

#[cfg(not(target_os = "linux"))]
const UNSUPPORTED: &str = "Native file recovery is not yet supported on this platform";

#[cfg(not(target_os = "linux"))]
fn empty_snapshot() -> RecoverySnapshot {
    RecoverySnapshot {
        revision: 0,
        items: vec![],
        storage: Default::default(),
        error: None,
    }
}

/// One copy or move request: wire `sources` into wire `destination`.
/// `shared` puts its history entry in every window's history (a drag
/// between windows).
#[derive(Debug, Clone)]
pub struct Transfer {
    pub mode: TransferMode,
    pub sources: Vec<String>,
    pub destination: String,
    pub shared: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferMode {
    Copy,
    Move,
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
    Replace { all: bool },
    Skip { all: bool },
    Cancel,
}

impl Answer {
    pub fn decision(self) -> Decision {
        let (choice, apply_to_all) = match self {
            Answer::Replace { all } => (Choice::Overwrite, all),
            Answer::Skip { all } => (Choice::Skip, all),
            Answer::Cancel => (Choice::Cancel, false),
        };
        Decision {
            choice,
            apply_to_all,
        }
    }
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

/// What a finished copy or move reports back to the pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferOutcome {
    /// Entries created in the destination (wire paths).
    pub created: Vec<String>,
    /// Requested sources that are no longer at their old path (moves).
    pub moved_sources: Vec<String>,
    /// Items that failed, or whose effect is uncertain, and session errors.
    pub errors: Vec<String>,
    /// Completed work's diagnostics.
    pub warnings: Vec<String>,
    pub cancelled: bool,
    /// Directories whose listings changed.
    pub affected: Vec<String>,
}

/// Reads a settled session: items are positional, so `sources[i]` is the
/// requested spelling of item `i`.
pub fn transfer_outcome(
    forward: Forward<SessionOutcome>,
    sources: &[String],
    mode: TransferMode,
) -> TransferOutcome {
    let mut out = TransferOutcome {
        affected: forward.affected,
        warnings: forward.warning.into_iter().collect(),
        ..Default::default()
    };
    match forward.result {
        Err(error) => out.errors.push(error),
        Ok(session) => {
            out.cancelled = session.cancelled;
            out.warnings.extend(session.warnings);
            for (index, item) in session.items.into_iter().enumerate() {
                match item {
                    ItemOutcome::Succeeded { receipt } => {
                        if receipt.unchanged {
                            continue;
                        }
                        out.created.push(receipt.path.clone());
                        if mode == TransferMode::Move {
                            out.moved_sources.extend(sources.get(index).cloned());
                        }
                        out.warnings.extend(receipt.warning);
                    }
                    ItemOutcome::Failed { error } | ItemOutcome::Uncertain { error } => {
                        out.errors.push(error)
                    }
                    ItemOutcome::Skipped | ItemOutcome::Unstarted => {}
                }
            }
        }
    }
    out
}

fn unchanged<T>(error: AppError) -> MutationOutcome<T> {
    MutationOutcome {
        result: Err(error),
        effect: ForwardEffect::Unchanged,
        warning: None,
        affected: Vec::new(),
    }
}

/// The app's `file_mutation::settle_entry`: a rename's receipt becomes its
/// inverse; a create is recorded without one (it still supersedes Redo).
fn settle_entry(outcome: entry_execution::Outcome) -> MutationOutcome<FileMutationReceipt> {
    let changed = admission::changed(&outcome.completion.result);
    let warning = outcome.completion.warning;
    let effect = if outcome.completion.result.is_ok() {
        match outcome.rename {
            Some((old, new)) if old == new => ForwardEffect::Unchanged,
            Some((old, new)) => file_mutation::rename_effect(
                explorer_platform::wire_path::encode_path(&outcome.target).into_owned(),
                old,
                new,
            ),
            None => ForwardEffect::Changed(None),
        }
    } else if changed {
        ForwardEffect::Changed(None)
    } else {
        ForwardEffect::Unchanged
    };
    let affected = if matches!(effect, ForwardEffect::Changed(_)) {
        outcome.affected
    } else {
        Vec::new()
    };
    MutationOutcome {
        result: outcome.completion.result,
        effect,
        warning,
        affected,
    }
}

fn execution_affected(result: &Execution) -> Vec<String> {
    let mut affected: Vec<_> = result
        .completed
        .iter()
        .chain(&result.uncertain)
        .flat_map(action::affected_dirs)
        .chain(result.refresh_dirs.iter().cloned())
        .collect();
    affected.sort_unstable();
    affected.dedup();
    affected
}

/// Inverse effects, admitted exactly as forward ones (L:740, L:749): the
/// app's `NativeOperations` without its plugin provenance hooks.
struct ShellOperations {
    runtime: admission::Runtime,
}

fn operation_error(error: AppError) -> execution::OperationError {
    match error {
        AppError::WorkerFailed(_) | AppError::MutationUncertain(_) => {
            execution::OperationError::Uncertain(error.to_string())
        }
        _ => execution::OperationError::Unchanged(error.to_string()),
    }
}

impl execution::Operations for ShellOperations {
    async fn trash_publication(
        &self,
        publication: Arc<explorer_platform::files::mutation::PublishedEntry>,
    ) -> Result<FileBatchOutcome, execution::OperationError> {
        trash::trash_publication(publication, &self.runtime)
            .await
            .map_err(operation_error)
    }

    async fn replacement(
        &self,
        history: explorer_platform::files::recovery::ReplacementHistory,
        direction: explorer_platform::files::recovery::ReplacementDirection,
    ) -> Result<explorer_platform::files::recovery::ReplacementOutcome, execution::OperationError>
    {
        self.runtime
            .execute_history(history, direction)
            .await
            .map_err(operation_error)
    }

    async fn rename(&self, path: String, name: String) -> execution::RenameResult {
        let plan = match EntryPlan::rename(path, name) {
            Ok(plan) => plan,
            Err(error) => {
                return execution::RenameResult {
                    result: Err(operation_error(error)),
                    warning: None,
                    affected: Vec::new(),
                }
            }
        };
        let outcome = entry_execution::execute(plan, &self.runtime).await;
        let changed = admission::changed(&outcome.completion.result);
        execution::RenameResult {
            result: outcome
                .completion
                .result
                .map(|_| outcome.target)
                .map_err(operation_error),
            warning: outcome.completion.warning,
            affected: if changed {
                outcome.affected
            } else {
                Vec::new()
            },
        }
    }

    async fn move_entry(&self, path: String, destination: String) -> execution::MoveResult {
        let plan = match move_plan::MovePlan::new(path, destination, false) {
            Ok(plan) => plan,
            Err(error) => {
                return execution::MoveResult {
                    result: Err(operation_error(error)),
                    warning: None,
                    affected: Vec::new(),
                }
            }
        };
        let outcome = move_execution::execute(plan, &self.runtime).await;
        let changed = admission::changed(&outcome.completion.result);
        execution::MoveResult {
            result: outcome
                .completion
                .result
                .map(|receipt| receipt.recovery.map(|recovery| recovery.message()))
                .map_err(operation_error),
            warning: outcome.completion.warning,
            affected: if changed {
                outcome.affected
            } else {
                Vec::new()
            },
        }
    }

    async fn trash_many(
        &self,
        paths: Vec<String>,
    ) -> Result<FileBatchOutcome, execution::OperationError> {
        let plan = BatchPlan::new(paths).map_err(execution::OperationError::Unchanged)?;
        trash::delete(plan, &self.runtime, false)
            .await
            .map_err(operation_error)
    }

    async fn restore(
        &self,
        requests: Vec<trash_artifact::RestoreRequest>,
    ) -> Result<FileBatchOutcome, execution::OperationError> {
        trash::restore(requests, &self.runtime)
            .await
            .map_err(operation_error)
    }
}

/// Where recovery records live: the Tauri app's own storage
/// (`app_local_data_dir()/file-recovery`, identifier
/// `io.github.xnmp.tauri-explorer`), so an operation interrupted in either
/// shell is listed in both, and the journal's OS admission lock serialises
/// the two processes' mutations of the same entries.
pub fn app_recovery_storage() -> Option<std::path::PathBuf> {
    Some(
        dirs::data_local_dir()?
            .join("io.github.xnmp.tauri-explorer")
            .join("file-recovery"),
    )
}

/// The directory-change port as a closure: called from a platform worker
/// with the listings a completed recovery effect changed.
pub type ChangedDirs = Arc<dyn Fn(Vec<String>) + Send + Sync>;

/// The admission runtime for `storage`. `shared_settings` reads retention
/// budgets from the shared `settings.json` (the app); otherwise defaults
/// (tests, which must not read the user's profile).
pub fn runtime(
    storage: std::path::PathBuf,
    shared_settings: bool,
    changed: ChangedDirs,
) -> admission::Runtime {
    #[cfg(target_os = "linux")]
    {
        use explorer_platform::files::recovery::{DirectoryChanges, Runtime};
        use explorer_platform::settings::{Settings, SettingsFile};
        struct Port(ChangedDirs);
        impl DirectoryChanges for Port {
            fn changed(&self, directories: &[String]) {
                (self.0)(directories.to_vec());
            }
        }
        struct Defaults;
        impl Settings for Defaults {
            fn read(&self) -> Option<serde_json::Value> {
                None
            }
        }
        let settings: Arc<dyn Settings> = if shared_settings {
            Arc::new(SettingsFile)
        } else {
            Arc::new(Defaults)
        };
        Runtime::with_ports(storage, settings, Arc::new(Port(changed)))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (storage, shared_settings, changed);
        admission::Runtime
    }
}
