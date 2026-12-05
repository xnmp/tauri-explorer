//! Optional recording service. The host owns publisher leases; the package owns history.
use super::{backend, package, root};
use crate::error::AppError;
#[cfg(feature = "native-codecs")]
use crate::image_crop;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock},
};

static OWNERSHIP: Mutex<()> = Mutex::new(());
pub(super) fn ownership_guard() -> Result<std::sync::MutexGuard<'static, ()>, AppError> {
    OWNERSHIP
        .lock()
        .map_err(|_| AppError::Other("Recording ownership lock is unavailable".into()))
}
static PUBLISHERS_CHANGED: Condvar = Condvar::new();
static LEASES: OnceLock<Mutex<HashMap<String, HashMap<i64, usize>>>> = OnceLock::new();
fn leases() -> &'static Mutex<HashMap<String, HashMap<i64, usize>>> {
    LEASES.get_or_init(|| Mutex::new(HashMap::new()))
}
pub(super) fn active_runs(package: &str) -> Vec<i64> {
    leases()
        .lock()
        .unwrap_or_else(|cause| cause.into_inner())
        .get(package)
        .map(|runs| runs.keys().copied().collect())
        .unwrap_or_default()
}
pub(super) fn wait_for_publishers() {
    let mut all = leases().lock().unwrap_or_else(|cause| cause.into_inner());
    while all.values().any(|runs| !runs.is_empty()) {
        all = PUBLISHERS_CHANGED
            .wait(all)
            .unwrap_or_else(|cause| cause.into_inner());
    }
}
struct Lease {
    package: String,
    id: i64,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut all = leases().lock().unwrap_or_else(|cause| cause.into_inner());
        if let Some(runs) = all.get_mut(&self.package) {
            runs.remove(&self.id);
        }
        PUBLISHERS_CHANGED.notify_all();
    }
}
#[derive(Clone, Default)]
pub struct TraceRunHandle(Option<Arc<Lease>>);
impl TraceRunHandle {
    pub fn recording(&self) -> bool {
        self.0.is_some()
    }
}
/// Crop recording needs the crop geometry types, which sit behind the
/// platform's `native-codecs` feature with the crop encoders.
#[cfg(feature = "native-codecs")]
pub struct CropMetadata {
    pub source_path: String,
    pub source_digest: String,
    pub rect: image_crop::CropRect,
    pub viewport: image_crop::SvgViewport,
}
#[derive(Serialize)]
pub struct OperationInput {
    pub path: String,
    pub digest: String,
}
#[derive(Serialize)]
pub struct OperationStart {
    pub operation: String,
    pub parameters: Value,
    pub inputs: Vec<OperationInput>,
}

