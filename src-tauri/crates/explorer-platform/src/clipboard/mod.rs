//! OS clipboard service. The app's `clipboard_*` Tauri commands are thin
//! wrappers over the functions here, including the report attachments built
//! from the clipboard (`report.rs`, #2070).
//!
//! - File lists (Copy/Cut/Paste/rename) go through one process-wide ordered
//!   worker that owns a `FileClipboardCoordinator` (`coordinator.rs`, #835,
//!   #871). Commands enqueue before awaiting, so a cancelled renderer request
//!   cannot cancel or overtake an accepted OS write.
//! - Text and images are stateless reads (`content.rs`), run off the worker.
//!
//! Platform code sits behind `backend::ClipboardBackend` (file lists) and
//! `backend::ClipboardReader` (text/images), selected once per process:
//! - Linux/freedesktop (`linux/`): on Wayland, a held `wl-copy --foreground`
//!   child owns each file write and `wl-paste` reads; on X11, `clipboard-rs`
//!   owns multi-target file writes with a Cut ownership token, `xclip` reads,
//!   and `x11rb` identifies the selection owner.
//! - macOS (`macos.rs`): `NSPasteboard` file writes with a private token
//!   type, `clipboard-rs` file reads, `pbpaste` and `osascript`.
//! - Windows (`windows.rs`): native `CF_HDROP` file lists with the clipboard
//!   sequence number and a private token format; PowerShell text/image reads.
//!
//! Cut needs proof that our write still owns the OS clipboard (#835, #877).
//! Windows and macOS prove it with a change counter (`change_counter.rs`).
//! Whenever a backend cannot prove it, Cut fails closed.

mod backend;
#[cfg(any(windows, target_os = "macos", test))]
mod change_counter;
mod content;
mod coordinator;
// The in-memory OS clipboard, for this crate's tests and (through
// `test-support`) other crates' tests (#2046).
#[cfg(any(test, feature = "test-support"))]
pub mod fake_backend;
// Public for the app's listing round-trip test (#1592).
#[cfg(any(all(not(windows), not(target_os = "macos")), test))]
pub mod file_uri;
#[cfg(all(not(windows), not(target_os = "macos")))]
mod linux;
/// The in-process Wayland data-control compositor on a socket, for other
/// crates' clipboard tests (#2046; `linux/test_compositor.rs`).
#[cfg(all(
    not(windows),
    not(target_os = "macos"),
    any(test, feature = "test-support")
))]
pub use linux::test_compositor::serve_on_socket as serve_wayland_test_compositor;
#[cfg(any(target_os = "macos", test))]
mod macos;
pub mod report;
#[cfg(windows)]
mod windows;

/// Dispatch the private Wayland clipboard owner mode (#927) before
/// initializing the application.
pub fn run_owner_mode() -> Option<i32> {
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        linux::owner_mode()
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        None
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

use crate::error::AppError;
use backend::ClipboardBackend;
pub use backend::{ClipboardOperation, ClipboardReader};
pub use content::read_report_image;
use coordinator::FileClipboardCoordinator;
pub use coordinator::FileClipboardSnapshot;
pub use report::{clipboard_has_report_attachment, clipboard_read_report_attachment};
use std::sync::mpsc;
use tokio::sync::oneshot;

/// This process's stateless text/image reader (no worker).
pub fn reader() -> Box<dyn ClipboardReader> {
    platform::reader()
}

pub async fn clipboard_read_text() -> Result<String, AppError> {
    tokio::task::spawn_blocking(|| platform::reader().read_text())
        .await
        .map_err(|error| AppError::Other(format!("Clipboard task failed: {error}")))?
}

/// Check if the clipboard contains image data.
pub async fn clipboard_has_image() -> Result<bool, AppError> {
    tokio::task::spawn_blocking(|| platform::reader().has_image_result())
        .await
        .map_err(|error| AppError::Other(format!("Clipboard task failed: {error}")))?
}

/// Paste clipboard image data to a file in the given directory.
/// Returns the path of the created file, or an error.
pub async fn clipboard_paste_image(directory: String) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || {
        content::paste_image(
            platform::reader().as_ref(),
            &directory,
            chrono::Local::now(),
        )
    })
    .await?
}

