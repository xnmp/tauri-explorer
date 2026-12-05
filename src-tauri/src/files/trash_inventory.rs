//! The in-app Trash location (#863). Listing, the ID registry and restore
//! planning are the platform crate's (`explorer_platform::files::trash_inventory`);
//! restore and deletion here admit through the recovery runtime.
use super::batch::{FileBatchOutcome, FileFailure};
use crate::error::AppError;
pub use explorer_platform::files::trash_inventory::*;
#[cfg(unix)]
use std::sync::Arc;
use std::{collections::HashSet, path::PathBuf};

#[tauri::command]
pub async fn list_trash() -> Result<TrashListing, AppError> {
    list().await
}

/// Restore the listed items. Pre-checked refusals join the engine's per-item
/// outcome so one blocked item does not prevent the others.
pub(crate) async fn restore(
    ids: Vec<String>,
    runtime: &super::admission::Runtime,
) -> Result<FileBatchOutcome, AppError> {
    let (requests, refused) = plan_restore(&ids);
    let mut outcome = if requests.is_empty() {
        FileBatchOutcome::default()
    } else {
        super::trash::restore_to_existing_parents(requests, runtime).await?
    };
    outcome.failed.extend(refused);
    Ok(outcome)
}

/// Restore listed items into `destination` (#1554). Like restoring to the
/// original location, this is not recorded as undoable history.
pub(crate) async fn restore_to(
    ids: Vec<String>,
    destination: PathBuf,
    runtime: &super::admission::Runtime,
) -> Result<FileBatchOutcome, AppError> {
    let (requests, refused) = plan_restore_to(&ids, &destination);
    let mut outcome = if requests.is_empty() {
        FileBatchOutcome::default()
    } else {
        super::trash::restore_to_existing_parents(requests, runtime).await?
    };
    outcome.failed.extend(refused);
    Ok(outcome)
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/trash_inventory.rs"]
mod tests;

#[cfg(all(test, not(target_os = "linux")))]
#[path = "../../test_support/trash_inventory_native.rs"]
mod native_tests;

/// Delete only registered IDs. Receipt keys remain opaque through settlement;
/// physical Trash paths never cross IPC and never become history actions.
pub(crate) async fn delete(
    ids: Vec<String>,
    runtime: &super::admission::Runtime,
) -> Result<FileBatchOutcome, AppError> {
    use super::batch::{self, BatchPlan};
    if ids.len() > 32_768
        || ids
            .iter()
            .try_fold(0usize, |size, id| size.checked_add(id.len()))
            .is_none_or(|size| size > 8 * 1024 * 1024)
    {
        return Err(AppError::InvalidPath(
            "Trash selection exceeds its count or size limit".into(),
        ));
    }
    let mut seen = HashSet::new();
    let ids: Vec<_> = ids
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect();
    if ids.is_empty() {
        return Ok(FileBatchOutcome::default());
    }
    let registered = registered(&ids);
    if registered.values().all(Option::is_none) {
        return Ok(FileBatchOutcome {
            failed: ids
                .into_iter()
                .map(|path| FileFailure {
                    path,
                    error: stale_id(),
                })
                .collect(),
            ..Default::default()
        });
    }
    let plan = BatchPlan { paths: ids };
    #[cfg(unix)]
    {
        let keys = Arc::new(plan.paths.clone());
        let prepare_registered = registered.clone();
        let prepare = move || {
            let mut auxiliary = HashSet::new();
            let entries = keys
                .iter()
                .map(|key| {
                    let entry = prepare_registered
                        .get(key)
                        .and_then(Option::as_ref)
                        .ok_or_else(stale_id)?;
                    #[cfg(target_os = "linux")]
                    if let Some(restorable) = &entry.restore {
                        auxiliary.extend(
                            super::freedesktop_trash::restoration::deletion_resources(
                                &restorable.artifact,
                            )
                            .map_err(|error| error.to_string())?,
                        );
                    }
                    if let Some(native) = &entry.native_deletion {
                        auxiliary.extend(
                            super::recovery::resources::capture_requests(&[
                                super::recovery::resources::Request {
                                    path: native.path.clone(),
                                    access: super::recovery::resources::Access::Write,
                                    scope: super::recovery::resources::Scope::Subtree,
                                },
                            ])
                            .map_err(|error| error.to_string())?,
                        );
                    }
                    deletion_source(entry)
                })
                .collect::<Vec<_>>();
            let (selection, mut resources) =
                super::permanent_delete::prepare_exact_selection(Arc::clone(&keys), &entries)?
                    .into_admission();
            resources.extend(auxiliary);
            Ok((selection, resources))
        };
        let execute = move |mut selection: super::permanent_delete::ExactSelection, owner| async move {
            Ok(batch::run_with_receipts_owned(owner, plan, move |key, _| {
                let entry = registered
                    .get(key)
                    .and_then(Option::as_ref)
                    .ok_or_else(stale_id);
                // Revalidate metadata and the listing's native identity directly
                // before the prepared engine captures its already-bound payload.
                // Consume aligned prepared refusals too, preserving later siblings.
                let verification = entry
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|entry| deletion_source(entry));
                if let Err(error) = verification {
                    selection.skip_next(key)?;
                    return Err(AppError::Other(error));
                }
                let entry = entry.map_err(AppError::Other)?;
                let mut success = selection.execute_next(key)?;
                if let Err(error) = cleanup_deletion(entry) {
                    let cleanup =
                        format!("Deleted item, but Trash metadata cleanup failed: {error}");
                    success.warning = Some(match success.warning {
                        Some(warning) => format!("{warning}; {cleanup}"),
                        None => cleanup,
                    });
                }
                Ok(success)
            })
            .await)
        };
        #[cfg(target_os = "linux")]
        {
            super::admission::admitted_prepared(runtime, prepare, execute).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = runtime;
            let (selection, _) = super::run_blocking(prepare).await?;
            execute(selection, ()).await
        }
    }
    #[cfg(target_os = "windows")]
    {
        let _ = runtime;
        batch::run_dedicated_receipts(
            plan,
            super::windows_restore::StaApartment::new,
            move |apartment, key| {
                let entry = registered
                    .get(key)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| AppError::Other(stale_id()))?;
                let restorable = entry
                    .restore
                    .as_ref()
                    .ok_or_else(|| AppError::Other(stale_id()))?;
                super::windows_restore::purge_exact(apartment, &restorable.artifact)
            },
        )
        .await
    }
}
