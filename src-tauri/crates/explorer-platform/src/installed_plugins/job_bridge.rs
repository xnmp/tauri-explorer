//! Durable host-qualified jobs. Backend notifications never author ownership.
use super::{
    backend::{self, Broker, CallLease},
    service_host,
};
use crate::{
    error::AppError,
    service_state::{
        job::{JobRecord, JobState},
        model::PackageGeneration,
        Store,
    },
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
fn error(message: &str) -> AppError {
    AppError::Other(message.into())
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(9_007_199_254_740_991) as u64
}
fn opaque(bytes: usize) -> Result<String, AppError> {
    let mut value = vec![0; bytes];
    getrandom::fill(&mut value)
        .map_err(|_| error("Could not allocate background operation identity"))?;
    Ok(hex::encode(value))
}
static BOOT: OnceLock<String> = OnceLock::new();
static RECONCILER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
static AUTO_RECONCILER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
/// Wakes both background loops, by counting: for shutdown, so joining them
/// never waits out a poll interval (#2045), and when a backend starts.
static LOOP_WAKE: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
const LOOP_INTERVAL: Duration = Duration::from_secs(2);
/// Between the passes that find nothing to do while no backend runs. Work
/// comes from a backend, whose start ends the wait; this bounds how long
/// anything else is left (#2437).
const IDLE_INTERVAL: Duration = Duration::from_secs(60);
/// Runs `pass`, which says whether it leaves anything to follow, until
/// `closing`.
fn run_passes(
    signal: &(Mutex<u64>, Condvar),
    mut pass: impl FnMut() -> bool,
    closing: impl Fn() -> bool,
) {
    let (lock, wake) = signal;
    let mut seen = *lock.lock().unwrap_or_else(|e| e.into_inner());
    while !closing() {
        let interval = match pass() {
            true => LOOP_INTERVAL,
            false => IDLE_INTERVAL,
        };
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        // CLOSING is set before `shutdown` notifies under this mutex, so a pass
        // that checked it just before shutdown cannot miss the wake-up; the
        // count tells of a backend that started since the last wait.
        let (count, _) = wake
            .wait_timeout_while(guard, interval, |count| !closing() && *count == seen)
            .unwrap_or_else(|e| e.into_inner());
        seen = *count;
    }
}
/// Ends both loops' wait.
pub(super) fn wake() {
    signal(&LOOP_WAKE);
}
fn signal((lock, wake): &(Mutex<u64>, Condvar)) {
    *lock.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    wake.notify_all();
}
pub(super) fn origin(label: &str) -> Result<String, AppError> {
    if label.len() > 64
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(error("Invalid background operation window"));
    }
    if BOOT.get().is_none() {
        let _ = BOOT.set(opaque(24)?);
    }
    Ok(format!("{label}.{}", BOOT.get().expect("initialized")))
}
pub(super) fn register(
    owner: PackageGeneration,
    operation: &str,
    kind: &str,
    origin_window: &str,
) -> Result<JobRecord, AppError> {
    let store = service_host::store()?;
    for _ in 0..8 {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes)
            .map_err(|_| error("Could not allocate background operation ID"))?;
        let id = (u64::from_le_bytes(bytes) & ((1 << 51) - 1)) | (1 << 51);
        let timestamp = now();
        let record = JobRecord {
            job_key: opaque(24)?,
            owner: owner.clone(),
            operation_id: operation.into(),
            job_id: id,
            kind: kind.into(),
            label: if kind == "openai-image" {
                "AI image".into()
            } else {
                kind.into()
            },
            origin_window: origin_window.into(),
            revision: 0,
            source_revision: 0,
            ownership_epoch: 0,
            created_at_ms: timestamp,
            updated_at_ms: timestamp,
            settled_at_ms: None,
            estimate_key: None,
            model_estimate_ms: None,
            state: JobState::Accepting,
            phase: Some("preparing".into()),
            output_path: None,
            cost: None,
            reveal: None,
            run_id: None,
            error: None,
        };
        // Collision refusal happens before plugin dispatch. Never reuse a key.
        match store.register_job(record) {
            Ok(record) => {
                emit(&record);
                return Ok(record);
            }
            Err(cause) if cause.to_string().contains("identity already belongs") => continue,
            Err(cause) => return Err(cause),
        }
    }
    Err(error("Background operation identity capacity reached"))
}
fn emit(record: &JobRecord) {
    backend::emit_job_event(json!({"type":"updated","job":record}));
}
fn observe(record: &JobRecord, status: &Value) -> Result<JobRecord, AppError> {
    observe_in(service_host::store()?, record, status)
}
pub(super) fn observe_in(
    store: &Store,
    record: &JobRecord,
    status: &Value,
) -> Result<JobRecord, AppError> {
    if status["jobId"].as_u64() != Some(record.job_id)
        || status["operationId"].as_str() != Some(&record.operation_id)
    {
        return Err(error("Consumer job receipt has a different native binding"));
    }
    let phase = status["recoveryState"].as_str().unwrap_or("recovering");
    let state = match status["status"].as_str() {
        Some("succeeded")
            if (status["outputPath"].as_str().is_some_and(|v| !v.is_empty())
                || crate::service_state::job::reveal(&status["reveal"]).is_some())
                && status["runId"].as_i64().is_some_and(|v| v > 0) =>
        {
            JobState::Completed
        }
        Some("failed") => JobState::Error,
        Some("cancelled") => JobState::Cancelled,
        Some("discarded") => JobState::Discarded,
        Some("running") if phase != "needs_attention" => JobState::Running,
        Some("pending") => JobState::Accepting,
        _ if phase == "needs_attention" => JobState::NeedsAttention,
        _ => JobState::Recovering,
    };
    let phase = if state == JobState::Error && status["providerExecution"]["state"] == "succeeded" {
        "delivery_failed"
    } else {
        phase
    };
    let output = if state == JobState::Completed {
        status["outputPath"].as_str().map(str::to_owned)
    } else {
        None
    };
    let message = status["error"]
        .as_str()
        .or_else(|| status["providerExecution"]["error"]["message"].as_str())
        .map(str::to_owned);
    let current = store
        .job(&record.job_key)?
        .ok_or_else(|| error("Background job is not retained"))?;
    if current.phase.as_deref() == Some("stopped") && state != JobState::Completed
        || current.phase.as_deref() == Some("provider_result_discarded")
            && state != JobState::Discarded
    {
        return Ok(current);
    }
    if current.run_id.is_some() && current.run_id != status["runId"].as_i64() {
        return Err(error("Consumer job receipt changed its original Trace run"));
    }
    store.observe_job_with_presentation(
        &record.owner,
        &record.job_key,
        status["revision"]
            .as_u64()
            .ok_or_else(|| error("Consumer job receipt has no revision"))?,
        state,
        Some(phase.into()),
        output,
        status["runId"].as_i64(),
        message,
        status
            .get("estimateKey")
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| error("Invalid estimate key"))
            })
            .transpose()?,
        Some(crate::service_state::job::JobPresentation {
            cost: crate::service_state::job::cost(&status["cost"]),
            reveal: crate::service_state::job::reveal(&status["reveal"]),
            model_estimate_ms: status["modelEstimateMs"].as_u64(),
        }),
    )
}
static STATUS_WORKERS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
struct StatusWorker(String);
impl Drop for StatusWorker {
    fn drop(&mut self) {
        STATUS_WORKERS
            .get()
            .expect("initialized")
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}
pub(super) fn schedule_status(broker: Arc<Broker>, record: JobRecord) {
    schedule_reconcile(Some(broker), record);
}
/// Lifecycle may adopt a preparation while this callback holds an older job
/// snapshot. Validate against the same durable row returned by adoption,
/// before invoking a consumer control or applying its receipt.
pub(super) fn recovery_job(
    store: &Store,
    manifest: &super::package::Manifest,
    current: &PackageGeneration,
    record: &JobRecord,
) -> Result<JobRecord, AppError> {
    let caller =
        super::service_bridge::recovery_caller(store, manifest, current, &record.operation_id)?;
    let recovered = store
        .job(&record.job_key)?
        .ok_or_else(|| error("Background operation is no longer retained"))?;
    if caller.package_id != recovered.owner.package_id
        || caller.digest != recovered.owner.digest
        || recovered.operation_id != record.operation_id
        || recovered.job_id != record.job_id
    {
        return Err(error("Consumer package changed"));
    }
    Ok(recovered)
}

fn schedule_reconcile(broker: Option<Arc<Broker>>, record: JobRecord) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let workers = STATUS_WORKERS.get_or_init(Default::default);
    {
        let mut live = workers.lock().unwrap_or_else(|e| e.into_inner());
        if live.len() >= 8 || !live.insert(record.job_key.clone()) {
            return;
        }
    }
    let owned = StatusWorker(record.job_key.clone());
    let spawned = std::thread::Builder::new()
        .name("native-job-status".into())
        .spawn(move || {
            let _done = owned;
            let result = crate::native_deadline::scoped(deadline, || {
                let broker = match broker {
                    Some(broker) => broker,
                    None => backend::ensure(&record.owner.package_id)?,
                };
                let _lease = {
                    let _gate = super::read_lifecycle()?;
                    if !broker.is_active() {
                        return Err(error("Consumer unavailable"));
                    }
                    CallLease::acquire_method(&record.owner.package_id, "jobs.status")?
                };
                let record = recovery_job(
                    service_host::store()?,
                    broker.manifest(),
                    &broker.generation(),
                    &record,
                )?;
                let status =
                    broker.call("jobs.status", json!({"operationId":record.operation_id}))?;
                if status.is_null() {
                    // A start still in flight in this process owns its answer,
                    // including one registered but not yet dispatched.
                    if broker.owns_job(record.job_id)
                        || now().saturating_sub(record.created_at_ms) < DISPATCH_GRACE_MS
                    {
                        return Err(error("Consumer is still accepting this operation"));
                    }
                    let settled = settle_unaccepted(
                        service_host::store()?,
                        &record,
                        &status,
                        &mut |method| {
                            broker.call(method, json!({"operationId":record.operation_id}))
                        },
                    )?
                    .ok_or_else(|| error("Consumer has not reported this operation"))?;
                    broker.finish_job(settled.job_id);
                    return Ok(settled);
                }
                let updated = observe(&record, &status)?;
                if updated.state.terminal() {
                    broker.finish_job(updated.job_id);
                }
                Ok::<_, AppError>(updated)
            });
            if let Ok(updated) = result {
                emit(&updated);
            }
        });
    if spawned.is_err() {
        backend::emit_operations_changed();
    }
}
pub(super) fn event(broker: Arc<Broker>, name: &str, payload: &Value) -> Result<(), AppError> {
    let store = service_host::store()?;
    let owner = match payload["operationId"].as_str() {
        Some(operation) => super::service_bridge::recovery_caller(
            store,
            broker.manifest(),
            &broker.generation(),
            operation,
        )?,
        None => broker.generation(),
    };
    event_in(store, &owner, name, payload, |record| {
        schedule_status(broker.clone(), record)
    })
}
pub(super) fn event_in(
    store: &Store,
    owner: &PackageGeneration,
    name: &str,
    payload: &Value,
    mut probe: impl FnMut(JobRecord),
) -> Result<(), AppError> {
    let Some(operation) = payload["operationId"].as_str() else {
        return Ok(());
    };
    let Some(record) = store.job_for_operation(&owner.package_id, operation)? else {
        return Ok(());
    };
    if owner.digest != record.owner.digest
        || payload["jobId"].as_u64() != Some(record.job_id)
        || ![
            format!("{}-complete", record.kind),
            format!("{}-error", record.kind),
            format!("{}-progress", record.kind),
        ]
        .iter()
        .any(|expected| expected == name)
    {
        return Err(error("Plugin event does not match its durable native job"));
    }
    if record.phase.as_deref() == Some("stopped") && !name.ends_with("-complete") {
        return Ok(());
    }
    if name.ends_with("-progress") {
        if record.state.terminal() {
            return Ok(());
        }
        let updated = observe_in(store, &record, payload)?;
        emit(&updated);
    } else {
        probe(record);
    }
    Ok(())
}
pub(super) fn disconnected(owner: &PackageGeneration) {
    if let Ok(snapshot) = service_host::store().and_then(|s| s.snapshot_jobs()) {
        for record in snapshot.jobs.into_iter().filter(|r| {
            r.owner == *owner
                && !r.state.terminal()
                && !matches!(
                    r.phase.as_deref(),
                    Some("stopped" | "provider_result_discarded")
                )
        }) {
            if let Ok(record) = service_host::store().and_then(|s| {
                s.update_job(
                    &record.owner,
                    &record.job_key,
                    JobState::Recovering,
                    Some("recovering".into()),
                    None,
                    record.run_id,
                    None,
                )
            }) {
                emit(&record);
            }
        }
    }
}
pub(super) fn initialize() -> Result<(), AppError> {
    for record in service_host::store()?.recover_jobs(None)? {
        emit(&record)
    }
    // Snapshot/status reconciliation is unpaid and owns at most eight workers.
    // Inactive shared operations recover or settle without user intervention.
    let mut reconciler = RECONCILER
        .lock()
        .map_err(|_| error("Background operation worker ownership is unavailable"))?;
    if reconciler.is_some() {
        return Ok(());
    }
    let mut automatic = AUTO_RECONCILER
        .lock()
        .map_err(|_| error("Automatic AI worker ownership is unavailable"))?;
    if automatic.is_none() {
        *automatic = Some(
            std::thread::Builder::new()
                .name("native-ai-settlement".into())
                .spawn(|| {
                    let pass = || super::ai_operations::auto_reconcile() || backend::any_alive();
                    run_passes(&LOOP_WAKE, pass, backend::is_closing)
                })
                .map_err(|_| error("Automatic AI worker could not start"))?,
        );
    }
    let worker = std::thread::Builder::new()
        .name("native-job-reconciler".into())
        .spawn(|| {
            let pass = || reconcile_jobs() || backend::any_alive();
            run_passes(&LOOP_WAKE, pass, backend::is_closing)
        })
        .map_err(|_| error("Background operation reconciliation worker could not start"))?;
    *reconciler = Some(worker);
    Ok(())
}
/// Asks after every job that is not settled. Whether there was one, or the
/// jobs could not be read.
fn reconcile_jobs() -> bool {
    let Ok(snapshot) = service_host::store().and_then(|s| s.snapshot_jobs()) else {
        return true;
    };
    let mut unsettled = false;
    for record in snapshot.jobs {
        // Retention authorizes adoption, not execution. Keep automatic
        // discovery alive beyond the attention timeout.
        if unacknowledged(&record)
            && service_host::store()
                .and_then(|s| admitted(s, &record))
                .is_ok_and(|a| !a)
        {
            unsettled = true;
            schedule_reconcile(None, record);
            continue;
        }
        if record.state == JobState::NeedsAttention && unacknowledged(&record) {
            // Probe only a consumer that is already running, e.g. after it
            // restarts; never respawn one for attention.
            let owner = &record.owner;
            if let Some(broker) = backend::active_instance(&owner.package_id, &owner.digest) {
                schedule_reconcile(Some(broker), record);
            }
            continue;
        }
        if !matches!(
            record.state,
            JobState::Accepting | JobState::Running | JobState::Recovering
        ) {
            continue;
        }
        unsettled = true;
        if now().saturating_sub(record.created_at_ms) > 600_000 {
            let updated = service_host::store().and_then(|s| {
                s.update_job(
                    &record.owner,
                    &record.job_key,
                    JobState::NeedsAttention,
                    Some("needs_attention".into()),
                    None,
                    record.run_id,
                    Some("Recovery ended without a confirmed result; the original operation has not been replayed".into()),
                )
            });
            if let Ok(updated) = updated {
                emit(&updated);
            }
            continue;
        }
        schedule_reconcile(None, record);
    }
    unsettled
}
pub(super) fn shutdown() {
    wake();
    let automatic = AUTO_RECONCILER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(worker) = automatic {
        let _ = worker.join();
    }
    let worker = {
        RECONCILER
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .take()
    };
    if let Some(worker) = worker {
        let _ = worker.join();
    }
}
pub(super) fn snapshot(label: &str) -> Result<Value, AppError> {
    let snapshot = service_host::store()?.snapshot_jobs()?;
    Ok(json!({"originWindow":origin(label)?,"watermark":snapshot.watermark,"jobs":snapshot.jobs}))
}
pub(super) fn cancel(key: &str) -> Result<Value, AppError> {
    let record = service_host::store()?
        .job(key)?
        .ok_or_else(|| error("Background operation is no longer retained"))?;
    if record.state.terminal() {
        return Ok(json!(record));
    }
    if record.phase.as_deref() == Some("stopped") {
        return Err(error("Automatic recovery was explicitly stopped; its unknown execution evidence remains retained"));
    }
    if record.phase.as_deref() == Some("provider_result_discarded") {
        return Err(error(
            "The provider result was discarded; this operation cannot be resumed",
        ));
    }
    let broker = backend::ensure(&record.owner.package_id)?;
    let record = recovery_job(
        service_host::store()?,
        broker.manifest(),
        &broker.generation(),
        &record,
    )?;
    let _lease = {
        let _gate = super::read_lifecycle()?;
        if !broker.is_active() {
            return Err(error("Consumer is unavailable"));
        }
        CallLease::acquire_method(&record.owner.package_id, "jobs.cancelOperation")?
    };
    broker.call(
        "jobs.cancelOperation",
        json!({"operationId":record.operation_id}),
    )?;
    schedule_status(broker, record.clone());
    Ok(json!(record))
}
pub(super) fn resume(key: &str) -> Result<Value, AppError> {
    let _action = super::ai_operations::action_guard()?;
    let record = service_host::store()?
        .job(key)?
        .ok_or_else(|| error("Background operation is no longer retained"))?;
    if record.state.terminal() {
        return Ok(json!(record));
    }
    if record.phase.as_deref() == Some("stopped")
        && !service_host::store()?
            .get(&record.owner.package_id, &record.operation_id)?
            .map(|a| service_host::store()?.success_known(&a))
            .transpose()?
            .unwrap_or(false)
    {
        return Err(error("Automatic recovery was explicitly stopped; its unknown execution evidence remains retained"));
    }
    let broker = backend::ensure(&record.owner.package_id)?;
    let record = recovery_job(
        service_host::store()?,
        broker.manifest(),
        &broker.generation(),
        &record,
    )?;
    let _lease = {
        let _gate = super::read_lifecycle()?;
        if !broker.is_active() {
            return Err(error("Consumer is unavailable"));
        }
        CallLease::acquire_method(&record.owner.package_id, "jobs.resumeOperation")?
    };
    let updated = resume_in(service_host::store()?, &record, || {
        broker
            .call(
                "jobs.resumeOperation",
                json!({"operationId":record.operation_id}),
            )
            .map(|_| ())
    })?;
    schedule_status(broker, updated.clone());
    Ok(json!(updated))
}

