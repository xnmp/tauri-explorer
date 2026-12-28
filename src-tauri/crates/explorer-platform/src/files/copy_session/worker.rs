//! Filesystem inspection and copy execution for the ordered session.
use super::{Conflict, Control, Inspection, Replaced, Resolution, Work};
use crate::{
    error::AppError,
    files::{
        self, file_ops, mutation::FileMutationReceipt, replacement::Displace, WorkerCompletion,
    },
    progress::ProgressTracker,
};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};

/// The native copy `Work`. Progress travels on the session's request channel
/// (`ProgressTracker::report_to`), never as a global event, so it needs no
/// event sink; `job_id` only labels the tracker's cancel reason.
#[derive(Clone)]
pub struct NativeWork {
    pub job_id: u64,
    #[cfg(target_os = "linux")]
    pub runtime: files::recovery::Runtime,
}

impl Work for NativeWork {
    async fn inspect(
        &self,
        source: String,
        destination: String,
        remaining: usize,
    ) -> Result<Inspection, AppError> {
        files::run_blocking(move || inspect(&COPY, source, destination, remaining)).await
    }

    async fn apply(
        &self,
        inspection: Inspection,
        resolution: Resolution,
        control: Arc<Control>,
        progress: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
    ) -> WorkerCompletion<FileMutationReceipt> {
        files::run_blocking_context(
            CopyWork {
                native: self.clone(),
                inspection,
                resolution,
                control,
                progress,
            },
            CopyWork::execute,
        )
        .await
    }
}

/// What tells a copy's inspection from a move's.
pub(in crate::files) struct Inspecting {
    /// "Copy" or "Move", for messages.
    pub verb: &'static str,
    /// Records what the source, folder and target were, for the copy's undo.
    #[cfg(target_os = "linux")]
    pub observes: bool,
}

const COPY: Inspecting = Inspecting {
    verb: "Copy",
    #[cfg(target_os = "linux")]
    observes: true,
};

/// Resolves one item of a copy or move and finds what is in its way, without
/// an effect.
pub(in crate::files) fn inspect(
    kind: &Inspecting,
    source: String,
    destination: String,
    remaining: usize,
) -> Result<Inspection, AppError> {
    let invalid = |what: &str| AppError::InvalidPath(format!("{} {what}", kind.verb));
    let path = crate::wire_path::decode(&source)?;
    let name = path
        .file_name()
        .ok_or_else(|| invalid("source has no name"))?;
    // Resolve aliases per child. The following worker uses these exact physical
    // spellings even if a user retargets a symlink while answering a prompt.
    let source_parent = fs::canonicalize(
        path.parent()
            .ok_or_else(|| invalid("source has no parent"))?,
    )?;
    let physical_source = source_parent.join(name);
    let presentation = destination;
    let destination = fs::canonicalize(crate::wire_path::decode(&presentation)?)?;
    if !destination.is_dir() {
        return Err(invalid("destination is not a directory"));
    }
    // Reject before any prompt: a directory relocated under itself would
    // detach the subtree from the namespace entirely.
    file_ops::reject_dir_into_itself(&physical_source, &destination)?;
    let source_meta = fs::symlink_metadata(&physical_source)?;
    let target = destination.join(name);
    let target_meta = match fs::symlink_metadata(&target) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    #[cfg(target_os = "linux")]
    let observation = if kind.observes {
        Some(files::mutation::CopyObservation {
            source: files::file_identity::version_from_metadata(&source_meta)?,
            parent: files::file_identity::of_file(
                &files::native_directory::Directory::open(&destination)?.file,
            )?,
            target: target_meta
                .as_ref()
                .map(files::file_identity::version_from_metadata)
                .transpose()?,
        })
    } else {
        None
    };
    // An item already in its destination is no conflict with itself.
    let conflict = if source_parent == destination {
        None
    } else {
        target_meta.as_ref().map(|meta| {
            conflict(
                &source,
                remaining,
                (&physical_source, &source_meta),
                (&target, meta),
            )
        })
    };
    Ok(Inspection {
        source: crate::wire_path::encode_path(&physical_source).into_owned(),
        destination: crate::wire_path::encode_path(&destination).into_owned(),
        presentation,
        conflict,
        // A folder's total is counted while it copies (`CopyWork::execute`),
        // never before: a whole-tree walk here held the copy's start (#2160).
        bytes: if source_meta.is_dir() {
            0
        } else {
            source_meta.len()
        },
        #[cfg(target_os = "linux")]
        observation,
    })
}

