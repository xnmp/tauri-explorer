//! Ordered native move sessions.
//!
//! Only the inspection and the effect are move-specific: `copy_session::run`
//! owns ordering, conflict pauses, cancellation and the completed prefix, so a
//! move session cannot drift into a weaker retention contract than a copy.
//!
//! A move removes the source, so the session must never begin an effect it
//! has not first admitted through the path-overlap coordinator.
use super::{
    admission,
    copy_session::{inspect, Control, Inspecting, Inspection, Removed, Resolution, Work},
    file_ops, move_execution,
    move_plan::MovePlan,
    mutation::FileMutationReceipt,
    WorkerCompletion,
};
use crate::{error::AppError, files, progress::ProgressTracker};
use std::{fs, sync::Arc};

#[derive(Clone)]
pub struct MoveWork {
    /// Progress travels on the request channel, so this session emits no
    /// global job events; `job_id` only labels the tracker's cancel reason.
    pub job_id: u64,
    /// The same admission seam `move_execution::execute` and the native
    /// history move adapter use (#881 follow-up, lesson 680). Trivial on
    /// non-Linux hosts, exactly like every other admitted mutation command.
    pub runtime: admission::Runtime,
}

impl Work for MoveWork {
    async fn inspect(
        &self,
        source: String,
        destination: String,
        remaining: usize,
    ) -> Result<Inspection, AppError> {
        files::run_blocking(move || inspect(&MOVE, source, destination, remaining)).await
    }

    async fn apply(
        &self,
        inspection: Inspection,
        resolution: Resolution,
        control: Arc<Control>,
        progress: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
    ) -> WorkerCompletion<FileMutationReceipt> {
        let (source, destination) = match inspection.native() {
            Ok(native) => native,
            Err(error) => {
                return WorkerCompletion {
                    result: Err(error),
                    warning: None,
                }
            }
        };
        let (source, destination) = (source.as_ref(), destination.as_ref());
        let name = match source.file_name() {
            Some(name) => name,
            None => {
                return WorkerCompletion {
                    result: Err(AppError::InvalidPath("Move source has no name".into())),
                    warning: None,
                }
            }
        };
        let mut target = destination.join(name);
        // Relocating an entry to the directory it already occupies is a
        // success that touches nothing. Reporting it as a conflict or an
        // overwrite would let a same-directory paste destroy the entry.
        if source == target {
            let mut receipt = present(FileMutationReceipt::committed(&target), &inspection);
            receipt.unchanged = true;
            return WorkerCompletion {
                result: Ok(receipt),
                warning: None,
            };
        }

        if resolution == Resolution::KeepBoth {
            let (folder, taken) = (destination.to_path_buf(), source.to_path_buf());
            let free = files::run_blocking(move || {
                let name = taken.file_name().expect("checked above");
                Ok(file_ops::generate_copy_name(
                    &folder,
                    name,
                    fs::symlink_metadata(&taken)?.is_dir(),
                ))
            });
            target = match free.await {
                Ok(target) => target,
                Err(error) => {
                    return WorkerCompletion {
                        result: Err(error),
                        warning: None,
                    }
                }
            };
        }
        let displace = match resolution {
            Resolution::Replace(displace) => Some(displace),
            Resolution::Free | Resolution::KeepBoth => None,
        };

        let tracker = ProgressTracker::new(
            None,
            "move-progress",
            "Move cancelled",
            self.job_id,
            inspection.bytes,
            Some(control.cancelled.cancellation_flag()),
        )
        .report_to(progress.as_ref());
        if let Err(error) = tracker.check_cancelled() {
            return WorkerCompletion {
                result: Err(error),
                warning: None,
            };
        }

        // Admit the resolved source/target through the same seam the native
        // history move adapter uses (`admission::admitted_execute` plus the
        // shared `move_execution` worker), so a session item can never run
        // while an overlapping operation holds either path (lesson 680;
        // ADR 0024 level 3).
        let plan = match MovePlan::new(inspection.source.clone(), inspection.destination.clone()) {
            Ok(plan) => plan.into_target(target, displace),
            Err(error) => {
                return WorkerCompletion {
                    result: Err(error),
                    warning: None,
                }
            }
        };
        let job_id = self.job_id;
        let bytes = inspection.bytes;
        let outcome = admission::admitted_execute(plan, &self.runtime, move |plan, owner| {
            move_execution::execute_owned_checked(plan, owner, move || {
                ProgressTracker::new(
                    None,
                    "move-progress",
                    "Move cancelled",
                    job_id,
                    bytes,
                    Some(control.cancelled.cancellation_flag()),
                )
                .check_cancelled()
            })
        })
        .await;
        map_completion(outcome.completion, &inspection)
    }

    async fn merged(&self, source: String) -> Option<Result<Removed, AppError>> {
        let folder = match crate::wire_path::decode(&source) {
            Ok(folder) => folder.into_owned(),
            Err(error) => return Some(Err(error)),
        };
        let listed = folder.clone();
        let empty = files::run_blocking(move || Ok(fs::read_dir(listed)?.next().is_none())).await;
        match empty {
            Ok(true) => {}
            // Something was skipped, failed or arrived: the folder stays.
            Ok(false) => return None,
            Err(error) => return Some(Err(error)),
        }
        // Through the trash, so that Undo has a folder to move back into. With
        // no trash the empty folder stays.
        Some(files::trash::trash_admitted(folder, &self.runtime).await)
    }
}

const MOVE: Inspecting = Inspecting {
    verb: "Move",
    #[cfg(target_os = "linux")]
    observes: false,
};

/// A destination that committed while its source removal did not finish is
/// not a success: the entry may still exist at both names, and an inverse
/// derived from it could destroy whichever copy is the real one. The session
/// records it as uncertain, which stops the run, keeps the cut clipboard and
/// offers no Undo. Also restores the pane's requested display spelling.
fn map_completion(
    mut completion: WorkerCompletion<FileMutationReceipt>,
    inspection: &Inspection,
) -> WorkerCompletion<FileMutationReceipt> {
    completion.result = completion.result.and_then(|receipt| {
        if let Some(recovery) = &receipt.recovery {
            return Err(AppError::MutationUncertain(recovery.message()));
        }
        Ok(present(receipt, inspection))
    });
    completion
}

/// Physical paths remain the recovery authority. Preserve the pane's spelling
/// only while its alias still names the inspected destination directory.
fn present(mut receipt: FileMutationReceipt, inspection: &Inspection) -> FileMutationReceipt {
    inspection.present(&mut receipt);
    receipt
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/move_session.rs"]
mod tests;
