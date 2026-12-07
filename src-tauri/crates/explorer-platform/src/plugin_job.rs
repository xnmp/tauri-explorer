//! Shared scaffolding for plugin background jobs (#278), for every shell
//! (#2036, #2044): the cancel/publish decision point, process-unique job ids,
//! output-target validation and staging, the timeout wrapper, and the
//! `{prefix}-complete` / `{prefix}-error` events the frontend plugins listen
//! for, published through the shell's [`PluginJobEvents`] sink, and the
//! traced image commit the built-in image producers publish with (#2076).
//! The Tauri app's `plugin_job` keeps only its event sink.

use crate::error::AppError;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);
static IMAGE_JOBS: LazyLock<ImageJobRegistry> = LazyLock::new(ImageJobRegistry::new);

#[derive(Clone)]
pub struct JobControl {
    state: Arc<Mutex<JobState>>,
}

enum JobState {
    Active,
    Cancelled,
    Committed,
}

impl Default for JobControl {
    fn default() -> Self {
        Self::new()
    }
}

impl JobControl {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(JobState::Active)),
        }
    }

    pub fn cancel(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*state, JobState::Active) {
            *state = JobState::Cancelled;
            true
        } else {
            false
        }
    }

    pub fn has_published(&self) -> bool {
        matches!(
            *self.state.lock().unwrap_or_else(|e| e.into_inner()),
            JobState::Committed
        )
    }

    pub fn check(&self) -> Result<(), AppError> {
        if matches!(
            *self.state.lock().unwrap_or_else(|e| e.into_inner()),
            JobState::Cancelled
        ) {
            Err(AppError::Other("Plugin job cancelled".into()))
        } else {
            Ok(())
        }
    }

    /// Publication and cancellation share one decision point. Once a file is
    /// published, timeout cancellation cannot describe it as an unpublished job.
    pub fn publish<T>(&self, publish: impl FnOnce() -> Result<T, AppError>) -> Result<T, AppError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*state, JobState::Cancelled) {
            return Err(AppError::Other("Plugin job cancelled".into()));
        }
        let result = publish();
        if result.is_ok() {
            *state = JobState::Committed;
        }
        result
    }
}

/// Allocate a process-unique job id.
pub fn next_job_id() -> u64 {
    NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed)
}

/// Tracks in-flight built-in image jobs by job ID so shells can cancel them
/// through their [`JobControl`].
#[derive(Clone, Default)]
pub struct ImageJobRegistry {
    jobs: Arc<Mutex<HashMap<u64, JobControl>>>,
}

/// Panic-safe RAII registration for one in-flight image job. Dropping the guard
/// removes `job_id` from its [`ImageJobRegistry`].
pub struct ImageJobGuard {
    jobs: Arc<Mutex<HashMap<u64, JobControl>>>,
    job_id: u64,
}

impl Drop for ImageJobGuard {
    fn drop(&mut self) {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.job_id);
    }
}

impl ImageJobRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `job_id` so [`Self::cancel`] can signal `control` until the
    /// returned [`ImageJobGuard`] is dropped.
    pub fn register(&self, job_id: u64, control: JobControl) -> ImageJobGuard {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(job_id, control);
        ImageJobGuard {
            jobs: Arc::clone(&self.jobs),
            job_id,
        }
    }

    /// Request cancellation of `job_id`. Returns `true` when `job_id` was
    /// registered and active (transitioned to cancelled), or `false` when the
    /// ID is unknown, already cancelled, or already committed.
    pub fn cancel(&self, job_id: u64) -> bool {
        let control = self
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&job_id)
            .cloned();
        control.is_some_and(|control| control.cancel())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_empty(&self) -> bool {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn contains(&self, job_id: u64) -> bool {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&job_id)
    }
}

/// Register an in-flight built-in image job in the process-wide registry.
/// The returned [`ImageJobGuard`] unregisters `job_id` on drop.
pub fn register_image_job(job_id: u64, control: JobControl) -> ImageJobGuard {
    IMAGE_JOBS.register(job_id, control)
}

