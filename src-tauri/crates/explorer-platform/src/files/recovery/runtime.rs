//! Application-owned lazy path-reservation runtime. Construction performs no
//! filesystem work; initialization and reservation happen inside the actual
//! blocking task.
use super::{
    context::MutationAdmission,
    coordinator::Coordinator,
    resources::{self, Request},
};
use crate::error::AppError;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub struct Runtime {
    /// Application-local coordinator storage, fixed for the runtime's lifetime.
    storage: Arc<PathBuf>,
    initialized: Arc<Mutex<Option<Arc<Coordinator>>>>,
}

impl Runtime {
    /// Construction performs no filesystem work; the coordinator opens on
    /// first use inside a blocking worker.
    pub fn new(storage: PathBuf) -> Self {
        Self {
            storage: Arc::new(storage),
            initialized: Arc::default(),
        }
    }

    /// Journal inspection for admission tests: reservations not yet retired.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unretired_reservations(&self) -> Result<usize, AppError> {
        self.coordinator()?.unretired_reservations()
    }

    /// Production replacement copy. Reserves source and target paths before
    /// staging and replacing the destination.
    pub fn copy_overwriting(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
        displace: crate::files::replacement::Displace,
        expected: Option<&crate::files::mutation::CopyObservation>,
        progress: &mut crate::progress::ProgressTracker,
    ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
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
        let coordinator = Coordinator::open(&self.storage)?;
        *initialized = Some(Arc::clone(&coordinator));
        Ok(coordinator)
    }

    /// Preparation and its captured claims share the coordinator's revision
    /// fence. The returned plan is already bound to those observations.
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