/// Resume the original consumer protocol, retaining the durable stop guard
/// and presentation update in the host path used by both RPC transports.
pub(super) fn resume_in(
    store: &Store,
    record: &JobRecord,
    invoke: impl FnOnce() -> Result<(), AppError>,
) -> Result<JobRecord, AppError> {
    let current = store
        .job(&record.job_key)?
        .ok_or_else(|| error("Background operation is no longer retained"))?;
    if current.state.terminal() {
        return Ok(current);
    }
    if current.phase.as_deref() == Some("stopped")
        && !store
            .get(&current.owner.package_id, &current.operation_id)?
            .map(|a| store.success_known(&a))
            .transpose()?
            .unwrap_or(false)
    {
        return Err(error("Automatic recovery was explicitly stopped; its unknown execution evidence remains retained"));
    }
    invoke()?;
    // A synchronous consumer can acknowledge during the RPC. Re-read its
    // durable result before updating presentation, rather than regressing it.
    let current = store
        .job(&record.job_key)?
        .ok_or_else(|| error("Background operation is no longer retained"))?;
    if current.state.terminal() {
        return Ok(current);
    }
    let updated = if current.phase.as_deref() == Some("stopped") {
        current
    } else {
        store.update_job(
            &current.owner,
            &current.job_key,
            JobState::Recovering,
            Some("recovering".into()),
            None,
            current.run_id,
            None,
        )?
    };
    emit(&updated);
    Ok(updated)
}