/// Cancel an in-flight built-in image job (`start_nano_banana_job` /
/// `start_upscale_job`) by job ID. Returns `true` if the job was active and
/// transitioned to cancelled, `false` if unknown or already terminal.
pub fn cancel_image_job(job_id: u64) -> bool {
    IMAGE_JOBS.cancel(job_id)
}

/// Generous upper bound for a single plugin job; external tools/APIs can be
/// slow but must never run forever.
pub const JOB_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);
const CANCEL_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Native acceptance shortens the timeout through the environment. Builds
/// without the `e2e-hooks` feature never read the variable at all.
#[cfg(feature = "e2e-hooks")]
fn job_timeout() -> std::time::Duration {
    job_timeout_with_override(
        std::env::var("TAURI_EXPLORER_E2E_PLUGIN_JOB_TIMEOUT_MS")
            .ok()
            .as_deref(),
    )
}

#[cfg(not(feature = "e2e-hooks"))]
fn job_timeout() -> std::time::Duration {
    JOB_TIMEOUT
}

#[cfg(feature = "e2e-hooks")]
fn job_timeout_with_override(override_ms: Option<&str>) -> std::time::Duration {
    override_ms
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .map_or(JOB_TIMEOUT, std::time::Duration::from_millis)
}

/// A bare filename that cannot escape its directory.
pub fn is_valid_output_filename(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

/// Validate the job's write target: `output_dir` must be an existing
/// directory and `output_filename` a bare, traversal-free name. Returns the
/// canonical output path. Resolving the directory once keeps a later symlink
/// retarget from redirecting either staging or publication.
pub fn validate_output_target(
    output_dir: &str,
    output_filename: &str,
) -> Result<PathBuf, AppError> {
    // Phase 1 of #1592: plugin jobs take native text; non-UTF-8 is refused.
    let output_dir = crate::wire_path::native_text(output_dir)?;
    let output_filename = crate::wire_path::native_text(output_filename)?;
    let (output_dir, output_filename) = (&*output_dir, &*output_filename);
    let output = PathBuf::from(output_dir);
    if !output.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "Output directory does not exist: {}",
            output_dir
        )));
    }
    // The output filename must stay inside output_dir — reject separators
    // and traversal outright rather than trusting the caller.
    if !is_valid_output_filename(output_filename) {
        return Err(AppError::InvalidPath(format!(
            "Invalid output filename: {}",
            output_filename
        )));
    }
    let output = std::fs::canonicalize(&output).map_err(|error| {
        AppError::InvalidPath(format!(
            "Failed to resolve output directory {output_dir}: {error}"
        ))
    })?;
    Ok(output.join(output_filename))
}

/// Publish a fully-written staging file only while this job still owns output.
/// The staging file is removed on cancellation or rename failure.
pub struct StagedOutput(tempfile::NamedTempFile);

impl StagedOutput {
    pub fn new(final_output: &std::path::Path) -> Result<Self, AppError> {
        let parent = final_output
            .parent()
            .ok_or_else(|| AppError::InvalidPath("Output has no parent".into()))?;
        tempfile::Builder::new()
            .prefix(".plugin-output-")
            .tempfile_in(parent)
            .map(Self)
            .map_err(|error| AppError::Other(format!("Failed to create staging output: {error}")))
    }

    pub fn file_mut(&mut self) -> &mut std::fs::File {
        self.0.as_file_mut()
    }
    #[cfg(test)]
    pub fn commit(
        self,
        final_output: &std::path::Path,
        control: &JobControl,
    ) -> Result<(), AppError> {
        control.publish(|| {
            self.0.persist(final_output).map(|_| ()).map_err(|error| {
                AppError::Other(format!("Failed to publish plugin output: {}", error.error))
            })
        })
    }
}

/// Publish a staged image output through its provenance trace run.
pub trait CommitTraced {
    fn commit_traced(
        self,
        run: &crate::installed_plugins::provenance::TraceRunHandle,
        target: &std::path::Path,
        control: &JobControl,
    ) -> Result<JobOutput, AppError>;
}

