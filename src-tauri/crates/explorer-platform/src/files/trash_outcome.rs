//! Pure interpretation of Windows Shell deletion completion evidence.
//!
//! The Shell copy engine uses non-negative HRESULTs for skipped or deferred
//! work. Only exact statuses whose documented meaning is consistent with the
//! returned artifact prove a committed deletion.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeletedArtifact {
    Missing,
    ParsingName(Vec<u16>),
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteItemCompletion {
    Missing,
    Duplicate,
    InvalidSource(String),
    One {
        hresult: i32,
        artifact: DeletedArtifact,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteCompletionEvidence {
    pub item: DeleteItemCompletion,
    /// A descendant, connected item, or otherwise non-matching callback means
    /// a skipped/vetoed root cannot prove that the operation had no effects.
    /// An exact `S_OK` root artifact still proves that root's recovery identity.
    pub other_activity: bool,
    /// Exact-root `PreDeleteItem` omitted recycle semantics, so the sink
    /// returned `E_ABORT` before that item could be deleted.
    pub rejected_transfer_flags: Option<u32>,
    pub perform_error: Option<String>,
    pub aborted: Result<bool, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteOutcome {
    Recycled(Vec<u16>),
    /// The source is known to be gone, but the app cannot offer an inverse.
    CommittedWithoutArtifact(String),
    /// The Shell would have deleted the item for good (a removable drive has
    /// no Recycle Bin, #2276), so the sink vetoed it before any effect.
    NoRecycleBin(String),
    Unchanged(String),
    Uncertain(String),
}

const S_OK: i32 = 0;
const COPYENGINE_S_USER_IGNORED: i32 = 0x0027_0005;
const COPYENGINE_S_DONT_PROCESS_CHILDREN: i32 = 0x0027_0008;

fn format_hresult(value: i32) -> String {
    format!("0x{:08X}", value as u32)
}

fn operation_context(evidence: &DeleteCompletionEvidence) -> String {
    let perform = evidence.perform_error.as_deref().map_or_else(
        || "PerformOperations returned success".to_string(),
        |error| format!("PerformOperations returned {error}"),
    );
    let aborted = match &evidence.aborted {
        Ok(true) => "GetAnyOperationsAborted reported an abort".to_string(),
        Ok(false) => "GetAnyOperationsAborted reported no abort".to_string(),
        Err(error) => format!("GetAnyOperationsAborted failed: {error}"),
    };
    format!("{perform}; {aborted}")
}

pub fn classify_delete(evidence: DeleteCompletionEvidence) -> DeleteOutcome {
    if let Some(flags) = evidence.rejected_transfer_flags {
        // The veto comes before the root's deletion. The Shell then reports
        // that failure for the root itself, or nothing at all; anything else
        // is activity the veto does not explain.
        let vetoed = match &evidence.item {
            DeleteItemCompletion::Missing => true,
            DeleteItemCompletion::One {
                hresult,
                artifact: DeletedArtifact::Missing,
            } => *hresult < 0,
            _ => false,
        };
        return if vetoed && !evidence.other_activity {
            DeleteOutcome::NoRecycleBin(
                "Windows has no Recycle Bin for this item, so it was left in place".into(),
            )
        } else {
            DeleteOutcome::Uncertain(format!(
                "Windows reported deletion activity ({:?}) after recycle-only semantics were rejected (transfer flags 0x{flags:08X}); {}",
                evidence.item,
                operation_context(&evidence)
            ))
        };
    }
    match &evidence.item {
        DeleteItemCompletion::One {
            hresult: S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN,
            artifact: DeletedArtifact::ParsingName(name),
        } if !name.is_empty() => DeleteOutcome::Recycled(name.clone()),
        DeleteItemCompletion::One {
            hresult: S_OK,
            artifact: DeletedArtifact::Missing,
        } => DeleteOutcome::CommittedWithoutArtifact(
            "Deletion completed, but Windows did not provide a recoverable Recycle Bin item; Undo is unavailable"
                .into(),
        ),
        DeleteItemCompletion::One {
            hresult: S_OK,
            artifact: DeletedArtifact::Unavailable(error),
        } => DeleteOutcome::CommittedWithoutArtifact(format!(
            "Windows recycled the item, but its exact Recycle Bin identity could not be retained: {error}"
        )),
        DeleteItemCompletion::One {
            hresult: COPYENGINE_S_USER_IGNORED,
            artifact: DeletedArtifact::Missing,
        } if !evidence.other_activity => DeleteOutcome::Unchanged(
            "Windows skipped the item without deleting it (COPYENGINE_S_USER_IGNORED)".into(),
        ),
        DeleteItemCompletion::One {
            hresult: COPYENGINE_S_USER_IGNORED,
            artifact: DeletedArtifact::Missing,
        } => DeleteOutcome::Uncertain(format!(
            "Windows skipped the root item but reported deletion activity for another Shell item; {}",
            operation_context(&evidence)
        )),
        DeleteItemCompletion::One { hresult, artifact } => {
            let artifact = match artifact {
                DeletedArtifact::Missing => "without a Recycle Bin item".to_string(),
                DeletedArtifact::ParsingName(_) => {
                    "while also returning a Recycle Bin item".to_string()
                }
                DeletedArtifact::Unavailable(error) => {
                    format!("with an unreadable Recycle Bin item: {error}")
                }
            };
            DeleteOutcome::Uncertain(format!(
                "Windows returned deletion status {} {artifact}; {}",
                format_hresult(*hresult),
                operation_context(&evidence)
            ))
        }
        DeleteItemCompletion::Missing => DeleteOutcome::Uncertain(format!(
            "Windows did not report completion after starting the deletion; {}",
            operation_context(&evidence)
        )),
        DeleteItemCompletion::Duplicate => DeleteOutcome::Uncertain(format!(
            "Windows reported more than one completion for a single deleted item; {}",
            operation_context(&evidence)
        )),
        DeleteItemCompletion::InvalidSource(error) => DeleteOutcome::Uncertain(format!(
            "Windows did not report completion for the queued item: {error}; {}",
            operation_context(&evidence)
        )),
    }
}

#[cfg(test)]
#[path = "../../test_support/trash_outcome.rs"]
mod tests;
