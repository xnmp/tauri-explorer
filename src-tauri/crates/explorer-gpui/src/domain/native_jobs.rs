//! Background jobs as data (ADR 0033): the durable package job records the
//! shared job bridge publishes (`domain/native-plugin-jobs.ts`), the
//! elapsed-time estimate image jobs show (`domain/image-job-progress.ts`)
//! and their cost line (`domain/job-presentation.ts`). Pure: times are
//! milliseconds since the epoch, passed in.

use serde::Deserialize;
use serde_json::Value;

/// A durable job's state (`NativeJobState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeState {
    Accepting,
    Running,
    Recovering,
    NeedsAttention,
    Completed,
    Error,
    Cancelled,
    Discarded,
}

impl NativeState {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Error | Self::Cancelled | Self::Discarded
        )
    }

    /// The row's state text (`jobStateLabel`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Accepting => "Preparing",
            Self::Running => "Generating",
            Self::Recovering | Self::NeedsAttention => "Recovering original operation",
            Self::Completed => "Complete",
            Self::Error => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Discarded => "Discarded",
        }
    }

    /// Whether Cancel is offered (`accepting`, `running`, `recovering`).
    pub fn cancellable(self) -> bool {
        matches!(self, Self::Accepting | Self::Running | Self::Recovering)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeOwner {
    pub package_id: String,
    pub digest: String,
    pub incarnation: u64,
}

/// One durable package job (`NativeJobRecord`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeRecord {
    pub job_key: String,
    pub owner: NativeOwner,
    pub operation_id: String,
    pub job_id: u64,
    #[serde(default)]
    pub ownership_epoch: Option<u64>,
    #[serde(default)]
    pub estimate_key: Option<String>,
    #[serde(default)]
    pub model_estimate_ms: Option<u64>,
    #[serde(default)]
    pub cost: Option<Value>,
    pub kind: String,
    pub label: String,
    pub origin_window: String,
    pub revision: u64,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default)]
    pub settled_at_ms: Option<u64>,
    pub state: NativeState,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