/// The consumer never acknowledged this operation: no receipt revision was
/// observed and no run was pinned. Host-settled stop/discard is excluded.
fn unacknowledged(record: &JobRecord) -> bool {
    record.source_revision == 0
        && record.run_id.is_none()
        && matches!(
            record.state,
            JobState::Accepting | JobState::Recovering | JobState::NeedsAttention
        )
        && !matches!(
            record.phase.as_deref(),
            Some("stopped" | "provider_result_discarded")
        )
}
/// Longer than the SDK 3 reply deadline: an older unanswered start has failed
/// in its own caller, which settles or reconciles it.
const DISPATCH_GRACE_MS: u64 = 30_000;
const NOT_ACCEPTED: &str =
    "Image request was not accepted; nothing was started. Review its inputs and connection settings before retrying";
fn settle(store: &Store, record: &JobRecord) -> Result<JobRecord, AppError> {
    store
        .settle_unaccepted_job(record, NOT_ACCEPTED)?
        .ok_or_else(|| error("Unaccepted job authority changed before settlement"))
}
fn admitted(store: &Store, record: &JobRecord) -> Result<bool, AppError> {
    Ok(store
        .get(&record.owner.package_id, &record.operation_id)?
        .is_some())
}
/// Settles a job its consumer authoritatively does not know. The consumer
/// first fences the original operation ID, so no late or repeated start can
/// accept it, then must still report it unknown. A service admission means
/// the provider may have work: such a job is never settled here.
pub(super) fn settle_unaccepted(
    store: &Store,
    record: &JobRecord,
    status: &Value,
    consumer: &mut dyn FnMut(&str) -> Result<Value, AppError>,
) -> Result<Option<JobRecord>, AppError> {
    let eligible = |store: &Store| -> Result<Option<JobRecord>, AppError> {
        match store.job(&record.job_key)? {
            Some(current)
                if current.owner == record.owner
                    && current.ownership_epoch == record.ownership_epoch
                    && current.revision == record.revision
                    && unacknowledged(&current)
                    && !admitted(store, &current)? =>
            {
                Ok(Some(current))
            }
            _ => Ok(None),
        }
    };
    if !status.is_null() || eligible(store)?.is_none() {
        return Ok(None);
    }
    consumer("jobs.cancelOperation")?;
    if !consumer("jobs.status")?.is_null() {
        return Ok(None);
    }
    eligible(store)?
        .map(|current| settle(store, &current))
        .transpose()
}
/// A start refused before its request reached the backend is definite.
fn settle_unsent(store: &Store, record: &JobRecord) -> Result<Option<JobRecord>, AppError> {
    match store.job(&record.job_key)? {
        Some(current)
            if current.owner == record.owner
                && current.ownership_epoch == record.ownership_epoch
                && current.revision == record.revision
                && unacknowledged(&current)
                && !admitted(store, &current)? =>
        {
            settle(store, &current).map(Some)
        }
        _ => Ok(None),
    }
}
pub(super) fn unsent(record: &JobRecord, broker: &Broker) -> Result<(), AppError> {
    if let Some(updated) = settle_unsent(service_host::store()?, record)? {
        broker.finish_job(record.job_id);
        emit(&updated);
    }
    Ok(())
}
/// A failed `jobs.start` whose request reached the backend. `current` is the
/// consumer that answered `status`, possibly a replacement after a crash.
pub(super) fn rejected(
    record: &JobRecord,
    current: &Broker,
    status: &Value,
) -> Result<(), AppError> {
    let generation = current.generation();
    if !current.is_active()
        || generation.package_id != record.owner.package_id
        || generation.digest != record.owner.digest
    {
        return Ok(());
    }
    // The dead incarnation's death already moved this job to Recovering,
    // bumping its revision past the caller's snapshot. Settle against the
    // durable row this replacement may act on, as the reconciler does;
    // `settle_unaccepted` still refuses if it changes again before the fence.
    let store = service_host::store()?;
    let record = recovery_job(store, current.manifest(), &generation, record)?;
    if let Some(updated) = settle_unaccepted(store, &record, status, &mut |method| {
        current.call(method, json!({"operationId":record.operation_id}))
    })? {
        backend::release_job(&record.owner, record.job_id);
        emit(&updated);
    }
    Ok(())
}
/// Dismissal removes presentation only; operation and receipt evidence stay.
pub(super) fn dismiss(key: &str) -> Result<Value, AppError> {
    let store = service_host::store()?;
    let record = store.job(key)?;
    if let Some(revision) = store.dismiss_job(key)? {
        if let Some(record) = record {
            backend::release_job(&record.owner, record.job_id);
        }
        backend::emit_job_event(json!({"type":"dismissed","jobKey":key,"revision":revision}));
    }
    Ok(Value::Null)
}

