//! One window's background jobs (`state/jobs.svelte.ts`,
//! `state/plugin-jobs.ts`): the built-in image jobs it started and the
//! durable package jobs the shared bridge reports. Pure: times are
//! milliseconds since the epoch, passed in.
//!
//! A built-in job's outcome can arrive before its start reply names its id;
//! it waits in `pending` until the id is registered (the WebView's
//! "listener ownership precedes the backend invocation"). An outcome is
//! applied once: a repeat, or one for a job this window never started, is
//! dropped.

use std::collections::{HashMap, VecDeque};

use crate::domain::native_jobs::{
    self, NativeEvent, NativeRecord, NativeSnapshot, NativeView, Timing,
};
use crate::model::image_jobs::{Control, ImageKind, ImageRequest, JobEvent};

const MAX_PENDING: usize = 128;
const MAX_SETTLED: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuiltInState {
    Running,
    Completed {
        output_path: String,
    },
    Failed {
        error: String,
    },
    /// Stopped by the user's Cancel: the platform's "cancelled" error
    /// event is not a failure to report.
    Cancelled,
}

/// A built-in image job this window started.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltInJob {
    pub kind: ImageKind,
    pub job_id: u64,
    /// The source file's name.
    pub label: String,
    pub request: ImageRequest,
    pub state: BuiltInState,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    /// A Retry is starting: its button is disabled until it settles.
    pub retrying: bool,
    /// Cancel was asked and the platform accepted it; the outcome event
    /// that follows settles the job.
    pub cancel_requested: bool,
}

/// What the panel asked of a package job, and how it went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ControlState {
    pub pending: Option<Control>,
    pub error: Option<String>,
    pub cancel_requested: bool,
}

/// A row's identity: what its actions name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum JobRef {
    BuiltIn(ImageKind, u64),
    Native(String),
    /// A copy, move, delete or archive job (`model::jobs`).
    File(u64),
}

/// A toast the store asks the window to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Announcement {
    Success(String),
    Error(String),
}

#[derive(Debug, Default)]
pub struct BackgroundJobs {
    built_in: Vec<BuiltInJob>,
    pending: VecDeque<((ImageKind, u64), JobEvent)>,
    settled: VecDeque<(ImageKind, u64)>,
    native: NativeView,
    controls: HashMap<String, ControlState>,
    /// Why the package job bridge could not be read.
    pub monitoring_error: Option<String>,
}

