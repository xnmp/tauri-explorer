//! Ordered copy intent and outcomes. No filesystem access or renderer state.
use crate::{
    error::AppError,
    files::mutation::{FileMutationReceipt, Trashed},
};
use serde::{Deserialize, Serialize};
use std::{path::Component, sync::Arc};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// The wire shape of one ordered session request. Copies and moves are the
/// same intent to the session engine; only the effect differs.
pub struct SessionRequest {
    pub request_id: String,
    pub sources: Vec<String>,
    pub dest_dir: String,
    pub job_id: u64,
    pub shared: bool,
}

pub struct Request {
    pub sources: Arc<Vec<String>>,
    pub destination: String,
}

impl Request {
    pub fn new(sources: Vec<String>, destination: String) -> Result<Self, AppError> {
        // Include repeated destination storage in the budget: every successful
        // receipt carries a destination path, even for tiny source spellings.
        let bytes = sources.iter().try_fold(0usize, |bytes, source| {
            bytes
                .checked_add(source.len())?
                .checked_add(destination.len())
        });
        if sources.is_empty() || sources.len() > 32_768 || bytes.is_none_or(|n| n > 8 * 1024 * 1024)
        {
            return Err(AppError::InvalidPath(
                "Selection exceeds its count or path-size limit".into(),
            ));
        }
        for (path, source) in
            std::iter::once((&destination, false)).chain(sources.iter().map(|path| (path, true)))
        {
            // Decode first; the structural checks run on the native path.
            let native = crate::wire_path::decode(path)?;
            if native.as_os_str().as_encoded_bytes().contains(&0)
                || !native.is_absolute()
                || (source && native.file_name().is_none())
                || native
                    .components()
                    .any(|part| matches!(part, Component::ParentDir))
            {
                return Err(AppError::InvalidPath(
                    "A session requires absolute paths without parent traversal or NUL bytes"
                        .into(),
                ));
            }
        }
        // Order and duplicates are meaningful: two same-parent requests can
        // produce two uniquely named copies. Never reserve hypothetical names.
        Ok(Self {
            sources: Arc::new(sources),
            destination,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    /// The existing item makes way ([`Replaced`] says how).
    Overwrite,
    /// A folder's entries go into the existing folder, each asked about in
    /// turn; only for a conflict between two folders.
    Merge,
    /// The incoming item gets a free name beside the existing one.
    KeepBoth,
    Skip,
    Cancel,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub choice: Choice,
    pub apply_to_all: bool,
}

/// What Replace does with the existing item (#2485).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Replaced {
    #[default]
    Trash,
    /// Its volume has no trash.
    Permanent,
    /// Kept in File Recovery (`durable-recovery` builds).
    Recovery,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    /// Display text for the prompt (#1592): bytes that are not UTF-8 show as
    /// U+FFFD. Never an identity; `source_path` is the wire identity.
    pub file_name: String,
    pub source_path: String,
    /// Display name of the folder the existing item is in.
    pub folder: String,
    pub remaining: usize,
    pub source_size: u64,
    pub source_modified: String,
    pub dest_size: u64,
    pub dest_modified: String,
    /// Directories themselves; a link to one is not.
    pub source_is_dir: bool,
    pub dest_is_dir: bool,
    pub replaced: Replaced,
}

impl Conflict {
    pub fn folders(&self) -> bool {
        self.source_is_dir && self.dest_is_dir
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    Ready,
    Conflict {
        item: usize,
        nonce: String,
        conflict: Conflict,
    },
    Started {
        item: usize,
        total: usize,
    },
    Progress {
        item: usize,
        progress: crate::progress::ByteProgress,
    },
    Completed {
        item: usize,
        total: usize,
        entry: Option<crate::files::FileEntry>,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ItemOutcome {
    Succeeded {
        receipt: Box<FileMutationReceipt>,
    },
    Skipped,
    Failed {
        error: String,
    },
    Uncertain {
        error: String,
    },
    Unstarted,
    /// Its entries went into the folder already there; what became of each,
    /// in the order they ran.
    Merged {
        items: Vec<MergedItem>,
        /// The folder itself left its source, being empty.
        gone: bool,
    },
    /// A merged folder that is gone from its source, its entries having all
    /// left it.
    Emptied {
        #[serde(skip)]
        trashed: Option<Trashed>,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedItem {
    pub source: String,
    /// The folder it was to go into.
    pub destination: String,
    pub outcome: ItemOutcome,
}

impl ItemOutcome {
    fn changed(&self) -> bool {
        match self {
            Self::Succeeded { .. } | Self::Uncertain { .. } | Self::Emptied { .. } => true,
            Self::Merged { items, .. } => items.iter().any(|item| item.outcome.changed()),
            Self::Skipped | Self::Failed { .. } | Self::Unstarted => false,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// Position is the identity, including repeated source paths.
    pub items: Vec<ItemOutcome>,
    pub cancelled: bool,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub refresh_dirs: Vec<String>,
}

impl Outcome {
    pub fn changed(&self) -> bool {
        self.items.iter().any(ItemOutcome::changed)
    }
}