enum FileClipboardJob {
    Publish {
        entries: Vec<serde_json::Value>,
        operation: String,
        reply: oneshot::Sender<Result<FileClipboardSnapshot, AppError>>,
        notify: Box<dyn FnOnce(u64) + Send>,
    },
    Snapshot {
        reply: oneshot::Sender<Result<FileClipboardSnapshot, AppError>>,
    },
    Clear {
        revision: u64,
        reply: oneshot::Sender<Result<bool, AppError>>,
    },
    Rekey {
        revision: u64,
        old_path: String,
        entry: serde_json::Value,
        reply: oneshot::Sender<Result<Option<FileClipboardSnapshot>, AppError>>,
    },
    ClaimCut {
        revision: u64,
        reply: oneshot::Sender<Result<bool, AppError>>,
    },
    ReleaseCut {
        revision: u64,
        reply: oneshot::Sender<bool>,
    },
}

impl FileClipboardJob {
    fn kind(&self) -> &'static str {
        match self {
            Self::Publish { .. } => "publish",
            Self::Snapshot { .. } => "snapshot",
            Self::Clear { .. } => "clear",
            Self::Rekey { .. } => "rekey",
            Self::ClaimCut { .. } => "claim-cut",
            Self::ReleaseCut { .. } => "release-cut",
        }
    }

    /// Apply the job. A dropped reply (a cancelled renderer request) does not
    /// undo it: the job was accepted when it was queued.
    fn run(self, coordinator: &mut FileClipboardCoordinator) {
        match self {
            Self::Publish {
                entries,
                operation,
                reply,
                notify,
            } => {
                let result = publish_selection(coordinator, entries, &operation);
                if let Ok(snapshot) = &result {
                    // Publication belongs to accepted native work, not its
                    // renderer: closing that window must not strand peers.
                    notify(snapshot.revision);
                }
                let _ = reply.send(result);
            }
            Self::Snapshot { reply } => {
                let _ = reply.send(coordinator.snapshot());
            }
            Self::Clear { revision, reply } => {
                let _ = reply.send(coordinator.clear(revision));
            }
            Self::Rekey {
                revision,
                old_path,
                entry,
                reply,
            } => {
                let _ = reply.send(coordinator.rekey(revision, &old_path, entry));
            }
            Self::ClaimCut { revision, reply } => {
                let _ = reply.send(coordinator.claim_cut(revision));
            }
            Self::ReleaseCut { revision, reply } => {
                let _ = reply.send(coordinator.release_cut(revision));
            }
        }
    }
}

