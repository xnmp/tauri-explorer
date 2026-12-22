//! Background jobs as data (ADR 0033): the durable package job records the
//! shared job bridge publishes (`domain/native-plugin-jobs.ts`), the
//! elapsed-time estimate image jobs show (`domain/image-job-progress.ts`)
//! and their cost line (`domain/job-presentation.ts`). Pure: times are
//! milliseconds since the epoch, passed in.

use serde::Deserialize;

pub use explorer_platform::service_state::job::{JobRecord, JobState};

/// Terminal, or parked by Stop/Discard (`nativeJobSettled`): no longer
/// active, and dismissable.
pub fn settled(job: &JobRecord) -> bool {
    job.state.terminal()
        || job.state == JobState::NeedsAttention
            && matches!(
                job.phase.as_deref(),
                Some("stopped" | "provider_result_discarded")
            )
}

fn same_identity(a: &JobRecord, b: &JobRecord) -> bool {
    a.job_key == b.job_key
        && a.job_id == b.job_id
        && a.kind == b.kind
        && a.operation_id == b.operation_id
        && a.owner.package_id == b.owner.package_id
        && (b.ownership_epoch > a.ownership_epoch
            || b.ownership_epoch == a.ownership_epoch && a.owner == b.owner)
        && (a.estimate_key.is_none() || a.estimate_key == b.estimate_key)
        && a.origin_window == b.origin_window
        && a.created_at_ms == b.created_at_ms
}

/// One `plugin-jobs:changed` payload (`NativeJobEvent`). The host's store
/// validates every record it publishes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NativeEvent {
    Updated {
        job: Box<JobRecord>,
    },
    #[serde(rename_all = "camelCase")]
    Dismissed {
        job_key: String,
        revision: u64,
    },
}

/// One `plugin_jobs_snapshot` reply (`NativeJobSnapshot`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NativeSnapshot {
    pub watermark: u64,
    pub jobs: Vec<JobRecord>,
}

const MAX_ACTIVE: usize = 128;
const MAX_SETTLED: usize = 256;
const MAX_TOMBSTONES: usize = 1024;

/// What the shell knows of the durable jobs (`NativeJobView`): records in
/// arrival order, ordered by the host's revisions; a dismissal leaves a
/// tombstone so a late, older update cannot bring the job back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NativeView {
    pub baseline: u64,
    pub jobs: Vec<JobRecord>,
    pub tombstones: Vec<(String, u64)>,
    /// Tombstones were trimmed: the next snapshot must be adopted.
    pub needs_snapshot: bool,
}

impl NativeView {
    pub fn get(&self, key: &str) -> Option<&JobRecord> {
        self.jobs.iter().find(|r| r.job_key == key)
    }

    fn tombstone(&self, key: &str) -> u64 {
        self.tombstones
            .iter()
            .find(|(k, _)| k == key)
            .map_or(0, |(_, r)| *r)
    }

    fn observed(&self) -> u64 {
        self.jobs
            .iter()
            .map(|r| r.revision)
            .chain(self.tombstones.iter().map(|(_, r)| *r))
            .fold(self.baseline, u64::max)
    }

    /// Adopts a snapshot unless it is older than what was already observed
    /// (`adoptNativeSnapshot`). Returns whether it was adopted.
    pub fn adopt(&mut self, snapshot: NativeSnapshot) -> bool {
        if snapshot.watermark < self.observed() {
            return false;
        }
        *self = Self {
            baseline: snapshot.watermark,
            jobs: snapshot.jobs,
            tombstones: Vec::new(),
            needs_snapshot: false,
        };
        true
    }

