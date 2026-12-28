//! Every job the shell lists, in one store: the file operations of the app
//! (`operations.svelte.ts`), the image jobs each window started
//! (`state/jobs.svelte.ts`) and the durable package jobs the shared bridge
//! reports (`state/plugin-jobs.ts`).
//!
//! File operations show in every window, but only once one has run past a
//! short gate, so quick ones never flash the panel. An image job shows in
//! its own window, and package jobs in every window; what a window asked of
//! a package job is its own. Pure: times are milliseconds, passed in.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use gpui_kit::{App, Task, Window};

use crate::domain::native_jobs::{self, settled, NativeEvent, NativeView, Timing};
use crate::domain::toast::ToastKind;
use crate::model::image_jobs::{Control, ImageKind, ImageRequest, JobEvent};
use crate::model::mutations::Event;

/// How long a file operation runs before the panel appears
/// (`DIALOG_DELAY_MS`).
pub const GATE_MS: u64 = 1500;
/// How long a completed file operation stays listed as "Complete"
/// (`COMPLETED_LINGER_MS`); a failed one stays until it is cleared.
pub const LINGER_MS: u64 = 1500;

pub enum JobKind {
    Copy,
    Move,
    Delete,
    Compress,
    Extract,
    Image(ImageJob),
}

impl JobKind {
    /// A file operation's row label (`.operation-type`).
    pub fn running_label(&self) -> Option<&'static str> {
        match self {
            JobKind::Copy => Some("Copying"),
            JobKind::Move => Some("Moving"),
            JobKind::Delete => Some("Deleting"),
            JobKind::Compress => Some("Compressing"),
            JobKind::Extract => Some("Extracting"),
            JobKind::Image(_) => None,
        }
    }
}

/// A built-in image job.
pub struct ImageJob {
    /// The window that started it.
    pub window: u64,
    /// The platform's id for it.
    pub job_id: u64,
    pub request: ImageRequest,
    output_path: Option<String>,
    /// A Retry is starting: its button is disabled until it settles.
    retrying: bool,
    /// The platform accepted a Cancel; the outcome that follows settles the
    /// job.
    cancel_requested: bool,
    /// Waits for the outcome. Dropped with the job, so a closed window's
    /// late outcome reaches nothing.
    outcome: Option<Task<()>>,
}

impl ImageJob {
    pub fn new(window: u64, job_id: u64, request: ImageRequest) -> Self {
        Self {
            window,
            job_id,
            request,
            output_path: None,
            retrying: false,
            cancel_requested: false,
            outcome: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobStatus {
    /// Behind the transfers started before it.
    Waiting,
    Running,
    Complete,
    Failed(String),
    /// An image job the user stopped: not a failure to report.
    Cancelled,
}

/// Runs what failed again, in the window it was asked in.
pub type RetryFn = Rc<dyn Fn(&mut Window, &mut App)>;

/// A failed file operation's retry action, and what stays on the row when some
/// failed items are not retried.
#[derive(Clone)]
pub struct Retry {
    pub run: RetryFn,
    pub left: Option<(String, Vec<(String, String)>)>,
}

/// How a file operation failed.
#[derive(Clone, Default)]
pub struct Failure {
    /// The error, or what came of each part ("488 copied, 9 failed").
    pub text: String,
    /// Each failed item and why, when there is more to it than `text`.
    pub items: Vec<(String, String)>,
    pub retry: Option<Retry>,
}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Default::default()
        }
    }
}

/// Asks a running job to stop. `false`: it is past the point of cancelling.
pub type Canceller = Box<dyn Fn() -> bool>;

/// Too little history makes the projection swing wildly; show nothing until then (#2256).
const MIN_ELAPSED_FOR_ESTIMATE_MS: u64 = 1000;

/// Remaining time projected from the average rate so far (`estimateRemainingMs`, #2256).
pub fn estimate_remaining_ms(start_ms: u64, progress: f32, now_ms: u64) -> Option<u64> {
    let elapsed = now_ms.checked_sub(start_ms)?;
    if progress.is_nan()
        || progress <= 0.0
        || progress >= 100.0
        || elapsed < MIN_ELAPSED_FOR_ESTIMATE_MS
    {
        return None;
    }
    Some(((elapsed as f64 * (100.0 - f64::from(progress))) / f64::from(progress)) as u64)
}

/// `"3 of 10 items"`, or `None` for a single-item operation (`itemCountLabel`, #2256).
pub fn item_count_label(done: Option<usize>, total: Option<usize>) -> Option<String> {
    let (done, total) = (done?, total?);
    (total > 1).then(|| format!("{} of {total} items", done.min(total)))
}

/// `"about 1m 5s left"`, or `None` when no estimate is available yet (`remainingLabel`, #2256).
pub fn remaining_label(start_ms: u64, progress: f32, now_ms: u64) -> Option<String> {
    let remaining = estimate_remaining_ms(start_ms, progress, now_ms)?;
    Some(format!(
        "about {} left",
        native_jobs::format_duration(remaining.max(1000))
    ))
}

pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    /// The item, or "N items".
    pub label: String,
    /// 0-100, or `None` while nothing is measured (a delete).
    pub percent: Option<f32>,
    /// Top-level items finished, and how many were requested (#2256).
    pub items_done: Option<usize>,
    pub items_total: Option<usize>,
    pub status: JobStatus,
    /// A failed file operation's items, and how to run them again.
    failed: Vec<(String, String)>,
    retry: Option<Retry>,
    /// `None` for a job that cannot be cancelled (a delete).
    cancel: Option<Canceller>,
    start_ms: u64,
    end_ms: Option<u64>,
}

impl Job {
    fn image(&self) -> Option<&ImageJob> {
        match &self.kind {
            JobKind::Image(image) => Some(image),
            _ => None,
        }
    }

    fn image_mut(&mut self) -> Option<&mut ImageJob> {
        match &mut self.kind {
            JobKind::Image(image) => Some(image),
            _ => None,
        }
    }

    /// Running, or a Retry is starting: it is not dismissed.
    fn active(&self) -> bool {
        self.pending() || self.image().is_some_and(|i| i.retrying)
    }