const MAX_SAFE: u64 = (1 << 53) - 1;

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn id(s: &str, limit: usize) -> bool {
    !s.is_empty()
        && s.len() <= limit
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn bounded(s: &str, limit: usize) -> bool {
    s.len() <= limit && !s.contains('\0')
}

fn printable(s: &str, limit: usize) -> bool {
    !s.is_empty() && s.len() <= limit && s.bytes().all(|b| (b'!'..=b'~').contains(&b))
}

impl NativeRecord {
    /// The host's record shape rules (`validNativeJob`): anything else is
    /// dropped, never drawn.
    pub fn valid(&self) -> bool {
        let safe = |v: u64| v <= MAX_SAFE;
        hex(&self.job_key, 48)
            && id(&self.owner.package_id, 256)
            && hex(&self.owner.digest, 64)
            && (1..=MAX_SAFE).contains(&self.owner.incarnation)
            && id(&self.operation_id, 128)
            && id(&self.kind, 128)
            && (1..=MAX_SAFE).contains(&self.job_id)
            && (1..=MAX_SAFE).contains(&self.revision)
            && self.ownership_epoch.is_none_or(safe)
            && safe(self.created_at_ms)
            && safe(self.updated_at_ms)
            && self.settled_at_ms.is_none_or(safe)
            && self
                .estimate_key
                .as_deref()
                .is_none_or(|k| printable(k, 128))
            && self
                .model_estimate_ms
                .is_none_or(|ms| (1_000..=3_600_000).contains(&ms))
            && !self.label.is_empty()
            && self.label.chars().count() <= 256
            && !self.label.chars().any(char::is_control)
            && printable(&self.origin_window, 128)
            && self.phase.as_deref().is_none_or(|p| bounded(p, 128))
            && self.error.as_deref().is_none_or(|e| bounded(e, 2048))
            && self.output_path.as_deref().is_none_or(|p| bounded(p, 4096))
    }

    /// Terminal, or parked by Stop/Discard (`nativeJobSettled`): no longer
    /// active, and dismissable.
    pub fn settled(&self) -> bool {
        self.state.terminal()
            || self.state == NativeState::NeedsAttention
                && matches!(
                    self.phase.as_deref(),
                    Some("stopped" | "provider_result_discarded")
                )
    }

    fn same_identity(&self, next: &Self) -> bool {
        let (a, b) = (self, next);
        let epoch = |r: &Self| r.ownership_epoch.unwrap_or(0);
        a.job_key == b.job_key
            && a.job_id == b.job_id
            && a.kind == b.kind
            && a.operation_id == b.operation_id
            && a.owner.package_id == b.owner.package_id
            && (epoch(b) > epoch(a)
                || epoch(b) == epoch(a)
                    && a.owner.digest == b.owner.digest
                    && a.owner.incarnation == b.owner.incarnation)
            && (a.estimate_key.is_none() || a.estimate_key == b.estimate_key)
            && a.origin_window == b.origin_window
            && a.created_at_ms == b.created_at_ms
    }
}

/// One `plugin-jobs:changed` payload (`NativeJobEvent`).
#[derive(Debug, Clone, PartialEq)]
pub enum NativeEvent {
    Updated(Box<NativeRecord>),
    Dismissed { job_key: String, revision: u64 },
}

impl NativeEvent {
    /// Reads a payload; a malformed one is `None` (`validNativeEvent`).
    pub fn parse(value: &Value) -> Option<Self> {
        match value.get("type")?.as_str()? {
            "updated" => {
                let record: NativeRecord =
                    serde_json::from_value(value.get("job")?.clone()).ok()?;
                record.valid().then(|| Self::Updated(Box::new(record)))
            }
            "dismissed" => {
                let job_key = value.get("jobKey")?.as_str()?.to_string();
                let revision = value.get("revision")?.as_u64()?;
                (hex(&job_key, 48) && (1..=MAX_SAFE).contains(&revision))
                    .then_some(Self::Dismissed { job_key, revision })
            }
            _ => None,
        }
    }
}

/// One `plugin_jobs_snapshot` reply (`NativeJobSnapshot`).
#[derive(Debug, Clone, PartialEq)]
pub struct NativeSnapshot {
    pub watermark: u64,
    pub jobs: Vec<NativeRecord>,
}

impl NativeSnapshot {
    /// Reads a reply; a malformed one is `None` (`validNativeSnapshot`).
    pub fn parse(value: &Value) -> Option<Self> {
        if !printable(value.get("originWindow")?.as_str()?, 128) {
            return None;
        }
        let watermark = value
            .get("watermark")?
            .as_u64()
            .filter(|w| *w <= MAX_SAFE)?;
        let raw = value.get("jobs")?.as_array()?;
        if raw.len() > 384 {
            return None;
        }
        let mut jobs: Vec<NativeRecord> = Vec::with_capacity(raw.len());
        for item in raw {
            let r: NativeRecord = serde_json::from_value(item.clone()).ok()?;
            let duplicate = jobs.iter().any(|j| {
                j.job_key == r.job_key
                    || j.job_id == r.job_id
                    || j.owner.package_id == r.owner.package_id && j.operation_id == r.operation_id
            });
            if !r.valid() || r.revision > watermark || duplicate {
                return None;
            }
            jobs.push(r);
        }
        Some(Self { watermark, jobs })
    }
}

const MAX_ACTIVE: usize = 128;
const MAX_SETTLED: usize = 256;
const MAX_TOMBSTONES: usize = 1024;

/// What the window knows of the durable jobs (`NativeJobView`): records in
/// arrival order, ordered by the host's revisions; a dismissal leaves a
/// tombstone so a late, older update cannot bring the job back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NativeView {
    pub baseline: u64,
    pub jobs: Vec<NativeRecord>,
    pub tombstones: Vec<(String, u64)>,
    /// Tombstones were trimmed: the next snapshot must be adopted.
    pub needs_snapshot: bool,
}

