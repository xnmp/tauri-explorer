//! Trash operations publish confirmed outcomes per path, even on partial failure.
//!
//! Unadmitted trash and restore effects (ADR 0019). Linux deletion, Redo,
//! exact-copy Undo and restore admit through the recovery coordinator; those
//! entry points stay with the coordinator in the Tauri crate (`files::trash`).
use super::batch::{self, BatchPlan};
pub use super::batch::{FileBatchOutcome, FileFailure};
use super::trash_artifact::RestoreRequest;
#[cfg(target_os = "windows")]
use super::trash_artifact::TrashSuccess;
use crate::error::AppError;
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
use std::path::Path;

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
fn trash_path(path: &str) -> Result<(), AppError> {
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
    trash_or_remove(&pathbuf)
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
        Ok(batch::run(plan, trash_path).await)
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