    /// It has yet to end.
    fn pending(&self) -> bool {
        matches!(self.status, JobStatus::Waiting | JobStatus::Running)
    }

    fn timing(&self, kind: ImageKind) -> Timing {
        Timing {
            source: kind.id().into(),
            estimate_key: None,
            model_estimate_ms: None,
            completed: self.status == JobStatus::Complete,
            settled: !self.pending(),
            start_ms: self.start_ms,
            end_ms: self.end_ms,
        }
    }

    /// The job as both job surfaces draw it. An image job's progress is an
    /// estimate drawn from `history`.
    fn row(&self, history: &[Timing], now_ms: u64) -> Row {
        let running = self.status == JobStatus::Running;
        let (icon, status, failure) = match &self.status {
            JobStatus::Waiting => (RowIcon::Waiting, "Waiting", None),
            JobStatus::Running => (RowIcon::Running, "", None),
            JobStatus::Complete => (RowIcon::Complete, "Complete", None),
            JobStatus::Failed(e) => (RowIcon::Failed, "", Some(e.clone())),
            JobStatus::Cancelled => (RowIcon::Settled, "Cancelled", None),
        };
        let row = Row {
            icon,
            status: status.into(),
            active: self.active(),
            ..Row::new(JobRef::Job(self.id), self.id, self.label.clone())
        };
        let Some(image) = self.image() else {
            let progress = self
                .percent
                .filter(|_| running)
                .map(|p| (p.round() as u8, format!("{}%", p.round())));
            let progress_detail = self.percent.filter(|_| running).and_then(|p| {
                let items = item_count_label(self.items_done, self.items_total);
                let left = remaining_label(self.start_ms, p, now_ms);
                (items.is_some() || left.is_some())
                    .then(|| (items.unwrap_or_default(), left.unwrap_or_default()))
            });
            return Row {
                verb: self.kind.running_label(),
                progress,
                progress_detail,
                error: failure,
                failed: self.failed.clone(),
                retry: self.retry.is_some().then_some(true),
                cancel: (self.pending() && self.cancel.is_some()).then_some(true),
                dismiss: (!self.pending()).then_some(true),
                ..row
            };
        };
        let timing = self.timing(image.request.kind());
        Row {
            job_id: image.job_id,
            detail: image.request.detail(),
            progress: running.then(|| native_jobs::estimate(&timing, history, now_ms)),
            retry: failure.is_some().then_some(!image.retrying),
            status: failure.unwrap_or(row.status),
            timing: native_jobs::elapsed_label(&timing, "", now_ms),
            output: image.output_path.as_deref().map(basename),
            reveal: image.output_path.clone(),
            cancel: running.then_some(!image.cancel_requested),
            cancel_requested: image.cancel_requested,
            dismiss: (!running).then_some(!image.retrying),
            ..row
        }
    }
}

/// What a window asked of a package job, and how it went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ControlState {
    pub pending: Option<Control>,
    pub error: Option<String>,
    pub cancel_requested: bool,
}

/// What one window knows beyond the shared jobs.
#[derive(Default)]
struct WindowState {
    /// Why the package job bridge could not be read.
    monitoring_error: Option<String>,
    controls: HashMap<String, ControlState>,
}

/// A row's identity: what its actions name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum JobRef {
    /// A file operation or image job.
    Job(u64),
    /// A package job's key.
    Package(String),
}

/// How a row's leading icon reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowIcon {
    Running,
    Complete,
    Failed,
    /// Active but not running (queued, preparing, recovering).
    Waiting,
    /// Settled otherwise (cancelled, discarded, parked).
    Settled,
}

/// One job as both job surfaces draw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub job: JobRef,
    /// The id the WebView's `data-job-id` carries.
    pub job_id: u64,
    /// A file operation's `.operation-type` before its name ("Copying").
    pub verb: Option<&'static str>,
    pub label: String,
    pub detail: String,
    pub icon: RowIcon,
    /// `(percent, text)`: a file operation's measure, or an image job's
    /// estimate while generating, never provider progress.
    pub progress: Option<(u8, String)>,
    /// `(items, time_left)` for a running file operation (#2256): `"3 of 10
    /// items"` and/or `"about 15s left"`.
    pub progress_detail: Option<(String, String)>,
    /// The state line ("Complete", "Recovering original operation ·
    /// cancellation requested", an image job's error).
    pub status: String,
    /// A file operation's or package job's own error.
    pub error: Option<String>,
    /// A file operation's failed items, each with its reason.
    pub failed: Vec<(String, String)>,
    /// Why the last Cancel/Dismiss failed.
    pub control_error: Option<String>,
    /// "1m 1s elapsed · US$0.08", or the cost alone.
    pub timing: Option<String>,
    /// The finished output's file name.
    pub output: Option<String>,
    /// The finished output's full wire path when the job produced a file
    /// that can be revealed in the active pane ("Show image",
    /// `JobsPanel.svelte:115`).
    pub reveal: Option<String>,
    /// Cancel is offered: `Some(enabled)`.
    pub cancel: Option<bool>,
    pub cancel_requested: bool,
    pub retry: Option<bool>,
    /// The × of a settled row: `Some(enabled)`.
    pub dismiss: Option<bool>,
    pub active: bool,
}

impl Row {
    fn new(job: JobRef, job_id: u64, label: String) -> Self {
        Self {
            job,
            job_id,
            verb: None,
            label,
            detail: String::new(),
            icon: RowIcon::Running,
            progress: None,
            progress_detail: None,
            status: String::new(),
            error: None,
            failed: Vec::new(),
            control_error: None,
            timing: None,
            output: None,
            reveal: None,
            cancel: None,
            cancel_requested: false,
            retry: None,
            dismiss: None,
            active: false,
        }
    }
}

fn basename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn failure_toast(kind: ImageKind, error: &str) -> (ToastKind, String) {
    let short: String = error.chars().take(100).collect();
    (
        ToastKind::Error,
        format!("{} failed: {short}", kind.action()),
    )
}

