//! Application-owned lazy recovery admission. Construction performs no filesystem
//! work; initialization and reservation happen inside the actual blocking task.
//!
//! The shell supplies two ports (#2043): [`Settings`] for the retention budget
//! and [`DirectoryChanges`] for listings a completed effect changed. Renderer
//! subscriptions follow a [`crate::lifetime::Owner`] the shell retires.
use super::{
    context::MutationAdmission,
    coordinator::Coordinator,
    resources::{self, Request},
};
use crate::{error::AppError, settings::Settings};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// The directory-change port: tells the shell which directory listings a
/// completed recovery effect changed, as wire paths. Called from the owned
/// blocking worker after the effect and before the inventory publication, at
/// most once per effect; a panic is contained and reported as a warning.
pub trait DirectoryChanges: Send + Sync {
    fn changed(&self, directories: &[String]);
}

/// A shell with no directory listings to refresh.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoDirectoryChanges;

impl DirectoryChanges for NoDirectoryChanges {
    fn changed(&self, _: &[String]) {}
}

#[derive(Clone)]
pub struct Runtime {
    /// Application-local recovery storage, fixed for the runtime's lifetime.
    storage: Arc<PathBuf>,
    initialized: Arc<Mutex<Option<Arc<Coordinator>>>>,
    subscriptions: super::subscriptions::Subscriptions,
    settings: Arc<dyn Settings>,
    changes: Arc<dyn DirectoryChanges>,
}

impl Runtime {
    /// Whether this build creates durable copy and move records: the one
    /// reading of the opt-in `durable-recovery` feature (ADR 0020, #880). Call
    /// sites branch on this; discovery, restore and history of existing
    /// records stay available either way.
    pub const DURABLE: bool = cfg!(feature = "durable-recovery");

    /// Construction performs no filesystem work; the coordinator opens on
    /// first use inside a blocking worker. `settings` is read for the retention
    /// budget each time one is enforced; `changes` hears every directory a
    /// completed copy or move changed.
    pub fn with_ports(
        storage: PathBuf,
        settings: Arc<dyn Settings>,
        changes: Arc<dyn DirectoryChanges>,
    ) -> Self {
        Self {
            storage: Arc::new(storage),
            initialized: Arc::default(),
            subscriptions: Default::default(),
            settings,
            changes,
        }
    }

