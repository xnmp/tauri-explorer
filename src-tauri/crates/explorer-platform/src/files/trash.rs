//! Trash operations publish confirmed outcomes per path, even on partial failure.
//!
//! Trash and restore effects (ADR 0019). Linux deletion, Redo, exact-copy Undo
//! and restore run as prepared selections admitted through the caller's
//! [`Admit`] (the Tauri app's recovery coordinator, or [`Unadmitted`](super::admission::Unadmitted)), #2028.
use super::admission::{Admit, Settle};
use super::batch::{self, BatchPlan};
pub use super::batch::{FileBatchOutcome, FileFailure};
use super::mutation::{PublishedEntry, Trashed};
use super::trash_artifact::RestoreRequest;
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
use super::trash_artifact::TrashArtifact;
#[cfg(target_os = "windows")]
use super::trash_artifact::TrashSuccess;
use crate::error::AppError;
use std::path::Path;
use std::sync::Arc;

/// UNC locations have no Recycle Bin. Other paths use the platform trash API.
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn trash_or_remove(path: &Path) -> Result<(), AppError> {
    if super::is_network_share(path) {
        return super::permanent_delete::remove_entry_at(path)
            .map_err(|error| AppError::MutationUncertain(error.to_string()));
    }
    trash::delete(path).map_err(|error| {
        AppError::MutationUncertain(format!("Moving item to trash did not finish: {error}"))
    })
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn trash_path(path: &str) -> Result<Option<super::trash_origins::Record>, AppError> {
    let pathbuf = crate::wire_path::decode(path)?.into_owned();
    // lstat preserves broken symlinks and reports actual permission/IO errors.
    std::fs::symlink_metadata(&pathbuf)?;
    // Record where the item landed so the in-app Trash can restore it (#863).
    if !super::is_network_share(&pathbuf) {
        if let (Some(store), Some(home)) = (
            super::trash_origins::Store::default_location(),
            dirs::home_dir(),
        ) {
            return super::trash_origins::trash_recorded(
                &pathbuf,
                &home.join(".Trash"),
                &store,
                trash_or_remove,
            );
        }
    }
    trash_or_remove(&pathbuf).map(|()| None)
}

/// Whether `path` could go to the trash, as far as reading alone can tell.
/// [`AppError::TrashUnavailable`]: its volume has none.
pub fn probe(path: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "linux")]
    {
        super::freedesktop_trash::Context::new()?.probe(path)
    }
    #[cfg(not(target_os = "linux"))]
    if super::is_network_share(path) {
        Err(AppError::TrashUnavailable(format!(
            "{} is on a network location, which has none",
            path.display()
        )))
    } else {
        Ok(())
    }
}

/// [`probe`], and on Linux creates the volume's trash folder if it has none
/// yet, which only then shows whether the volume can hold one (#1550). For a
/// caller about to do long work before it trashes `path`.
pub fn ensure_available(path: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "linux")]
    {
        super::freedesktop_trash::Context::new()?.open_for(path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        probe(path)
    }
}

/// Trashes one entry from a blocking worker that already owns `path`, so
/// without a second admission. An `Err` other than
/// [`AppError::MutationUncertain`] left it in place; unlike a deletion, an
/// entry whose location has no trash is refused, never removed.
pub fn trash_owned(path: &Path) -> Result<(Option<Trashed>, Option<String>), AppError> {
    probe(path)?;
    let plan = one(path)?;
    only(path, crate::executor::block_on(run_recorded(plan))?)
}

/// [`trash_owned`] for a caller that owns nothing yet.
pub async fn trash_admitted(
    path: std::path::PathBuf,
    admission: &super::admission::Runtime,
) -> Result<(Option<Trashed>, Option<String>), AppError> {
    let probed = path.clone();
    super::run_blocking(move || probe(&probed)).await?;
    let plan = one(&path)?;
    #[cfg(target_os = "linux")]
    let outcome = delete(plan, admission, false).await?;
    #[cfg(not(target_os = "linux"))]
    let outcome = {
        let _ = admission;
        run_recorded(plan).await?
    };
    only(&path, outcome)
}

fn one(path: &Path) -> Result<BatchPlan, AppError> {
    BatchPlan::new(vec![crate::wire_path::encode_path(path).into_owned()])
        .map_err(AppError::InvalidPath)
}