#[derive(Default)]
pub struct Jobs {
    jobs: Vec<Job>,
    next: u64,
    /// The file operations stay up once shown, until every one is gone.
    shown: bool,
    packages: NativeView,
    /// The open windows.
    windows: BTreeMap<u64, WindowState>,
    /// The panels' clock runs (`ui::jobs`).
    pub(crate) ticking: bool,
}

impl Jobs {
    pub fn open_window(&mut self, window: u64) {
        self.windows.entry(window).or_default();
    }

    /// The window closed: its image jobs leave with it. One still running
    /// keeps going (only Cancel stops it) and its outcome reaches nothing.
    pub fn close_window(&mut self, window: u64) {
        self.windows.remove(&window);
        self.jobs
            .retain(|j| j.image().is_none_or(|i| i.window != window));
    }

    pub fn is_open(&self, window: u64) -> bool {
        self.windows.contains_key(&window)
    }

    pub fn windows(&self) -> Vec<u64> {
        self.windows.keys().copied().collect()
    }

    // ── File operations and image jobs ───────────────────────────────────

    pub fn start(
        &mut self,
        kind: JobKind,
        label: String,
        cancel: Option<Canceller>,
        now_ms: u64,
    ) -> u64 {
        self.next += 1;
        self.jobs.push(Job {
            id: self.next,
            percent: (!matches!(kind, JobKind::Delete | JobKind::Image(_))).then_some(0.),
            items_done: None,
            items_total: None,
            kind,
            label,
            status: JobStatus::Running,
            failed: Vec::new(),
            retry: None,
            cancel,
            start_ms: now_ms,
            end_ms: None,
        });
        self.next
    }

    /// Registers a job waiting its turn behind earlier transfers.
    pub fn start_waiting(
        &mut self,
        kind: JobKind,
        label: String,
        cancel: Option<Canceller>,
        now_ms: u64,
    ) -> u64 {
        let id = self.start(kind, label, cancel, now_ms);
        self.jobs.last_mut().expect("just pushed").status = JobStatus::Waiting;
        id
    }

    /// Its turn came.
    pub fn begin(&mut self, id: u64, now_ms: u64) {
        if let Some(job) = self.job(id) {
            job.status = JobStatus::Running;
            job.start_ms = now_ms;
        }
    }

    /// Takes a failed file operation's Retry: if some failed items are not
    /// retried the row stays with only those and no Retry; otherwise it goes.
    pub fn take_retry(&mut self, id: u64) -> Option<RetryFn> {
        let job = self.job(id)?;
        let Retry { run, left } = job.retry.take()?;
        if let Some((text, items)) = left {
            job.status = JobStatus::Failed(text);
            job.failed = items;
        } else {
            self.jobs.retain(|j| j.id != id);
        }
        Some(run)
    }

    fn job(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    /// Item `item` of `total` finished (`completed` events).
    pub fn item_done(&mut self, id: u64, item: usize, total: usize) {
        if let Some(job) = self.job(id) {
            job.percent = Some(percent(item as f64 + 1., total));
            job.items_done = Some(item + 1);
            job.items_total = Some(total);
        }
    }

    /// Bytes of item `item` copied so far (`progress` events).
    pub fn bytes(&mut self, id: u64, item: usize, total: usize, done: u64, of: u64) {
        let fraction = if of > 0 {
            (done as f64 / of as f64).min(1.)
        } else {
            0.
        };
        if let Some(job) = self.job(id) {
            job.percent = Some(percent(item as f64 + fraction, total));
            job.items_done = Some(item);
            job.items_total = Some(total);
        }
    }

    /// A copy or move session's event moves job `id` (`total` sources):
    /// byte progress while an item copies, completion when it ends.
    pub fn apply(&mut self, id: u64, total: usize, event: &Event) {
        match event {
            Event::Progress { item, progress } => {
                self.bytes(id, *item, total, progress.bytes_done, progress.bytes_total)
            }
            Event::Completed { item, total, .. } => self.item_done(id, *item, *total),
            _ => {}
        }
    }

    /// The file operation ended: it reads "Complete" for a moment, or its
    /// error until cleared, and a failure shows the panel at once
    /// (`failOperation`). A cancelled one leaves at once.
    pub fn finish(&mut self, id: u64, outcome: Result<(), Failure>, cancelled: bool, now_ms: u64) {
        if cancelled {
            self.jobs.retain(|j| j.id != id);
            return;
        }
        let Some(job) = self.job(id) else { return };
        job.end_ms = Some(now_ms);
        match outcome {
            Ok(()) => {
                job.status = JobStatus::Complete;
                job.percent = Some(100.);
            }
            Err(failure) => {
                job.status = JobStatus::Failed(failure.text);
                job.failed = failure.items;
                job.retry = failure.retry;
                self.shown = true;
            }
        }
    }

    /// Keeps the task that waits for image job `id`'s outcome.
    pub fn await_outcome(&mut self, id: u64, outcome: Task<()>) {
        if let Some(image) = self.job(id).and_then(Job::image_mut) {
            image.outcome = Some(outcome);
        }
    }

    /// Image job `id`'s outcome. Returns the toast to show.
    pub fn finish_image(
        &mut self,
        id: u64,
        event: JobEvent,
        now_ms: u64,
    ) -> Option<(ToastKind, String)> {
        let job = self.job(id)?;
        job.end_ms = Some(now_ms);
        let JobKind::Image(image) = &mut job.kind else {
            return None;
        };
        let kind = image.request.kind();
        match event {
            JobEvent::Complete {
                output_path,
                warning,
                ..
            } => {
                let warning = warning.map(|w| format!(". {w}")).unwrap_or_default();
                let name = basename(&output_path);
                image.output_path = Some(output_path);
                job.status = JobStatus::Complete;
                Some((
                    ToastKind::Success,
                    format!("{} complete: {name}{warning}", kind.action()),
                ))
            }
            // The platform reports an accepted Cancel as an error.
            JobEvent::Failed { .. } if image.cancel_requested => {
                job.status = JobStatus::Cancelled;
                None
            }
            JobEvent::Failed { error, .. } => {
                let toast = failure_toast(kind, &error);
                job.status = JobStatus::Failed(error);
                Some(toast)
            }
        }
    }

    /// Asks running job `id` to stop: a copy or move before the next item
    /// (or inside the current file), an archive job removes its partial
    /// output. An image job is asked until the platform accepts, then waits
    /// for its outcome.
    pub fn cancel(&mut self, id: u64) {
        let Some(job) = self
            .job(id)
            .filter(|j| j.pending() && j.image().is_none_or(|i| !i.cancel_requested))
        else {
            return;
        };
        let accepted = job.cancel.as_ref().is_some_and(|cancel| cancel());
        if let Some(image) = job.image_mut() {
            image.cancel_requested = accepted;
        }
    }

    /// Starts a Retry of a failed image job: returns its window and request,
    /// or `None` when it has not failed or a retry is already starting.
    pub fn begin_retry(&mut self, id: u64) -> Option<(u64, ImageRequest)> {
        let job = self.job(id)?;
        let failed = matches!(job.status, JobStatus::Failed(_));
        let image = job.image_mut().filter(|i| failed && !i.retrying)?;
        image.retrying = true;
        Some((image.window, image.request.clone()))
    }

    /// A Retry settled: a started replacement removes the failed entry (the
    /// caller starts the new job); a refusal keeps it with the reason, and
    /// returns the toast to show.
    pub fn end_retry(
        &mut self,
        id: u64,
        started: Result<(), String>,
    ) -> Option<(ToastKind, String)> {
        let Err(error) = started else {
            self.jobs.retain(|j| j.id != id);
            return None;
        };
        let job = self.job(id)?;
        let image = job.image_mut()?;
        image.retrying = false;
        let toast = failure_toast(image.request.kind(), &error);
        job.status = JobStatus::Failed(error);
        Some(toast)
    }

    /// Drops file operations that completed more than [`LINGER_MS`] ago and
    /// settles whether they show. Returns whether anything changed.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let before = (self.jobs.len(), self.shown);
        self.jobs.retain(|j| {
            j.image().is_some()
                || j.status != JobStatus::Complete
                || j.end_ms
                    .is_none_or(|at| now_ms.saturating_sub(at) < LINGER_MS)
        });
        let past_gate = self
            .files()
            .any(|j| j.pending() && now_ms.saturating_sub(j.start_ms) >= GATE_MS);
        self.shown = self.files().next().is_some() && (self.shown || past_gate);
        before != (self.jobs.len(), self.shown)
    }

