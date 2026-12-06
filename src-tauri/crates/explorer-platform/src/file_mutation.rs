//! Receipt and inverse projection for native file mutations (#2043): how a
//! filesystem outcome becomes a forward history effect, its affected parent
//! directories and, where the receipt proves one, the inverse action. The
//! app's commands own window ownership, admission and history settlement.
use crate::error::AppError;
use crate::{
    file_history::{
        model::{Action, ForwardEffect, Recovery},
        MutationOutcome,
    },
    files::{batch::FileBatchOutcome, mutation::FileMutationReceipt},
    platform,
};

pub fn delete_effect(outcome: &FileBatchOutcome, permanent: bool) -> ForwardEffect {
    if outcome.succeeded.is_empty()
        && outcome.uncertain.is_empty()
        && outcome.worker_error.is_none()
    {
        return ForwardEffect::Unchanged;
    }
    if permanent {
        return ForwardEffect::Changed(None);
    }
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let mut indices = std::collections::HashMap::new();
    for path in &outcome.succeeded {
        if !outcome.artifacts.contains_key(path) {
            continue;
        }
        let directory = parent(path)
            .into_iter()
            .next()
            .expect("validated deletion parent");
        let index = *indices.entry(directory.clone()).or_insert_with(|| {
            groups.push((directory, Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(path.clone());
    }
    let mut actions: Vec<_> = groups
        .into_iter()
        .map(|(parent_dir, paths)| {
            let artifacts = paths
                .iter()
                .map(|path| (path.clone(), outcome.artifacts[path].clone()))
                .collect();
            Action::Delete {
                paths,
                parent_dir,
                recovery: Recovery::Restore(std::sync::Arc::new(artifacts)),
            }
        })
        .collect();
    let inverse = match actions.len() {
        0 => None,
        1 => actions.pop(),
        _ => Some(Action::Batch {
            actions,
            label: "Delete".into(),
        }),
    };
    ForwardEffect::Changed(inverse)
}

pub fn delete_outcome(
    mut result: FileBatchOutcome,
    permanent: bool,
) -> MutationOutcome<FileBatchOutcome> {
    if !permanent && platform::TRASH_RESTORE_SUPPORTED {
        for path in &result.succeeded {
            if !result.artifacts.contains_key(path)
                && !result.warnings.iter().any(|warning| &warning.path == path)
            {
                result.warnings.push(crate::files::batch::FileFailure {
                    path: path.clone(),
                    error: "Deletion completed, but no exact recovery identity is available; Undo is unavailable for this item".into(),
                });
            }
        }
    }
    let effect = delete_effect(&result, permanent);
    let mut affected: Vec<_> = result
        .affected_paths()
        .flat_map(|path| parent(path))
        .collect();
    affected.sort_unstable();
    affected.dedup();
    MutationOutcome {
        result: Ok(result),
        warning: None,
        effect,
        affected,
    }
}

/// A Trash-view restore changes the published destination folders.
pub fn restore_outcome(
    result: Result<FileBatchOutcome, AppError>,
) -> MutationOutcome<FileBatchOutcome> {
    match result {
        Ok(result) => {
            let mut affected: Vec<_> = result
                .affected_paths()
                .flat_map(|path| parent(path))
                .collect();
            affected.sort_unstable();
            affected.dedup();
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
                affected,
            }
        }
        Err(error) => MutationOutcome {
            result: Err(error),
            warning: None,
            effect: ForwardEffect::Unchanged,
            affected: Vec::new(),
        },
    }
}

/// The wire parent of a wire path (its structure is the native one).
pub fn parent(path: &str) -> Vec<String> {
    crate::wire_path::parent(path)
        .map(str::to_owned)
        .into_iter()
        .collect()
}

/// Derive inverse authority only from the native effect receipt. Ordinary copy
/// keys use its resolved publication path, so alias spellings cannot disagree
/// with the real trash outcome's key during subsequent settlement.
pub fn copy_inverse(receipt: &FileMutationReceipt) -> Option<Action> {
    if receipt.recovery.is_some() {
        return None;
    }
    if let Some(replacement) = &receipt.replacement {
        return Some(Action::Replacement {
            path: receipt.path.clone(),
            recovery: Some(replacement.history.clone()),
        });
    }
    let publication = receipt.publication.as_ref()?;
    Some(Action::Copy {
        copied_path: crate::wire_path::encode_path(&publication.path).into_owned(),
        parent_dir: crate::wire_path::encode_path(publication.path.parent()?).into_owned(),
        restore_supported: platform::TRASH_RESTORE_SUPPORTED,
        recovery: Recovery::Capture,
        publication: Some(publication.clone()),
    })
}

pub fn rename_effect(committed_path: String, old_name: String, new_name: String) -> ForwardEffect {
    // Only classify after the filesystem operation succeeds: equal names do
    // not excuse a missing source, invalid name, or inaccessible directory.
    if old_name == new_name {
        return ForwardEffect::Unchanged;
    }
    ForwardEffect::Changed(Some(Action::Rename {
        path: committed_path,
        old_name,
        new_name,
    }))
}