/// [`run_batch`], keeping the record macOS needs to put an entry back.
async fn run_recorded(plan: BatchPlan) -> Result<FileBatchOutcome, AppError> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        run_batch(plan).await
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Ok(batch::run_with_receipts(plan, |path, _| {
            Ok(super::trash_artifact::TrashSuccess {
                artifact: trash_path(path)?.map(|record| Arc::new(TrashArtifact::from(record))),
                ..Default::default()
            })
        })
        .await)
    }
}

/// The result of a batch of one.
fn only(
    path: &Path,
    mut outcome: FileBatchOutcome,
) -> Result<(Option<Trashed>, Option<String>), AppError> {
    let wire = crate::wire_path::encode_path(path).into_owned();
    if outcome.succeeded.contains(&wire) {
        let warning = outcome.warning_messages().next();
        let entry = outcome.artifacts.remove(&wire);
        return Ok((
            entry.map(|artifact| Trashed {
                path: wire,
                artifact,
            }),
            warning,
        ));
    }
    let refused = outcome.trash_unavailable.contains(&wire);
    match (outcome.failed.pop(), outcome.worker_error.is_some()) {
        (Some(failure), false) if refused => Err(AppError::TrashUnavailable(failure.error)),
        (Some(failure), false) => Err(AppError::Other(failure.error)),
        _ => Err(AppError::MutationUncertain(
            outcome
                .failure_message()
                .unwrap_or_else(|| "Moving the item to trash did not finish".into()),
        )),
    }
}

/// Puts what [`trash_owned`] took back in its place, never over anything.
pub fn restore_owned(Trashed { path, artifact }: Trashed) -> Result<(), AppError> {
    let request = RestoreRequest { path, artifact };
    let outcome = crate::executor::block_on(restore(vec![request], &super::admission::Unadmitted))?;
    match outcome.failure_message() {
        None => Ok(()),
        Some(error) => Err(AppError::Other(error)),
    }
}

#[cfg(test)]
pub async fn move_to_trash(path: String) -> Result<(), AppError> {
    let outcome = move_multiple_to_trash(vec![path]).await?;
    if let Some(failure) = outcome.uncertain.into_iter().next() {
        return Err(AppError::MutationUncertain(failure.error));
    }
    if let Some(failure) = outcome.failed.into_iter().next() {
        return Err(AppError::Other(failure.error));
    }
    if outcome.succeeded.len() == 1 {
        Ok(())
    } else {
        Err(AppError::Other("Trash operation was not started".into()))
    }
}

pub async fn move_multiple_to_trash(paths: Vec<String>) -> Result<FileBatchOutcome, AppError> {
    let plan = BatchPlan::new(paths).map_err(AppError::InvalidPath)?;
    run_batch(plan).await
}

pub async fn run_batch(plan: BatchPlan) -> Result<FileBatchOutcome, AppError> {
    if plan.paths.is_empty() {
        return Ok(FileBatchOutcome::default());
    }
    #[cfg(target_os = "windows")]
    {
        batch::run_dedicated_receipts(
            plan,
            super::windows_restore::StaApartment::new,
            |apartment, path| {
                let native = crate::wire_path::decode(path)?;
                if super::is_network_share(&native) {
                    super::permanent_delete::delete_path(path)?;
                    Ok(TrashSuccess {
                        publication: None,
                        artifact: None,
                        warning: Some("Permanently deleted from a network share, which has no Recycle Bin; Undo is unavailable for this item".into()),
                    })
                } else {
                    super::windows_restore::delete_item(apartment, &native)
                }
            },
        )
        .await
    }
    #[cfg(target_os = "linux")]
    {
        batch::run_with_setup_owned(
            (),
            plan,
            |paths| super::freedesktop_trash::Context::new()?.prepare_selection(paths),
            |selection, path, _| selection.execute_next(path),
        )
        .await
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Ok(batch::run(plan, |path| trash_path(path).map(drop)).await)
    }
}

/// One restore path per request: a batch assigns each path one artifact.
pub fn restore_plan(requests: &[RestoreRequest]) -> Result<BatchPlan, AppError> {
    let plan = BatchPlan::new(
        requests
            .iter()
            .map(|request| request.path.clone())
            .collect(),
    )
    .map_err(AppError::InvalidPath)?;
    if plan.paths.len() != requests.len() {
        return Err(AppError::InvalidPath(
            "A restore batch cannot assign multiple artifacts to one path".into(),
        ));
    }
    Ok(plan)
}