impl NativeView {
    fn get(&self, key: &str) -> Option<&NativeRecord> {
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
            NativeEvent::Updated(r) => (r.job_key.clone(), r.revision),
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
                if self.get(&key).is_some_and(|r| !r.settled()) {
                    return false;
                }
                self.jobs.retain(|r| r.job_key != key);
                self.set_tombstone(key, revision);
            }
            NativeEvent::Updated(next) => {
                let previous = self.get(&key);
                // The host verifies a late acknowledged result before it
                // repairs settled presentation; Completed never regresses.
                let was_completed = previous.is_some_and(|p| p.state == NativeState::Completed);
                let recovered = !was_completed
                    && next.state == NativeState::Completed
                    && next.output_path.is_some();
                let consumer_removed = !was_completed
                    && next.state == NativeState::Error
                    && next.phase.as_deref() == Some("consumer_removed")
                    && next.error.is_some();
                if let Some(p) = previous {
                    if !p.same_identity(&next)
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
                    && !next.settled()
                    && self.jobs.iter().filter(|r| !r.settled()).count() >= MAX_ACTIVE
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
                    .filter(|r| r.settled())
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
    /// `None` when a settled job's end was never recorded.
    pub elapsed_ms: Option<u64>,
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
    let elapsed_ms = duration(job, now_ms);
    let known = elapsed_ms.unwrap_or(0);
    Progress {
        expected_ms,
        elapsed_ms,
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

/// `formatJobCost`: an exact decimal (never a float), "US$0.08",
/// "≈<US$0.01"; empty for a malformed cost.
pub fn format_cost(cost: &Value) -> String {
    let Some(obj) = cost.as_object() else {
        return String::new();
    };
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "amount" | "currency" | "estimated" | "source"))
    {
        return String::new();
    }
    let (Some(amount), Some(currency), Some(estimated), Some(source)) = (
        obj.get("amount").and_then(Value::as_str),
        obj.get("currency").and_then(Value::as_str),
        obj.get("estimated").and_then(Value::as_bool),
        obj.get("source").and_then(Value::as_str),
    ) else {
        return String::new();
    };
    let (whole, fraction) = amount.split_once('.').unwrap_or((amount, ""));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole)
        || amount.contains('.') && (!digits(fraction) || fraction.len() > 6)
        || whole.len() > 12
        || currency.len() != 3
        || !currency.bytes().all(|b| b.is_ascii_uppercase())
        || source.is_empty()
        || source.chars().count() > 64
        || source.chars().any(char::is_control)
    {
        return String::new();
    }
    let micros: u128 = whole.parse::<u128>().unwrap_or(0) * 1_000_000
        + format!("{fraction:0<6}").parse::<u128>().unwrap_or(0);
    let prefix = if estimated { "≈" } else { "" };
    let symbol = if currency == "USD" {
        "US$".to_string()
    } else {
        format!("{currency} ")
    };
    if currency == "USD" && micros > 0 && micros < 10_000 {
        return format!("{prefix}<{symbol}0.01");
    }
    let cents = (micros + 5_000) / 10_000;
    format!("{prefix}{symbol}{}.{:02}", cents / 100, cents % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        NativeEvent::parse(&json!({"type": "updated", "job": record(n, revision, state)})).unwrap()
    }

    fn view(records: Vec<Value>, watermark: u64) -> NativeView {
        let mut v = NativeView::default();
        let snap = NativeSnapshot::parse(
            &json!({"originWindow": "main", "watermark": watermark, "jobs": records}),
        )
        .unwrap();
        assert!(v.adopt(snap));
        v
    }

    #[test]
    fn malformed_records_and_snapshots_are_refused() {
        let mut bad = record(1, 1, "running");
        bad["jobKey"] = json!("short");
        assert!(NativeEvent::parse(&json!({"type": "updated", "job": bad})).is_none());
        let mut bad = record(1, 1, "running");
        bad["state"] = json!("exploded");
        assert!(NativeEvent::parse(&json!({"type": "updated", "job": bad})).is_none());
        assert!(
            NativeEvent::parse(&json!({"type": "dismissed", "jobKey": "x", "revision": 1}))
                .is_none()
        );
        assert!(NativeEvent::parse(&Value::Null).is_none());
        // A record newer than its snapshot's watermark, or a duplicate id.
        assert!(NativeSnapshot::parse(
            &json!({"originWindow": "main", "watermark": 1, "jobs": [record(1, 2, "running")]})
        )
        .is_none());
        let mut twin = record(2, 1, "running");
        twin["jobId"] = json!(9001);
        assert!(NativeSnapshot::parse(
            &json!({"originWindow": "main", "watermark": 3, "jobs": [record(1, 1, "running"), twin]})
        )
        .is_none());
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
        let older = NativeSnapshot::parse(
            &json!({"originWindow": "main", "watermark": 1, "jobs": [record(1, 1, "recovering")]}),
        )
        .unwrap();
        assert!(!v.adopt(older), "an older snapshot is not adopted");
        assert_eq!(v.jobs[0].state, NativeState::Completed);
    }

    #[test]
    fn a_late_acknowledged_result_replaces_settled_history() {
        let mut stopped = record(1, 1, "discarded");
        stopped["phase"] = json!("stopped");
        let mut v = view(vec![stopped], 1);
        let mut late = record(1, 2, "completed");
        late["outputPath"] = json!("/recovered/late.png");
        let late = NativeEvent::parse(&json!({"type": "updated", "job": late})).unwrap();
        assert!(v.merge(late));
        assert_eq!(v.jobs[0].state, NativeState::Completed);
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
        let forged = NativeEvent::parse(&json!({"type": "updated", "job": forged})).unwrap();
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
            serde_json::from_value::<NativeRecord>(record(1, 1, "needs_attention")).unwrap();
        assert!(!parked.settled());
        parked.phase = Some("stopped".into());
        assert!(parked.settled());
        assert_eq!(
            NativeState::Recovering.label(),
            "Recovering original operation"
        );
        assert_eq!(NativeState::Discarded.label(), "Discarded");
        assert!(NativeState::Accepting.cancellable() && !NativeState::Completed.cancellable());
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
        let cost = |amount: &str, estimated: bool| json!({"amount": amount, "currency": "USD", "estimated": estimated, "source": "bfl.credits"});
        assert_eq!(format_cost(&cost("0.075", false)), "US$0.08");
        assert_eq!(format_cost(&cost("0.005", true)), "≈<US$0.01");
        assert_eq!(format_cost(&cost("12", false)), "US$12.00");
        assert_eq!(format_cost(&cost("0.1234567", false)), "", "over 6 places");
        assert_eq!(format_cost(&cost("-1", false)), "");
        assert_eq!(format_cost(&json!({"amount": "1"})), "");
    }
}
