//! Shell-independent file mutation and history service (#2022, #2043).
//!
//! Owns the shared [`Histories`] state, [`admission::Runtime`] execution,
//! forward/inverse reservation orchestration, [`NativeOperations`] for inverse
//! replay, and cross-platform recovery runtime wrappers. Both shells can build
//! on this service without re-implementing history settlement or admission.

use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::error::AppError;
use crate::file_history::model::{
    Action, ClientId, Direction, Execution, ForwardEffect, ForwardReservation, Histories,
    Reservation, Summary,
};
use crate::file_history::{action, execution, plan, MutationOutcome};
use crate::file_mutation;
use crate::files::batch::{BatchPlan, FileBatchOutcome};
use crate::files::copy_session::{
    self, Control, Event, ItemOutcome, MergedItem, Outcome as SessionOutcome, Request,
};
use crate::files::entry_plan::EntryPlan;
use crate::files::mutation::{FileMutationReceipt, PublishedEntry};
use crate::files::recovery::model::{RecoveryChoice, RecoverySnapshot};
use crate::files::recovery::{ReplacementDirection, ReplacementHistory, ReplacementOutcome};
use crate::files::{
    admission, entry_execution, move_execution, move_plan, move_session, trash, trash_artifact,
    trash_inventory,
};
use crate::platform::TrashRestore;

/// What a forward operation reports once history has settled it.
#[derive(Debug)]
pub struct Forward<T> {
    pub result: Result<T, String>,
    /// The error is the user's own cancel.
    pub cancelled: bool,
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

/// An item a copy or move did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferFailure {
    pub source: String,
    /// The folder it was to go into.
    pub destination: String,
    pub error: String,
    /// It changed nothing, so it can run again. An uncertain effect must be
    /// looked at first.
    pub retryable: bool,
}

/// What a finished copy or move reports back to the pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferOutcome {
    /// Top-level entries created or merged into in the destination (wire
    /// paths).
    pub created: Vec<String>,
    /// Requested sources that are no longer at their old path (moves).
    pub moved_sources: Vec<String>,
    /// Every entry a move relocated, from and to.
    pub moved: Vec<(String, String)>,
    /// Entries that arrived, a merged folder's counted one by one.
    pub done: usize,
    pub skipped: usize,
    pub failures: Vec<TransferFailure>,
    /// Why the session as a whole did not run or finish.
    pub error: Option<String>,
    /// Completed work's diagnostics.
    pub warnings: Vec<String>,
    pub cancelled: bool,
    /// Directories whose listings changed.
    pub affected: Vec<String>,
}

impl TransferOutcome {
    pub fn first_error(&self) -> Option<&str> {
        let failed = self.failures.first().map(|failure| failure.error.as_str());
        self.error.as_deref().or(failed)
    }

    /// One item that is not a merged folder itself.
    fn item(&mut self, source: &str, destination: &str, outcome: ItemOutcome, mode: TransferMode) {
        let mut failed = |error, retryable| {
            self.failures.push(TransferFailure {
                source: source.to_owned(),
                destination: destination.to_owned(),
                error,
                retryable,
            })
        };
        match outcome {
            ItemOutcome::Succeeded { receipt } if receipt.unchanged => {}
            ItemOutcome::Succeeded { receipt } => {
                self.done += 1;
                self.warnings.extend(receipt.warning);
                if mode == TransferMode::Move {
                    self.moved.push((source.to_owned(), receipt.path));
                }
            }
            ItemOutcome::Failed { error } => failed(error, true),
            ItemOutcome::Uncertain { error } => failed(error, false),
            // Left over when an uncertain item stopped the session.
            ItemOutcome::Unstarted if !self.cancelled => failed("Not started".into(), true),
            ItemOutcome::Skipped => self.skipped += 1,
            ItemOutcome::Unstarted | ItemOutcome::Emptied { .. } | ItemOutcome::Merged { .. } => {}
        }
    }
}

/// Reads a settled session: items are positional, so `sources[i]` is the
/// requested spelling of item `i`.
pub fn transfer_outcome(
    forward: Forward<SessionOutcome>,
    sources: &[String],
    destination: &str,
    mode: TransferMode,
) -> TransferOutcome {
    let mut out = TransferOutcome {
        affected: forward.affected,
        warnings: forward.warning.into_iter().collect(),
        ..Default::default()
    };
    let session = match forward.result {
        Err(error) => {
            out.error = Some(error);
            return out;
        }
        Ok(session) => session,
    };
    out.cancelled = session.cancelled;
    out.warnings.extend(session.warnings);
    for (source, item) in sources.iter().zip(session.items) {
        match item {
            ItemOutcome::Merged { items, gone } => {
                let before = out.done;
                for MergedItem {
                    source,
                    destination,
                    outcome,
                } in items
                {
                    out.item(&source, &destination, outcome, mode);
                }
                if let (true, Some(name)) = (out.done > before, crate::wire_path::file_name(source))
                {
                    out.created.push(crate::wire_path::join(destination, name));
                }
                out.moved_sources.extend(gone.then(|| source.clone()));
            }
            item => {
                if let ItemOutcome::Succeeded { receipt } = &item {
                    if !receipt.unchanged {
                        out.created.push(receipt.path.clone());
                        let moved = mode == TransferMode::Move;
                        out.moved_sources.extend(moved.then(|| source.clone()));
                    }
                }
                out.item(source, destination, item, mode);
            }
        }
    }
    out
}