    /// Applies one event under the host's ordering rules
    /// (`mergeNativeJobEvent`). Returns whether anything changed.
    pub fn merge(&mut self, event: NativeEvent) -> bool {
        let (key, revision) = match &event {
            NativeEvent::Updated { job: r } => (r.job_key.clone(), r.revision),
            NativeEvent::Dismissed { job_key, revision } => (job_key.clone(), *revision),
        };
        if revision <= self.baseline
            || revision <= self.tombstone(&key)
            || revision <= self.get(&key).map_or(0, |r| r.revision)
        {
            return false;
        }
        match event {
            NativeEvent::Dismissed { .. } => {
                if self.get(&key).is_some_and(|r| !settled(r)) {
                    return false;
                }
                self.jobs.retain(|r| r.job_key != key);
                self.set_tombstone(key, revision);
            }
            NativeEvent::Updated { job: next } => {
                let previous = self.get(&key);
                // The host verifies a late acknowledged result before it
                // repairs settled presentation; Completed never regresses.
                let was_completed = previous.is_some_and(|p| p.state == JobState::Completed);
                let recovered = !was_completed
                    && next.state == JobState::Completed
                    && next.output_path.is_some();
                let consumer_removed = !was_completed
                    && next.state == JobState::Error
                    && next.phase.as_deref() == Some("consumer_removed")
                    && next.error.is_some();
                if let Some(p) = previous {
                    if !same_identity(p, &next)
                        || p.state.terminal()
                            && p.state != next.state
                            && !recovered
                            && !consumer_removed
                    {
                        return false;
                    }
                }
                if self.jobs.iter().any(|r| {
                    r.job_key != key
                        && (r.job_id == next.job_id
                            || r.owner.package_id == next.owner.package_id
                                && r.operation_id == next.operation_id)
                }) {
                    return false;
                }
                if previous.is_none()
                    && !settled(&next)
                    && self.jobs.iter().filter(|r| !settled(r)).count() >= MAX_ACTIVE
                {
                    return false;
                }
                match self.jobs.iter_mut().find(|r| r.job_key == key) {
                    Some(slot) => *slot = *next,
                    None => self.jobs.push(*next),
                }
                let mut finished: Vec<(u64, String)> = self
                    .jobs
                    .iter()
                    .filter(|r| settled(r))
                    .map(|r| (r.revision, r.job_key.clone()))
                    .collect();
                finished.sort();
                let excess = finished.len().saturating_sub(MAX_SETTLED);
                for (revision, key) in finished.into_iter().take(excess) {
                    self.jobs.retain(|r| r.job_key != key);
                    self.set_tombstone(key, revision);
                }
            }
        }
        if self.tombstones.len() > MAX_TOMBSTONES {
            self.tombstones.sort_by_key(|(_, r)| *r);
            let excess = self.tombstones.len() - MAX_TOMBSTONES;
            for (_, revision) in self.tombstones.drain(..excess) {
                self.baseline = self.baseline.max(revision);
            }
            self.needs_snapshot = true;
        }
        true
    }

    fn set_tombstone(&mut self, key: String, revision: u64) {
        match self.tombstones.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = revision,
            None => self.tombstones.push((key, revision)),
        }
    }
}

// ── Image job timing (`image-job-progress.ts`) ───────────────────────────

/// A package job's timing: its duration ends when the host settled it,
/// never at a later update.
pub fn timing(job: &JobRecord) -> Timing {
    let settled = settled(job);
    Timing {
        source: job.kind.clone(),
        estimate_key: job.estimate_key.clone(),
        model_estimate_ms: job.model_estimate_ms,
        completed: job.state == JobState::Completed,
        settled,
        start_ms: job.created_at_ms,
        end_ms: job.settled_at_ms.filter(|_| settled),
    }
}

/// What an elapsed-time estimate reads of a job.
#[derive(Debug, Clone, PartialEq)]
pub struct Timing {
    /// The job's kind (`nano-banana`, `upscale`, a package's kind).
    pub source: String,
    pub estimate_key: Option<String>,
    pub model_estimate_ms: Option<u64>,
    pub completed: bool,
    pub settled: bool,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
}

/// An estimate from elapsed time, never provider-reported progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub expected_ms: u64,
    pub percent: u8,
    pub remaining_ms: u64,
    pub overdue: bool,
}

const SAMPLE_LIMIT: usize = 20;
const MIN_SAMPLES: usize = 3;
const DEFAULT_MS: u64 = 120_000;

/// How long a job has run: now − start while active, the frozen end −
/// start once settled, `None` for a settled job with no recorded end.
pub fn duration(job: &Timing, now_ms: u64) -> Option<u64> {
    let end = if job.settled { job.end_ms? } else { now_ms };
    Some(end.saturating_sub(job.start_ms))
}

fn median(samples: &[&Timing]) -> Option<u64> {
    if samples.len() < MIN_SAMPLES {
        return None;
    }
    let mut recent: Vec<&&Timing> = samples.iter().collect();
    recent.sort_by_key(|t| t.end_ms);
    let start = recent.len().saturating_sub(SAMPLE_LIMIT);
    let mut durations: Vec<u64> = recent[start..]
        .iter()
        .map(|t| t.end_ms.unwrap_or(0) - t.start_ms)
        .collect();
    durations.sort_unstable();
    let middle = durations.len() / 2;
    Some(if durations.len() % 2 == 1 {
        durations[middle]
    } else {
        (durations[middle - 1] + durations[middle]) / 2
    })
}