#[cfg(not(target_os = "linux"))]
pub async fn restore_entries(requests: Vec<RestoreRequest>) -> Result<FileBatchOutcome, AppError> {
    let plan = restore_plan(&requests)?;
    if plan.paths.is_empty() {
        return Ok(FileBatchOutcome::default());
    }
    let requests: std::collections::HashMap<_, _> = requests
        .into_iter()
        .map(|request| (request.path.clone(), request))
        .collect();
    #[cfg(target_os = "windows")]
    {
        batch::run_dedicated(
            plan,
            super::windows_restore::StaApartment::new,
            move |apartment, path| {
                super::windows_restore::restore_exact(apartment, &requests[path])
            },
        )
        .await
    }
    // Only items Tauri Explorer trashed and recorded carry a restore artifact.
    #[cfg(not(target_os = "windows"))]
    {
        let store = super::trash_origins::Store::default_location();
        Ok(batch::run(plan, move |path| {
            let record = requests[path]
                .artifact
                .as_recorded()
                .ok_or_else(|| AppError::Other("Cannot restore trash on this platform".into()))?;
            let store = store.as_ref().ok_or_else(|| {
                AppError::Other("The application data folder is unavailable".into())
            })?;
            super::trash_origins::restore(&record, store)
        })
        .await)
    }
}

/// Forward deletion and trash Redo. Linux holds whole-selection admission
/// until the actual batch worker and its captures finish; renderer retirement
/// does not abandon native-owned work.
pub async fn delete<A: Admit>(
    plan: BatchPlan,
    admission: &A,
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
                admission,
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
            admission,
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
        let _ = admission;
        if permanent {
            Ok(batch::run_with_receipts(plan, |path, _| {
                super::permanent_delete::delete_path_receipt(path)
            })
            .await)
        } else {
            run_batch(plan).await
        }
    }
}

impl Settle for Result<FileBatchOutcome, AppError> {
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
pub async fn run_prepared<A: Admit, T: Send + 'static>(
    plan: BatchPlan,
    admission: &A,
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
    admission
        .admit_prepared(prepare, |mut prepared, owner| async move {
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
pub async fn trash_publication<A: Admit>(
    publication: Arc<PublishedEntry>,
    admission: &A,
) -> Result<FileBatchOutcome, AppError> {
    let paths = Arc::new(vec![
        crate::wire_path::encode_path(&publication.path).into_owned()
    ]);
    let plan = BatchPlan::new(paths.as_ref().clone()).map_err(AppError::InvalidPath)?;
    #[cfg(target_os = "linux")]
    {
        run_prepared(
            plan,
            admission,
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
        let _ = (publication, plan, admission);
        Err(AppError::Other(
            "Exact ordinary-copy Undo is unsupported on this platform".into(),
        ))
    }
}

/// Restore only artifacts captured by an accepted native deletion. No inventory
/// or timestamp lookup participates in an inverse.
pub async fn restore<A: Admit>(
    requests: Vec<RestoreRequest>,
    admission: &A,
) -> Result<FileBatchOutcome, AppError> {
    #[cfg(target_os = "linux")]
    {
        let plan = restore_plan(&requests)?;
        run_prepared(
            plan,
            admission,
            move || super::freedesktop_trash::restoration::prepare(&requests),
            |selection, path, effects| selection.execute_next(path, effects),
        )
        .await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = admission;
        restore_entries(requests).await
    }
}

/// Restore listed Trash-view items (#863) without recreating a missing
/// original folder; otherwise identical to [`restore`].
pub async fn restore_to_existing_parents<A: Admit>(
    requests: Vec<RestoreRequest>,
    admission: &A,
) -> Result<FileBatchOutcome, AppError> {
    #[cfg(target_os = "linux")]
    {
        let plan = restore_plan(&requests)?;
        run_prepared(
            plan,
            admission,
            move || super::freedesktop_trash::restoration::prepare_existing_parents(&requests),
            |selection, path, effects| selection.execute_next(path, effects),
        )
        .await
    }
    // Neither the Windows Shell move nor the macOS rename creates a parent.
    #[cfg(not(target_os = "linux"))]
    {
        let _ = admission;
        restore_entries(requests).await
    }
}
