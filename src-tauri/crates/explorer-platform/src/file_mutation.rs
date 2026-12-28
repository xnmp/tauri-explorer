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
    files::{
        batch::FileBatchOutcome,
        copy_session::{ItemOutcome, Outcome as SessionOutcome},
        mutation::{FileMutationReceipt, Trashed},
    },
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

/// A replaced entry goes back when what replaced it has gone: Undo runs a
/// batch backwards.
fn with_replaced(replaced: Option<&Trashed>, action: Action) -> Action {
    let Some(replaced) = replaced else {
        return action;
    };
    Action::Batch {
        label: format!("Replaced {}", display_name(&replaced.path)),
        actions: vec![trashed_action(replaced), action],
    }
}

fn trashed_action(Trashed { path, artifact }: &Trashed) -> Action {
    Action::Delete {
        paths: vec![path.clone()],
        parent_dir: parent(path).pop().unwrap_or_default(),
        recovery: Recovery::Restore(std::sync::Arc::new(
            [(path.clone(), artifact.clone())].into_iter().collect(),
        )),
    }
}

fn display_name(path: &str) -> String {
    let name = crate::wire_path::file_name(path).unwrap_or(path);
    crate::wire_path::lossy(name).into_owned()
}

/// The inverses of a session's items in the order they ran, and every folder
/// they changed.
#[derive(Default)]
struct Effects {
    actions: Vec<Action>,
    affected: Vec<String>,
    changed: bool,
}

impl Effects {
    fn item(
        &mut self,
        source: &str,
        outcome: &ItemOutcome,
        effect: fn(&str, &FileMutationReceipt, &mut Vec<String>) -> Option<Action>,
    ) {
        match outcome {
            // An entry already at its destination changed nothing. A session
            // of only such items must not advance history at all, because a
            // forward entry, even one with no inverse, discards the redo stack.
            ItemOutcome::Succeeded { receipt } if receipt.unchanged => {}
            ItemOutcome::Succeeded { receipt } => {
                self.changed = true;
                self.affected.extend(parent(&receipt.path));
                self.actions
                    .extend(effect(source, receipt, &mut self.affected));
            }
            ItemOutcome::Merged { items } => {
                let mut merged = Self::default();
                for item in items {
                    merged.item(&item.source, &item.outcome, effect);
                }
                self.changed |= merged.changed;
                self.affected.append(&mut merged.affected);
                if !merged.actions.is_empty() {
                    self.actions.push(Action::Batch {
                        label: format!("Merged {}", display_name(source)),
                        actions: merged.actions,
                    });
                }
            }
            ItemOutcome::Emptied { trashed } => {
                self.changed = true;
                self.affected.extend(parent(source));
                self.actions.extend(trashed.as_ref().map(trashed_action));
            }
            ItemOutcome::Uncertain { .. } => self.changed = true,
            ItemOutcome::Skipped | ItemOutcome::Failed { .. } | ItemOutcome::Unstarted => {}
        }
    }

    fn outcome(
        mut self,
        verb: &str,
        result: SessionOutcome,
        destination: String,
    ) -> MutationOutcome<SessionOutcome> {
        if self.changed {
            self.affected.push(destination);
        }
        self.affected.sort_unstable();
        self.affected.dedup();
        let effect = if self.changed {
            ForwardEffect::Changed(match self.actions.len() {
                0 | 1 => self.actions.pop(),
                count => Some(Action::Batch {
                    label: format!("{verb} {count} items"),
                    actions: self.actions,
                }),
            })
        } else {
            ForwardEffect::Unchanged
        };
        MutationOutcome {
            result: Ok(result),
            effect,
            warning: None,
            affected: self.affected,
        }
    }
}

/// Position is the item identity: `sources[index]` is the requested spelling
/// of `items[index]`, including repeated paths.
pub fn copy_session_outcome(
    result: SessionOutcome,
    sources: &[String],
    destination: String,
) -> MutationOutcome<SessionOutcome> {
    let mut effects = Effects {
        affected: result.refresh_dirs.clone(),
        ..Default::default()
    };
    for (source, item) in sources.iter().zip(&result.items) {
        effects.item(source, item, copied);
    }
    effects.outcome("Copy", result, destination)
}

fn copied(_: &str, receipt: &FileMutationReceipt, affected: &mut Vec<String>) -> Option<Action> {
    if let Some(publication) = &receipt.publication {
        affected.extend(parent(&crate::wire_path::encode_path(&publication.path)));
    }
    let action = copy_inverse(receipt);
    // Retain existing non-Linux ordinary-copy Undo until each native
    // publication adapter is qualified. Never downgrade a replacement.
    #[cfg(not(target_os = "linux"))]
    let action = action.or_else(|| {
        (receipt.replacement.is_none() && receipt.recovery.is_none()).then(|| Action::Copy {
            copied_path: receipt.path.clone(),
            parent_dir: parent(&receipt.path).pop().unwrap_or_default(),
            restore_supported: platform::TRASH_RESTORE_SUPPORTED,
            recovery: Recovery::Capture,
            publication: None,
        })
    });
    action.map(|action| with_replaced(receipt.displaced.as_ref(), action))
}

/// [`copy_session_outcome`] for a move.
pub fn move_session_outcome(
    result: SessionOutcome,
    sources: &[String],
    destination: String,
) -> MutationOutcome<SessionOutcome> {
    let mut effects = Effects {
        affected: result.refresh_dirs.clone(),
        ..Default::default()
    };
    for (source, item) in sources.iter().zip(&result.items) {
        effects.item(source, item, moved);
    }
    let mut outcome = effects.outcome("Move", result, destination);
    if matches!(outcome.effect, ForwardEffect::Unchanged) {
        outcome.affected.clear();
    }
    outcome
}

fn moved(
    source: &str,
    receipt: &FileMutationReceipt,
    affected: &mut Vec<String>,
) -> Option<Action> {
    affected.extend(parent(source));
    if let Some(relocation) = &receipt.relocation {
        // The durable record IS the inverse. Never pair it with a
        // path-only action: replaying one can destroy the last copy.
        return Some(Action::Replacement {
            path: receipt.path.clone(),
            recovery: Some(relocation.history.clone()),
        });
    }
    // Without the durable journal there is no record to name, so this
    // is the pre-existing renderer inverse moved into native history
    // rather than a new hazard. `move_session.rs` refuses to produce a
    // receipt whose source removal did not finish, so the only paths
    // reaching here are complete relocations.
    let original_dir = parent(source).pop().unwrap_or_default();
    let relocated = |source_path| Action::Move {
        source_path,
        dest_path: receipt.path.clone(),
        original_dir: original_dir.clone(),
    };
    let names = (
        crate::wire_path::file_name(source),
        crate::wire_path::file_name(&receipt.path),
    );
    let action = match names {
        // Kept beside an entry of its name: a Move keeps names, so the new
        // name is an action of its own.
        (Some(old), Some(new)) if old != new => {
            let renamed = crate::wire_path::join(&original_dir, new);
            Action::Batch {
                label: format!("Moved to {}", display_name(&receipt.path)),
                actions: vec![
                    Action::Rename {
                        path: renamed.clone(),
                        old_name: old.to_owned(),
                        new_name: new.to_owned(),
                    },
                    relocated(renamed),
                ],
            }
        }
        _ => relocated(source.to_owned()),
    };
    Some(with_replaced(receipt.displaced.as_ref(), action))
}
