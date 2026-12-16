//! Running file operations as the jobs panel shows them
//! (`operations.svelte.ts`, `ProgressDialog.svelte`, `e2e/jobs-panel.spec.ts`):
//! each copy, move or delete is one job whose progress follows its session's
//! events, and the panel appears only once a job has run past a short gate,
//! so quick operations never flash it. Pure: times are passed in.

use std::time::{Duration, Instant};

use crate::model::mutations::Event;

/// How long a job runs before the panel appears (`DIALOG_DELAY_MS`).
pub const GATE: Duration = Duration::from_millis(1500);
/// How long a completed job stays listed as "Complete"
/// (`COMPLETED_LINGER_MS`); a failed one stays until it is cleared.
pub const LINGER: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Copy,
    Move,
    Delete,
    Compress,
    Extract,
}

impl JobKind {
    /// The row's operation label (`.operation-type`).
    pub fn running_label(self) -> &'static str {
        match self {
            JobKind::Copy => "Copying",
            JobKind::Move => "Moving",
            JobKind::Delete => "Deleting",
            JobKind::Compress => "Compressing",
            JobKind::Extract => "Extracting",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum JobStatus {
    Running,
    Complete,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    /// The item, or "N items".
    pub label: String,
    /// 0-100, or `None` while nothing is measured (a delete).
    pub percent: Option<f32>,
    pub status: JobStatus,
    /// Whether the job can be cancelled (copies and moves).
    pub cancellable: bool,
    started: Instant,
    finished: Option<Instant>,
}

impl Job {
    /// The job as the progress panel draws every row
    /// (`ProgressDialog.svelte`'s `.operation-item`): its percentage while
    /// it runs, then "Complete" or the error; Cancel while a cancellable
    /// job runs, the × once it ends.
    pub fn row(&self) -> crate::model::background_jobs::Row {
        use crate::model::background_jobs::{JobRef, Row, RowIcon};
        let running = self.status == JobStatus::Running;
        let (icon, status, error) = match &self.status {
            JobStatus::Running => (RowIcon::Running, String::new(), None),
            JobStatus::Complete => (RowIcon::Complete, "Complete".to_string(), None),
            JobStatus::Failed(e) => (RowIcon::Failed, String::new(), Some(e.clone())),
        };
        Row {
            job: JobRef::File(self.id),
            job_id: self.id,
            verb: Some(self.kind.running_label()),
            label: self.label.clone(),
            detail: String::new(),
            icon,
            progress: self
                .percent
                .filter(|_| running)
                .map(|p| (p.round() as u8, format!("{}%", p.round()))),
            status,
            error,
            control_error: None,
            timing: None,
            output: None,
            reveal: None,
            cancel: (running && self.cancellable).then_some(true),
            cancel_requested: false,
            retry: None,
            dismiss: (!running).then_some(true),
            active: running,
        }
    }
}

#[derive(Debug, Default)]
pub struct Jobs {
    jobs: Vec<Job>,
    next: u64,
    /// The panel stays up once shown, until every job is gone.
    shown: bool,
}

impl Jobs {
    pub fn start(&mut self, kind: JobKind, label: String, now: Instant) -> u64 {
        self.next += 1;
        self.jobs.push(Job {
            id: self.next,
            kind,
            label,
            percent: (kind != JobKind::Delete).then_some(0.),
            status: JobStatus::Running,
            cancellable: kind != JobKind::Delete,
            started: now,
            finished: None,
        });
        self.next
    }

    fn job(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    /// Item `item` of `total` finished (`completed` events).
    pub fn item_done(&mut self, id: u64, item: usize, total: usize) {
        if let Some(job) = self.job(id) {
            job.percent = Some(percent(item as f64 + 1., total));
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

    /// The job ended: it reads "Complete" for a moment, or its error until
    /// cleared, and a failure shows the panel at once (`failOperation`).
    /// A cancelled job leaves at once.
    pub fn finish(&mut self, id: u64, outcome: Result<(), String>, cancelled: bool, now: Instant) {
        if cancelled {
            self.jobs.retain(|j| j.id != id);
            return;
        }
        if let Some(job) = self.job(id) {
            job.finished = Some(now);
            job.cancellable = false;
            match outcome {
                Ok(()) => {
                    job.status = JobStatus::Complete;
                    job.percent = Some(100.);
                }
                Err(e) => {
                    job.status = JobStatus::Failed(e);
                    self.shown = true;
                }
            }
        }
    }

    /// Drops jobs that completed more than [`LINGER`] ago and settles
    /// whether the panel shows. Returns whether anything changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let before = (self.jobs.len(), self.shown);
        self.jobs.retain(|j| {
            j.status != JobStatus::Complete
                || j.finished.is_none_or(|at| now.duration_since(at) < LINGER)
        });
        if self.jobs.is_empty() {
            self.shown = false;
        } else if self
            .jobs
            .iter()
            .any(|j| j.status == JobStatus::Running && now.duration_since(j.started) >= GATE)
        {
            self.shown = true;
        }
        before != (self.jobs.len(), self.shown)
    }

    /// The jobs the panel lists, oldest first; empty while it is hidden.
    pub fn visible(&self) -> &[Job] {
        if self.shown {
            &self.jobs
        } else {
            &[]
        }
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Whether the clock still matters: a job runs (its gate) or lingers
    /// as Complete. Failures wait for the user.
    pub fn timed(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| !matches!(j.status, JobStatus::Failed(_)))
    }

    /// Every job, shown or not, oldest first.
    pub fn all(&self) -> &[Job] {
        &self.jobs
    }

    /// Clears one finished job (its row's Dismiss, `clearOperation`).
    pub fn clear(&mut self, id: u64) {
        self.jobs
            .retain(|j| j.id != id || j.status == JobStatus::Running);
    }

    /// Hides the panel (its close button) without touching running jobs.
    pub fn dismiss(&mut self) {
        self.shown = false;
        self.jobs.retain(|j| j.status == JobStatus::Running);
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

    #[test]
    fn clearing_removes_a_finished_job_and_never_a_running_one() {
        let t0 = Instant::now();
        let mut jobs = Jobs::default();
        let done = jobs.start(JobKind::Copy, "a".into(), t0);
        let running = jobs.start(JobKind::Copy, "b".into(), t0);
        jobs.finish(done, Ok(()), false, t0);
        jobs.clear(running);
        jobs.clear(done);
        jobs.clear(999);
        let left: Vec<u64> = jobs.all().iter().map(|j| j.id).collect();
        assert_eq!(left, [running]);
    }

    #[test]
    fn a_quick_job_never_shows_the_panel() {
        let t0 = Instant::now();
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "a.txt".into(), t0);
        jobs.tick(t0 + Duration::from_millis(500));
        jobs.finish(id, Ok(()), false, t0 + Duration::from_millis(600));
        jobs.tick(t0 + Duration::from_millis(700));
        assert!(jobs.visible().is_empty(), "under the gate: no panel");
        jobs.tick(t0 + Duration::from_secs(5));
        assert!(jobs.is_empty());
    }

    #[test]
    fn a_slow_job_shows_progress_then_complete_then_leaves() {
        let t0 = Instant::now();
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "3 items".into(), t0);
        jobs.item_done(id, 0, 3);
        jobs.bytes(id, 1, 3, 50, 100);
        assert!(jobs.tick(t0 + GATE));
        let job = &jobs.visible()[0];
        assert_eq!(job.kind.running_label(), "Copying");
        assert_eq!(job.percent, Some(50.));
        jobs.finish(id, Ok(()), false, t0 + Duration::from_secs(2));
        assert_eq!(jobs.visible()[0].status, JobStatus::Complete);
        assert_eq!(jobs.visible()[0].percent, Some(100.));
        jobs.tick(t0 + Duration::from_secs(2) + LINGER);
        assert!(jobs.visible().is_empty() && jobs.is_empty());
    }

    /// DLG-8 (`operations.svelte.ts`): a completed job lingers 1500ms; a
    /// failure shows the panel at once, under the gate too, and stays
    /// until it is cleared.
    #[test]
    fn a_failure_shows_at_once_and_stays_until_cleared() {
        let t0 = Instant::now();
        let mut jobs = Jobs::default();
        let done = jobs.start(JobKind::Copy, "a".into(), t0);
        let failed = jobs.start(JobKind::Compress, "b".into(), t0);
        jobs.finish(done, Ok(()), false, t0);
        jobs.finish(failed, Err("disk full".into()), false, t0);
        jobs.tick(t0);
        assert_eq!(jobs.visible().len(), 2, "shown at once, under the gate");
        jobs.tick(t0 + Duration::from_millis(1499));
        assert_eq!(jobs.visible().len(), 2);
        assert!(jobs.timed(), "the Complete job still lingers");
        jobs.tick(t0 + Duration::from_millis(1500));
        let left: Vec<u64> = jobs.visible().iter().map(|j| j.id).collect();
        assert_eq!(left, [failed], "Complete lingers 1500ms");
        assert!(!jobs.timed(), "a failure alone needs no clock");
        jobs.tick(t0 + Duration::from_secs(3600));
        assert_eq!(jobs.visible().len(), 1, "the failure stays");
        jobs.clear(failed);
        jobs.tick(t0 + Duration::from_secs(3600));
        assert!(jobs.visible().is_empty() && jobs.is_empty());
    }

    #[test]
    fn a_cancelled_job_leaves_at_once_and_reports_nothing() {
        let t0 = Instant::now();
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Move, "a".into(), t0);
        jobs.tick(t0 + GATE);
        jobs.finish(id, Ok(()), true, t0 + GATE);
        jobs.tick(t0 + GATE);
        assert!(jobs.visible().is_empty());
    }

    #[test]
    fn progress_is_clamped_and_empty_totals_are_complete() {
        assert_eq!(percent(5., 2), 100.);
        assert_eq!(percent(0., 0), 100.);
        let mut jobs = Jobs::default();
        let id = jobs.start(JobKind::Copy, "a".into(), Instant::now());
        jobs.bytes(id, 0, 1, 10, 0);
        jobs.tick(Instant::now() + GATE);
        assert_eq!(jobs.visible()[0].percent, Some(0.));
    }
}