    /// A runtime that reads the settings file and refreshes no listings: for
    /// tests, and shells whose listings are not cached.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(storage: PathBuf) -> Self {
        Self::with_ports(
            storage,
            Arc::new(crate::settings::SettingsFile),
            Arc::new(NoDirectoryChanges),
        )
    }

    /// Journal inspection for admission tests: reservations not yet retired.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unretired_reservations(&self) -> Result<usize, AppError> {
        self.coordinator()?.unretired_reservations()
    }

    /// Production replacement policy. Transient copies obey their claims.
    pub fn copy_overwriting(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
        displace: crate::files::replacement::Displace,
        expected: Option<&crate::files::mutation::CopyObservation>,
        progress: &mut crate::progress::ProgressTracker,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
        if Self::DURABLE {
            match expected {
                Some(expected) => self.replace_copy_observed(source, target, expected, progress),
                None => self.replace_copy(source, target, progress),
            }
        } else {
            use super::resources::{Access, Scope};
            let coordinator = self.coordinator()?;
            let reservation = coordinator.reserve(vec![
                Request {
                    path: source.to_owned(),
                    access: Access::Read,
                    scope: Scope::Subtree,
                },
                Request {
                    path: target.to_owned(),
                    access: Access::Write,
                    scope: Scope::Subtree,
                },
            ])?;
            let result = (|| {
                let paths: Vec<_> = reservation.paths().collect();
                let source = paths[0];
                let target = paths[1];
                let destination = target
                    .parent()
                    .ok_or_else(|| AppError::InvalidPath("Copy target requires a parent".into()))?;
                crate::files::file_ops::copy_entry_tracked(
                    source,
                    destination,
                    Some(true),
                    progress,
                    expected,
                    |source, destination, target, tracker| {
                        crate::files::file_ops::copy_entry_overwriting_observed(
                            source,
                            destination,
                            target,
                            displace,
                            tracker,
                            expected,
                        )
                    },
                )
            })();
            // The current blocking worker owns this reservation through all
            // staging/publication effects. Never turn committed work into an
            // ordinary error that invites replay after cleanup fails.
            match (result, reservation.finish()) {
                (Ok(receipt), Ok(())) => Ok(receipt),
                (Ok(mut receipt), Err(error)) => {
                    let cleanup = format!("Copy committed, but ownership cleanup failed: {error}");
                    receipt.warning = Some(match receipt.warning.take() {
                        Some(warning) => format!("{warning}\n{cleanup}"),
                        None => cleanup,
                    });
                    Ok(receipt)
                }
                (Err(error), Ok(())) => Err(error),
                (Err(error), Err(cleanup)) => Err(AppError::MutationUncertain(format!(
                    "{error}; copy ownership cleanup failed: {cleanup}"
                ))),
            }
        }
    }

    /// Durable move: parks a cross-filesystem source and retains a displaced
    /// original until explicit retirement. Callers dispatch here only when
    /// [`Self::DURABLE`]; this refusal keeps a misrouted default build from
    /// creating records.
    pub fn move_entry(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
        progress: &mut impl crate::files::anchored_copy::CopyProgress,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
        if !Self::DURABLE {
            return Err(AppError::Other(
                "Durable move recovery is not enabled in this build".into(),
            ));
        }
        let coordinator = self.coordinator()?;
        let prepared = super::forward_move::PreparedMove::prepare(&coordinator, source, target)?;
        let result = prepared.execute(progress);
        let refresh: Vec<String> = result
            .as_ref()
            .ok()
            .and_then(|receipt| receipt.relocation.as_ref())
            .map(|relocation| relocation.history.refresh_dirs.clone())
            .unwrap_or_default();
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.changes.changed(&refresh);
        }))
        .is_err()
        {
            log::warn!("Move completed, but directory refresh publication was interrupted");
        }
        // Publication belongs to the owned worker, so losing the requesting IPC
        // future cannot hide an operation that actually completed.
        match super::service::list(&coordinator) {
            Ok(snapshot) => self.subscriptions.publish(&snapshot),
            Err(error) => log::warn!("Could not refresh move recovery inventory: {error}"),
        }
        result
    }

    pub async fn execute_history(
        &self,
        history: super::ReplacementHistory,
        direction: super::ReplacementDirection,
    ) -> Result<super::ReplacementOutcome, AppError> {
        let runtime = self.clone();
        super::super::run_blocking(move || {
            let coordinator = runtime.coordinator()?;
            let mut result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                super::history::execute(&coordinator, history, direction)
            }));
            // The native owner has dropped before inventory publication, including
            // unwinding. History's outer supervisor owns filesystem refresh using
            // the captured token projection, avoiding duplicate watcher events.
            match super::service::list(&coordinator) {
                Ok(snapshot) => runtime.subscriptions.publish(&snapshot),
                Err(error) => {
                    log::warn!("Could not refresh replacement history inventory: {error}");
                    if let Ok(Ok(outcome)) = &mut result {
                        outcome.warning = Some(format!("File history completed, but File Recovery inventory could not refresh: {error}"));
                    }
                }
            }
            match result { Ok(result) => result, Err(panic) => std::panic::resume_unwind(panic) }
        }).await
    }

    /// Called inside the copy's owned blocking worker. Publish after the
    /// executor releases its native owner, even if the IPC waiter disappeared.
    pub fn replace_copy(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
        progress: &mut impl crate::files::anchored_copy::CopyProgress,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
        self.replace_copy_with(source, target, progress, super::service::enforce)
    }

    pub fn replace_copy_observed(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
        expected: &crate::files::mutation::CopyObservation,
        progress: &mut impl crate::files::anchored_copy::CopyProgress,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
        self.replace_copies_observed(
            &[(source, target)],
            Some(expected),
            progress,
            super::service::enforce,
        )
        .map(super::forward_copy::BatchExecution::into_single)?
    }

    pub fn replace_generated(
        &self,
        generated: &std::path::Path,
        original: &std::path::Path,
        revision: &crate::files::image_crop::SourceRevision,
        trace: Option<&crate::installed_plugins::provenance::TraceRunHandle>,
        digest: &str,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
        struct Progress;
        impl crate::files::anchored_copy::CopyProgress for Progress {
            fn check_cancelled(&mut self) -> Result<(), AppError> {
                Ok(())
            }
            fn advance(&mut self, _: u64, _: &std::path::Path) -> Result<(), AppError> {
                Ok(())
            }
        }
        let coordinator = self.coordinator()?;
        let mut prepared = super::forward_copy::prepare_batch(
            &coordinator,
            &[(generated, original)],
            &mut Progress,
        )?;
        let receipt = prepared
            .pop()
            .expect("one generated replacement")
            .execute_traced(
                &mut Progress,
                Some(revision),
                trace.map(|run| (run, digest)),
            );
        // Discovery failure never revokes a completed replacement receipt.
        match super::service::enforce(&coordinator) {
            Ok(snapshot) => self.subscriptions.publish(&snapshot),
            Err(error) => log::warn!("Could not refresh generated replacement inventory: {error}"),
        }
        receipt
    }

    fn replace_copy_with(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
        progress: &mut impl crate::files::anchored_copy::CopyProgress,
        inventory: impl FnOnce(&Arc<Coordinator>) -> Result<super::model::RecoverySnapshot, AppError>,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
        self.replace_copies_with(&[(source, target)], progress, inventory)
            .map(super::forward_copy::BatchExecution::into_single)?
    }

    fn replace_copies_with(
        &self,
        copies: &[(&std::path::Path, &std::path::Path)],
        progress: &mut impl crate::files::anchored_copy::CopyProgress,
        inventory: impl FnOnce(&Arc<Coordinator>) -> Result<super::model::RecoverySnapshot, AppError>,
    ) -> Result<super::forward_copy::BatchExecution, AppError> {
        self.replace_copies_observed(copies, None, progress, inventory)
    }

    fn replace_copies_observed(
        &self,
        copies: &[(&std::path::Path, &std::path::Path)],
        expected: Option<&crate::files::mutation::CopyObservation>,
        progress: &mut impl crate::files::anchored_copy::CopyProgress,
        inventory: impl FnOnce(&Arc<Coordinator>) -> Result<super::model::RecoverySnapshot, AppError>,
    ) -> Result<super::forward_copy::BatchExecution, AppError> {
        let coordinator = self.coordinator()?;
        let prepared = super::forward_copy::prepare_batch(&coordinator, copies, progress)?;
        if expected.is_some_and(|expected| {
            prepared.len() != 1 || !prepared[0].matches_observation(expected)
        }) {
            return Err(super::forward_copy::PreparedCopy::retire(prepared,
                AppError::Other("Copy source or conflict changed before admission; retry to review the current entries".into())));
        }
        let mut result = super::forward_copy::execute_batch(prepared, progress);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.changes.changed(&result.physical_refresh);
        }))
        .is_err()
        {
            result.warn(
                "Copy completed its execution, but directory refresh publication was interrupted"
                    .into(),
            );
        }
        let publication = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let snapshot = inventory(&coordinator)?;
            self.subscriptions.publish(&snapshot);
            Ok::<(), AppError>(())
        }));
        match publication {
            Ok(Ok(())) => {},
            Ok(Err(error)) => {
                log::warn!("Could not refresh retained copy recovery inventory: {error}");
                result.warn(format!("File Recovery inventory could not refresh: {error}"));
            },
            Err(_) => result.warn("File Recovery inventory publication was interrupted; reopen File Recovery to retry discovery".into()),
        }
        Ok(result)
    }

    fn coordinator(&self) -> Result<Arc<Coordinator>, AppError> {
        let mut initialized = self
            .initialized
            .lock()
            .map_err(|_| AppError::Other("Recovery initialization was interrupted".into()))?;
        if let Some(coordinator) = initialized.as_ref() {
            return Ok(Arc::clone(coordinator));
        }
        let parent = self.storage.parent().ok_or_else(|| {
            AppError::InvalidPath("Recovery storage requires an application directory".into())
        })?;
        std::fs::create_dir_all(parent)?;
        let coordinator = Coordinator::open_with(&self.storage, Arc::clone(&self.settings))?;
        *initialized = Some(Arc::clone(&coordinator));
        Ok(coordinator)
    }

    /// Register before dispatching discovery so concurrent completed operations
    /// cannot fall into a list-then-listen gap. The pending guard seals a failed
    /// or cancelled acknowledgement; committed channels follow renderer lifetime.
    pub async fn subscribe(
        &self,
        owner: crate::lifetime::Owner,
        token: u64,
        receive: impl Fn(&super::model::RecoverySnapshot) -> bool + Send + Sync + 'static,
    ) -> Result<super::model::RecoverySnapshot, AppError> {
        let registration = self
            .subscriptions
            .subscribe(owner, token, Arc::new(receive))?;
        let snapshot = self.list().await?;
        registration.commit()?;
        Ok(snapshot)
    }

    pub fn unsubscribe(&self, owner: &crate::lifetime::Owner, token: u64) -> Result<(), AppError> {
        self.subscriptions.unsubscribe(owner, token)
    }

    fn inventory(&self) -> Result<super::model::RecoverySnapshot, AppError> {
        let coordinator = match self.coordinator() {
            Ok(coordinator) => coordinator,
            Err(error) => {
                // Never replace a live indexed view with revision-zero fallback.
                if self
                    .initialized
                    .lock()
                    .map_err(|_| AppError::Other("Recovery initialization was interrupted".into()))?
                    .is_some()
                {
                    return Err(error);
                }
                let intents = Coordinator::discover_catalog(&self.storage)?;
                if intents.is_empty() {
                    return Err(error);
                }
                return Ok(super::service::unindexed(
                    intents,
                    error,
                    self.settings.as_ref(),
                ));
            }
        };
        // Evidence only. Listing is on the automatic session-bootstrap path
        // (`subscribe` calls it), so it must not claim ownership, probe user
        // volumes or remove anything — ADR 0020's startup boundary. Retention
        // enforcement runs from `retire_eligible` and after a record is
        // created, both of which are deliberate activity.
        super::service::list(&coordinator)
    }

    pub async fn list(&self) -> Result<super::model::RecoverySnapshot, AppError> {
        let runtime = self.clone();
        super::super::run_blocking(move || {
            let result = runtime.inventory();
            if let Ok(snapshot) = &result {
                runtime.subscriptions.publish(snapshot);
            }
            result
        })
        .await
    }

    /// Publication belongs to the owned worker, so losing the requesting IPC
    /// future does not hide an operation that actually completed. On failure a
    /// claim may already have advanced: publish fresh inventory when available,
    /// preserving the original operation error and never retrying its effects.
    async fn operate(
        &self,
        operation: impl FnOnce(&Arc<Coordinator>) -> Result<super::model::RecoverySnapshot, AppError>
            + Send
            + 'static,
    ) -> Result<super::model::RecoverySnapshot, AppError> {
        let runtime = self.clone();
        super::super::run_blocking(move || {
            let coordinator = runtime.coordinator()?;
            let result = operation(&coordinator);
            match &result {
                Ok(snapshot) => runtime.subscriptions.publish(snapshot),
                Err(_) => {
                    if let Ok(snapshot) = super::service::list(&coordinator) {
                        runtime.subscriptions.publish(&snapshot);
                    }
                }
            }
            result
        })
        .await
    }

    /// Explicit retention enforcement from recovery-session activity.
    pub async fn retire_eligible(&self) -> Result<super::model::RecoverySnapshot, AppError> {
        self.operate(super::service::enforce).await
    }

    pub async fn inspect(&self, id: String) -> Result<super::model::RecoverySnapshot, AppError> {
        self.operate(move |coordinator| super::service::inspect(coordinator, &id))
            .await
    }

    pub async fn resolve(
        &self,
        id: String,
        generation: u64,
        choice: super::model::RecoveryChoice,
    ) -> Result<super::model::RecoverySnapshot, AppError> {
        self.operate(move |coordinator| {
            super::service::resolve(coordinator, &id, generation, choice)
        })
        .await
    }

    /// Preparation and its captured claims share the coordinator's revision
    /// fence. The returned plan is already bound to those observations; this
    /// admission intentionally exposes no replacement execution paths.
    pub async fn admit_prepared<T: Send + 'static>(
        &self,
        prepare: impl FnMut() -> Result<(T, Vec<resources::Resource>), AppError> + Send + 'static,
    ) -> Result<(T, MutationAdmission), AppError> {
        let runtime = self.clone();
        super::super::run_blocking(move || {
            runtime
                .coordinator()?
                .reserve_prepared(prepare)
                .map(|(prepared, reservation)| (prepared, MutationAdmission::new(reservation)))
        })
        .await
        .map_err(|error| {
            AppError::Other(format!(
                "Could not acquire file operation ownership: {error}"
            ))
        })
    }

    pub async fn admit(&self, requests: Vec<Request>) -> Result<MutationAdmission, AppError> {
        let runtime = self.clone();
        super::super::run_blocking(move || {
            resources::validate_requests(&requests)?;
            let coordinator = runtime.coordinator()?;
            coordinator.reserve(requests).map(MutationAdmission::new)
        })
        .await
        .map_err(|error| {
            // Admission has not dispatched user-file work. A failed admission
            // worker must not be classified as an uncertain filesystem effect.
            AppError::Other(format!(
                "Could not acquire file operation ownership: {error}"
            ))
        })
    }
}

#[cfg(test)]
#[path = "../../../test_support/recovery_runtime.rs"]
mod tests;