fn publish_selection(
    coordinator: &mut FileClipboardCoordinator,
    entries: Vec<serde_json::Value>,
    operation: &str,
) -> Result<FileClipboardSnapshot, AppError> {
    #[cfg(feature = "e2e-hooks")]
    if let Some(gate) = publish_gate(&entries) {
        std::fs::write(gate.with_extension("started"), b"")?;
        let started = std::time::Instant::now();
        while gate.exists() {
            if started.elapsed() > std::time::Duration::from_secs(30) {
                return Err(AppError::Other(
                    "Clipboard test write gate timed out".into(),
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    coordinator.publish(entries, operation)
}

/// Hook builds only: a fixture can hold a native write without replacing the
/// platform clipboard. Hidden sidecars are explicit opt-in and bounded above.
#[cfg(feature = "e2e-hooks")]
fn publish_gate(entries: &[serde_json::Value]) -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(entries.first()?.get("path")?.as_str()?);
    let name = path.file_name()?.to_str()?;
    let gate = path.with_file_name(format!(".{name}.clipboard-hold"));
    gate.exists().then_some(gate)
}

/// Start a worker that applies jobs in submission order. The backend is
/// created on the worker thread, which then owns its native state.
fn spawn_worker(
    make_backend: impl FnOnce() -> Box<dyn ClipboardBackend> + Send + 'static,
) -> mpsc::Sender<FileClipboardJob> {
    let (sender, receiver) = mpsc::channel::<FileClipboardJob>();
    std::thread::Builder::new()
        .name("file-clipboard".into())
        .spawn(move || {
            let mut coordinator = FileClipboardCoordinator::new(make_backend());
            // Queue wait is the gap from the job's `queued` line to its
            // `started` line; Paste waits behind every earlier job (#912).
            while let Ok(job) = receiver.recv() {
                let kind = job.kind();
                let started = std::time::Instant::now();
                log::debug!("file clipboard job={kind} started");
                job.run(&mut coordinator);
                log::debug!(
                    "file clipboard job={kind} finished elapsed={:?}",
                    started.elapsed()
                );
            }
        })
        .expect("clipboard worker must start");
    sender
}

/// One ordered file-clipboard worker (Copy, Cut, Paste and rename). The free
/// `clipboard_*` functions use the process-wide one over this OS's clipboard;
/// a test starts its own over `fake_backend::FakeOs` (`test-support`).
/// Every method queues its job before its first await, so a cancelled caller
/// cannot cancel or overtake an accepted job.
#[derive(Clone)]
pub struct FileClipboard {
    queue: mpsc::Sender<FileClipboardJob>,
}

impl FileClipboard {
    fn spawn(make_backend: impl FnOnce() -> Box<dyn ClipboardBackend> + Send + 'static) -> Self {
        Self {
            queue: spawn_worker(make_backend),
        }
    }

    /// The process-wide worker over this OS's clipboard, started on first use.
    pub fn process() -> &'static Self {
        static PROCESS: std::sync::OnceLock<FileClipboard> = std::sync::OnceLock::new();
        PROCESS.get_or_init(|| Self::spawn(platform::backend))
    }

    /// Publish a file selection. `notify` runs on the worker with the
    /// accepted revision, even when the caller has gone.
    pub async fn publish(
        &self,
        entries: Vec<serde_json::Value>,
        operation: String,
        notify: impl FnOnce(u64) + Send + 'static,
    ) -> Result<FileClipboardSnapshot, AppError> {
        #[cfg(feature = "e2e-hooks")]
        if let Some(gate) = publish_gate(&entries) {
            std::fs::write(gate.with_extension("queued"), b"")?;
        }
        request(&self.queue, |reply| FileClipboardJob::Publish {
            entries,
            operation,
            reply,
            notify: Box::new(notify),
        })
        .await?
    }

    pub async fn snapshot(&self) -> Result<FileClipboardSnapshot, AppError> {
        request(&self.queue, |reply| FileClipboardJob::Snapshot { reply }).await?
    }

    pub async fn compare_and_clear(&self, revision: u64) -> Result<bool, AppError> {
        request(&self.queue, |reply| FileClipboardJob::Clear {
            revision,
            reply,
        })
        .await?
    }

    pub async fn rekey(
        &self,
        revision: u64,
        old_path: String,
        entry: serde_json::Value,
    ) -> Result<Option<FileClipboardSnapshot>, AppError> {
        request(&self.queue, |reply| FileClipboardJob::Rekey {
            revision,
            old_path,
            entry,
            reply,
        })
        .await?
    }

    /// Claim the Cut at `revision` so exactly one paste moves it. A complete
    /// move then clears it with [`Self::compare_and_clear`]; an unfinished one
    /// returns it with [`Self::release_cut`].
    pub async fn claim_cut(&self, revision: u64) -> Result<bool, AppError> {
        request(&self.queue, |reply| FileClipboardJob::ClaimCut {
            revision,
            reply,
        })
        .await?
    }

    pub async fn release_cut(&self, revision: u64) -> Result<bool, AppError> {
        request(&self.queue, |reply| FileClipboardJob::ReleaseCut {
            revision,
            reply,
        })
        .await
    }
}

/// Queue a job, then wait for its reply. Queueing happens before the first
/// await, so the job runs even if the caller is cancelled.
async fn request<T>(
    queue: &mpsc::Sender<FileClipboardJob>,
    job: impl FnOnce(oneshot::Sender<T>) -> FileClipboardJob,
) -> Result<T, AppError> {
    let (reply, received) = oneshot::channel();
    let job = job(reply);
    log::debug!("file clipboard job={} queued", job.kind());
    queue
        .send(job)
        .map_err(|_| AppError::WorkerFailed("Clipboard worker exited".into()))?;
    received
        .await
        .map_err(|_| AppError::WorkerFailed("Clipboard worker exited".into()))
}

/// Publish a file selection on the process-wide worker. `notify` runs on the
/// worker with the accepted revision, even when the caller has gone (the app
/// emits `app://clipboard-sync` so every window refreshes).
pub async fn clipboard_publish(
    entries: Vec<serde_json::Value>,
    operation: String,
    notify: impl FnOnce(u64) + Send + 'static,
) -> Result<FileClipboardSnapshot, AppError> {
    FileClipboard::process()
        .publish(entries, operation, notify)
        .await
}

pub async fn clipboard_snapshot() -> Result<FileClipboardSnapshot, AppError> {
    FileClipboard::process().snapshot().await
}

/// Whether the file clipboard can be read without the user noticing, so an
/// app may look at it unasked. macOS may ask permission for a read that no
/// paste asked for; some Wayland sessions move the focus.
pub async fn clipboard_reads_silently() -> bool {
    #[cfg(target_os = "macos")]
    {
        false
    }
    #[cfg(windows)]
    {
        true
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        // The session does not change while the app runs.
        static SILENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        tokio::task::spawn_blocking(|| *SILENT.get_or_init(platform::reads_silently))
            .await
            .unwrap_or(false)
    }
}

pub async fn clipboard_compare_and_clear(revision: u64) -> Result<bool, AppError> {
    FileClipboard::process().compare_and_clear(revision).await
}

pub async fn clipboard_rekey(
    revision: u64,
    old_path: String,
    entry: serde_json::Value,
) -> Result<Option<FileClipboardSnapshot>, AppError> {
    FileClipboard::process()
        .rekey(revision, old_path, entry)
        .await
}

/// Claim the Cut at `revision` so exactly one paste moves it. A complete move
/// then clears it with `clipboard_compare_and_clear`; an unfinished one
/// returns it with `clipboard_release_cut`.
pub async fn clipboard_claim_cut(revision: u64) -> Result<bool, AppError> {
    FileClipboard::process().claim_cut(revision).await
}

pub async fn clipboard_release_cut(revision: u64) -> Result<bool, AppError> {
    FileClipboard::process().release_cut(revision).await
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use crate::clipboard::backend::ClipboardOperation;
    use crate::clipboard::fake_backend::{Capabilities, FakeOs};
    use serde_json::json;

    fn worker(capabilities: Capabilities) -> (FakeOs, mpsc::Sender<FileClipboardJob>) {
        let os = FakeOs::default();
        let handle = os.clone();
        let queue = spawn_worker(move || handle.backend(capabilities));
        (os, queue)
    }

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("test runtime")
            .block_on(future)
    }

    fn publish_job(
        path: &str,
        operation: &str,
    ) -> impl FnOnce(oneshot::Sender<Result<FileClipboardSnapshot, AppError>>) -> FileClipboardJob
    {
        let entries = vec![json!({ "name": path, "path": path })];
        let operation = operation.to_string();
        move |reply| FileClipboardJob::Publish {
            entries,
            operation,
            reply,
            notify: Box::new(|_| {}),
        }
    }

    #[test]
    fn an_accepted_job_completes_after_its_caller_is_cancelled() {
        let (os, queue) = worker(Capabilities::COPY_ONLY);
        // Poll the command's request once, then drop it: the renderer
        // cancelled while the job was already queued.
        block_on(async {
            tokio::select! {
                biased;
                // The worker may win the race and reply within that poll.
                _ = request(&queue, publish_job("/tmp/survives.txt", "copy")) => {}
                _ = std::future::ready(()) => {}
            }
        });

        let observed = block_on(request(&queue, |reply| FileClipboardJob::Snapshot {
            reply,
        }))
        .unwrap();
        let observed = observed.unwrap();
        assert_eq!(observed.paths, vec!["/tmp/survives.txt"]);
        assert_eq!(observed.operation, Some(ClipboardOperation::Copy));
        assert_eq!(os.paths(), vec!["/tmp/survives.txt"]);
    }

    #[test]
    fn jobs_apply_in_submission_order_across_callers() {
        let (os, queue) = worker(Capabilities::OWNED);
        // Two windows publish without waiting; the later request wins.
        let (first, first_reply) = oneshot::channel();
        let (second, second_reply) = oneshot::channel();
        queue
            .send(publish_job("/tmp/a.txt", "copy")(first))
            .unwrap();
        queue
            .send(publish_job("/tmp/b.txt", "cut")(second))
            .unwrap();
        first_reply.blocking_recv().unwrap().unwrap();
        let cut = second_reply.blocking_recv().unwrap().unwrap();
        assert_eq!(os.paths(), vec!["/tmp/b.txt"]);

        // Two windows paste the same Cut: exactly one claim succeeds.
        let claims = [0, 1].map(|_| {
            let (reply, received) = oneshot::channel();
            queue
                .send(FileClipboardJob::ClaimCut {
                    revision: cut.revision,
                    reply,
                })
                .unwrap();
            received
        });
        let won: Vec<bool> = claims
            .into_iter()
            .map(|claim| claim.blocking_recv().unwrap().unwrap())
            .collect();
        assert_eq!(won, vec![true, false]);

        let released = block_on(request(&queue, |reply| FileClipboardJob::ReleaseCut {
            revision: cut.revision,
            reply,
        }))
        .unwrap();
        assert!(released);

        // A finished move consumes the Cut; it cannot be claimed again.
        let cleared = block_on(request(&queue, |reply| FileClipboardJob::Clear {
            revision: cut.revision,
            reply,
        }))
        .unwrap()
        .unwrap();
        assert!(cleared);
        let reclaimed = block_on(request(&queue, |reply| FileClipboardJob::ClaimCut {
            revision: cut.revision,
            reply,
        }))
        .unwrap()
        .unwrap();
        assert!(!reclaimed);
    }

    /// The public handle a shell's tests use (#2046): a production worker over
    /// the fake OS clipboard, read through the snapshot accessors.
    #[test]
    fn a_fake_os_worker_serves_the_public_handle() {
        let os = FakeOs::default();
        let clipboard = os.file_clipboard(Capabilities::OWNED);
        let entries = vec![json!({ "name": "a.txt", "path": "/tmp/a.txt" })];
        let notified = std::sync::Arc::new(std::sync::Mutex::new(None));
        let seen = notified.clone();
        let cut = block_on(
            clipboard.publish(entries.clone(), "cut".into(), move |revision| {
                *seen.lock().unwrap() = Some(revision);
            }),
        )
        .unwrap();
        assert_eq!(cut.paths(), ["/tmp/a.txt"]);
        assert_eq!(cut.entries(), Some(entries.as_slice()));
        assert_eq!(cut.operation(), Some(ClipboardOperation::Cut));
        assert_eq!(cut.mirror_error(), None);
        assert_eq!(*notified.lock().unwrap(), Some(cut.revision()));
        assert_eq!(os.paths(), vec!["/tmp/a.txt"]);

        // Another program replaces the clipboard: a new revision, no app
        // selection, and the old Cut can no longer be claimed.
        os.external_copy(&["/tmp/b.txt"]);
        let external = block_on(clipboard.snapshot()).unwrap();
        assert_ne!(external.revision(), cut.revision());
        assert_eq!(external.paths(), ["/tmp/b.txt"]);
        assert_eq!(external.entries(), None);
        assert_eq!(external.operation(), None);
        assert!(!block_on(clipboard.claim_cut(cut.revision())).unwrap());

        // Separate fakes are separate clipboards.
        let other = FakeOs::default().file_clipboard(Capabilities::COPY_ONLY);
        assert!(block_on(other.snapshot()).unwrap().paths().is_empty());
    }

    #[test]
    fn a_failed_copy_mirror_is_reported_through_its_accessor() {
        let os = FakeOs::default();
        let clipboard = os.file_clipboard(Capabilities::COPY_ONLY);
        os.fail_writes(true);
        let copy = block_on(clipboard.publish(
            vec![json!({ "name": "a.txt", "path": "/tmp/a.txt" })],
            "copy".into(),
            |_| {},
        ))
        .unwrap();
        assert_eq!(copy.operation(), Some(ClipboardOperation::Copy));
        assert!(copy.mirror_error().is_some_and(|error| !error.is_empty()));
    }

    #[test]
    fn a_stopped_worker_reports_failure_instead_of_hanging() {
        let (queue, receiver) = mpsc::channel::<FileClipboardJob>();
        drop(receiver);
        let error = block_on(request(&queue, |reply| FileClipboardJob::Snapshot {
            reply,
        }))
        .unwrap_err();
        assert!(matches!(error, AppError::WorkerFailed(_)), "{error}");
    }
}

#[cfg(test)]
#[path = "../../test_support/clipboard_order.rs"]
mod order_tests;