fn failure_toast(kind: ImageKind, error: &str) -> Announcement {
    let short: String = error.chars().take(100).collect();
    Announcement::Error(format!("{} failed: {short}", kind.action()))
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl BackgroundJobs {
    pub fn built_in(&self) -> &[BuiltInJob] {
        &self.built_in
    }

    pub fn native(&self) -> &[NativeRecord] {
        &self.native.jobs
    }

    pub fn control(&self, key: &str) -> ControlState {
        self.controls.get(key).cloned().unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.built_in.is_empty() && self.native.jobs.is_empty()
    }

    /// Whether any job is still running (the elapsed clock must tick).
    pub fn has_active(&self) -> bool {
        self.built_in
            .iter()
            .any(|j| j.state == BuiltInState::Running || j.retrying)
            || self.native.jobs.iter().any(|r| !r.settled())
            || self.controls.values().any(|c| c.pending.is_some())
    }

    /// Registers a started job. An outcome that arrived first applies now.
    pub fn accept(
        &mut self,
        job_id: u64,
        label: String,
        request: ImageRequest,
        now_ms: u64,
    ) -> Option<Announcement> {
        let kind = request.kind();
        let key = (kind, job_id);
        if self.settled.contains(&key) || self.find(kind, job_id).is_some() {
            return None;
        }
        self.built_in.push(BuiltInJob {
            kind,
            job_id,
            label,
            request,
            state: BuiltInState::Running,
            start_ms: now_ms,
            end_ms: None,
            retrying: false,
            cancel_requested: false,
        });
        let early = self.pending.iter().position(|(k, _)| *k == key)?;
        let (_, event) = self.pending.remove(early)?;
        self.outcome(event, now_ms)
    }

    fn find(&self, kind: ImageKind, job_id: u64) -> Option<usize> {
        self.built_in
            .iter()
            .position(|j| j.kind == kind && j.job_id == job_id)
    }

    /// A job's terminal event. Returns the toast to show.
    pub fn outcome(&mut self, event: JobEvent, now_ms: u64) -> Option<Announcement> {
        let key = match &event {
            JobEvent::Complete { kind, job_id, .. } | JobEvent::Failed { kind, job_id, .. } => {
                (*kind, *job_id)
            }
        };
        if self.settled.contains(&key) {
            return None;
        }
        let Some(ix) = self
            .find(key.0, key.1)
            .filter(|ix| self.built_in[*ix].state == BuiltInState::Running)
        else {
            if !self.pending.iter().any(|(k, _)| *k == key) {
                self.pending.push_back((key, event));
                while self.pending.len() > MAX_PENDING {
                    self.pending.pop_front();
                }
            }
            return None;
        };
        self.settled.push_back(key);
        while self.settled.len() > MAX_SETTLED {
            self.settled.pop_front();
        }
        let job = &mut self.built_in[ix];
        job.end_ms = Some(now_ms);
        Some(match event {
            JobEvent::Complete {
                kind,
                output_path,
                warning,
                ..
            } => {
                let name = basename(&output_path).to_string();
                job.state = BuiltInState::Completed { output_path };
                let warning = warning.map(|w| format!(". {w}")).unwrap_or_default();
                Announcement::Success(format!("{} complete: {name}{warning}", kind.action()))
            }
            JobEvent::Failed { .. } if job.cancel_requested => {
                job.state = BuiltInState::Cancelled;
                return None;
            }
            JobEvent::Failed { kind, error, .. } => {
                let toast = failure_toast(kind, &error);
                job.state = BuiltInState::Failed { error };
                toast
            }
        })
    }

    /// Cancel on a running built-in job: `true` when the platform should be
    /// asked (the job runs and no Cancel is pending). A finished job, an
    /// unknown one or a second click does nothing.
    pub fn begin_cancel(&mut self, kind: ImageKind, job_id: u64) -> bool {
        match self
            .built_in
            .iter_mut()
            .find(|j| j.kind == kind && j.job_id == job_id)
        {
            Some(job) if job.state == BuiltInState::Running && !job.cancel_requested => {
                job.cancel_requested = true;
                true
            }
            _ => false,
        }
    }

    /// The platform did not accept the Cancel (the job was already past
    /// the point of cancelling): its button comes back.
    pub fn end_cancel_refused(&mut self, kind: ImageKind, job_id: u64) {
        if let Some(job) = self
            .built_in
            .iter_mut()
            .find(|j| j.kind == kind && j.job_id == job_id)
        {
            job.cancel_requested = false;
        }
    }

    /// Starts a Retry of a failed built-in job: returns its request, or
    /// `None` when it has not failed or a retry is already starting.
    pub fn begin_retry(&mut self, kind: ImageKind, job_id: u64) -> Option<ImageRequest> {
        let job = self
            .built_in
            .iter_mut()
            .find(|j| j.kind == kind && j.job_id == job_id)?;
        if job.retrying || !matches!(job.state, BuiltInState::Failed { .. }) {
            return None;
        }
        job.retrying = true;
        Some(job.request.clone())
    }

    /// A Retry settled: a started replacement removes the failed entry (the
    /// caller accepts the new job); a refusal keeps it with the reason.
    pub fn end_retry(
        &mut self,
        kind: ImageKind,
        job_id: u64,
        started: Result<(), String>,
    ) -> Option<Announcement> {
        let ix = self.find(kind, job_id)?;
        match started {
            Ok(()) => {
                self.built_in.remove(ix);
                None
            }
            Err(error) => {
                let job = &mut self.built_in[ix];
                job.retrying = false;
                job.state = BuiltInState::Failed {
                    error: error.clone(),
                };
                Some(failure_toast(kind, &error))
            }
        }
    }

    /// Removes a finished entry; running jobs and retries stay. A package
    /// job is dismissed through the bridge instead (see [`Self::begin_control`]).
    pub fn dismiss_built_in(&mut self, kind: ImageKind, job_id: u64) {
        self.built_in.retain(|j| {
            !(j.kind == kind && j.job_id == job_id)
                || j.state == BuiltInState::Running
                || j.retrying
        });
    }

    /// Clear Completed: every settled built-in entry. Returns the settled
    /// package jobs to dismiss through the bridge.
    pub fn clear_completed(&mut self) -> Vec<String> {
        self.built_in
            .retain(|j| j.state == BuiltInState::Running || j.retrying);
        self.native
            .jobs
            .iter()
            .filter(|r| r.settled() && self.control(&r.job_key).pending.is_none())
            .map(|r| r.job_key.clone())
            .collect()
    }

    // ── Package jobs ─────────────────────────────────────────────────────

    /// A bridge snapshot. A malformed one sets the monitoring error.
    pub fn adopt_snapshot(&mut self, value: &serde_json::Value) -> bool {
        match NativeSnapshot::parse(value) {
            Some(snapshot) => {
                self.monitoring_error = None;
                let adopted = self.native.adopt(snapshot);
                self.prune_controls();
                adopted
            }
            None => {
                self.monitoring_error = Some(
                    "Native job presentation is unavailable or malformed. Update the host or reload Background Operations."
                        .into(),
                );
                true
            }
        }
    }

    /// A `plugin-jobs:changed` payload. Returns whether a snapshot is now
    /// needed (tombstones were trimmed).
    pub fn package_event(&mut self, value: &serde_json::Value) -> (bool, bool) {
        let Some(event) = NativeEvent::parse(value) else {
            return (false, false);
        };
        let changed = self.native.merge(event);
        self.prune_controls();
        (changed, self.native.needs_snapshot)
    }

    fn prune_controls(&mut self) {
        let jobs = &self.native.jobs;
        self.controls
            .retain(|key, _| jobs.iter().any(|r| r.job_key == *key));
        for r in jobs {
            if r.state.terminal() {
                if let Some(c) = self.controls.get_mut(&r.job_key) {
                    c.cancel_requested = false;
                    c.pending = None;
                }
            }
        }
    }

    /// Starts `control` on a package job (`controlJob`): refused while one
    /// is pending, a Dismiss of an active job, or a Cancel of a finished one.
    pub fn begin_control(&mut self, key: &str, control: Control) -> bool {
        let Some(record) = self.native.jobs.iter().find(|r| r.job_key == key) else {
            return false;
        };
        let state = self.controls.entry(key.to_string()).or_default();
        if state.pending.is_some()
            || control == Control::Dismiss && !record.settled()
            || control == Control::Cancel && record.state.terminal()
        {
            return false;
        }
        state.pending = Some(control);
        state.error = None;
        true
    }

    /// The bridge answered a control.
    pub fn end_control(&mut self, key: &str, control: Control, result: Result<(), String>) {
        let terminal = self
            .native
            .jobs
            .iter()
            .find(|r| r.job_key == key)
            .is_some_and(|r| r.state.terminal());
        let Some(state) = self.controls.get_mut(key) else {
            return;
        };
        state.pending = None;
        match result {
            Ok(()) if control == Control::Cancel && !terminal => state.cancel_requested = true,
            Ok(()) => {}
            Err(e) => state.error = Some(e),
        }
    }

    // ── Timing ───────────────────────────────────────────────────────────

    fn timing_of_built_in(j: &BuiltInJob) -> Timing {
        Timing {
            source: j.kind.id().into(),
            estimate_key: None,
            model_estimate_ms: None,
            completed: matches!(j.state, BuiltInState::Completed { .. }),
            settled: j.state != BuiltInState::Running,
            start_ms: j.start_ms,
            end_ms: j.end_ms,
        }
    }

    fn timing_of_native(r: &NativeRecord) -> Timing {
        let settled = r.settled();
        Timing {
            source: r.kind.clone(),
            estimate_key: r.estimate_key.clone(),
            model_estimate_ms: r.model_estimate_ms,
            completed: r.state == native_jobs::NativeState::Completed,
            settled,
            start_ms: r.created_at_ms,
            end_ms: if settled { r.settled_at_ms } else { None },
        }
    }

    /// Every job's timing, the history estimates draw on.
    pub fn history(&self) -> Vec<Timing> {
        self.built_in
            .iter()
            .map(Self::timing_of_built_in)
            .chain(self.native.jobs.iter().map(Self::timing_of_native))
            .collect()
    }

    /// The elapsed-time estimate of a row.
    pub fn progress(&self, job: &JobRef, now_ms: u64) -> Option<native_jobs::Progress> {
        let timing = match job {
            JobRef::BuiltIn(kind, id) => {
                Self::timing_of_built_in(&self.built_in[self.find(*kind, *id)?])
            }
            JobRef::Native(key) => {
                Self::timing_of_native(self.native.jobs.iter().find(|r| r.job_key == *key)?)
            }
            JobRef::File(_) => return None,
        };
        Some(native_jobs::progress(&timing, &self.history(), now_ms))
    }
}

/// How a row's leading icon reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowIcon {
    Running,
    Complete,
    Failed,
    /// Active but not running (preparing, recovering).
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
    /// A file job's `.operation-type` before its name ("Copying").
    pub verb: Option<&'static str>,
    pub label: String,
    pub detail: String,
    pub icon: RowIcon,
    /// `(percent, estimate)` while generating: never provider progress.
    pub progress: Option<(u8, String)>,
    /// The state line ("Complete", "Recovering original operation ·
    /// cancellation requested", a built-in job's error).
    pub status: String,
    /// A package job's own error.
    pub error: Option<String>,
    /// Why the last Cancel/Resume/Dismiss failed.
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

impl BackgroundJobs {
    /// The rows, built-in jobs first, each in arrival order.
    pub fn rows(&self, now_ms: u64) -> Vec<Row> {
        let history = self.history();
        let elapsed = |t: &Timing, cost: &str| {
            let p = native_jobs::progress(t, &history, now_ms);
            match p.elapsed_ms {
                Some(ms) if cost.is_empty() => {
                    Some(format!("{} elapsed", native_jobs::format_duration(ms)))
                }
                Some(ms) => Some(format!(
                    "{} elapsed · {cost}",
                    native_jobs::format_duration(ms)
                )),
                None => (!cost.is_empty()).then(|| cost.to_string()),
            }
        };
        let estimate = |t: &Timing| {
            let p = native_jobs::progress(t, &history, now_ms);
            (p.percent, native_jobs::estimate_label(&p))
        };
        let built_in = self.built_in.iter().map(|j| {
            let t = Self::timing_of_built_in(j);
            let running = j.state == BuiltInState::Running;
            let (icon, status, output, reveal) = match &j.state {
                BuiltInState::Running => (RowIcon::Running, String::new(), None, None),
                BuiltInState::Completed { output_path } => (
                    RowIcon::Complete,
                    "Complete".to_string(),
                    Some(basename(output_path).to_string()),
                    Some(output_path.clone()),
                ),
                BuiltInState::Failed { error } => (RowIcon::Failed, error.clone(), None, None),
                BuiltInState::Cancelled => (RowIcon::Settled, "Cancelled".to_string(), None, None),
            };
            let failed = matches!(j.state, BuiltInState::Failed { .. });
            Row {
                job: JobRef::BuiltIn(j.kind, j.job_id),
                job_id: j.job_id,
                verb: None,
                label: j.label.clone(),
                detail: j.request.detail(),
                icon,
                progress: running.then(|| estimate(&t)),
                status,
                error: None,
                control_error: None,
                timing: elapsed(&t, ""),
                output,
                reveal,
                cancel: running.then_some(!j.cancel_requested),
                cancel_requested: j.cancel_requested,
                retry: failed.then_some(!j.retrying),
                dismiss: (!running).then_some(!j.retrying),
                active: running || j.retrying,
            }
        });
        let native = self.native.jobs.iter().map(|r| {
            use native_jobs::NativeState as S;
            let t = Self::timing_of_native(r);
            let c = self.control(&r.job_key);
            let requested = if c.cancel_requested {
                " · cancellation requested"
            } else {
                ""
            };
            let phase_or_label = r
                .phase
                .clone()
                .unwrap_or_else(|| r.state.label().to_string());
            let status = match r.state {
                S::Running | S::Accepting => format!("{phase_or_label}{requested}"),
                _ => format!("{}{requested}", r.state.label()),
            };
            let completed = r.state == S::Completed;
            let cost = if completed {
                r.cost
                    .as_ref()
                    .map(native_jobs::format_cost)
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let settled = r.settled();
            Row {
                job: JobRef::Native(r.job_key.clone()),
                job_id: r.job_id,
                verb: None,
                label: r.label.clone(),
                detail: String::new(),
                icon: match r.state {
                    S::Running => RowIcon::Running,
                    S::Completed => RowIcon::Complete,
                    S::Error => RowIcon::Failed,
                    _ if settled => RowIcon::Settled,
                    _ => RowIcon::Waiting,
                },
                progress: (r.state == S::Running).then(|| estimate(&t)),
                status,
                error: r.error.clone(),
                control_error: c.error.clone(),
                timing: elapsed(&t, &cost),
                output: completed
                    .then(|| r.output_path.as_deref().map(|p| basename(p).to_string()))
                    .flatten(),
                reveal: completed.then(|| r.output_path.clone()).flatten(),
                cancel: r
                    .state
                    .cancellable()
                    .then_some(c.pending.is_none() && !c.cancel_requested),
                cancel_requested: c.cancel_requested,
                retry: None,
                dismiss: settled.then_some(c.pending.is_none()),
                active: !settled || c.pending.is_some(),
            }
        });
        built_in.chain(native).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn upscale(name: &str) -> ImageRequest {
        ImageRequest::Upscale {
            source: format!("/p/{name}"),
            output_dir: "/p".into(),
            output_filename: "out.png".into(),
            factor: 2,
        }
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

    #[test]
    fn an_outcome_that_beats_its_start_reply_applies_once_registered() {
        let mut jobs = BackgroundJobs::default();
        assert_eq!(jobs.outcome(complete(7), 10), None, "buffered");
        assert!(
            jobs.built_in().is_empty(),
            "nothing shows for an unknown job"
        );
        let toast = jobs.accept(7, "a.png".into(), upscale("a.png"), 5);
        assert_eq!(
            toast,
            Some(Announcement::Success("Upscale complete: out.png".into()))
        );
        assert_eq!(
            jobs.built_in()[0].state,
            BuiltInState::Completed {
                output_path: "/p/out.png".into()
            }
        );
        // A repeat of the event, or a second accept, changes nothing.
        assert_eq!(jobs.outcome(failed(7, "late"), 20), None);
        assert_eq!(jobs.accept(7, "a.png".into(), upscale("a.png"), 30), None);
        assert_eq!(jobs.built_in().len(), 1);
    }

    #[test]
    fn a_failure_is_announced_with_its_reason_cut_to_100_characters() {
        let mut jobs = BackgroundJobs::default();
        jobs.accept(1, "a.png".into(), upscale("a.png"), 0);
        let long = "x".repeat(300);
        let Some(Announcement::Error(text)) = jobs.outcome(failed(1, &long), 5) else {
            panic!("no error toast")
        };
        assert_eq!(text, format!("Upscale failed: {}", "x".repeat(100)));
        assert!(!jobs.has_active());
    }

    #[test]
    fn retry_replaces_a_failed_entry_or_keeps_it_with_the_refusal() {
        let mut jobs = BackgroundJobs::default();
        jobs.accept(1, "a.png".into(), upscale("a.png"), 0);
        assert_eq!(
            jobs.begin_retry(ImageKind::Upscale, 1),
            None,
            "still running"
        );
        jobs.outcome(failed(1, "refused"), 5);
        let request = jobs.begin_retry(ImageKind::Upscale, 1).unwrap();
        assert_eq!(request, upscale("a.png"));
        assert!(
            jobs.begin_retry(ImageKind::Upscale, 1).is_none(),
            "one at a time"
        );
        jobs.dismiss_built_in(ImageKind::Upscale, 1);
        assert_eq!(
            jobs.built_in().len(),
            1,
            "a retrying entry is not dismissed"
        );
        assert_eq!(
            jobs.end_retry(ImageKind::Upscale, 1, Err("Rate limited, try later".into())),
            Some(Announcement::Error(
                "Upscale failed: Rate limited, try later".into()
            ))
        );
        assert_eq!(
            jobs.built_in()[0].state,
            BuiltInState::Failed {
                error: "Rate limited, try later".into()
            }
        );
        jobs.begin_retry(ImageKind::Upscale, 1).unwrap();
        jobs.end_retry(ImageKind::Upscale, 1, Ok(()));
        jobs.accept(2, "a.png".into(), upscale("a.png"), 9);
        let ids: Vec<u64> = jobs.built_in().iter().map(|j| j.job_id).collect();
        assert_eq!(ids, [2]);
    }

    #[test]
    fn clear_completed_keeps_running_jobs() {
        let mut jobs = BackgroundJobs::default();
        jobs.accept(1, "a.png".into(), upscale("a.png"), 0);
        jobs.accept(2, "b.png".into(), upscale("b.png"), 0);
        jobs.outcome(complete(1), 3);
        assert!(jobs.clear_completed().is_empty());
        let ids: Vec<u64> = jobs.built_in().iter().map(|j| j.job_id).collect();
        assert_eq!(ids, [2]);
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
        let mut jobs = BackgroundJobs::default();
        jobs.adopt_snapshot(&json!({"originWindow": "w", "watermark": 1, "jobs": records}));
        let p = jobs
            .progress(&JobRef::Native(format!("{:048x}", 4)), now)
            .unwrap();
        assert_eq!(p.expected_ms, 40_000, "the settled cohort's median");
        assert_eq!(native_jobs::estimate_label(&p), "Estimate · ~20s remaining");
    }

    #[test]
    fn package_controls_wait_for_the_bridge_and_dismiss_only_settled_jobs() {
        let mut jobs = BackgroundJobs::default();
        jobs.adopt_snapshot(
            &json!({"originWindow": "w", "watermark": 1, "jobs": [record(1, "recovering")]}),
        );
        let key = "a".repeat(48);
        assert!(!jobs.begin_control(&key, Control::Dismiss), "active");
        assert!(jobs.begin_control(&key, Control::Cancel));
        assert!(!jobs.begin_control(&key, Control::Cancel), "one at a time");
        jobs.end_control(&key, Control::Cancel, Ok(()));
        assert!(jobs.control(&key).cancel_requested);
        jobs.package_event(&json!({"type": "updated", "job": record(2, "completed")}));
        assert!(!jobs.control(&key).cancel_requested, "settled");
        assert!(jobs.begin_control(&key, Control::Dismiss));
        jobs.end_control(
            &key,
            Control::Dismiss,
            Err("Presentation ledger unavailable".into()),
        );
        assert_eq!(
            jobs.control(&key).error.as_deref(),
            Some("Presentation ledger unavailable")
        );
        assert_eq!(jobs.native().len(), 1, "a failed dismissal keeps the row");
        jobs.package_event(&json!({"type": "dismissed", "jobKey": key, "revision": 3}));
        assert!(jobs.is_empty());
    }

    #[test]
    fn a_malformed_snapshot_reports_instead_of_drawing() {
        let mut jobs = BackgroundJobs::default();
        jobs.adopt_snapshot(&json!({"jobs": "nope"}));
        assert!(jobs.monitoring_error.is_some());
        assert!(jobs.is_empty());
    }

    #[test]
    fn rows_read_like_the_webview_panels() {
        let mut jobs = BackgroundJobs::default();
        jobs.accept(1, "parent.png".into(), upscale("parent.png"), 0);
        let row = &jobs.rows(61_000)[0];
        assert_eq!(row.detail, "Upscale 2×");
        assert_eq!(row.timing.as_deref(), Some("1m 1s elapsed"));
        assert_eq!(row.progress, Some((50, "Estimate · ~59s remaining".into())));
        assert_eq!(row.dismiss, None, "a running job has no ×");
        jobs.outcome(complete(1), 61_000);
        let row = &jobs.rows(200_000)[0];
        assert_eq!(row.status, "Complete");
        assert_eq!(row.progress, None);
        assert_eq!(row.timing.as_deref(), Some("1m 1s elapsed"), "frozen");
        assert_eq!(row.output.as_deref(), Some("out.png"));
        assert_eq!(row.dismiss, Some(true));

        jobs.adopt_snapshot(
            &json!({"originWindow": "w", "watermark": 1, "jobs": [record(1, "recovering")]}),
        );
        let key = "a".repeat(48);
        jobs.begin_control(&key, Control::Cancel);
        jobs.end_control(&key, Control::Cancel, Ok(()));
        let row = &jobs.rows(200_000)[1];
        assert_eq!(
            row.status,
            "Recovering original operation · cancellation requested"
        );
        assert_eq!(row.progress, None, "no fabricated progress");
        assert_eq!(row.cancel, Some(false));
        assert_eq!(row.dismiss, None);
    }
}