pub fn begin_operation(start: OperationStart) -> Result<TraceRunHandle, AppError> {
    let _guard = super::read_lifecycle()?;
    let Some(provider) = package::list(&root()?)?
        .into_iter()
        .find(|entry| entry.enabled && entry.manifest.provenance)
    else {
        return Ok(TraceRunHandle::default());
    };
    let _admission = backend::CallLease::acquire(&provider.manifest.id)?;
    drop(_guard);
    let broker = backend::ensure(&provider.manifest.id)?;
    let _ownership = ownership_guard()?;
    let result = broker.call("provenance.begin", json!({"start":start}))?;
    let id = result["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| AppError::Other("Invalid recording handle".into()))?;
    leases()
        .lock()
        .unwrap_or_else(|cause| cause.into_inner())
        .entry(provider.manifest.id.clone())
        .or_default()
        .insert(id, 1);
    Ok(TraceRunHandle(Some(Arc::new(Lease {
        package: provider.manifest.id,
        id,
    }))))
}
fn call(run: &TraceRunHandle, method: &str, mut params: Value) -> Result<(), AppError> {
    let _guard = super::read_lifecycle()?;
    let Some(lease) = &run.0 else {
        return Ok(());
    };
    let _admission = backend::CallLease::acquire_method(&lease.package, method)?;
    drop(_guard);
    params["run"] = json!({"id":lease.id});
    backend::call(&lease.package, method, params).map(|_| ())
}
#[cfg(feature = "native-codecs")]
pub fn begin_crop(metadata: &CropMetadata) -> Result<TraceRunHandle, AppError> {
    begin_operation(OperationStart {
        operation: "image.crop".into(),
        parameters: json!({"rect":metadata.rect,"viewport":metadata.viewport}),
        inputs: vec![OperationInput {
            path: metadata.source_path.clone(),
            digest: metadata.source_digest.clone(),
        }],
    })
}
pub fn prepare_operation_output(
    run: &TraceRunHandle,
    target: &Path,
    digest: &str,
    staged: Option<&Path>,
) -> Result<(), AppError> {
    if !run.recording() {
        return Ok(());
    }
    call(
        run,
        "provenance.prepare",
        json!({"target":target,"digest":digest,"staged":staged.ok_or_else(||AppError::Other("Recording requires publication evidence".into()))?}),
    )
}
pub use prepare_operation_output as prepare_crop_output;
#[cfg(target_os = "linux")]
pub fn prepare_linked_output(
    run: &TraceRunHandle,
    target: &Path,
    digest: &str,
    publisher: &Path,
) -> Result<(), AppError> {
    call(
        run,
        "provenance.prepareLinked",
        json!({"target":target,"digest":digest,"publisher":publisher}),
    )
}
pub fn complete_operation(run: &TraceRunHandle, path: &str) -> Result<(), AppError> {
    call(run, "provenance.complete", json!({"path":path}))
}
pub use complete_operation as complete_crop;
pub fn fail_operation(run: &TraceRunHandle, reason: &str) -> Result<(), AppError> {
    call(run, "provenance.fail", json!({"reason":reason}))
}
pub fn fail_crop(run: &TraceRunHandle) -> Result<(), AppError> {
    fail_operation(run, "crop_failed")
}
pub fn cancel_operation(run: &TraceRunHandle) -> Result<(), AppError> {
    call(run, "provenance.cancel", json!({}))
}
pub fn mark_operation_uncertain(run: &TraceRunHandle, reason: &str) -> Result<(), AppError> {
    call(run, "provenance.uncertain", json!({"reason":reason}))
}
pub fn mark_crop_uncertain(run: &TraceRunHandle) -> Result<(), AppError> {
    mark_operation_uncertain(run, "crop_completion_pending")
}
pub fn record_operation_details(run: &TraceRunHandle, details: &Value) -> Result<(), AppError> {
    call(run, "provenance.details", json!({"details":details}))
}
pub async fn relocate_after_rename(source: PathBuf, target: PathBuf) -> Result<(), AppError> {
    crate::executor::spawn_blocking(move || {
        let _guard = super::read_lifecycle()?;
        let Some(provider) = package::list(&root()?)?
            .into_iter()
            .find(|entry| entry.enabled && entry.manifest.provenance)
        else {
            return Ok(());
        };
        let _admission = backend::CallLease::acquire(&provider.manifest.id)?;
        drop(_guard);
        backend::call(
            &provider.manifest.id,
            "provenance.relocate",
            relocate_params(&source, &target),
        )
        .map(|_| ())
    })
    .await
    .map_err(|cause| AppError::WorkerFailed(cause.to_string()))?
}

/// Paths cross to the provider in wire form (ADR 0031): `json!` over a native
/// `PathBuf` panics on a non-UTF-8 name.
fn relocate_params(source: &std::path::Path, target: &std::path::Path) -> Value {
    json!({
        "source": crate::wire_path::encode_path(source),
        "target": crate::wire_path::encode_path(target),
    })
}

#[cfg(all(test, unix))]
mod relocate_tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn relocate_params_encode_a_non_utf8_parent_without_panicking() {
        let parent = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9"));
        let source = parent.join("a.txt");
        let target = parent.join("b.txt");
        let params = relocate_params(&source, &target);
        let wire_source = params["source"].as_str().unwrap();
        let decoded = crate::wire_path::decode(wire_source).unwrap();
        assert_eq!(
            decoded.as_os_str().as_bytes(),
            source.as_os_str().as_bytes()
        );
        assert!(params["target"].as_str().unwrap().ends_with("b.txt"));
    }
}
