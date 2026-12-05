//! Trash operations publish confirmed outcomes per path, even on partial failure.
//!
//! The unadmitted trash and restore effects are the platform crate's
//! (`explorer_platform::files::trash`); the entry points here admit Linux
//! deletion, Redo, exact-copy Undo and restore through the recovery runtime.
use super::admission::Runtime;
use super::batch::{self, BatchPlan};
use super::mutation::PublishedEntry;
use super::trash_artifact::RestoreRequest;
use crate::error::AppError;
#[cfg(not(target_os = "linux"))]
pub(crate) use explorer_platform::files::trash::restore_entries;
#[cfg(target_os = "linux")]
use explorer_platform::files::trash::restore_plan;
#[cfg(not(target_os = "linux"))]
pub(crate) use explorer_platform::files::trash::run_batch;
pub use explorer_platform::files::trash::{move_multiple_to_trash, FileBatchOutcome, FileFailure};
use std::sync::Arc;

/// Forward deletion and trash Redo. Linux holds whole-selection admission
/// until the actual batch worker and its captures finish; renderer retirement
/// does not abandon native-owned work.
pub(crate) async fn delete(
    plan: BatchPlan,
    runtime: &Runtime,
    permanent: bool,
) -> Result<FileBatchOutcome, AppError> {
    #[cfg(target_os = "linux")]
    {
        let paths = Arc::new(plan.paths.clone());
        if permanent {
            // Claims, physical parents and staging names come from one fenced
            // observation; execution binds each receipt to its prepared item.
            return run_prepared(
                plan,
                runtime,
                move || {
                    super::permanent_delete::prepare_selection(Arc::clone(&paths))
                        .map(|selection| selection.into_admission())
                },
                |selection, path, _| selection.execute_next(path),
            )
            .await;
        }
        run_prepared(
            plan,
            runtime,
            move || {
                super::freedesktop_trash::Context::new()?
                    .prepare_selection(Arc::clone(&paths))
                    .map(|selection| selection.into_admission())
            },
            |selection, path, _| selection.execute_next(path),
        )
        .await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = runtime;
        if permanent {
            Ok(
                batch::run_with_receipts(plan, |path, _| {
                    super::file_ops::delete_path_receipt(path)
                })
                .await,
            )
        } else {
            run_batch(plan).await
        }
    }
}

impl super::admission::Settle for Result<FileBatchOutcome, AppError> {
    fn refused(error: AppError) -> Self {
        Err(error)
    }

    // Only a completed batch holds an admission to retire.
    fn unretired(&mut self, error: AppError) {
        if let Ok(result) = self {
            let cleanup = format!("File operation finished, but ownership cleanup failed: {error}");
            result.worker_error = Some(match result.worker_error.take() {
                Some(previous) => format!("{previous}; {cleanup}"),
                None => cleanup,
            });
        }
    }
}

#[cfg(target_os = "linux")]
async fn run_prepared<T: Send + 'static>(
    plan: BatchPlan,
    runtime: &Runtime,
    prepare: impl FnMut() -> Result<(T, Vec<super::recovery::resources::Resource>), AppError>
        + Send
        + 'static,
    mut execute: impl FnMut(
            &mut T,
            &str,
            &batch::DirectoryEffects,
        ) -> Result<super::trash_artifact::TrashSuccess, AppError>
        + Send
        + 'static,
) -> Result<FileBatchOutcome, AppError> {
    if plan.paths.is_empty() {
        return Ok(FileBatchOutcome::default());
    }
    super::admission::admitted_prepared(runtime, prepare, |mut prepared, owner| async move {
        Ok(
            batch::run_with_receipts_owned(owner, plan, move |path, effects| {
                execute(&mut prepared, path, effects)
            })
            .await,
        )
    })
    .await
}

/// Trash only the exact native object published by an ordinary copy. This
/// inverse is native-owned: callers provide neither a path-only fallback nor a
/// replacement identity reconstructed from presentation metadata.
pub(crate) async fn trash_publication(
    publication: Arc<PublishedEntry>,
    runtime: &Runtime,
) -> Result<FileBatchOutcome, AppError> {
    let paths = Arc::new(vec![
        crate::wire_path::encode_path(&publication.path).into_owned()
    ]);
    let plan = BatchPlan::new(paths.as_ref().clone()).map_err(AppError::InvalidPath)?;
    #[cfg(target_os = "linux")]
    {
        run_prepared(
            plan,
            runtime,
            move || {
                super::freedesktop_trash::Context::new()?
                    .prepare_publication(Arc::clone(&paths), Arc::clone(&publication))
                    .map(|selection| selection.into_admission())
            },
            |selection, path, _| selection.execute_next(path),
        )
        .await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (publication, plan, runtime);
        Err(AppError::Other(
            "Exact ordinary-copy Undo is unsupported on this platform".into(),
        ))
    }
}

/// Restore only artifacts captured by an accepted native deletion. No inventory
/// or timestamp lookup participates in an inverse.
pub(crate) async fn restore(
    requests: Vec<RestoreRequest>,
    runtime: &Runtime,
) -> Result<FileBatchOutcome, AppError> {
    #[cfg(target_os = "linux")]
    {
        let plan = restore_plan(&requests)?;
        run_prepared(
            plan,
            runtime,
            move || super::freedesktop_trash::restoration::prepare(&requests),
            |selection, path, effects| selection.execute_next(path, effects),
        )
        .await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = runtime;
        restore_entries(requests).await
    }
}

/// Restore listed Trash-view items (#863) without recreating a missing
/// original folder; otherwise identical to [`restore`].
pub(crate) async fn restore_to_existing_parents(
    requests: Vec<RestoreRequest>,
    runtime: &Runtime,
) -> Result<FileBatchOutcome, AppError> {
    #[cfg(target_os = "linux")]
    {
        let plan = restore_plan(&requests)?;
        run_prepared(
            plan,
            runtime,
            move || super::freedesktop_trash::restoration::prepare_existing_parents(&requests),
            |selection, path, effects| selection.execute_next(path, effects),
        )
        .await
    }
    // Neither the Windows Shell move nor the macOS rename creates a parent.
    #[cfg(not(target_os = "linux"))]
    {
        let _ = runtime;
        restore_entries(requests).await
    }
}

#[cfg(test)]
#[path = "../../test_support/file_batch_outcomes.rs"]
mod file_batch_outcomes;