/// A failed forward mutation that made no filesystem changes.
pub fn unchanged<T>(error: AppError) -> MutationOutcome<T> {
    MutationOutcome {
        result: Err(error),
        effect: ForwardEffect::Unchanged,
        warning: None,
        affected: Vec::new(),
    }
}

/// Classifies an entry mutation outcome for history settlement: a rename's
/// receipt becomes its inverse; a create is recorded without one (it still
/// supersedes Redo).
pub fn settle_entry(outcome: entry_execution::Outcome) -> MutationOutcome<FileMutationReceipt> {
    let changed = admission::changed(&outcome.completion.result);
    let warning = outcome.completion.warning;
    let effect = if outcome.completion.result.is_ok() {
        match outcome.rename {
            Some((old, new)) if old == new => ForwardEffect::Unchanged,
            Some((old, new)) => file_mutation::rename_effect(
                crate::wire_path::encode_path(&outcome.target).into_owned(),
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

/// Deduplicated directories affected by an inverse [`Execution`].
pub fn execution_affected(result: &Execution) -> Vec<String> {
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

/// Maps an [`AppError`] to an inverse [`execution::OperationError`].
pub fn operation_error(error: AppError) -> execution::OperationError {
    match error {
        AppError::WorkerFailed(_) | AppError::MutationUncertain(_) => {
            execution::OperationError::Uncertain(error.to_string())
        }
        _ => execution::OperationError::Unchanged(error.to_string()),
    }
}

/// Shell-independent inverse operations admitted through [`admission::Runtime`].
pub struct NativeOperations {
    pub runtime: admission::Runtime,
}

impl execution::Operations for NativeOperations {
    async fn trash_publication(
        &self,
        publication: Arc<PublishedEntry>,
    ) -> Result<FileBatchOutcome, execution::OperationError> {
        trash::trash_publication(publication, &self.runtime)
            .await
            .map_err(operation_error)
    }

    async fn replacement(
        &self,
        history: ReplacementHistory,
        direction: ReplacementDirection,
    ) -> Result<ReplacementOutcome, execution::OperationError> {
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

    async fn move_entry(&self, path: String, target: String) -> execution::MoveResult {
        let plan = match move_plan::MovePlan::exact(path, target) {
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

async fn spawn_supervised<F>(future: F) -> Result<F::Output, String>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    crate::executor::spawn(future)
        .await
        .map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn spawn_recovery<F>(future: F) -> impl Future<Output = F::Output> + Send + 'static
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let task = crate::executor::spawn(future);
    async move {
        match task.await {
            Ok(value) => value,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => panic!("platform runtime stopped: {error}"),
        }
    }
}

/// The history service and the admission runtime every effect runs under.
pub struct MutationService {
    histories: Mutex<Histories>,
    runtime: admission::Runtime,
}

struct PendingInverse {
    service: Arc<MutationService>,
    reservation: Option<Reservation>,
}

impl Drop for PendingInverse {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take() {
            self.service.histories().finish(
                reservation,
                &Execution {
                    error: Some("Undo cancelled before execution".into()),
                    ..Execution::default()
                },
            );
        }
    }
}

struct Reserved {
    service: Arc<MutationService>,
    reservation: Option<ForwardReservation>,
}

impl Drop for Reserved {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take() {
            self.service
                .histories()
                .finish_forward(reservation, ForwardEffect::Unchanged);
        }
    }
}

impl MutationService {
    pub fn new(runtime: admission::Runtime) -> Arc<Self> {
        Arc::new(Self {
            histories: Mutex::new(Histories::default()),
            runtime,
        })
    }

    fn histories(&self) -> std::sync::MutexGuard<'_, Histories> {
        self.histories.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register(&self, client: ClientId) {
        self.histories().register(client);
    }

    pub fn retire(&self, client: ClientId) {
        self.histories().retire(client);
    }

    pub fn summary(&self, client: ClientId) -> Summary {
        self.histories().summary(client)
    }

    pub fn runtime(&self) -> &admission::Runtime {
        &self.runtime
    }

    /// Runs one forward effect under a history reservation and settles it.
    /// `potential` names every directory the work could change, refreshed if
    /// it panics.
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
        let reserved = this
            .histories()
            .begin_forward(client, shared)
            .map(|reservation| Reserved {
                service: this.clone(),
                reservation: Some(reservation),
            });
        async move {
            let mut reserved = match reserved {
                Ok(reserved) => reserved,
                Err(error) => {
                    return Forward {
                        result: Err(error),
                        cancelled: false,
                        warning: None,
                        affected: Vec::new(),
                    }
                }
            };
            let outcome = match spawn_supervised(work).await {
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
                cancelled: matches!(outcome.result, Err(AppError::Cancelled(_))),
                result: outcome.result.map_err(|e| e.to_string()),
                warning: (!warnings.is_empty()).then(|| warnings.join("\n")),
                affected: outcome.affected,
            }
        }
    }

    /// Undo or Redo the client's newest entry. Admits synchronously when asked
    /// so a window closing right after invoking Undo still settles its
    /// accepted work.
    pub fn execute(
        self: &Arc<Self>,
        client: ClientId,
        direction: Direction,
    ) -> impl Future<Output = HistoryReply> + Send + 'static {
        self.execute_with_hook(client, direction, |_| std::future::ready(()))
    }

    /// Like [`Self::execute`], invoking `on_admitted(entry_id)` synchronously
    /// after admission (outside the history lock) and awaiting the returned
    /// future before disk execution.
    pub fn execute_with_hook<G>(
        self: &Arc<Self>,
        client: ClientId,
        direction: Direction,
        on_admitted: impl FnOnce(u64) -> G,
    ) -> impl Future<Output = HistoryReply> + Send + 'static
    where
        G: Future<Output = ()> + Send + 'static,
    {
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
                            service: this.clone(),
                            reservation: Some(res),
                        },
                        expected,
                    )
                }),
            }
        };
        let admitted = admitted.map(|(pending, entry_id)| (pending, on_admitted(entry_id)));
        async move {
            let (mut pending, wait) = match admitted {
                Ok(pair) => pair,
                Err(error) => {
                    return HistoryReply {
                        error: Some(error),
                        ..Default::default()
                    }
                }
            };
            wait.await;
            let action = pending
                .reservation
                .as_ref()
                .expect("reservation held until finish")
                .action
                .clone();
            let prepared = plan::Prepared::new(action, direction);
            let potential = prepared.affected_dirs();
            let operations = NativeOperations {
                runtime: this.runtime.clone(),
            };
            let run = spawn_supervised(async move {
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

    /// Compress to ZIP or extract one, settled as one forward history entry.
    pub fn archive(
        self: &Arc<Self>,
        client: ClientId,
        owner: crate::lifetime::Owner,
        events: Option<crate::archive::ProgressEvents>,
        job_id: u64,
        job: crate::archive::Job,
        potential: Vec<String>,
    ) -> impl Future<Output = Forward<String>> + Send + 'static {
        let runtime = self.runtime.clone();
        self.forward(
            client,
            false,
            potential,
            crate::archive::run(owner, runtime, events, Some(job_id), job),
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

    /// Restores Recycle Bin items (listed IDs) to where they came from.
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

    /// Restores Recycle Bin items into `destination` (#1554).
    pub fn restore_trash_to(
        self: &Arc<Self>,
        client: ClientId,
        ids: Vec<String>,
        destination: String,
    ) -> impl Future<Output = Forward<FileBatchOutcome>> + Send + 'static {
        let runtime = self.runtime.clone();
        self.forward(client, false, vec![destination.clone()], async move {
            let native = match crate::wire_path::decode(&destination) {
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

    /// One ordered copy or move session.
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
                    file_mutation::copy_session_outcome(result, &sources, destination)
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
    pub fn recovery_list(
        &self,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send + 'static {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            spawn_recovery(async move { runtime.list().await.map_err(|e| e.to_string()) })
        }
        #[cfg(not(target_os = "linux"))]
        std::future::ready(Ok(empty_snapshot()))
    }

    /// Lists the records now and calls `receive` with every later change
    /// until `owner` retires.
    pub fn recovery_subscribe(
        &self,
        owner: crate::lifetime::Owner,
        receive: impl Fn(&RecoverySnapshot) -> bool + Send + Sync + 'static,
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send + 'static {
        #[cfg(target_os = "linux")]
        {
            static NEXT_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let token = NEXT_TOKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let runtime = self.runtime.clone();
            spawn_recovery(async move {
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
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send + 'static {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            spawn_recovery(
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
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send + 'static {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            spawn_recovery(async move { runtime.inspect(id).await.map_err(|e| e.to_string()) })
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
    ) -> impl Future<Output = Result<RecoverySnapshot, String>> + Send + 'static {
        #[cfg(target_os = "linux")]
        {
            let runtime = self.runtime.clone();
            spawn_recovery(async move {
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
        use crate::files::recovery::{DirectoryChanges, Runtime};
        use crate::settings::{Settings, SettingsFile};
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