fn estimated(job: &Timing, history: &[Timing], now_ms: u64) -> u64 {
    let samples: Vec<&Timing> = history
        .iter()
        .filter(|t| !std::ptr::eq(*t, job) && t != &job)
        .filter(|t| t.source == job.source && t.completed)
        .filter(|t| {
            t.end_ms.is_some_and(|end| {
                end <= now_ms
                    && end >= t.start_ms
                    && (1_000..=3_600_000).contains(&(end - t.start_ms))
            })
        })
        .collect();
    let keyed = job.estimate_key.as_ref().and_then(|key| {
        let same: Vec<&Timing> = samples
            .iter()
            .copied()
            .filter(|t| t.estimate_key.as_ref() == Some(key))
            .collect();
        median(&same)
    });
    keyed.or_else(|| median(&samples)).unwrap_or(DEFAULT_MS)
}

/// `imageJobProgress`: capped at 95% until a result arrives.
pub fn progress(job: &Timing, history: &[Timing], now_ms: u64) -> Progress {
    let expected_ms = job
        .model_estimate_ms
        .unwrap_or_else(|| estimated(job, history, now_ms))
        .max(1);
    let known = duration(job, now_ms).unwrap_or(0);
    Progress {
        expected_ms,
        percent: if job.completed {
            100
        } else {
            (known * 100 / expected_ms).min(95) as u8
        },
        remaining_ms: expected_ms.saturating_sub(known),
        overdue: known >= expected_ms,
    }
}

/// `imageJobEstimateLabel`.
pub fn estimate_label(p: &Progress) -> String {
    if p.overdue {
        "Estimate · longer than usual".into()
    } else {
        format!("Estimate · ~{} remaining", format_duration(p.remaining_ms))
    }
}

/// `formatJobDuration`: "45s", "1m 1s".
pub fn format_duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 60 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

/// A running row's `(percent, label)`.
pub fn estimate(job: &Timing, history: &[Timing], now_ms: u64) -> (u8, String) {
    let p = progress(job, history, now_ms);
    (p.percent, estimate_label(&p))
}

