//! Admission policy and projections for recorded file actions.
use super::model::{Action, Recovery};
use crate::platform::TrashRestore;
use std::{collections::BTreeSet, path::Path};

fn unc(path: &str) -> bool {
    crate::files::is_network_share(Path::new(path))
}

/// Cap both recursive shape and retained allocation before history takes
/// ownership. Recoverability comes from the host at admission, never the caller.
#[cfg(any(test, feature = "test-support"))]
pub fn prepare(action: Action, trash_restore: TrashRestore) -> Result<Option<Action>, String> {
    let action = prepare_with_origin(action, trash_restore, Origin::Native)?;
    check_budget(action)
}

fn check_budget(action: Option<Action>) -> Result<Option<Action>, String> {
    if action
        .as_ref()
        .is_some_and(|action| super::model::entry_bytes(action) > super::model::MAX_BYTES)
    {
        return Err("File history action exceeds its memory budget".into());
    }
    Ok(action)
}

pub fn prepare_forward(
    action: Action,
    trash_restore: TrashRestore,
) -> Result<super::retention::Retained, String> {
    Ok(
        match prepare_with_origin(action, trash_restore, Origin::Native)? {
            Some(action) => super::retention::retain(
                action,
                super::model::Direction::Undo,
                super::model::MAX_BYTES,
            ),
            None => super::retention::Retained {
                action: None,
                warning: None,
            },
        },
    )
}

/// Who recorded an action: only native completion carries native identity.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Native,
    Renderer,
}

fn prepare_with_origin(
    action: Action,
    trash_restore: TrashRestore,
    origin: Origin,
) -> Result<Option<Action>, String> {
    validate(&action, 0, &mut 0, origin)?;
    Ok(normalize(action, trash_restore))
}

fn validate(
    action: &Action,
    depth: usize,
    nodes: &mut usize,
    origin: Origin,
) -> Result<(), String> {
    *nodes += 1;
    if depth > 64 || *nodes > 100_000 {
        return Err("File history action is too large".into());
    }
    let path = |path: &str| -> Result<(), String> {
        if path.is_empty()
            || path.contains('\0')
            || !Path::new(path).is_absolute()
            || crate::wire_path::decode(path).is_err()
        {
            Err("File history requires absolute paths without NUL bytes".into())
        } else {
            Ok(())
        }
    };
    let name = |name: &str| -> Result<(), String> {
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.contains(['/', '\\', '\0'])
            || crate::wire_path::decode_name(name).is_err()
        {
            Err("Invalid file history entry name".into())
        } else {
            Ok(())
        }
    };
    match action {
        Action::Rename {
            path: target,
            old_name,
            new_name,
        } => {
            path(target)?;
            name(old_name)?;
            name(new_name)?;
        }
        Action::Move {
            source_path,
            dest_path,
            original_dir,
        } => {
            path(source_path)?;
            path(dest_path)?;
            path(original_dir)?;
        }
        Action::Copy {
            copied_path,
            parent_dir,
            publication,
            ..
        } => {
            path(copied_path)?;
            path(parent_dir)?;
            if origin == Origin::Renderer && publication.is_some() {
                return Err("Copy publication identity must come from a native operation".into());
            }
            if publication
                .as_ref()
                .is_some_and(|entry| crate::wire_path::encode_path(&entry.path) != *copied_path)
            {
                return Err("Copy history path does not match its native publication".into());
            }
            if publication.as_ref().is_some_and(|entry| {
                entry
                    .path
                    .parent()
                    .map(crate::wire_path::encode_path)
                    .as_deref()
                    != Some(parent_dir.as_str())
            }) {
                return Err("Copy history parent does not match its native publication".into());
            }
        }
        Action::Delete {
            paths,
            parent_dir,
            recovery,
        } => {
            if origin == Origin::Renderer {
                return Err(
                    "Deletion history must be recorded by the native file operation".into(),
                );
            }
            *nodes += paths.len();
            if *nodes > 100_000 {
                return Err("File history action is too large".into());
            }
            path(parent_dir)?;
            for item in paths {
                path(item)?;
            }
            if let Recovery::Restore(artifacts) = recovery {
                let unique = paths.iter().collect::<BTreeSet<_>>();
                if unique.len() != artifacts.len()
                    || paths.iter().any(|path| !artifacts.contains_key(path))
                {
                    return Err("Delete history paths do not match their recovery artifacts".into());
                }
            }
        }
        Action::Replacement {
            path: target,
            recovery,
        } => {
            if origin == Origin::Renderer {
                return Err(
                    "Replacement history must be recorded by the native file operation".into(),
                );
            }
            path(target)?;
            let token = recovery
                .as_ref()
                .ok_or("Replacement history lacks native authority")?;
            if token.id.len() != 64
                || !token
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || token.revision == 0
            {
                return Err("Replacement history has invalid native identity".into());
            }
            for directory in &token.refresh_dirs {
                path(directory)?;
            }
        }
        Action::Batch { actions, .. } => {
            for action in actions {
                validate(action, depth + 1, nodes, origin)?;
            }
        }
    }
    Ok(())
}

