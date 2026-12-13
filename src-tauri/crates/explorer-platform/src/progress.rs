//! Shared byte-level progress + cooperative cancellation for streaming file work.
//!
//! Long-running filesystem operations (zip compress/extract, large copies)
//! stream their data in chunks. Each chunk advances a [`ProgressTracker`],
//! which emits a throttled progress event through the shell's
//! [`ProgressSink`] and checks a cancellation flag so the operation can be
//! aborted mid-file. Extracted so archive and copy paths share one
//! implementation instead of duplicating the pattern.

use crate::error::AppError;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Minimum spacing between progress emits, so a fast operation on many small
/// chunks doesn't flood the event loop.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// Payload of byte-progress events (`zip-progress`, `unzip-progress`,
/// `copy-progress`). Shape is stable across all three so the frontend can
/// share one `ZipProgressEvent` type.
#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ByteProgress {
    pub job_id: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current_file: String,
}

/// Where a tracker's global progress events go: the shell's event bus (the
/// Tauri app emits them to every window). Called on the worker thread, at most
/// once per [`PROGRESS_EMIT_INTERVAL`].
pub trait ProgressSink: Sync {
    fn emit(&self, event: &'static str, progress: ByteProgress);
}

/// Byte-level progress + cancellation, threaded through a streaming file walk.
///
/// `event` is the event name to emit; `cancel_msg` is the error returned when
/// the job is cancelled. When `app` is `None` (unit tests, or an internal copy
/// with no UI job) no events are emitted; when `cancelled` is `None` the job
/// can never be cancelled.
pub struct ProgressTracker<'a> {
    app: Option<&'a dyn ProgressSink>,
    event: &'static str,
    cancel_msg: &'static str,
    job_id: u64,
    bytes_done: u64,
    bytes_total: u64,
    cancelled: Option<&'a AtomicBool>,
    last_emit: Instant,
    reporter: Option<&'a (dyn Fn(ByteProgress) + Send + Sync)>,
    late_total: Option<&'a AtomicU64>,
}

impl<'a> ProgressTracker<'a> {
    pub fn new(
        app: Option<&'a dyn ProgressSink>,
        event: &'static str,
        cancel_msg: &'static str,
        job_id: u64,
        bytes_total: u64,
        cancelled: Option<&'a AtomicBool>,
    ) -> Self {
        Self {
            app,
            event,
            cancel_msg,
            job_id,
            bytes_done: 0,
            bytes_total,
            cancelled,
            // Backdated so the very first chunk emits immediately.
            last_emit: Instant::now() - PROGRESS_EMIT_INTERVAL,
            reporter: None,
            late_total: None,
        }
    }

    /// A request-owned channel can carry progress without global job IDs.
    pub fn report_to(mut self, reporter: &'a (dyn Fn(ByteProgress) + Send + Sync)) -> Self {
        self.app = None;
        self.reporter = Some(reporter);
        self
    }

    /// A total that is still being counted while the work runs (#2160): 0
    /// until known, then stored once. Emits report it once it arrives, so the
    /// reported total goes from unknown (0) to known and never changes again.
    pub fn total_from(mut self, total: &'a AtomicU64) -> Self {
        self.late_total = Some(total);
        self
    }

    /// Return an error if the job has been cancelled. Cheap enough to call
    /// before every chunk.
    pub fn check_cancelled(&self) -> Result<(), AppError> {
        if self
            .cancelled
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err(AppError::Other(self.cancel_msg.into()));
        }
        Ok(())
    }

    /// Record `n` more bytes processed; throttled progress emit + cancel check.
    pub fn advance(&mut self, n: u64, current_file: &Path) -> Result<(), AppError> {
        self.bytes_done += n;
        self.check_cancelled()?;
        if (self.app.is_some() || self.reporter.is_some())
            && self.last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL
        {
            self.last_emit = Instant::now();
            let progress = ByteProgress {
                job_id: self.job_id,
                bytes_done: self.bytes_done,
                bytes_total: self
                    .late_total
                    .map_or(self.bytes_total, |total| total.load(Ordering::Relaxed)),
                // Display text for the progress toast, not a path identity (#1592).
                current_file: crate::wire_path::lossy(&crate::wire_path::encode_path(current_file))
                    .into_owned(),
            };
            if let Some(reporter) = self.reporter {
                reporter(progress);
            } else if let Some(app) = self.app {
                app.emit(self.event, progress);
            }
        }
        Ok(())
    }
}
