//! One ordered native request owns its pauses, cancellation and confirmed
//! effects. Filesystem workers never wait for a renderer response.
//!
//! This is the session engine, not the copy effect: `Work` is the only
//! operation-specific seam, and `files::move_session` supplies the second
//! implementation. Ordering, conflict pauses, cancellation, the bounded
//! diagnostic budget and the completed prefix are shared by construction, so
//! a move can never acquire a weaker cancellation or retention contract than
//! a copy by drifting apart from it.
//!
//! The copy `Work` ([`NativeWork`], `copy_session/worker.rs`) and the move
//! `Work` (`files::move_session`) bind each item to the recovery runtime;
//! requests arrive from the shell's commands (#2043).
mod control;
mod ledger;
mod model;
mod worker;
pub use control::{lookup, Control, Registration};
pub use model::{
    Choice, Conflict, Decision, Event, ItemOutcome, MergedItem, Outcome, Replaced, Request,
    SessionRequest,
};
pub use worker::NativeWork;
pub(super) use worker::{inspect, Inspecting};

use super::{
    mutation::{FileMutationReceipt, Trashed},
    replacement::Displace,
    worker::Completion as WorkerCompletion,
};
use crate::{diagnostics::Warnings, error::AppError};
use ledger::{Kind, Ledger, Step};
use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    sync::{Arc, Mutex},
};

/// Paths are wire spellings (#1592): `source`/`destination` of the resolved
/// physical objects, `presentation` the pane's requested destination.
pub struct Inspection {
    pub source: String,
    pub destination: String,
    pub presentation: String,
    pub conflict: Option<Conflict>,
    pub bytes: u64,
    #[cfg(target_os = "linux")]
    pub observation: Option<super::mutation::CopyObservation>,
}

impl Inspection {
    /// Native physical (source, destination directory).
    pub fn native(
        &self,
    ) -> Result<
        (
            std::borrow::Cow<'_, std::path::Path>,
            std::borrow::Cow<'_, std::path::Path>,
        ),
        AppError,
    > {
        Ok((
            crate::wire_path::decode(&self.source)?,
            crate::wire_path::decode(&self.destination)?,
        ))
    }

    /// Re-spell a committed receipt under the pane's requested destination
    /// while that alias still names the inspected directory. Physical paths
    /// remain the recovery authority.
    pub fn present(&self, receipt: &mut FileMutationReceipt) {
        let (Ok(presentation), Ok(destination)) = (
            crate::wire_path::decode(&self.presentation),
            crate::wire_path::decode(&self.destination),
        ) else {
            return;
        };
        if std::fs::canonicalize(presentation).ok().as_deref() != Some(destination.as_ref()) {
            return;
        }
        if let Some(name) = crate::wire_path::file_name(&receipt.path) {
            receipt.path = crate::wire_path::join(&self.presentation, name);
            if let Some(entry) = &mut receipt.entry {
                entry.path = receipt.path.clone();
            }
        }
    }
}

/// How an item goes in where its name is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Nothing was there when it was inspected.
    Free,
    Replace(Displace),
    KeepBoth,
}

pub trait Work: Send + 'static {
    fn inspect(
        &self,
        source: String,
        destination: String,
        remaining: usize,
    ) -> impl Future<Output = Result<Inspection, AppError>> + Send;
    /// Apply this session's effect to one inspected item.
    fn apply(
        &self,
        inspection: Inspection,
        resolution: Resolution,
        control: Arc<Control>,
        progress: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
    ) -> impl Future<Output = WorkerCompletion<FileMutationReceipt>> + Send;
    /// Every entry of the folder `source` has been merged or refused. A move
    /// removes the folder if nothing is left in it; `None` left it alone.
    fn merged(
        &self,
        _source: String,
    ) -> impl Future<Output = Option<Result<Removed, AppError>>> + Send {
        std::future::ready(None)
    }
}