fn normalize(action: Action, trash_restore: TrashRestore) -> Option<Action> {
    let restorable = |path: &str| trash_restore == TrashRestore::Supported && !unc(path);
    match action {
        Action::Copy {
            copied_path,
            parent_dir,
            recovery,
            publication,
            ..
        } => {
            let restore_supported = restorable(&copied_path);
            Some(Action::Copy {
                copied_path,
                parent_dir,
                restore_supported,
                recovery,
                publication,
            })
        }
        Action::Delete {
            paths,
            parent_dir,
            recovery,
        } => {
            // macOS restores what this app itself trashed and recorded.
            let recorded = |path: &str| recovery.artifact(path).is_some_and(|a| a.is_recorded());
            let paths: Vec<_> = paths
                .into_iter()
                .filter(|path| restorable(path) || recorded(path))
                .collect();
            let recovery = recovery.subset(&paths);
            (!paths.is_empty()).then_some(Action::Delete {
                paths,
                parent_dir,
                recovery,
            })
        }
        Action::Batch { actions, label } => {
            let actions: Vec<_> = actions
                .into_iter()
                .filter_map(|action| normalize(action, trash_restore))
                .collect();
            (!actions.is_empty()).then_some(Action::Batch { actions, label })
        }
        action => Some(action),
    }
}

/// Renderer input can describe newly copied/moved entries, but only native
/// deletion completion can mint a restorable Delete action.
pub fn prepare_renderer(
    action: Action,
    trash_restore: TrashRestore,
) -> Result<Option<Action>, String> {
    check_budget(prepare_with_origin(
        action,
        trash_restore,
        Origin::Renderer,
    )?)
}

pub fn affected_dirs(action: &Action) -> Vec<String> {
    fn collect(action: &Action, dirs: &mut BTreeSet<String>) {
        let parent = |path: &str| crate::wire_path::parent(path).map(str::to_owned);
        match action {
            Action::Rename { path, .. } => {
                if let Some(path) = parent(path) {
                    dirs.insert(path);
                }
            }
            Action::Move {
                source_path,
                dest_path,
                ..
            } => {
                dirs.extend(parent(source_path));
                dirs.extend(parent(dest_path));
            }
            Action::Copy {
                copied_path,
                publication,
                ..
            } => {
                dirs.extend(parent(copied_path));
                dirs.extend(
                    publication
                        .as_ref()
                        .and_then(|entry| entry.path.parent())
                        .map(|path| crate::wire_path::encode_path(path).into_owned()),
                );
            }
            Action::Delete { paths, .. } => {
                for path in paths {
                    dirs.extend(parent(path));
                }
            }
            Action::Replacement { recovery, .. } => {
                if let Some(token) = recovery {
                    dirs.extend(token.refresh_dirs.iter().cloned());
                }
            }
            Action::Batch { actions, .. } => {
                for action in actions {
                    collect(action, dirs);
                }
            }
        }
    }
    let mut dirs = BTreeSet::new();
    collect(action, &mut dirs);
    dirs.into_iter().collect()
}

#[cfg(test)]
#[path = "../../test_support/file_history_action.rs"]
mod tests;