impl CommitTraced for StagedOutput {
    fn commit_traced(
        mut self,
        run: &crate::installed_plugins::provenance::TraceRunHandle,
        target: &std::path::Path,
        control: &JobControl,
    ) -> Result<JobOutput, AppError> {
        use std::io::{Seek, SeekFrom};
        self.file_mut().sync_all()?;
        self.file_mut().seek(SeekFrom::Start(0))?;
        crate::image_operation::execute_recorded(run, target, control, || {
            let bytes = crate::image_operation::bounded_bytes(self.file_mut())?;
            Ok(crate::image_operation::GeneratedImage {
                bytes,
                details: serde_json::Value::Null,
            })
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginJobCompleteEvent {
    #[serde(rename = "jobId")]
    pub job_id: u64,
    #[serde(rename = "outputPath")]
    pub output_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

pub struct JobOutput {
    pub path: String,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginJobErrorEvent {
    #[serde(rename = "jobId")]
    pub job_id: u64,
    pub error: String,
}

/// Where a plugin job's terminal events go: the shell's event bus.
pub trait PluginJobEvents {
    /// `trace:changed`: the job's provenance trace may have changed.
    fn trace_changed(&self);
    /// `{prefix}-complete` with the published output.
    fn complete(&self, event: &str, payload: PluginJobCompleteEvent);
    /// `{prefix}-error` with the failure message.
    fn error(&self, event: &str, payload: PluginJobErrorEvent);
}

/// Await `job` under [`JOB_TIMEOUT`], then emit `{prefix}-complete` with the
/// output path or `{prefix}-error` with the failure message.
pub async fn run_and_emit_detailed(
    events: &impl PluginJobEvents,
    event_prefix: &str,
    job_id: u64,
    control: JobControl,
    job: impl std::future::Future<Output = Result<JobOutput, AppError>>,
) {
    let result = run_with_timeout(event_prefix, control, job_timeout(), job).await;
    events.trace_changed();
    emit_result(events, event_prefix, job_id, result);
}

/// Like [`run_and_emit_detailed`], while holding `registration` for the
/// lifetime of `job`. The guard is dropped as soon as `job` settles (before
/// emitting the terminal event) and also drops on panic or future cancellation.
pub async fn run_registered_and_emit_detailed(
    events: &impl PluginJobEvents,
    event_prefix: &str,
    job_id: u64,
    control: JobControl,
    registration: ImageJobGuard,
    job: impl std::future::Future<Output = Result<JobOutput, AppError>>,
) {
    run_registered_with_timeout_and_emit(
        events,
        event_prefix,
        job_id,
        control,
        registration,
        job_timeout(),
        job,
    )
    .await;
}

async fn run_registered_with_timeout_and_emit(
    events: &impl PluginJobEvents,
    event_prefix: &str,
    job_id: u64,
    control: JobControl,
    registration: ImageJobGuard,
    timeout: std::time::Duration,
    job: impl std::future::Future<Output = Result<JobOutput, AppError>>,
) {
    let result = run_with_timeout(event_prefix, control, timeout, job).await;
    drop(registration);
    events.trace_changed();
    emit_result(events, event_prefix, job_id, result);
}

async fn run_with_timeout<T>(
    event_prefix: &str,
    control: JobControl,
    timeout: std::time::Duration,
    job: impl std::future::Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    tokio::pin!(job);
    match tokio::time::timeout(timeout, &mut job).await {
        Ok(result) => result,
        Err(_) => {
            let cancelled = control.cancel();
            // `spawn_blocking` work cannot be aborted once running. Signal its
            // cooperative owner and briefly drain it before publishing the
            // terminal timeout event. Any worker still alive after this bound
            // cannot publish because final output commit checks `control`.
            match tokio::time::timeout(CANCEL_DRAIN_TIMEOUT, &mut job).await {
                Ok(result) if !cancelled => result,
                _ => Err(AppError::Other(format!("{} job timed out", event_prefix))),
            }
        }
    }
}

fn emit_result(
    events: &impl PluginJobEvents,
    event_prefix: &str,
    job_id: u64,
    result: Result<JobOutput, AppError>,
) {
    match result {
        Ok(output) => {
            events.complete(
                &format!("{}-complete", event_prefix),
                PluginJobCompleteEvent {
                    job_id,
                    output_path: output.path,
                    warning: output.warning,
                },
            );
        }
        Err(e) => {
            events.error(
                &format!("{}-error", event_prefix),
                PluginJobErrorEvent {
                    job_id,
                    error: e.to_string(),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[cfg(feature = "e2e-hooks")]
    #[test]
    fn hook_builds_honour_a_positive_timeout_override() {
        assert_eq!(
            job_timeout_with_override(Some("100")),
            std::time::Duration::from_millis(100)
        );
    }

    #[cfg(not(feature = "e2e-hooks"))]
    #[test]
    fn builds_without_hooks_ignore_the_timeout_override() {
        // The variable is never read (it is absent from release binaries), so
        // the production timeout is fixed even when the override is set. No
        // other code in a build without the feature reads this variable, so
        // setting it cannot race a concurrently running test.
        const OVERRIDE: &str = "TAURI_EXPLORER_E2E_PLUGIN_JOB_TIMEOUT_MS";
        std::env::set_var(OVERRIDE, "100");
        let timeout = job_timeout();
        std::env::remove_var(OVERRIDE);
        assert_eq!(timeout, JOB_TIMEOUT);
        assert_ne!(timeout, std::time::Duration::from_millis(100));
    }

    #[cfg(feature = "e2e-hooks")]
    #[test]
    fn malformed_or_zero_e2e_timeout_overrides_keep_the_default() {
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("-5"),
            Some("ten"),
            Some("99999999999999999999999"),
        ] {
            assert_eq!(job_timeout_with_override(value), JOB_TIMEOUT, "{value:?}");
        }
    }

    #[test]
    fn cancellation_of_a_held_staging_file_removes_it_without_publication() {
        let dir = tempfile::tempdir().unwrap();
        let final_output = dir.path().join("result.png");
        let control = JobControl::new();
        let mut staging = StagedOutput::new(&final_output).unwrap();
        std::io::Write::write_all(staging.file_mut(), b"complete bytes").unwrap();

        assert!(
            !final_output.exists(),
            "staging became visible before commit"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(control.cancel());
        assert!(staging.commit(&final_output, &control).is_err());
        assert!(!final_output.exists(), "cancelled staging was published");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn cancellation_and_publication_have_one_serialized_winner() {
        for attempt in 0..64 {
            let dir = tempfile::tempdir().unwrap();
            let final_output = dir.path().join("result.png");
            let control = JobControl::new();
            let publish_control = control.clone();
            let publish_output = final_output.clone();
            let gate = Arc::new(std::sync::Barrier::new(2));
            let publish_gate = Arc::clone(&gate);
            let publisher = std::thread::spawn(move || {
                let mut staging = StagedOutput::new(&publish_output).unwrap();
                std::io::Write::write_all(staging.file_mut(), b"owned").unwrap();
                publish_gate.wait();
                staging.commit(&publish_output, &publish_control)
            });

            gate.wait();
            let cancelled = control.cancel();
            let published = publisher.join().unwrap().is_ok();
            assert_ne!(
                cancelled, published,
                "attempt {attempt} had no unique winner"
            );
            assert_eq!(final_output.exists(), published);
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                usize::from(published)
            );
        }
    }

    #[test]
    fn output_filename_cannot_traverse() {
        assert!(is_valid_output_filename("edited.png"));
        assert!(!is_valid_output_filename(""));
        assert!(!is_valid_output_filename("../escape.png"));
        assert!(!is_valid_output_filename("a/b.png"));
        assert!(!is_valid_output_filename("a\\b.png"));
        assert!(!is_valid_output_filename("."));
        assert!(!is_valid_output_filename(".."));
    }

    #[test]
    fn validate_output_target_joins_valid_names() {
        let dir = std::env::temp_dir();
        let joined = validate_output_target(dir.to_str().unwrap(), "out.png").unwrap();
        assert_eq!(joined, std::fs::canonicalize(&dir).unwrap().join("out.png"));
        assert!(validate_output_target(dir.to_str().unwrap(), "../x.png").is_err());
        assert!(validate_output_target("/definitely/not/a/dir", "x.png").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolved_output_target_is_stable_when_directory_symlink_is_retargeted() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let alias = root.path().join("output");
        symlink(&first, &alias).unwrap();

        let target = validate_output_target(alias.to_str().unwrap(), "result.png").unwrap();
        std::fs::remove_file(&alias).unwrap();
        symlink(&second, &alias).unwrap();

        let control = JobControl::new();
        let mut staging = StagedOutput::new(&target).unwrap();
        std::io::Write::write_all(staging.file_mut(), b"owned").unwrap();
        staging.commit(&target, &control).unwrap();

        assert_eq!(std::fs::read(first.join("result.png")).unwrap(), b"owned");
        assert!(!second.join("result.png").exists());
    }

    #[test]
    fn timeout_revokes_late_blocking_output_before_reporting_failure() {
        let dir = tempfile::tempdir().unwrap();
        let final_output = dir.path().join("result.png");
        let control = JobControl::new();
        let worker_control = control.clone();
        let worker_final = final_output.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();

        let result = runtime.block_on(run_with_timeout(
            "test",
            control,
            std::time::Duration::from_millis(10),
            async move {
                tokio::task::spawn_blocking(move || {
                    let mut staging = StagedOutput::new(&worker_final)?;
                    std::io::Write::write_all(staging.file_mut(), b"late").unwrap();
                    // Finish only after the timeout has cancelled the job. A fixed
                    // sleep raced the timer on loaded runners: when the runtime
                    // polled late, the finished job won and the test saw Ok.
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    while worker_control.check().is_ok() && std::time::Instant::now() < deadline {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    staging.commit(&worker_final, &worker_control)?;
                    Ok(worker_final.to_string_lossy().into_owned())
                })
                .await
                .unwrap()
            },
        ));

        assert!(result.unwrap_err().to_string().contains("timed out"));
        assert!(
            !final_output.exists(),
            "timed-out worker published final output"
        );
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "timed-out worker left staging output"
        );
    }

    #[test]
    fn job_ids_are_unique_and_increasing() {
        let a = next_job_id();
        let b = next_job_id();
        assert!(b > a);
    }

    #[derive(Default)]
    struct RecordedJobEvents {
        completes: Mutex<Vec<(String, PluginJobCompleteEvent)>>,
        errors: Mutex<Vec<(String, PluginJobErrorEvent)>>,
        /// When set, each terminal event records whether its job was still
        /// registered: a cancel after the event must not report success.
        watched: Mutex<Option<ImageJobRegistry>>,
        registered_at_emit: Mutex<Vec<bool>>,
    }

    impl RecordedJobEvents {
        fn note_registration(&self, job_id: u64) {
            if let Some(registry) = self.watched.lock().unwrap().as_ref() {
                self.registered_at_emit
                    .lock()
                    .unwrap()
                    .push(registry.contains(job_id));
            }
        }
    }

    impl PluginJobEvents for Arc<RecordedJobEvents> {
        fn trace_changed(&self) {}
        fn complete(&self, event: &str, payload: PluginJobCompleteEvent) {
            self.note_registration(payload.job_id);
            self.completes
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        }
        fn error(&self, event: &str, payload: PluginJobErrorEvent) {
            self.note_registration(payload.job_id);
            self.errors
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        }
    }

    #[test]
    fn image_job_cancel_before_finish_stops_job_and_reports_cancelled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let registry = ImageJobRegistry::new();
            let events = Arc::new(RecordedJobEvents::default());
            let job_id = next_job_id();
            let control = JobControl::new();
            let worker_control = control.clone();
            let registration = registry.register(job_id, control.clone());
            let started = Arc::new(tokio::sync::Notify::new());
            let notify_started = Arc::clone(&started);
            let task_events = Arc::clone(&events);

            let handle = tokio::spawn(async move {
                run_registered_and_emit_detailed(
                    &task_events,
                    "nano-banana",
                    job_id,
                    control,
                    registration,
                    async move {
                        notify_started.notify_one();
                        loop {
                            worker_control.check()?;
                            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        }
                    },
                )
                .await;
            });

            started.notified().await;
            assert!(registry.contains(job_id));
            assert!(registry.cancel(job_id));
            // Second cancel while draining returns false (already cancelled).
            assert!(!registry.cancel(job_id));
            handle.await.unwrap();

            assert!(registry.is_empty());
            assert!(!registry.cancel(job_id));
            assert!(events.completes.lock().unwrap().is_empty());
            let errors = events.errors.lock().unwrap();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].0, "nano-banana-error");
            assert_eq!(errors[0].1.job_id, job_id);
            assert!(
                errors[0].1.error.contains("cancelled"),
                "unexpected error: {}",
                errors[0].1.error
            );
        });
    }

    #[test]
    fn image_job_cancel_of_unknown_or_finished_id_returns_false() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let registry = ImageJobRegistry::new();
            assert!(!registry.cancel(u64::MAX));
            assert!(!cancel_image_job(u64::MAX));

            let events = Arc::new(RecordedJobEvents::default());
            let job_id = next_job_id();
            let control = JobControl::new();
            let registration = registry.register(job_id, control.clone());

            run_registered_and_emit_detailed(
                &events,
                "upscale",
                job_id,
                control,
                registration,
                async {
                    Ok(JobOutput {
                        path: "/tmp/out.png".into(),
                        warning: None,
                    })
                },
            )
            .await;

            assert!(registry.is_empty());
            assert!(!registry.cancel(job_id));
            assert_eq!(events.completes.lock().unwrap().len(), 1);
            assert!(events.errors.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn image_job_registry_is_empty_after_every_terminal_path() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let registry = ImageJobRegistry::new();
            let events = Arc::new(RecordedJobEvents::default());
            *events.watched.lock().unwrap() = Some(registry.clone());

            // 1. Success
            let id = next_job_id();
            let control = JobControl::new();
            let reg = registry.register(id, control.clone());
            run_registered_and_emit_detailed(&events, "upscale", id, control, reg, async {
                Ok(JobOutput {
                    path: "/tmp/ok.png".into(),
                    warning: None,
                })
            })
            .await;
            assert!(registry.is_empty(), "not empty after success");

            // 2. Error
            let id = next_job_id();
            let control = JobControl::new();
            let reg = registry.register(id, control.clone());
            run_registered_and_emit_detailed(&events, "upscale", id, control, reg, async {
                Err(AppError::Other("provider failed".into()))
            })
            .await;
            assert!(registry.is_empty(), "not empty after error");

            // 3. Timeout
            let id = next_job_id();
            let control = JobControl::new();
            let worker_control = control.clone();
            let reg = registry.register(id, control.clone());
            run_registered_with_timeout_and_emit(
                &events,
                "upscale",
                id,
                control,
                reg,
                std::time::Duration::from_millis(10),
                async move {
                    loop {
                        worker_control.check()?;
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                },
            )
            .await;
            assert!(registry.is_empty(), "not empty after timeout");

            // 4. Panic unwind
            let id = next_job_id();
            let control = JobControl::new();
            let reg = registry.register(id, control.clone());
            let panic_events = Arc::clone(&events);
            let join = tokio::spawn(async move {
                run_registered_and_emit_detailed(
                    &panic_events,
                    "upscale",
                    id,
                    control,
                    reg,
                    async {
                        panic!("simulated worker panic");
                    },
                )
                .await;
            })
            .await;
            assert!(join.unwrap_err().is_panic());
            assert!(registry.is_empty(), "not empty after panic");

            // 5. Dropped future before completion
            let id = next_job_id();
            let control = JobControl::new();
            let reg = registry.register(id, control.clone());
            assert!(registry.contains(id));
            let fut = run_registered_and_emit_detailed(
                &events,
                "upscale",
                id,
                control,
                reg,
                std::future::pending::<Result<JobOutput, AppError>>(),
            );
            drop(fut);
            assert!(registry.is_empty(), "not empty after dropped future");

            // Every terminal event was emitted after its job left the registry.
            let seen = events.registered_at_emit.lock().unwrap();
            assert!(
                seen.len() >= 3,
                "expected success, error and timeout events"
            );
            assert!(
                seen.iter().all(|registered| !registered),
                "a job was still registered when its terminal event fired: {seen:?}"
            );
        });
    }

    #[test]
    fn concurrent_image_jobs_cancel_independently() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let registry = ImageJobRegistry::new();
            let events = Arc::new(RecordedJobEvents::default());

            let id_a = next_job_id();
            let control_a = JobControl::new();
            let worker_a = control_a.clone();
            let reg_a = registry.register(id_a, control_a.clone());
            let started_a = Arc::new(tokio::sync::Notify::new());
            let notify_a = Arc::clone(&started_a);
            let events_a = Arc::clone(&events);

            let id_b = next_job_id();
            let control_b = JobControl::new();
            let worker_b = control_b.clone();
            let reg_b = registry.register(id_b, control_b.clone());
            let started_b = Arc::new(tokio::sync::Notify::new());
            let notify_b = Arc::clone(&started_b);
            let release_b = Arc::new(tokio::sync::Notify::new());
            let wait_b = Arc::clone(&release_b);
            let events_b = Arc::clone(&events);

            let handle_a = tokio::spawn(async move {
                run_registered_and_emit_detailed(
                    &events_a,
                    "nano-banana",
                    id_a,
                    control_a,
                    reg_a,
                    async move {
                        notify_a.notify_one();
                        loop {
                            worker_a.check()?;
                            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        }
                    },
                )
                .await;
            });

            let handle_b = tokio::spawn(async move {
                run_registered_and_emit_detailed(
                    &events_b,
                    "upscale",
                    id_b,
                    control_b,
                    reg_b,
                    async move {
                        notify_b.notify_one();
                        wait_b.notified().await;
                        worker_b.check()?;
                        Ok(JobOutput {
                            path: "/tmp/b.png".into(),
                            warning: None,
                        })
                    },
                )
                .await;
            });

            started_a.notified().await;
            started_b.notified().await;
            assert!(registry.contains(id_a) && registry.contains(id_b));

            // Cancel only job A; job B must remain active and finish cleanly.
            assert!(registry.cancel(id_a));
            handle_a.await.unwrap();
            assert!(!registry.contains(id_a));
            assert!(registry.contains(id_b));

            release_b.notify_one();
            handle_b.await.unwrap();
            assert!(registry.is_empty());

            let errors = events.errors.lock().unwrap();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].1.job_id, id_a);
            assert!(errors[0].1.error.contains("cancelled"));

            let completes = events.completes.lock().unwrap();
            assert_eq!(completes.len(), 1);
            assert_eq!(completes[0].1.job_id, id_b);
            assert_eq!(completes[0].1.output_path, "/tmp/b.png");
        });
    }

    #[test]
    fn global_cancel_image_job_cancels_registered_job_and_cleans_up() {
        let id = next_job_id();
        let control = JobControl::new();
        let guard = register_image_job(id, control.clone());
        assert!(IMAGE_JOBS.contains(id));
        assert!(cancel_image_job(id));
        assert!(control.check().is_err());
        assert!(!cancel_image_job(id));
        drop(guard);
        assert!(!IMAGE_JOBS.contains(id));
        assert!(!cancel_image_job(id));
    }
}
