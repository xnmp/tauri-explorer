//! Filesystem inspection and copy execution for the ordered session.
use super::{Conflict, Control, Inspection, Work};
use crate::{
    error::AppError,
    files::{self, file_ops, mutation::FileMutationReceipt, WorkerCompletion},
    progress::ProgressTracker,
};
use std::{fs, sync::Arc};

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
        files::run_blocking(move || inspect(source, destination, remaining)).await
    }

    async fn apply(
        &self,
        inspection: Inspection,
        overwrite: bool,
        control: Arc<Control>,
        progress: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
    ) -> WorkerCompletion<FileMutationReceipt> {
        files::run_blocking_context(
            CopyWork {
                native: self.clone(),
                inspection,
                overwrite,
                control,
                progress,
            },
            CopyWork::execute,
        )
        .await
    }
}

fn inspect(source: String, destination: String, remaining: usize) -> Result<Inspection, AppError> {
    let path = crate::wire_path::decode(&source)?;
    let name = path
        .file_name()
        .ok_or_else(|| AppError::InvalidPath("Copy source has no name".into()))?;
    // Resolve aliases per child. The following worker uses these exact physical
    // spellings even if a user retargets a symlink while answering a prompt.
    let source_parent = fs::canonicalize(
        path.parent()
            .ok_or_else(|| AppError::InvalidPath("Copy source has no parent".into()))?,
    )?;
    let physical_source = source_parent.join(name);
    let presentation = destination;
    let destination = fs::canonicalize(crate::wire_path::decode(&presentation)?)?;
    if !destination.is_dir() {
        return Err(AppError::InvalidPath(
            "Copy destination is not a directory".into(),
        ));
    }
    let source_meta = fs::symlink_metadata(&physical_source)?;
    let target = destination.join(name);
    let target_meta = match fs::symlink_metadata(&target) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    #[cfg(target_os = "linux")]
    let observation = Some(files::mutation::CopyObservation {
        source: files::file_identity::version_from_metadata(&source_meta)?,
        parent: files::file_identity::of_file(
            &files::native_directory::Directory::open(&destination)?.file,
        )?,
        target: target_meta
            .as_ref()
            .map(files::file_identity::version_from_metadata)
            .transpose()?,
    });
    let conflict = if source_parent == destination {
        None
    } else {
        target_meta.as_ref().map(|meta| {
            let original = files::metadata_to_entry_with_git_repo_probe(&target, meta, false);
            let source_entry =
                files::metadata_to_entry_with_git_repo_probe(&physical_source, &source_meta, false);
            Conflict {
                file_name: crate::wire_path::lossy(&crate::wire_path::encode(name)).into_owned(),
                source_path: source.clone(),
                remaining,
                source_size: source_entry.size,
                source_modified: source_entry.modified,
                dest_size: original.size,
                dest_modified: original.modified,
            }
        })
    };
    Ok(Inspection {
        source: crate::wire_path::encode_path(&physical_source).into_owned(),
        destination: crate::wire_path::encode_path(&destination).into_owned(),
        presentation,
        conflict,
        // A folder's total is its tree's bytes, counted as the copy counts
        // them, so its progress moves while it copies instead of jumping from
        // 0 to 100 when it completes (#2086, #2106).
        bytes: if source_meta.is_dir() {
            let (mut files, mut bytes) = (0, 0);
            file_ops::estimate_path_size(&physical_source, &mut files, &mut bytes);
            bytes
        } else {
            source_meta.len()
        },
        #[cfg(target_os = "linux")]
        observation,
    })
}

struct CopyWork {
    native: NativeWork,
    inspection: Inspection,
    overwrite: bool,
    control: Arc<Control>,
    progress: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
}
impl CopyWork {
    fn execute(&mut self) -> Result<FileMutationReceipt, AppError> {
        let mut tracker = ProgressTracker::new(
            None,
            "copy-progress",
            "Copy cancelled",
            self.native.job_id,
            self.inspection.bytes,
            Some(self.control.cancelled.cancellation_flag()),
        )
        .report_to(self.progress.as_ref());
        let (source, destination) = self.inspection.native()?;
        let (source, destination) = (source.as_ref(), destination.as_ref());
        #[cfg(target_os = "linux")]
        let result = {
            file_ops::copy_entry_tracked(
                source,
                destination,
                Some(self.overwrite),
                &mut tracker,
                self.inspection.observation.as_ref(),
                |source, _, target, tracker| {
                    self.native.runtime.copy_overwriting(
                        source,
                        target,
                        self.inspection.observation.as_ref(),
                        tracker,
                    )
                },
            )
        };
        #[cfg(not(target_os = "linux"))]
        let result = file_ops::copy_entry_tracked(
            source,
            destination,
            Some(self.overwrite),
            &mut tracker,
            None,
            file_ops::copy_entry_overwriting,
        );
        result.map(|mut receipt| {
            // Preserve pane aliases only while they still name the inspected
            // directory. Native inverse keys remain physical on publication.
            self.inspection.present(&mut receipt);
            receipt
        })
    }
}