/// Reveal refresh is read-only and never starts a disabled/disconnected backend.
pub(super) fn latest_reveal(
    job_key: &str,
) -> Result<Option<crate::service_state::job::JobReveal>, AppError> {
    let Some(record) = service_host::store()?.job(job_key)? else {
        return Ok(None);
    };
    let (broker, _lease) = {
        let _gate = super::read_lifecycle()?;
        let Some(broker) = backend::active_instance(&record.owner.package_id, &record.owner.digest)
        else {
            return Ok(None);
        };
        let lease = CallLease::acquire_method(&record.owner.package_id, "jobs.status")?;
        (broker, lease)
    };
    let status = broker.call("jobs.status", json!({"operationId":record.operation_id}))?;
    Ok(reveal_from_status(&record, &status))
}
fn reveal_from_status(
    record: &JobRecord,
    status: &Value,
) -> Option<crate::service_state::job::JobReveal> {
    if status["jobId"].as_u64() != Some(record.job_id)
        || status["operationId"].as_str() != Some(&record.operation_id)
    {
        return None;
    }
    crate::service_state::job::reveal(&status["reveal"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service_state::model::{Admission, AdmissionPhase, Limits, ServiceTarget};
    const OPERATION: &str = "0123456789abcdef0123456789abcdef";
    fn owner() -> PackageGeneration {
        PackageGeneration {
            package_id: "xnmp.trace-explorer".into(),
            digest: "a".repeat(64),
            incarnation: 7,
        }
    }
    fn fixture() -> (tempfile::TempDir, Store, JobRecord) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("service-state"), Limits::default()).unwrap();
        let created = now().saturating_sub(60_000);
        // Exactly what register() persists before dispatch.
        let record = store
            .register_job(JobRecord {
                job_key: opaque(24).unwrap(),
                owner: owner(),
                operation_id: OPERATION.into(),
                job_id: (1u64 << 51) | 5,
                kind: "openai-image".into(),
                label: "AI image".into(),
                origin_window: "main.x".into(),
                revision: 0,
                source_revision: 0,
                ownership_epoch: 0,
                created_at_ms: created,
                updated_at_ms: created,
                settled_at_ms: None,
                estimate_key: None,
                model_estimate_ms: None,
                state: JobState::Accepting,
                phase: Some("preparing".into()),
                output_path: None,
                cost: None,
                reveal: None,
                run_id: None,
                error: None,
            })
            .unwrap();
        (dir, store, record)
    }
    #[test]
    fn reveal_status_must_match_the_retained_job_and_be_valid() {
        let (_root, _store, record) = fixture();
        let mut status = json!({"jobId":record.job_id,"operationId":record.operation_id,"reveal":{"kind":"view","viewId":"trace.view","directory":"/images","targetId":"42"}});
        assert!(reveal_from_status(&record, &status).is_some());
        status["reveal"] = json!({"kind":"file","path":"/images/saved.png"});
        assert_eq!(
            serde_json::to_value(reveal_from_status(&record, &status)).unwrap(),
            status["reveal"]
        );
        status["jobId"] = json!(1);
        assert!(reveal_from_status(&record, &status).is_none());
        status["jobId"] = json!(record.job_id);
        status["operationId"] = json!("foreign-operation");
        assert!(reveal_from_status(&record, &status).is_none());
        status["operationId"] = json!(record.operation_id);
        status["reveal"] = json!({"kind":"file","path":""});
        assert!(reveal_from_status(&record, &status).is_none());
    }
    /// A consumer that does not know the operation: it records every call.
    fn unknown<'a>(calls: &'a mut Vec<String>) -> impl FnMut(&str) -> Result<Value, AppError> + 'a {
        move |method| {
            calls.push(method.into());
            Ok(Value::Null)
        }
    }
    fn admit(store: &Store) {
        let provider = PackageGeneration {
            package_id: "xnmp.image-generation".into(),
            digest: "c".repeat(64),
            incarnation: 1,
        };
        store
            .reserve(Admission {
                consumer: owner(),
                provider: provider.clone(),
                target: ServiceTarget {
                    package_id: provider.package_id.clone(),
                    service_id: "image-generation".into(),
                    major: 1,
                },
                operation_id: OPERATION.into(),
                fingerprint: "b".repeat(64),
                phase: AdmissionPhase::Reserved,
                inputs: vec![],
                output: None,
                needs_attention: false,
                disposition: None,
                transfer_receipt: None,
            })
            .unwrap();
        assert!(store.get(&owner().package_id, OPERATION).unwrap().is_some());
    }

    #[test]
    fn a_job_the_consumer_never_accepted_settles_after_its_fence_and_unblocks_the_package() {
        let (_dir, store, record) = fixture();
        // A crashed or timed-out start: the host saw no definite rejection.
        let attention = store
            .update_job(
                &record.owner,
                &record.job_key,
                JobState::NeedsAttention,
                Some("needs_attention".into()),
                None,
                None,
                Some("Recovery requires attention".into()),
            )
            .unwrap();
        assert!(store.busy("xnmp.trace-explorer").unwrap());
        let mut calls = vec![];
        let settled = settle_unaccepted(&store, &attention, &Value::Null, &mut unknown(&mut calls))
            .unwrap()
            .expect("settled");
        // The original ID is fenced before its absence is trusted.
        assert_eq!(calls, ["jobs.cancelOperation", "jobs.status"]);
        assert_eq!(settled.state, JobState::Error);
        assert_eq!(settled.phase.as_deref(), Some("not_accepted"));
        assert!(!store.busy("xnmp.trace-explorer").unwrap());
        assert!(store.dismiss_job(&settled.job_key).unwrap().is_some());
    }

    #[test]
    fn an_admitted_operation_is_never_settled_as_not_accepted() {
        let (_dir, store, record) = fixture();
        admit(&store);
        let mut calls = vec![];
        assert!(
            settle_unaccepted(&store, &record, &Value::Null, &mut unknown(&mut calls))
                .unwrap()
                .is_none()
        );
        assert!(settle_unsent(&store, &record).unwrap().is_none());
        assert_eq!(
            store.job(&record.job_key).unwrap().unwrap().state,
            JobState::Accepting
        );
        assert!(calls.is_empty());
    }

    #[test]
    fn only_an_authoritative_unknown_after_the_fence_settles() {
        let (_dir, store, record) = fixture();
        // Acknowledged at the fence: the consumer now owns its answer.
        let mut calls = 0;
        let mut acknowledged = |method: &str| {
            calls += 1;
            Ok(if method == "jobs.status" {
                json!({"jobId":record.job_id,"operationId":OPERATION,"status":"pending","revision":1})
            } else {
                Value::Null
            })
        };
        assert!(
            settle_unaccepted(&store, &record, &Value::Null, &mut acknowledged)
                .unwrap()
                .is_none()
        );
        assert_eq!(calls, 2);
        // The fence itself failed: no settlement from an unfenced absence.
        let mut unreachable =
            |_: &str| -> Result<Value, AppError> { Err(error("Plugin backend is unavailable")) };
        assert!(settle_unaccepted(&store, &record, &Value::Null, &mut unreachable).is_err());
        // A non-null first answer is a receipt for observe(), never a settlement.
        let mut calls = vec![];
        assert!(settle_unaccepted(
            &store,
            &record,
            &json!({"jobId":record.job_id,"operationId":OPERATION,"status":"running"}),
            &mut unknown(&mut calls)
        )
        .unwrap()
        .is_none());
        assert!(calls.is_empty());
        assert_eq!(
            store.job(&record.job_key).unwrap().unwrap().state,
            JobState::Accepting
        );
    }

    #[test]
    fn a_job_the_consumer_once_reported_is_never_settled_as_not_accepted() {
        let (_dir, store, record) = fixture();
        let observed = store
            .observe_job(
                &record.owner,
                &record.job_key,
                1,
                JobState::Recovering,
                Some("recovering".into()),
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let mut calls = vec![];
        assert!(
            settle_unaccepted(&store, &observed, &Value::Null, &mut unknown(&mut calls))
                .unwrap()
                .is_none()
        );
        assert!(settle_unsent(&store, &observed).unwrap().is_none());
        assert!(calls.is_empty());
        assert_eq!(
            store.job(&record.job_key).unwrap().unwrap().state,
            JobState::Recovering
        );
    }

    #[test]
    fn a_start_refused_before_it_was_sent_settles_without_a_consumer() {
        let (_dir, store, record) = fixture();
        let settled = settle_unsent(&store, &record).unwrap().expect("settled");
        assert_eq!(settled.state, JobState::Error);
        assert_eq!(settled.phase.as_deref(), Some("not_accepted"));
        assert!(!store.busy("xnmp.trace-explorer").unwrap());
        // Settling again is a no-op, never a second terminal transition.
        assert!(settle_unsent(&store, &record).unwrap().is_none());
    }

    #[test]
    fn a_compatible_retained_preparation_converges_from_missing_consumer_status() {
        for capture in 0..=2 {
            let (dir, store, record) = fixture();
            if capture != 0 {
                let path = dir.path().join("input.png");
                image::RgbaImage::from_pixel(2, 3, image::Rgba([12, 34, 56, 255]))
                    .save(&path)
                    .unwrap();
                store
                    .capture(
                        &record.owner,
                        &record.operation_id,
                        vec![crate::service_state::model::CaptureInput {
                            path: path.to_string_lossy().into(),
                            expected_digest: None,
                        }],
                    )
                    .unwrap();
                if capture == 2 {
                    let conn =
                        rusqlite::Connection::open(dir.path().join("service-state/ledger.sqlite"))
                            .unwrap();
                    conn.execute("UPDATE operations SET captures=NULL", [])
                        .unwrap();
                    conn.execute("UPDATE artifacts SET status='capturing'", [])
                        .unwrap();
                }
            }
            store
                .abandon_package_work_deferred(
                    &record.owner.package_id,
                    |_| false,
                    |_, _| Some("d".repeat(64)),
                )
                .unwrap();
            let replacement = PackageGeneration {
                digest: "d".repeat(64),
                incarnation: 8,
                ..record.owner.clone()
            };
            store
                .adopt_preparation(&replacement, &record.operation_id)
                .unwrap();
            let record = store.job(&record.job_key).unwrap().unwrap();
            let mut calls = vec![];
            let settled =
                settle_unaccepted(&store, &record, &Value::Null, &mut unknown(&mut calls))
                    .unwrap()
                    .expect("retention must not leave an unaccepted job active forever");
            assert_eq!(calls, ["jobs.cancelOperation", "jobs.status"]);
            assert_eq!(settled.state, JobState::Error);
            assert_eq!(settled.phase.as_deref(), Some("not_accepted"));
            assert!(!store
                .preparation_retained(&record.owner.package_id, &record.operation_id)
                .unwrap());
            let conn =
                rusqlite::Connection::open(dir.path().join("service-state/ledger.sqlite")).unwrap();
            assert_eq!(
                conn.query_row("SELECT coalesce(sum(bytes),0) FROM artifacts", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
            assert_eq!(
                std::fs::read_dir(dir.path().join("service-state/bytes"))
                    .unwrap()
                    .count(),
                0
            );
            let late = dir.path().join("late.png");
            image::RgbaImage::from_pixel(2, 3, image::Rgba([12, 34, 56, 255]))
                .save(&late)
                .unwrap();
            assert!(store
                .capture(
                    &record.owner,
                    &record.operation_id,
                    vec![crate::service_state::model::CaptureInput {
                        path: late.to_string_lossy().into(),
                        expected_digest: None
                    }]
                )
                .is_err());
        }
    }
    #[test]
    fn old_owner_unknown_responses_cannot_settle_an_adopted_preparation() {
        let (_dir, store, record) = fixture();
        store
            .abandon_package_work_deferred(
                &record.owner.package_id,
                |_| false,
                |_, _| Some("d".repeat(64)),
            )
            .unwrap();
        let replacement = PackageGeneration {
            digest: "d".repeat(64),
            incarnation: 8,
            ..record.owner.clone()
        };
        assert!(
            settle_unaccepted(&store, &record, &Value::Null, &mut |method| {
                if method == "jobs.cancelOperation" {
                    store.adopt_preparation(&replacement, &record.operation_id)?;
                }
                Ok(Value::Null)
            })
            .unwrap()
            .is_none()
        );
        assert!(settle_unsent(&store, &record).unwrap().is_none());
        let current = store.job(&record.job_key).unwrap().unwrap();
        assert_eq!(current.owner, replacement);
        assert_eq!(current.state, JobState::Accepting);
    }

    #[test]
    fn unaccepted_settlement_rechecks_a_concurrent_acknowledgement() {
        let (_dir, store, record) = fixture();
        store
            .observe_job(
                &record.owner,
                &record.job_key,
                1,
                JobState::Running,
                Some("running".into()),
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert!(store
            .settle_unaccepted_job(&record, NOT_ACCEPTED)
            .unwrap()
            .is_none());
        assert_eq!(
            store.job(&record.job_key).unwrap().unwrap().state,
            JobState::Running
        );
    }
}

#[cfg(test)]
mod loop_tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    /// #2437: a loop with nothing to do rests until a backend starts.
    #[test]
    fn a_loop_polls_only_while_something_is_left() {
        let (closing, left) = (AtomicBool::new(false), AtomicBool::new(true));
        // Its own signal: other tests start backends in this process.
        let own = (Mutex::new(0), Condvar::new());
        let (passed, passes) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let pass = || {
                    // Answered before the test hears of the pass and changes it.
                    let more = left.load(Ordering::SeqCst);
                    passed.send(()).unwrap();
                    more
                };
                run_passes(&own, pass, || closing.load(Ordering::SeqCst))
            });
            let next = |wait: Duration| passes.recv_timeout(wait).is_ok();
            let soon = LOOP_INTERVAL * 5;
            let first = next(soon);
            left.store(false, Ordering::SeqCst);
            let polled = next(soon);
            let rested = !next(LOOP_INTERVAL * 2);
            signal(&own);
            let woken = next(soon);
            closing.store(true, Ordering::SeqCst);
            signal(&own);
            assert_eq!([first, polled, rested, woken], [true; 4]);
        });
    }
}