/// A row's timing line: "1m 1s elapsed", with the cost after it, or the
/// cost alone when the duration is unknown.
pub fn elapsed_label(job: &Timing, cost: &str, now_ms: u64) -> Option<String> {
    let elapsed = duration(job, now_ms).map(|ms| format!("{} elapsed", format_duration(ms)));
    match (elapsed, cost) {
        (elapsed, "") => elapsed,
        (Some(elapsed), cost) => Some(format!("{elapsed} · {cost}")),
        (None, cost) => Some(cost.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use explorer_platform::service_state::job;
    use serde_json::{json, Value};

    fn event(value: Value) -> Option<NativeEvent> {
        serde_json::from_value(value).ok()
    }

    fn snapshot(watermark: u64, jobs: Vec<Value>) -> Option<NativeSnapshot> {
        serde_json::from_value(
            json!({"originWindow": "main", "watermark": watermark, "jobs": jobs}),
        )
        .ok()
    }

    fn record(n: u8, revision: u64, state: &str) -> Value {
        json!({
            "jobKey": format!("{:0>48}", format!("{n:x}")),
            "owner": {"packageId": "consumer", "digest": "b".repeat(64), "incarnation": 1},
            "operationId": format!("op-{n}"), "jobId": 9000 + u64::from(n),
            "kind": "openai-image", "label": format!("job-{n}.png"),
            "originWindow": "main", "revision": revision,
            "createdAtMs": 1000, "updatedAtMs": 2000, "state": state,
        })
    }

    fn updated(n: u8, revision: u64, state: &str) -> NativeEvent {
        event(json!({"type": "updated", "job": record(n, revision, state)})).unwrap()
    }

    fn view(records: Vec<Value>, watermark: u64) -> NativeView {
        let mut v = NativeView::default();
        assert!(v.adopt(snapshot(watermark, records).unwrap()));
        v
    }

    #[test]
    fn malformed_records_and_snapshots_are_refused() {
        let mut bad = record(1, 1, "running");
        bad["state"] = json!("exploded");
        assert!(event(json!({"type": "updated", "job": bad})).is_none());
        assert!(event(json!({"type": "dismissed", "jobKey": "x"})).is_none());
        assert!(event(Value::Null).is_none());
        assert!(snapshot(1, vec![bad]).is_none());
    }

    #[test]
    fn stale_events_and_older_snapshots_never_regress_a_job() {
        let mut v = view(vec![record(1, 1, "recovering")], 1);
        assert!(v.merge(updated(1, 2, "completed")));
        assert!(
            !v.merge(updated(1, 3, "running")),
            "Completed never regresses"
        );
        assert!(!v.merge(updated(1, 2, "completed")), "a repeat is ignored");
        let older = snapshot(1, vec![record(1, 1, "recovering")]).unwrap();
        assert!(!v.adopt(older), "an older snapshot is not adopted");
        assert_eq!(v.jobs[0].state, JobState::Completed);
    }

    #[test]
    fn a_late_acknowledged_result_replaces_settled_history() {
        let mut stopped = record(1, 1, "discarded");
        stopped["phase"] = json!("stopped");
        let mut v = view(vec![stopped], 1);
        let mut late = record(1, 2, "completed");
        late["outputPath"] = json!("/recovered/late.png");
        let late = event(json!({"type": "updated", "job": late})).unwrap();
        assert!(v.merge(late));
        assert_eq!(v.jobs[0].state, JobState::Completed);
        assert_eq!(
            v.jobs[0].output_path.as_deref(),
            Some("/recovered/late.png")
        );
    }

    #[test]
    fn a_forged_owner_or_an_active_dismissal_is_ignored() {
        let mut v = view(vec![record(1, 1, "running")], 1);
        let mut forged = record(1, 2, "completed");
        forged["owner"]["packageId"] = json!("intruder");
        let forged = event(json!({"type": "updated", "job": forged})).unwrap();
        assert!(!v.merge(forged));
        let dismiss = |revision| NativeEvent::Dismissed {
            job_key: format!("{:0>48}", "1"),
            revision,
        };
        assert!(!v.merge(dismiss(3)), "a running job is not dismissed");
        assert!(v.merge(updated(1, 4, "completed")));
        assert!(v.merge(dismiss(5)));
        assert!(v.jobs.is_empty());
        assert!(!v.merge(updated(1, 4, "completed")), "the tombstone holds");
    }

    #[test]
    fn parked_jobs_are_settled_and_states_read_as_the_webview_labels() {
        let mut parked =
            serde_json::from_value::<JobRecord>(record(1, 1, "needs_attention")).unwrap();
        assert!(!settled(&parked));
        parked.phase = Some("stopped".into());
        assert!(settled(&parked));
        assert_eq!(
            JobState::Recovering.label(),
            "Recovering original operation"
        );
        assert_eq!(JobState::Discarded.label(), "Discarded");
        assert!(JobState::Accepting.cancellable() && !JobState::Completed.cancellable());
    }

    fn timing(source: &str, key: Option<&str>, start: u64, end: Option<u64>) -> Timing {
        Timing {
            source: source.into(),
            estimate_key: key.map(Into::into),
            model_estimate_ms: None,
            completed: end.is_some(),
            settled: end.is_some(),
            start_ms: start,
            end_ms: end,
        }
    }

    #[test]
    fn the_estimate_uses_the_matching_cohort_and_stays_overdue_until_a_result() {
        let now = 1_000_000;
        let mut history: Vec<Timing> = (0..3)
            .map(|i| timing("img", Some("fast"), i * 10, Some(i * 10 + 40_000)))
            .chain((0..3).map(|i| timing("img", Some("slow"), i * 10, Some(i * 10 + 200_000))))
            .collect();
        let job = timing("img", Some("fast"), now - 20_000, None);
        history.push(job.clone());
        let p = progress(&job, &history, now);
        assert_eq!(estimate_label(&p), "Estimate · ~20s remaining");
        assert_eq!(p.percent, 50);
        let p = progress(&job, &history, now + 25_000);
        assert_eq!(estimate_label(&p), "Estimate · longer than usual");
        assert_eq!(p.percent, 95, "capped until a result arrives");
        // Without enough samples: the two-minute default.
        let lone = timing("other", None, now, None);
        assert_eq!(progress(&lone, &history, now + 61_000).percent, 50);
    }

    #[test]
    fn a_settled_job_freezes_its_elapsed_time() {
        let done = timing("img", None, 0, Some(61_000));
        assert_eq!(duration(&done, 500_000), Some(61_000));
        assert_eq!(format_duration(61_000), "1m 1s");
        assert_eq!(format_duration(45_999), "45s");
        let mut lost = done.clone();
        lost.end_ms = None;
        assert_eq!(duration(&lost, 500_000), None, "never a growing figure");
    }

    #[test]
    fn costs_format_as_exact_decimals() {
        let format_cost = |v: &Value| job::cost(v).map_or_else(String::new, |cost| cost.format());
        let cost = |amount: &str, estimated: bool| json!({"amount": amount, "currency": "USD", "estimated": estimated, "source": "bfl.credits"});
        assert_eq!(format_cost(&cost("0.075", false)), "US$0.08");
        assert_eq!(format_cost(&cost("0.005", true)), "≈<US$0.01");
        assert_eq!(format_cost(&cost("12", false)), "US$12.00");
        assert_eq!(format_cost(&cost("0.1234567", false)), "", "over 6 places");
        assert_eq!(format_cost(&cost("-1", false)), "");
        assert_eq!(format_cost(&json!({"amount": "1"})), "");
    }
}