/// What the user is asked about when `target` is taken: each side is its path
/// and its own (unfollowed) metadata.
fn conflict(
    requested: &str,
    remaining: usize,
    (source, source_meta): (&Path, &fs::Metadata),
    (target, target_meta): (&Path, &fs::Metadata),
) -> Conflict {
    let incoming = files::metadata_to_entry_with_git_repo_probe(source, source_meta, false);
    let existing = files::metadata_to_entry_with_git_repo_probe(target, target_meta, false);
    // Display text: an entry's name is the wire form.
    let display = |path: &Path| {
        let name = path.file_name().map_or(path, Path::new);
        name.display().to_string()
    };
    Conflict {
        file_name: display(target),
        source_path: requested.to_owned(),
        folder: target.parent().map_or_else(String::new, display),
        remaining,
        source_size: incoming.size,
        source_modified: incoming.modified,
        dest_size: existing.size,
        dest_modified: existing.modified,
        source_is_dir: source_meta.is_dir(),
        dest_is_dir: target_meta.is_dir(),
        replaced: replaced(target),
    }
}

fn replaced(target: &Path) -> Replaced {
    #[cfg(target_os = "linux")]
    if files::recovery::Runtime::DURABLE {
        return Replaced::Recovery;
    }
    // Any other trouble shows when the item is replaced, which then fails.
    match files::trash::probe(target) {
        Err(AppError::TrashUnavailable(_)) => Replaced::Permanent,
        _ => Replaced::Trash,
    }
}

struct CopyWork {
    native: NativeWork,
    inspection: Inspection,
    resolution: Resolution,
    control: Arc<Control>,
    progress: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
}
impl CopyWork {
    fn execute(&mut self) -> Result<FileMutationReceipt, AppError> {
        let source = self.inspection.native()?.0.into_owned();
        with_concurrent_total(
            self.inspection.bytes,
            |stop| file_ops::tree_bytes_until(&source, stop),
            |total| self.copy(total),
        )
    }

    fn copy(&mut self, total: &AtomicU64) -> Result<FileMutationReceipt, AppError> {
        let mut tracker = ProgressTracker::new(
            None,
            "copy-progress",
            "Copy cancelled",
            self.native.job_id,
            self.inspection.bytes,
            Some(self.control.cancelled.cancellation_flag()),
        )
        .report_to(self.progress.as_ref())
        .total_from(total);
        let (source, destination) = self.inspection.native()?;
        let (source, destination) = (source.as_ref(), destination.as_ref());
        let (overwrite, displace) = match self.resolution {
            Resolution::Replace(displace) => (true, displace),
            Resolution::Free | Resolution::KeepBoth => (false, Displace::Trash),
        };
        #[cfg(target_os = "linux")]
        let observation = self.inspection.observation.as_ref();
        #[cfg(not(target_os = "linux"))]
        let observation = None;
        let result = file_ops::copy_entry_tracked(
            source,
            destination,
            Some(overwrite),
            &mut tracker,
            observation,
            |source, _destination, target, tracker| {
                #[cfg(target_os = "linux")]
                {
                    let runtime = &self.native.runtime;
                    runtime.copy_overwriting(source, target, displace, observation, tracker)
                }
                #[cfg(not(target_os = "linux"))]
                file_ops::copy_entry_overwriting_observed(
                    source,
                    _destination,
                    target,
                    displace,
                    tracker,
                    None,
                )
            },
        );
        result.map(|mut receipt| {
            // Preserve pane aliases only while they still name the inspected
            // directory. Native inverse keys remain physical on publication.
            self.inspection.present(&mut receipt);
            receipt
        })
    }
}

/// Runs `copy` at once while, if `known` is 0 (a folder, or an empty file),
/// `walk` counts its byte total on a scoped thread (#2160): a folder's progress moves while it copies (#2086, #2106), and its
/// start never waits for a size walk of a large or slow tree. `copy` sees
/// `known` (0 = unknown) until the walk stores its total. When the copy ends
/// first, the walk is told to stop, so returning waits at most one entry.
pub(super) fn with_concurrent_total<R>(
    known: u64,
    walk: impl FnOnce(&AtomicBool) -> Option<u64> + Send,
    copy: impl FnOnce(&AtomicU64) -> R,
) -> R {
    let (total, stop) = (AtomicU64::new(known), AtomicBool::new(false));
    std::thread::scope(|scope| {
        // A failed spawn only leaves the total unknown.
        let _ = (known == 0).then(|| {
            std::thread::Builder::new()
                .name("copy-size-walk".into())
                .spawn_scoped(scope, || {
                    if let Some(bytes) = walk(&stop) {
                        total.store(bytes, Ordering::Relaxed);
                    }
                })
        });
        let result = copy(&total);
        stop.store(true, Ordering::Relaxed);
        result
    })
}
