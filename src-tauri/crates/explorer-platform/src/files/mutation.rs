//! Committed filesystem effects are independent of presentation metadata.
use super::{metadata_to_entry_probed, FileEntry};
use crate::error::AppError;
use serde::Serialize;
use std::{fs, path::Path};

/// Native observation of the object an ordinary copy actually published.
/// Paths are resolved at publication; callers cannot mint this through IPC.
/// EntryVersion detects ordinary replacement/metadata changes, not arbitrary
/// recursive edits or restored timestamps (see entry_version.rs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedEntry {
    pub path: std::path::PathBuf,
    pub parent: super::object_id::ObjectId,
    pub version: super::entry_version::EntryVersion,
}

impl PublishedEntry {
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + 2 * std::mem::size_of::<usize>() + self.path.capacity()
    }
}

/// Objects inspected for an ordered copy before requesting an overwrite choice.
#[cfg(target_os = "linux")]
pub struct CopyObservation {
    pub source: super::entry_version::EntryVersion,
    pub parent: super::object_id::ObjectId,
    pub target: Option<super::entry_version::EntryVersion>,
}

/// Other platforms cannot supply an observation until their copy adapters are
/// qualified. Shared copy dispatch accepts only `None` on these platforms.
#[cfg(not(target_os = "linux"))]
pub enum CopyObservation {}

/// An entry an effect moved to the trash, and what Undo restores it from.
#[derive(Clone, Debug)]
pub struct Trashed {
    /// Its physical wire path before.
    pub path: String,
    pub artifact: std::sync::Arc<super::trash_artifact::TrashArtifact>,
}

#[derive(Debug, Serialize)]
pub struct FileMutationReceipt {
    pub path: String,
    pub entry: Option<FileEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<FileMutationRecovery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement: Option<CopyReplacementReceipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relocation: Option<MoveRecoveryReceipt>,
    #[serde(skip)]
    pub warning: Option<String>,
    #[serde(skip)]
    pub publication: Option<std::sync::Arc<PublishedEntry>>,
    /// The entry this effect replaced: Undo restores it after removing the
    /// replacement.
    #[serde(skip)]
    pub displaced: Option<Trashed>,
    /// A relocation whose entry was already at the requested destination. It
    /// changed nothing, so it must produce no inverse and must not advance
    /// history — path comparison cannot decide this, because the requested
    /// spelling and the destination spelling can name one directory.
    #[serde(skip)]
    pub unchanged: bool,
}

/// The original is durably retained. An ordinary Copy inverse would remove the
/// publication without restoring it, so callers must not record that inverse.
#[derive(Debug, Serialize)]
pub struct CopyReplacementReceipt {
    pub id: String,
    #[serde(skip)]
    pub history: super::recovery::ReplacementHistory,
    #[serde(skip)]
    pub warning: Option<String>,
}

/// A durable move record IS its own inverse. Undo re-executes that record by
/// identity and revision; a path-only Move action can destroy the last copy.
#[derive(Debug, Serialize)]
pub struct MoveRecoveryReceipt {
    pub id: String,
    #[serde(skip)]
    pub history: super::recovery::ReplacementHistory,
    #[serde(skip)]
    pub warning: Option<String>,
}

/// A destination was committed, but the complete requested move did not
/// finish. Never infer that the remaining source is intact after a recursive
/// removal error, or offer a path-only inverse which can destroy the last copy.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMutationRecovery {
    pub source_path: String,
    pub destination_path: String,
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub displaced_path: Option<String>,
}

impl FileMutationRecovery {
    pub fn message(&self) -> String {
        let retained = self
            .displaced_path
            .as_ref()
            .map(|path| {
                format!(
                    " The previous destination is retained at {}.",
                    crate::wire_path::lossy(path)
                )
            })
            .unwrap_or_default();
        format!("Files were copied to {}, but removing {} did not finish: {}. Inspect both locations before continuing.{retained}", crate::wire_path::lossy(&self.destination_path), crate::wire_path::lossy(&self.source_path), self.error)
    }
}

impl FileMutationReceipt {
    pub fn committed(path: &Path) -> Self {
        Self::inspect(path, |path| {
            let metadata = fs::symlink_metadata(path)?;
            Ok(metadata_to_entry_probed(path, &metadata))
        })
    }

    pub fn inspect(
        path: &Path,
        inspect: impl FnOnce(&Path) -> Result<FileEntry, AppError>,
    ) -> Self {
        let entry = inspect(path)
            .map_err(|error| {
                log::warn!(
                    "Mutation committed at {}, but its entry metadata is unavailable: {error}",
                    path.display()
                );
            })
            .ok();
        Self {
            path: crate::wire_path::encode_path(path).into_owned(),
            entry,
            recovery: None,
            replacement: None,
            relocation: None,
            warning: None,
            publication: None,
            displaced: None,
            unchanged: false,
        }
    }
}
