//! Explicit ownership of a destination displaced by an overwrite operation.
//! Unlike unpublished staging, dropping this owner never deletes user data.
//! Persistent journals/startup reconciliation and identity anchoring remain
//! prerequisites for complete overwrite history and process-crash recovery.

use super::{
    mutation::Trashed,
    publication::{private_directory, rename_noreplace},
    trash,
};
use crate::error::AppError;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Where Replace puts the entry it displaces (#2485).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Displace {
    /// To the trash, from where one Undo restores it.
    Trash,
    /// Gone for good: its volume has no trash and the user agreed.
    Delete,
}

/// The entry a committed replacement displaced.
pub enum Displaced {
    Held(DisplacedEntry),
    Trashed {
        /// What Undo restores it from, when the trash could name it.
        entry: Option<Trashed>,
        warning: Option<String>,
    },
}

impl Displaced {
    /// The replacement is complete: what Undo needs, and any warning.
    pub fn settle(self) -> (Option<Trashed>, Option<String>) {
        match self {
            Self::Held(held) => {
                held.discard();
                (None, None)
            }
            Self::Trashed { entry, warning } => {
                let unnamed = "Undo cannot bring back the replaced item; look for it in the trash";
                let warning = warning.or_else(|| entry.is_none().then(|| unnamed.to_owned()));
                (entry, warning)
            }
        }
    }

    /// The replacement did not finish cleanly: where the original is, when
    /// that can be named.
    pub fn retain(self) -> Option<PathBuf> {
        match self {
            Self::Held(held) => Some(held.retain()),
            Self::Trashed { entry, .. } => entry?.artifact.trashed_path(),
        }
    }
}

pub struct DisplacedEntry {
    root: PathBuf,
    payload: PathBuf,
    original: PathBuf,
}

impl DisplacedEntry {
    fn capture(original: &Path) -> Result<Self, AppError> {
        let parent = original
            .parent()
            .ok_or_else(|| AppError::InvalidPath(original.display().to_string()))?;
        let directory = private_directory(parent, ".tauri-explorer-recovery-")?;
        // This record makes a retained original identifiable to manual recovery.
        // It is not a durable multi-volume transaction journal or global index.
        fs::write(
            directory.path().join("original-path.json"),
            serde_json::to_vec(original).map_err(|error| AppError::Other(error.to_string()))?,
        )?;
        let payload = directory.path().join("original");
        // Relinquish destructor cleanup BEFORE moving any user bytes. Even an
        // ambiguous rename error must not destroy an original that arrived.
        let held = Self {
            root: directory.keep(),
            payload,
            original: original.to_owned(),
        };
        if let Err(error) = rename_noreplace(original, &held.payload) {
            return Err(AppError::Other(format!(
                "Could not retain {} before replacement: {error}. Inspect recovery data at {}",
                original.display(),
                held.root.display()
            )));
        }
        Ok(held)
    }

    pub fn retain(self) -> PathBuf {
        self.payload
    }

    /// Called only after a complete overwrite has committed. Failed removal
    /// retains the original-path record and reports the leftover artifact.
    pub fn discard(self) {
        match super::file_ops::remove_entry_at(&self.payload) {
            Ok(()) => self.remove_record(),
            Err(error) => log::warn!(
                "Overwrite committed; previous destination remains at {}: {error}",
                self.payload.display()
            ),
        }
    }

    fn remove_record(self) {
        if let Err(error) = fs::remove_file(self.root.join("original-path.json"))
            .and_then(|_| fs::remove_dir(&self.root))
        {
            log::warn!(
                "Could not remove resolved replacement record {}: {error}",
                self.root.display()
            );
        }
    }

    fn restore(self, cause: AppError) -> AppError {
        match rename_noreplace(&self.payload, &self.original) {
            Ok(()) => { self.remove_record(); cause },
            Err(error) => AppError::MutationUncertain(format!(
                "{cause}; could not restore the previous destination to {}: {error}. It is retained at {}",
                self.original.display(), self.payload.display()
            )),
        }
    }
}

/// Keep rollback policy shared across copy and move. The caller receives the
/// displaced artifact only after publication and decides whether recovery still
/// needs it. A rollback never replaces an entry created by another operation.
pub fn replace<T>(
    target: &Path,
    displace: Displace,
    publish: impl FnOnce() -> Result<T, AppError>,
) -> Result<(T, Displaced), AppError> {
    if displace == Displace::Delete {
        return replace_verified(target, |_| Ok(()), publish)
            .map(|(result, held)| (result, Displaced::Held(held)));
    }
    let (entry, warning) = trash::trash_owned(target)?;
    let error = match publish() {
        Ok(result) => return Ok((result, Displaced::Trashed { entry, warning })),
        Err(error) => error,
    };
    let restored = match entry {
        Some(entry) => trash::restore_owned(entry),
        None => Err(AppError::Other("its place there is not known".into())),
    };
    Err(match restored {
        Ok(()) => error,
        Err(restore) => AppError::MutationUncertain(format!(
            "{error}; the previous {} is in the trash and could not be put back: {restore}",
            target.display()
        )),
    })
}

/// Verify the captured displaced object before publishing generated content.
/// Validation failure restores it through the same no-overwrite rollback.
pub fn replace_verified<T>(
    target: &Path,
    verify: impl FnOnce(&Path) -> Result<(), AppError>,
    publish: impl FnOnce() -> Result<T, AppError>,
) -> Result<(T, DisplacedEntry), AppError> {
    let held = DisplacedEntry::capture(target)?;
    match verify(&held.payload).and_then(|()| publish()) {
        Ok(result) => Ok((result, held)),
        Err(error) => Err(held.restore(error)),
    }
}