    fn files(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(|j| j.image().is_none())
    }

    fn images(&self, window: u64) -> impl Iterator<Item = (&Job, &ImageJob)> {
        self.jobs
            .iter()
            .filter_map(|j| Some((j, j.image()?)))
            .filter(move |(_, i)| i.window == window)
    }

    /// The file operations the panel lists, oldest first; none while they
    /// are hidden.
    pub fn visible(&self) -> Vec<&Job> {
        self.files().filter(|_| self.shown).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Whether the clock matters to the file operations: one runs (its
    /// gate) or lingers as Complete. Failures wait for the user.
    pub fn files_timed(&self) -> bool {
        self.files()
            .any(|j| !matches!(j.status, JobStatus::Failed(_)))
    }

    /// Whether any visible file operation is running (its time-left estimate
    /// ticks once a second, #2256).
    pub fn files_running(&self) -> bool {
        self.shown && self.files().any(|j| j.status == JobStatus::Running)
    }

    /// The windows showing a running image or package job, whose elapsed
    /// times move.
    pub fn busy_windows(&self) -> Vec<u64> {
        let packages = self.packages.jobs.iter().any(|r| !settled(r));
        self.windows
            .iter()
            .filter(|(id, w)| {
                packages
                    || self.images(**id).any(|(j, _)| j.active())
                    || w.controls.values().any(|c| c.pending.is_some())
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Every file operation and image job, shown or not, oldest first.
    pub fn all(&self) -> &[Job] {
        &self.jobs
    }

    /// Clears one finished job (its row's Dismiss, `clearOperation`).
    pub fn clear(&mut self, id: u64) {
        self.jobs.retain(|j| j.id != id || j.active());
    }

    /// Hides the file operations without touching running ones.
    pub fn dismiss(&mut self) {
        self.shown = false;
        self.jobs.retain(|j| j.image().is_some() || j.active());
    }

    /// Clear Completed: every settled image job of `window`. Returns the
    /// settled package jobs to dismiss through the bridge.
    pub fn clear_completed(&mut self, window: u64) -> Vec<String> {
        self.jobs
            .retain(|j| j.active() || j.image().is_none_or(|i| i.window != window));
        self.packages
            .jobs
            .iter()
            .filter(|r| settled(r))
            .map(|r| r.job_key.clone())
            .collect()
    }

    // ── Package jobs ─────────────────────────────────────────────────────

    pub fn monitoring_error(&self, window: u64) -> Option<String> {
        self.windows.get(&window)?.monitoring_error.clone()
    }

    /// The bridge's reply to a snapshot `window` asked for. A failed or
    /// malformed one sets the window's monitoring error.
    pub fn adopt_snapshot(&mut self, window: u64, reply: Result<serde_json::Value, String>) {
        let Some(state) = self.windows.get_mut(&window) else {
            return;
        };
        let parsed = reply.and_then(|value| {
            serde_json::from_value(value).map_err(|_| {
                "Native job presentation is unavailable or malformed. Update the host or reload Background Operations."
                    .to_string()
            })
        });
        match parsed {
            Ok(snapshot) => {
                state.monitoring_error = None;
                self.packages.adopt(snapshot);
                self.prune_controls();
            }
            Err(e) => state.monitoring_error = Some(e),
        }
    }

    /// A `plugin-jobs:changed` payload. Returns whether anything changed and
    /// whether a snapshot is now needed (tombstones were trimmed).
    pub fn package_event(&mut self, value: &serde_json::Value) -> (bool, bool) {
        let Ok(event) = <NativeEvent as serde::Deserialize>::deserialize(value) else {
            return (false, false);
        };
        let changed = self.packages.merge(event);
        self.prune_controls();
        (changed, self.packages.needs_snapshot)
    }

    fn prune_controls(&mut self) {
        for state in self.windows.values_mut() {
            state.controls.retain(|key, control| {
                let Some(record) = self.packages.get(key) else {
                    return false;
                };
                if record.state.terminal() {
                    control.cancel_requested = false;
                    control.pending = None;
                }
                true
            });
        }
    }

    /// Starts `control` on a package job (`controlJob`): refused while one
    /// is pending, a Dismiss of an active job, or a Cancel of a finished one.
    pub fn begin_control(&mut self, window: u64, key: &str, control: Control) -> bool {
        let (Some(record), Some(state)) = (self.packages.get(key), self.windows.get_mut(&window))
        else {
            return false;
        };
        let state = state.controls.entry(key.to_string()).or_default();
        if state.pending.is_some()
            || control == Control::Dismiss && !settled(record)
            || control == Control::Cancel && record.state.terminal()
        {
            return false;
        }
        state.pending = Some(control);
        state.error = None;
        true
    }

    /// The bridge answered a control.
    pub fn end_control(
        &mut self,
        window: u64,
        key: &str,
        control: Control,
        result: Result<(), String>,
    ) {
        let terminal = self.packages.get(key).is_some_and(|r| r.state.terminal());
        let Some(state) = self
            .windows
            .get_mut(&window)
            .and_then(|w| w.controls.get_mut(key))
        else {
            return;
        };
        state.pending = None;
        match result {
            Ok(()) if control == Control::Cancel && !terminal => state.cancel_requested = true,
            Ok(()) => {}
            Err(e) => state.error = Some(e),
        }
    }

    // ── Rows ─────────────────────────────────────────────────────────────

    /// The file operations' rows, while they show.
    pub fn file_rows(&self, now_ms: u64) -> Vec<Row> {
        self.visible().iter().map(|j| j.row(&[], now_ms)).collect()
    }

    /// `window`'s background jobs: its image jobs, then the package jobs,
    /// each in arrival order. Estimates draw on the same jobs.
    pub fn background_rows(&self, window: u64, now_ms: u64) -> Vec<Row> {
        let history: Vec<Timing> = self
            .images(window)
            .map(|(j, i)| j.timing(i.request.kind()))
            .chain(self.packages.jobs.iter().map(native_jobs::timing))
            .collect();
        let controls = self.windows.get(&window).map(|w| &w.controls);
        self.images(window)
            .map(|(j, _)| j.row(&history, now_ms))
            .chain(self.packages.jobs.iter().map(|r| {
                let control = controls.and_then(|c| c.get(&r.job_key));
                package_row(r, &control.cloned().unwrap_or_default(), &history, now_ms)
            }))
            .collect()
    }
}

fn package_row(
    r: &native_jobs::JobRecord,
    control: &ControlState,
    history: &[Timing],
    now_ms: u64,
) -> Row {
    use native_jobs::JobState as S;
    let timing = native_jobs::timing(r);
    let settled = settled(r);
    let completed = r.state == S::Completed;
    let output = r.output_path.as_ref().filter(|_| completed);
    let cost = r.cost.as_ref().filter(|_| completed);
    let idle = control.pending.is_none();
    let label = match r.state {
        S::Running | S::Accepting => r.phase.as_deref(),
        _ => None,
    };
    let requested = if control.cancel_requested {
        " · cancellation requested"
    } else {
        ""
    };
    Row {
        icon: match r.state {
            S::Running => RowIcon::Running,
            S::Completed => RowIcon::Complete,
            S::Error => RowIcon::Failed,
            _ if settled => RowIcon::Settled,
            _ => RowIcon::Waiting,
        },
        progress: (r.state == S::Running).then(|| native_jobs::estimate(&timing, history, now_ms)),
        status: format!("{}{requested}", label.unwrap_or(r.state.label())),
        error: r.error.clone(),
        control_error: control.error.clone(),
        timing: native_jobs::elapsed_label(
            &timing,
            &cost.map(|c| c.format()).unwrap_or_default(),
            now_ms,
        ),
        output: output.map(|p| basename(p)),
        reveal: output.cloned(),
        cancel: r
            .state
            .cancellable()
            .then_some(idle && !control.cancel_requested),
        cancel_requested: control.cancel_requested,
        dismiss: settled.then_some(idle),
        active: !settled || !idle,
        ..Row::new(
            JobRef::Package(r.job_key.clone()),
            r.job_id,
            r.label.clone(),
        )
    }
}

fn percent(done: f64, total: usize) -> f32 {
    if total == 0 {
        return 100.;
    }
    ((done / total as f64) * 100.).clamp(0., 100.) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const W: u64 = 7;

    #[test]
    fn clearing_removes_a_finished_job_and_never_a_running_one() {
        let t0 = 1_000_000;
        let mut jobs = Jobs::default();
        let done = jobs.start(JobKind::Copy, "a".into(), None, t0);
        let running = jobs.start(JobKind::Copy, "b".into(), None, t0);
        jobs.finish(done, Ok(()), false, t0);
        jobs.clear(running);
        jobs.clear(done);
        jobs.clear(999);
        let left: Vec<u64> = jobs.all().iter().map(|j| j.id).collect();
        assert_eq!(left, [running]);
    }

    #[test]
    fn a_quick_job_never_shows_the_panel() {
        let t0 = 1_000_000;
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "a.txt".into(), None, t0);
        jobs.tick(t0 + 500);
        jobs.finish(id, Ok(()), false, t0 + 600);
        jobs.tick(t0 + 700);
        assert!(jobs.visible().is_empty(), "under the gate: no panel");
        jobs.tick(t0 + 5_000);
        assert!(jobs.is_empty());
    }

    #[test]
    fn a_slow_job_shows_progress_then_complete_then_leaves() {
        let t0 = 1_000_000;
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "3 items".into(), None, t0);
        jobs.item_done(id, 0, 3);
        jobs.bytes(id, 1, 3, 50, 100);
        assert!(jobs.tick(t0 + GATE_MS));
        let job = &jobs.visible()[0];
        assert_eq!(job.kind.running_label(), Some("Copying"));
        assert_eq!(job.percent, Some(50.));
        jobs.finish(id, Ok(()), false, t0 + 2_000);
        assert_eq!(jobs.visible()[0].status, JobStatus::Complete);
        assert_eq!(jobs.visible()[0].percent, Some(100.));
        jobs.tick(t0 + 2_000 + LINGER_MS);
        assert!(jobs.visible().is_empty() && jobs.is_empty());
    }

    /// DLG-8 (`operations.svelte.ts`): a completed job lingers 1500ms; a
    /// failure shows the panel at once, under the gate too, and stays
    /// until it is cleared.
    #[test]
    fn a_failure_shows_at_once_and_stays_until_cleared() {
        let t0 = 1_000_000;
        let mut jobs = Jobs::default();
        let done = jobs.start(JobKind::Copy, "a".into(), None, t0);
        let failed = jobs.start(JobKind::Compress, "b".into(), None, t0);
        jobs.finish(done, Ok(()), false, t0);
        jobs.finish(failed, Err("disk full".to_string().into()), false, t0);
        jobs.tick(t0);
        assert_eq!(jobs.visible().len(), 2, "shown at once, under the gate");
        jobs.tick(t0 + 1499);
        assert_eq!(jobs.visible().len(), 2);
        assert!(jobs.files_timed(), "the Complete job still lingers");
        jobs.tick(t0 + 1500);
        let left: Vec<u64> = jobs.visible().iter().map(|j| j.id).collect();
        assert_eq!(left, [failed], "Complete lingers 1500ms");
        assert!(!jobs.files_timed(), "a failure alone needs no clock");
        jobs.tick(t0 + 3_600_000);
        assert_eq!(jobs.visible().len(), 1, "the failure stays");
        jobs.clear(failed);
        jobs.tick(t0 + 3_600_000);
        assert!(jobs.visible().is_empty() && jobs.is_empty());
    }

    #[test]
    fn a_cancelled_job_leaves_at_once_and_reports_nothing() {
        let t0 = 1_000_000;
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Move, "a".into(), None, t0);
        jobs.tick(t0 + GATE_MS);
        jobs.finish(id, Ok(()), true, t0 + GATE_MS);
        jobs.tick(t0 + GATE_MS);
        assert!(jobs.visible().is_empty());
    }

    #[test]
    fn progress_is_clamped_and_empty_totals_are_complete() {
        assert_eq!(percent(5., 2), 100.);
        assert_eq!(percent(0., 0), 100.);
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "a".into(), None, 0);
        jobs.bytes(id, 0, 1, 10, 0);
        jobs.tick(GATE_MS);
        assert_eq!(jobs.visible()[0].percent, Some(0.));
    }

    fn upscale(name: &str) -> ImageRequest {
        ImageRequest::Upscale {
            source: format!("/p/{name}"),
            output_dir: "/p".into(),
            output_filename: "out.png".into(),
            factor: 2,
        }
    }

    fn open() -> Jobs {
        let mut jobs = Jobs::default();
        jobs.open_window(W);
        jobs
    }

    fn image(jobs: &mut Jobs, window: u64, job_id: u64, name: &str, now: u64) -> u64 {
        let kind = JobKind::Image(ImageJob::new(window, job_id, upscale(name)));
        jobs.start(kind, name.into(), Some(Box::new(|| true)), now)
    }

    fn complete(job_id: u64) -> JobEvent {
        JobEvent::Complete {
            kind: ImageKind::Upscale,
            job_id,
            output_path: "/p/out.png".into(),
            warning: None,
        }
    }

    fn failed(job_id: u64, error: &str) -> JobEvent {
        JobEvent::Failed {
            kind: ImageKind::Upscale,
            job_id,
            error: error.into(),
        }
    }

    fn job_ids(jobs: &Jobs, window: u64) -> Vec<u64> {
        let rows = jobs.background_rows(window, 100);
        rows.iter().map(|r| r.job_id).collect()
    }

    fn snapshot(jobs: &mut Jobs, watermark: u64, records: Vec<serde_json::Value>) {
        let reply = json!({"originWindow": "w", "watermark": watermark, "jobs": records});
        jobs.adopt_snapshot(W, Ok(reply));
    }

    #[test]
    fn a_failure_is_announced_with_its_reason_cut_to_100_characters() {
        let mut jobs = open();
        let id = image(&mut jobs, W, 1, "a.png", 0);
        assert_eq!(jobs.busy_windows(), [W]);
        let toast = jobs.finish_image(id, failed(1, &"x".repeat(300)), 5);
        let text = format!("Upscale failed: {}", "x".repeat(100));
        assert_eq!(toast, Some((ToastKind::Error, text)));
        assert!(jobs.busy_windows().is_empty());
    }

    #[test]
    fn retry_replaces_a_failed_entry_or_keeps_it_with_the_refusal() {
        let mut jobs = open();
        let id = image(&mut jobs, W, 1, "a.png", 0);
        assert_eq!(jobs.begin_retry(id), None, "still running");
        jobs.finish_image(id, failed(1, "refused"), 5);
        assert_eq!(jobs.begin_retry(id), Some((W, upscale("a.png"))));
        assert!(jobs.begin_retry(id).is_none(), "one at a time");
        jobs.clear(id);
        assert_eq!(job_ids(&jobs, W), [1], "a retrying entry is not dismissed");
        assert_eq!(
            jobs.end_retry(id, Err("Rate limited, try later".into())),
            Some((
                ToastKind::Error,
                "Upscale failed: Rate limited, try later".into()
            ))
        );
        let row = &jobs.background_rows(W, 5)[0];
        assert_eq!(row.icon, RowIcon::Failed);
        assert_eq!(row.status, "Rate limited, try later");
        jobs.begin_retry(id).unwrap();
        jobs.end_retry(id, Ok(()));
        image(&mut jobs, W, 2, "a.png", 9);
        assert_eq!(job_ids(&jobs, W), [2]);
    }

    #[test]
    fn clear_completed_keeps_running_jobs() {
        let mut jobs = open();
        let done = image(&mut jobs, W, 1, "a.png", 0);
        image(&mut jobs, W, 2, "b.png", 0);
        jobs.finish_image(done, complete(1), 3);
        assert!(jobs.clear_completed(W).is_empty());
        assert_eq!(job_ids(&jobs, W), [2]);
    }

    /// An image job lists, clears, estimates and leaves with its own window;
    /// the file operations of the app are untouched by any of it.
    #[test]
    fn image_jobs_belong_to_the_window_that_started_them() {
        let mut jobs = open();
        jobs.open_window(8);
        let file = jobs.start(JobKind::Copy, "a".into(), None, 0);
        for n in 1..=3 {
            let id = image(&mut jobs, W, n, "a.png", 0);
            jobs.finish_image(id, complete(n), 40_000);
        }
        image(&mut jobs, 8, 4, "b.png", 50_000);
        assert_eq!(job_ids(&jobs, W), [1, 2, 3]);
        assert_eq!(job_ids(&jobs, 8), [4]);
        assert_eq!(jobs.busy_windows(), [8]);
        let progress = jobs.background_rows(8, 70_000)[0].progress.clone();
        assert_eq!(
            progress,
            Some((16, "Estimate · ~1m 40s remaining".into())),
            "another window's jobs do not train the estimate"
        );
        jobs.clear_completed(8);
        assert_eq!(job_ids(&jobs, W).len(), 3);
        jobs.close_window(8);
        assert!(job_ids(&jobs, 8).is_empty() && jobs.busy_windows().is_empty());
        jobs.tick(GATE_MS);
        assert_eq!(jobs.visible()[0].id, file);
        jobs.finish(file, Err("disk full".to_string().into()), false, GATE_MS);
        jobs.dismiss();
        assert!(jobs.visible().is_empty());
        assert_eq!(job_ids(&jobs, W).len(), 3);
    }

    /// A Cancel the platform refuses may be asked again; an accepted one is
    /// asked once, and a finished job never.
    #[test]
    fn an_image_job_is_asked_to_cancel_until_the_platform_accepts() {
        use std::{cell::RefCell, rc::Rc};
        let answers = Rc::new(RefCell::new(vec![true, false]));
        let platform = answers.clone();
        let mut jobs = open();
        let id = jobs.start(
            JobKind::Image(ImageJob::new(W, 1, upscale("a.png"))),
            "a.png".into(),
            Some(Box::new(move || platform.borrow_mut().pop().unwrap())),
            0,
        );
        jobs.cancel(id);
        assert_eq!(jobs.background_rows(W, 1)[0].cancel, Some(true), "refused");
        jobs.cancel(id);
        assert_eq!(jobs.background_rows(W, 1)[0].cancel, Some(false));
        jobs.cancel(id);
        assert!(answers.borrow().is_empty());
        assert_eq!(jobs.finish_image(id, failed(1, "cancelled"), 2), None);
        assert_eq!(jobs.background_rows(W, 2)[0].status, "Cancelled");
        jobs.cancel(id);
    }

    fn record(revision: u64, state: &str) -> serde_json::Value {
        json!({
            "jobKey": "a".repeat(48),
            "owner": {"packageId": "xnmp.trace-explorer", "digest": "b".repeat(64), "incarnation": 1},
            "operationId": "retained", "jobId": 99001, "kind": "openai-image",
            "label": "retained.png", "originWindow": "w", "revision": revision,
            "createdAtMs": 1000, "updatedAtMs": 2000, "state": state,
        })
    }

    /// TraceExplorer #32: a package job's estimate trains on when earlier
    /// jobs settled (`settledAtMs`), never on `updatedAtMs`, which later
    /// presentation writes (an acknowledgement, a dismissal) keep moving.
    #[test]
    fn package_estimates_train_on_settled_times_not_updates() {
        let job = |i: u64, state: &str, settled: Option<u64>| {
            let mut r = record(1, state);
            r["jobKey"] = json!(format!("{i:048x}"));
            r["jobId"] = json!(i);
            r["operationId"] = json!(format!("op-{i}"));
            r["createdAtMs"] = json!(1_000);
            r["updatedAtMs"] = json!(900_000);
            if let Some(at) = settled {
                r["settledAtMs"] = json!(at);
            }
            r
        };
        let now = 1_000_000;
        let mut records: Vec<_> = (1..=3).map(|i| job(i, "completed", Some(41_000))).collect();
        let mut running = job(4, "running", None);
        running["createdAtMs"] = json!(now - 20_000);
        records.push(running);
        let mut jobs = open();
        snapshot(&mut jobs, 1, records);
        assert_eq!(
            jobs.background_rows(W, now)[3].progress,
            Some((50, "Estimate · ~20s remaining".into())),
            "the settled cohort's median, 40s"
        );
    }

    #[test]
    fn package_controls_wait_for_the_bridge_and_dismiss_only_settled_jobs() {
        let mut jobs = open();
        snapshot(&mut jobs, 1, vec![record(1, "recovering")]);
        let key = "a".repeat(48);
        assert!(!jobs.begin_control(W, &key, Control::Dismiss), "active");
        assert!(jobs.begin_control(W, &key, Control::Cancel));
        assert!(
            !jobs.begin_control(W, &key, Control::Cancel),
            "one at a time"
        );
        jobs.end_control(W, &key, Control::Cancel, Ok(()));
        assert!(jobs.background_rows(W, 0)[0].cancel_requested);
        jobs.package_event(&json!({"type": "updated", "job": record(2, "completed")}));
        assert!(!jobs.background_rows(W, 0)[0].cancel_requested, "settled");
        assert!(jobs.begin_control(W, &key, Control::Dismiss));
        jobs.end_control(
            W,
            &key,
            Control::Dismiss,
            Err("Presentation ledger unavailable".into()),
        );
        assert_eq!(
            jobs.background_rows(W, 0)[0].control_error.as_deref(),
            Some("Presentation ledger unavailable")
        );
        assert_eq!(
            job_ids(&jobs, W).len(),
            1,
            "a failed dismissal keeps the row"
        );
        jobs.package_event(&json!({"type": "dismissed", "jobKey": key, "revision": 3}));
        assert!(job_ids(&jobs, W).is_empty());
    }

    #[test]
    fn a_malformed_snapshot_reports_instead_of_drawing() {
        let mut jobs = open();
        jobs.adopt_snapshot(W, Ok(json!({"jobs": "nope"})));
        assert!(jobs.monitoring_error(W).is_some());
        assert!(job_ids(&jobs, W).is_empty());
    }

    #[test]
    fn rows_read_like_the_webview_panels() {
        let mut jobs = open();
        let id = image(&mut jobs, W, 1, "parent.png", 0);
        let row = &jobs.background_rows(W, 61_000)[0];
        assert_eq!(row.detail, "Upscale 2×");
        assert_eq!(row.timing.as_deref(), Some("1m 1s elapsed"));
        assert_eq!(row.progress, Some((50, "Estimate · ~59s remaining".into())));
        assert_eq!(row.dismiss, None, "a running job has no ×");
        jobs.finish_image(id, complete(1), 61_000);
        let row = &jobs.background_rows(W, 200_000)[0];
        assert_eq!(row.status, "Complete");
        assert_eq!(row.progress, None);
        assert_eq!(row.timing.as_deref(), Some("1m 1s elapsed"), "frozen");
        assert_eq!(row.output.as_deref(), Some("out.png"));
        assert_eq!(row.dismiss, Some(true));

        snapshot(&mut jobs, 1, vec![record(1, "recovering")]);
        let key = "a".repeat(48);
        jobs.begin_control(W, &key, Control::Cancel);
        jobs.end_control(W, &key, Control::Cancel, Ok(()));
        let row = &jobs.background_rows(W, 200_000)[1];
        assert_eq!(
            row.status,
            "Recovering original operation · cancellation requested"
        );
        assert_eq!(row.progress, None, "no fabricated progress");
        assert_eq!(row.cancel, Some(false));
        assert_eq!(row.dismiss, None);
    }

    /// `tests/domain/operation-progress.test.ts` (#2256): running file
    /// operations show `"N of M items"` for multi-item copies and `"about Xs
    /// left"` once a second of history exists.
    #[test]
    fn running_file_operations_report_item_counts_and_time_left() {
        assert_eq!(item_count_label(Some(0), Some(1)), None);
        assert_eq!(
            item_count_label(Some(3), Some(10)).as_deref(),
            Some("3 of 10 items")
        );
        assert_eq!(
            item_count_label(Some(12), Some(10)).as_deref(),
            Some("10 of 10 items")
        );
        assert_eq!(remaining_label(1_000, 0.0, 5_000), None);
        assert_eq!(remaining_label(1_000, 50.0, 1_500), None, "< 1s elapsed");
        assert_eq!(
            remaining_label(1_000, 25.0, 11_000).as_deref(),
            Some("about 30s left")
        );
        assert_eq!(
            remaining_label(1_000, 50.0, 66_000).as_deref(),
            Some("about 1m 5s left")
        );

        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "4 items".into(), None, 1_000);
        jobs.item_done(id, 0, 4);
        jobs.tick(1_000 + GATE_MS);
        let rows = jobs.file_rows(1_000 + 10_000);
        assert_eq!(
            rows[0].progress_detail,
            Some(("1 of 4 items".into(), "about 30s left".into()))
        );
    }