/// An emptied folder's removal: what Undo restores it from, and a warning.
pub type Removed = (Option<Trashed>, Option<String>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionBoundary {
    ReadyPublished,
    InspectionCompleted { item: usize },
    BeforeStart { item: usize },
    StartedPublished { item: usize },
    ApplyCompleted { item: usize },
    ReceiptRetained { item: usize },
    CompletedPublished { item: usize },
}

/// The ledger belongs to the supervisor, outside the async orchestration and
/// all blocking-worker captures. Cancellation never drops an active worker.
pub async fn run(
    request: Request,
    control: Arc<Control>,
    work: impl Work,
    emit: impl Fn(Event) -> bool + Send + Sync + 'static,
) -> Outcome {
    run_with_observer(request, control, work, emit, |_| std::future::ready(())).await
}

pub async fn run_with_observer<Observer, Observation>(
    request: Request,
    control: Arc<Control>,
    work: impl Work,
    emit: impl Fn(Event) -> bool + Send + Sync + 'static,
    observe: Observer,
) -> Outcome
where
    Observer: Fn(SessionBoundary) -> Observation + Send + Sync + 'static,
    Observation: Future<Output = ()> + Send + 'static,
{
    let ledger = Ledger::new(&request.sources, &request.destination);
    let affected = Arc::new(Mutex::new(BTreeSet::new()));
    let session = Session {
        control: control.clone(),
        work,
        emit: Arc::new(emit),
        observe,
        ledger: ledger.clone(),
        affected: affected.clone(),
        standing: HashMap::new(),
        diagnostic_budget: 64 * 1024,
    };
    let mut task = crate::executor::spawn(session.run());
    let joined = tokio::select! {
        biased;
        _ = control.renderer.retired() => {
            control.cancelled.retire();
            task.await
        }
        result = &mut task => result,
    };
    let mut warnings = Warnings::default();
    if let Err(error) = joined {
        warnings.push(format!(
            "Native session was interrupted; inspect unfinished items before retrying: {error}"
        ));
    }
    let (items, item_warnings) = ledger.finish();
    for warning in item_warnings {
        warnings.push(if warning.is_empty() {
            "Additional per-item diagnostics were omitted".into()
        } else {
            warning
        });
    }
    let refresh_dirs = std::mem::take(&mut *affected.lock().unwrap_or_else(|e| e.into_inner()))
        .into_iter()
        .collect();
    Outcome {
        items,
        cancelled: !control.cancelled.active() || !control.renderer.active(),
        warnings: warnings.into_vec(),
        refresh_dirs,
    }
}

struct Session<W, E, O> {
    control: Arc<Control>,
    work: W,
    emit: Arc<E>,
    observe: O,
    ledger: Ledger,
    affected: Arc<Mutex<BTreeSet<String>>>,
    /// "Do this for all", per kind of conflict (incoming, existing: is it a
    /// folder?): an answer about files never replaces a whole folder.
    standing: HashMap<(bool, bool), (Choice, Replaced)>,
    diagnostic_budget: usize,
}

/// What the user (or a standing answer) wants for an item.
enum Answer {
    Apply(Resolution),
    Merge,
    Skip,
    Cancel,
}

impl<W, E, O, Observation> Session<W, E, O>
where
    W: Work,
    E: Fn(Event) -> bool + Send + Sync + 'static,
    O: Fn(SessionBoundary) -> Observation + Send + Sync + 'static,
    Observation: Future<Output = ()> + Send + 'static,
{
    async fn run(mut self) {
        self.tell(Event::Ready);
        (self.observe)(SessionBoundary::ReadyPublished).await;
        while self.active() {
            let Some(step) = self.ledger.next() else {
                break;
            };
            let going = match step.kind {
                Kind::Emptied => {
                    self.finish_merge(step).await;
                    true
                }
                Kind::Requested | Kind::Merged => self.item(step).await,
            };
            if !going {
                break;
            }
        }
    }

    fn active(&self) -> bool {
        self.control.cancelled.active() && self.control.renderer.active()
    }

    /// A closed channel cancels the rest of the session.
    fn tell(&self, event: Event) {
        if !(self.emit)(event) {
            self.control.cancelled.retire();
        }
    }

    /// One item, asked about again when its trash turns out to be missing
    /// only once Replace needs it. Returns whether the session goes on.
    async fn item(&mut self, step: Step) -> bool {
        let (item, _) = self.ledger.position();
        let mut no_trash = false;
        loop {
            let inspected = self
                .work
                .inspect(
                    step.source.clone(),
                    step.destination.clone(),
                    self.ledger.remaining(),
                )
                .await;
            let mut inspection = match inspected {
                Ok(inspection) => inspection,
                Err(error) => {
                    let error = self.bounded(error.to_string());
                    self.ledger.begin();
                    self.ledger.complete(ItemOutcome::Failed { error }, None);
                    return true;
                }
            };
            if let (true, Some(conflict)) = (no_trash, &mut inspection.conflict) {
                conflict.replaced = Replaced::Permanent;
            }
            (self.observe)(SessionBoundary::InspectionCompleted { item }).await;
            let answer = match &inspection.conflict {
                None => Answer::Apply(Resolution::Free),
                Some(conflict) => {
                    let conflict = conflict.clone();
                    self.answer(item, conflict, step.kind).await
                }
            };
            let resolution = match answer {
                Answer::Apply(resolution) => resolution,
                Answer::Cancel => {
                    self.control.cancelled.retire();
                    return false;
                }
                Answer::Skip => {
                    self.ledger.begin();
                    self.ledger.complete(ItemOutcome::Skipped, None);
                    return true;
                }
                Answer::Merge => {
                    self.merge(&inspection).await;
                    return true;
                }
            };
            (self.observe)(SessionBoundary::BeforeStart { item }).await;
            if !self.active() {
                return false;
            }
            let (_, total) = self.ledger.position();
            self.tell(Event::Started { item, total });
            (self.observe)(SessionBoundary::StartedPublished { item }).await;
            // Cancellation can race the Started event before the worker is
            // launched. Keep that boundary effect-free; workers still own
            // cancellation after apply begins.
            if !self.active() {
                return false;
            }
            self.touch(&inspection.destination);
            self.ledger.begin();
            let completion = self
                .work
                .apply(
                    inspection,
                    resolution,
                    self.control.clone(),
                    self.progress(item),
                )
                .await;
            (self.observe)(SessionBoundary::ApplyCompleted { item }).await;
            if matches!(completion.result, Err(AppError::TrashUnavailable(_)))
                && resolution == Resolution::Replace(Displace::Trash)
            {
                self.ledger.reconsider();
                no_trash = true;
                continue;
            }
            return self.settle(item, completion).await;
        }
    }

    async fn answer(&mut self, item: usize, conflict: Conflict, kind: Kind) -> Answer {
        // Merging a folder merges the folders in it.
        if conflict.folders() && kind == Kind::Merged {
            return Answer::Merge;
        }
        let sort = (conflict.source_is_dir, conflict.dest_is_dir);
        let (replaced, folders) = (conflict.replaced, conflict.folders());
        let choice = match self.standing.get(&sort) {
            // Agreeing to the trash is not agreeing to a deletion.
            Some(&(choice, agreed))
                if choice != Choice::Overwrite
                    || agreed == replaced
                    || agreed == Replaced::Permanent =>
            {
                choice
            }
            _ => {
                let decision = self
                    .control
                    .decide(item, conflict, self.emit.as_ref())
                    .await;
                if decision.apply_to_all {
                    self.standing.insert(sort, (decision.choice, replaced));
                }
                decision.choice
            }
        };
        match choice {
            Choice::Cancel => Answer::Cancel,
            Choice::Skip => Answer::Skip,
            Choice::KeepBoth => Answer::Apply(Resolution::KeepBoth),
            Choice::Merge if folders => Answer::Merge,
            // Offered only for two folders; anything else has nothing to merge.
            Choice::Merge => Answer::Skip,
            Choice::Overwrite => Answer::Apply(Resolution::Replace(match replaced {
                Replaced::Permanent => Displace::Delete,
                Replaced::Trash | Replaced::Recovery => Displace::Trash,
            })),
        }
    }

    async fn merge(&mut self, inspection: &Inspection) {
        let folder = inspection.source.clone();
        let listed = super::run_blocking(move || entries(&folder)).await;
        match (listed, crate::wire_path::file_name(&inspection.source)) {
            (Ok(entries), Some(name)) => {
                // The folders asked about, whatever their aliases name by now.
                let destination = crate::wire_path::join(&inspection.destination, name);
                self.touch(&inspection.destination);
                self.ledger
                    .merge(inspection.source.clone(), entries, destination);
            }
            (listed, _) => {
                let error = listed.err().map_or_else(
                    || "The folder has no name".into(),
                    |error| error.to_string(),
                );
                let error = self.bounded(error);
                self.ledger.begin();
                self.ledger.complete(ItemOutcome::Failed { error }, None);
            }
        }
    }

    async fn finish_merge(&mut self, step: Step) {
        self.ledger.begin();
        let (outcome, warning) = match self.work.merged(step.source.clone()).await {
            None => (ItemOutcome::Skipped, None),
            Some(Ok((trashed, warning))) => {
                if let Some(parent) = crate::wire_path::parent(&step.source) {
                    self.touch(parent);
                }
                (ItemOutcome::Emptied { trashed }, warning)
            }
            // Its entries are where they were wanted: not a failed move.
            Some(Err(error)) => (
                ItemOutcome::Skipped,
                Some(format!(
                    "The merged folder {} was left behind: {error}",
                    crate::wire_path::lossy(&step.source)
                )),
            ),
        };
        let warning = warning.map(|warning| self.bounded(warning));
        self.ledger.complete(outcome, warning);
    }

    async fn settle(
        &mut self,
        item: usize,
        completion: WorkerCompletion<FileMutationReceipt>,
    ) -> bool {
        let entry = completion
            .result
            .as_ref()
            .ok()
            .and_then(|receipt| receipt.entry.clone());
        let (outcome, warning) = match completion.result {
            Ok(mut receipt) => {
                let messages: Warnings = [
                    completion.warning,
                    receipt.warning.take(),
                    receipt.replacement.as_mut().and_then(|r| r.warning.take()),
                ]
                .into_iter()
                .flatten()
                .collect();
                let message = messages.into_vec().join("\n");
                let warning = (!message.is_empty()).then(|| self.bounded(message));
                let receipt = Box::new(receipt);
                (ItemOutcome::Succeeded { receipt }, warning)
            }
            Err(error @ (AppError::WorkerFailed(_) | AppError::MutationUncertain(_))) => {
                let error = self.bounded(error.to_string());
                (ItemOutcome::Uncertain { error }, None)
            }
            // The cancel stopped it, and it left nothing behind.
            Err(_) if !self.active() => (ItemOutcome::Unstarted, None),
            Err(error) => {
                let error = self.bounded(error.to_string());
                (ItemOutcome::Failed { error }, None)
            }
        };
        let uncertain = matches!(outcome, ItemOutcome::Uncertain { .. });
        self.ledger.complete(outcome, warning);
        (self.observe)(SessionBoundary::ReceiptRetained { item }).await;
        // Report only after retaining the effect. A broken channel or panic
        // cannot erase the successfully completed prefix.
        let (_, total) = self.ledger.position();
        self.tell(Event::Completed { item, total, entry });
        (self.observe)(SessionBoundary::CompletedPublished { item }).await;
        !uncertain
    }

    fn progress(&self, item: usize) -> Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync> {
        let (emit, control) = (self.emit.clone(), self.control.clone());
        Arc::new(move |progress| {
            if !emit(Event::Progress { item, progress }) {
                control.cancelled.retire();
            }
        })
    }

    /// A folder whose listing the session may have changed.
    fn touch(&self, folder: &str) {
        self.affected
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(folder.to_owned());
    }

    fn bounded(&mut self, message: String) -> String {
        bounded_message(message, &mut self.diagnostic_budget)
    }
}

/// The entries of folder `path`, by name.
fn entries(path: &str) -> Result<Vec<String>, AppError> {
    let mut entries = std::fs::read_dir(crate::wire_path::decode(path)?)?
        .map(|entry| Ok(crate::wire_path::encode_path(&entry?.path()).into_owned()))
        .collect::<Result<Vec<_>, AppError>>()?;
    entries.sort_unstable();
    Ok(entries)
}

fn bounded_message(error: String, budget: &mut usize) -> String {
    let mut end = error.len().min(4096).min(*budget);
    while !error.is_char_boundary(end) {
        end -= 1;
    }
    *budget -= end;
    error[..end].to_owned()
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/copy_session.rs"]
mod tests;

#[cfg(test)]
#[path = "../../test_support/session_cancellation.rs"]
mod cancellation_tests;

// A `durable-recovery` build keeps replaced entries in File Recovery instead.
#[cfg(all(test, not(target_os = "macos"), not(feature = "durable-recovery")))]
#[path = "../../test_support/transfer_conflicts.rs"]
mod conflict_tests;