    #[test]
    fn take_retry_keeps_unretried_items_and_drops_the_row_when_all_retry() {
        let mut jobs = Jobs::default();
        let partial = jobs.start(JobKind::Copy, "2 items".into(), None, 0);
        jobs.finish(
            partial,
            Err(Failure {
                text: "1 copied, 2 failed".into(),
                items: vec![
                    ("uncertain.txt".into(), "inspect destination".into()),
                    ("missing.txt".into(), "Not started".into()),
                ],
                retry: Some(Retry {
                    run: Rc::new(|_, _| {}),
                    left: Some((
                        "1 failed".into(),
                        vec![("uncertain.txt".into(), "inspect destination".into())],
                    )),
                }),
            }),
            false,
            10,
        );
        assert!(jobs.take_retry(partial).is_some());
        assert!(jobs.take_retry(partial).is_none(), "no second retry");
        let rows = jobs.file_rows(10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].error.as_deref(), Some("1 failed"));
        assert_eq!(
            rows[0].failed,
            [("uncertain.txt".into(), "inspect destination".into())]
        );
        assert_eq!(rows[0].retry, None);
        assert_eq!(rows[0].dismiss, Some(true));

        let full = jobs.start(JobKind::Move, "a.txt".into(), None, 20);
        jobs.finish(
            full,
            Err(Failure {
                text: "permission denied".into(),
                items: Vec::new(),
                retry: Some(Retry {
                    run: Rc::new(|_, _| {}),
                    left: None,
                }),
            }),
            false,
            30,
        );
        assert!(jobs.take_retry(full).is_some());
        let ids: Vec<u64> = jobs.all().iter().map(|j| j.id).collect();
        assert_eq!(ids, [partial]);
    }

    #[test]
    fn a_waiting_job_registers_as_waiting_until_its_turn_begins() {
        let mut jobs = Jobs::default();
        let id = jobs.start_waiting(
            JobKind::Copy,
            "queued.txt".into(),
            Some(Box::new(|| true)),
            1_000,
        );
        assert!(jobs.files_timed());
        jobs.tick(1_000 + GATE_MS);
        assert!(!jobs.files_running(), "waiting is not running");
        let row = &jobs.file_rows(1_000 + GATE_MS)[0];
        assert_eq!(row.icon, RowIcon::Waiting);
        assert_eq!(row.status, "Waiting");
        assert_eq!(row.progress, None);
        assert_eq!(row.cancel, Some(true));

        jobs.begin(id, 5_000);
        assert!(jobs.files_running());
        let row = &jobs.file_rows(5_000)[0];
        assert_eq!(row.icon, RowIcon::Running);
        assert_eq!(row.status, "");
        assert_eq!(row.progress, Some((0, "0%".into())));
    }
}
