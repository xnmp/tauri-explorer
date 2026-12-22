//! Generic installed-package services; provider implementation stays external.
//!
//! Shell-agnostic (#2036): the shell installs a [`PluginHost`] at
//! [`initialize`] and wraps the async entry points below in its own commands.
mod ai_operations;
mod backend;
pub mod cli;
mod diagnostics;
mod job_bridge;
mod lifecycle;
mod owner_record;
mod ownership;
mod package;
mod process_run;
pub mod provenance;
mod queue;
mod service_bridge;
#[cfg(test)]
mod service_bridge_tests;
mod service_graph;
#[cfg(test)]
mod service_graph_tests;
mod service_host;
#[cfg(all(test, target_os = "linux"))]
mod startup_native_tests;
#[cfg(all(test, target_os = "linux"))]
mod test_host;
mod text_service;
pub mod ui_protocol;
use crate::{config_paths as config, error::AppError};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

/// The shell's event channel to its windows. The Tauri app implements it over
/// its `AppHandle`; brokers, the install queue and job bridges emit through it.
pub trait PluginHost: Send + Sync {
    /// Emit `event` with a JSON `payload` to every window. A host must refuse
    /// an event name its windows cannot receive (Tauri accepts only
    /// alphanumerics, `-`, `/`, `:` and `_`): a plugin chooses the names of
    /// its `event` notifications, and the refusal becomes its RPC error.
    fn emit(&self, event: &str, payload: Value) -> Result<(), String>;
    /// Report that a reloadable config file was rewritten
    /// (`config-file-changed`).
    fn config_file_changed(&self, filename: &str);
}
static LIFECYCLE: RwLock<()> = RwLock::new(());
pub(crate) fn read_lifecycle() -> Result<RwLockReadGuard<'static, ()>, AppError> {
    let guard = crate::native_deadline::read(&LIFECYCLE, "Plugin lifecycle lock is unavailable")?;
    if backend::is_closing() {
        return Err(AppError::Other("Plugin host is shutting down".into()));
    }
    Ok(guard)
}
static MUTATIONS: OnceLock<Mutex<()>> = OnceLock::new();
static PENDING_INSTALL_NOTICES: Mutex<StartupInstallNotices> = Mutex::new(StartupInstallNotices {
    errors: Vec::new(),
    installed: Vec::new(),
});

#[derive(Default, serde::Serialize)]
pub struct StartupInstallNotices {
    errors: Vec<String>,
    installed: Vec<StartupInstalledPlugin>,
}

#[derive(serde::Serialize)]
struct StartupInstalledPlugin {
    id: String,
    name: String,
    version: String,
}

impl StartupInstallNotices {
    fn is_empty(&self) -> bool {
        self.errors.is_empty() && self.installed.is_empty()
    }

    fn record_installed(&mut self, plugin: StartupInstalledPlugin) {
        // Several queued upgrades can target the same package. Report its
        // final installed version in the startup notification.
        if let Some(previous) = self
            .installed
            .iter_mut()
            .find(|entry| entry.id == plugin.id)
        {
            *previous = plugin;
        } else {
            self.installed.push(plugin);
        }
    }
}
static PROFILE_OWNER: Mutex<Option<ownership::ProfileOwner>> = Mutex::new(None);
static QUEUE_WORKER: queue::WorkerSlot = Mutex::new(None);
static STARTUP_QUEUE: Mutex<Option<Result<queue::Pending, AppError>>> = Mutex::new(None);
/// The file-picker portal backend never owns the profile (#1427): it is
/// activated by other applications and may outlive the explorer window.
const PICKER_PROCESS: &str = "Plugin services are not available in the file picker";
const STORAGE_DEFERRED: &str =
    "AI operation storage requires recovery; queued package changes were deferred";
pub fn initialize(host: Arc<dyn PluginHost>) -> Result<(), AppError> {
    if crate::portal_mode::is_portal_mode() {
        return Ok(());
    }
    backend::initialize(host);
    // Ordinary browsing, and legacy backends with no durable AI involvement,
    // stay available when the profile is owned elsewhere or its AI ledger is
    // damaged. Package rollback and queued updates wait for readable claims:
    // the queue is applied when this process first becomes the ready owner,
    // whether here or on a later retry (#1528).
    let services = mutation_lock().and_then(|_initializing| bootstrap_services());
    if let Err(cause) = &services {
        log::warn!("Plugin AI services are unavailable: {cause}");
        let owned = PROFILE_OWNER
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .is_some();
        PENDING_INSTALL_NOTICES
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .errors
            .push(match cause {
                _ if owned => STORAGE_DEFERRED.into(),
                // A refusal may name the process holding the lease (#1433).
                AppError::Other(message) if ownership::is_not_owner(message) => message.clone(),
                _ => ownership::not_owner(),
            });
    }
    Ok(())
}
/// Profile ownership, then the durable ledger, then startup recovery. The
/// caller holds the mutation lock. Each step is retryable: nothing is marked
/// ready until all succeed, and a process that cannot own the profile never
/// opens its ledger, recovers its claims or starts service participants.
fn bootstrap_services() -> Result<(), AppError> {
    let was_ready = backend::ownership_ready();
    bootstrap_services_in(crate::portal_mode::is_portal_mode())?;
    // Startup, explicit actions and opportunistic retries all transition to
    // ownership here, under the mutation gate. Queued package requests wait
    // for that transition, not for process startup: a process that acquires
    // the profile after the previous owner exits must still apply them (#1528).
    if !was_ready {
        start_pending_queue();
    }
    Ok(())
}
/// Spawns the single queue worker once this process owns a ready profile.
/// The caller holds the mutation gate, as `queue::publish_worker` requires.
fn start_pending_queue() {
    let notify = || {
        if let Some(app) = backend::app() {
            let _ = app.emit("plugins:changed", Value::Null);
        }
    };
    let pending = STARTUP_QUEUE
        .lock()
        .unwrap_or_else(|cause| cause.into_inner())
        .take();
    let pending = match pending {
        Some(Ok(pending)) if !pending.is_empty() => pending,
        Some(Err(cause)) => {
            PENDING_INSTALL_NOTICES
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .errors
                .push(format!(
                    "Could not read queued plugin installations: {cause}"
                ));
            notify();
            return;
        }
        _ => return,
    };
    let spawned = queue::publish_worker(&QUEUE_WORKER, backend::is_closing, || {
        std::thread::Builder::new()
            .name("plugin-install-queue".into())
            .spawn(move || {
                #[cfg(all(test, target_os = "linux"))]
                QUEUE_WORKERS_STARTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut installed = Vec::new();
                let errors = pending
                    .apply(
                        |path| {
                            let manifest = install_path(path)?.manifest;
                            installed.push(StartupInstalledPlugin {
                                id: manifest.id,
                                name: manifest.name,
                                version: manifest.version,
                            });
                            Ok(())
                        },
                        backend::is_closing,
                    )
                    .unwrap_or_else(|cause| {
                        vec![format!(
                            "Could not process queued plugin installation: {cause}"
                        )]
                    });
                for error in &errors {
                    log::warn!("{error}");
                }
                {
                    let mut notices = PENDING_INSTALL_NOTICES
                        .lock()
                        .unwrap_or_else(|cause| cause.into_inner());
                    notices.errors.extend(errors);
                    for plugin in installed {
                        notices.record_installed(plugin);
                    }
                }
                notify();
            })
    });
    // Queued files stay in place, so a refused worker retries next launch.
    if let Err(cause) = spawned {
        PENDING_INSTALL_NOTICES
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .errors
            .push(format!(
                "Queued plugin installation will retry on next launch: {cause}"
            ));
        notify();
    }
}
/// Queue workers started by this process; the Linux-only native fixture
/// (`startup_native_tests`) asserts one, so the counter shares its gate.
#[cfg(all(test, target_os = "linux"))]
static QUEUE_WORKERS_STARTED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
fn bootstrap_services_in(file_picker_portal: bool) -> Result<(), AppError> {
    // Every service entry point (startup, explicit actions, opportunistic
    // retries from IPC reads) reaches ownership only through here.
    if file_picker_portal {
        return Err(AppError::Other(PICKER_PROCESS.into()));
    }
    if backend::ownership_ready() {
        return Ok(());
    }
    let profile = config::config_dir()?;
    acquire_profile(&profile, true).map_err(ownership_error)?;
    bootstrap_profile(&profile)?;
    let _bootstrap = write_lifecycle()?;
    service_host::store()?.revisit_uncertain_settlements()?;
    service_bridge::recover_startup()?;
    ai_operations::settle_stopped_backlog(service_host::store()?)?;
    job_bridge::initialize()?;
    backend::finish_initialize();
    Ok(())
}
fn ownership_error(refusal: ownership::Refusal) -> AppError {
    log::warn!("Plugin profile ownership refused: {refusal}");
    AppError::Other(refusal.message())
}

fn acquire_profile(profile: &Path, capture_queue: bool) -> Result<(), ownership::Refusal> {
    let mut owner = PROFILE_OWNER
        .lock()
        .unwrap_or_else(|cause| cause.into_inner());
    if owner.is_none() {
        let profile_path = profile
            .canonicalize()
            .map_err(|cause| ownership::Refusal::Unavailable(cause.into()))?;
        // Capture before taking the lease. A request published by a CLI that
        // sees this lease belongs to the next owner, even during slow startup.
        let pending =
            capture_queue.then(|| queue::Pending::capture(queue::directory(&profile_path)));
        *owner = Some(ownership::acquire(&profile_path)?);
        if let Some(pending) = pending {
            *STARTUP_QUEUE
                .lock()
                .unwrap_or_else(|cause| cause.into_inner()) = Some(pending);
        }
    }
    Ok(())
}

/// The package mutation path needs journal recovery without GUI services.
fn bootstrap_profile(profile: &Path) -> Result<(), AppError> {
    // Reconstruct native metadata under this bootstrap gate so newly scheduled
    // reconciliation cannot race readiness. Service participants cannot have
    // started yet; no provider RPC or candidate handshake occurs under it.
    {
        let _bootstrap = write_lifecycle()?;
        service_host::initialize(profile)?;
    }
    // Journal recovery owns short lifecycle fences and may retire/join a
    // surviving degraded broker. Never keep the global gate across that IO.
    lifecycle::recover(&root()?)
}
/// Explicit service actions retry a bootstrap that failed earlier, e.g. once
/// another process released the profile or transient storage errors cleared.
fn ensure_services() -> Result<(), AppError> {
    if backend::ownership_ready() {
        return Ok(());
    }
    let _initializing = mutation_lock()?;
    bootstrap_services()
}
/// Opportunistic retry from frequent read paths: bounded to one attempt per
/// interval and never waits behind a running package mutation.
fn retry_services() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if backend::ownership_ready() {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(|cause| cause.into_inner());
        if last.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(2)) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    let Some(_initializing) = MUTATIONS.get_or_init(|| Mutex::new(())).try_lock().ok() else {
        return;
    };
    if !backend::is_closing() {
        if let Err(cause) = bootstrap_services() {
            log::debug!("Plugin AI services remain unavailable: {cause}");
        }
    }
}
/// Without ready AI services only legacy (SDK 1/2) backends start, and only
/// when nothing durable can involve them: no interrupted package change is
/// awaiting rollback and, when the ledger is readable, no claim names them.
/// SDK 3 packages are service participants and wait for recovery.
fn degraded_backend_allowed(installed: &package::Installed) -> Result<bool, AppError> {
    if installed.manifest.sdk_version >= 3 || root()?.join("upgrade-pending").exists() {
        return Ok(false);
    }
    let Ok(store) = service_host::store() else {
        return Ok(true);
    };
    let id = &installed.manifest.id;
    Ok(!store
        .claims()?
        .iter()
        .any(|a| &a.consumer.package_id == id || &a.provider.package_id == id))
}
pub fn shutdown() {
    backend::shutdown();
    let mutations = MUTATIONS.get_or_init(|| Mutex::new(()));
    // Never join while holding the gate: the worker's installer acquires it.
    queue::settle_worker(mutations, &QUEUE_WORKER);
    // A private candidate is owned by its mutation, rather than the routable
    // broker map. Wait for its commit/rollback on every platform.
    let _settled = mutations.lock().unwrap_or_else(|cause| cause.into_inner());
    service_bridge::shutdown_recovery();
    job_bridge::shutdown();
    backend::wait_for_admissions();
    provenance::wait_for_publishers();
    PROFILE_OWNER
        .lock()
        .unwrap_or_else(|cause| cause.into_inner())
        .take();
}
fn root() -> Result<PathBuf, AppError> {
    Ok(config::config_dir()?.join("installed-plugins"))
}

fn write_lifecycle() -> Result<RwLockWriteGuard<'static, ()>, AppError> {
    let guard = LIFECYCLE
        .write()
        .map_err(|_| AppError::Other("Plugin lifecycle lock is unavailable".into()))?;
    if backend::is_closing() {
        return Err(AppError::Other("Plugin host is shutting down".into()));
    }
    Ok(guard)
}
fn mutation_lock() -> Result<std::sync::MutexGuard<'static, ()>, AppError> {
    let guard = crate::native_deadline::lock(
        MUTATIONS.get_or_init(|| Mutex::new(())),
        "Plugin installation lock is unavailable",
    )?;
    if backend::is_closing() {
        return Err(AppError::Other("Plugin host is shutting down".into()));
    }
    Ok(guard)
}
#[cfg(all(test, target_os = "linux"))]
fn drain_idle(id: &str) -> Result<backend::DrainGuard, AppError> {
    lifecycle::drain_idle(service_host::store()?, id)
}

fn install_notice_window(label: &str, visible: bool, focused: bool) -> bool {
    visible && focused && (label == "main" || label.starts_with("explorer-"))
}

/// Whether the window should be told (`plugins:changed`) that startup
/// install notices await it.
pub fn install_notices_pending_for(label: &str, visible: bool, focused: bool) -> bool {
    install_notice_window(label, visible, focused)
        && !PENDING_INSTALL_NOTICES
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .is_empty()
}

fn upgrade_package(path: &Path) -> Result<package::Installed, AppError> {
    let root = root()?;
    let profile = lifecycle::Profile {
        root: &root,
        store: service_host::store()?,
    };
    lifecycle::upgrade(&profile, path, &backend::preflight_candidate)
}

enum InstallOutcome {
    Installed(Box<package::Installed>),
    Queued,
}

fn install_offline(path: &Path) -> Result<InstallOutcome, AppError> {
    let profile = config::config_dir()?;
    let result = (|| {
        {
            let _initializing = mutation_lock()?;
            match acquire_profile(&profile, false) {
                Ok(()) => {}
                Err(ownership::Refusal::Held { .. }) => {
                    queue::stage(&profile, path)?;
                    return Ok(InstallOutcome::Queued);
                }
                Err(refusal) => return Err(ownership_error(refusal)),
            }
            // Keep publication order if older requests already await startup.
            if !queue::Pending::capture(queue::directory(&profile))?.is_empty() {
                queue::stage(&profile, path)?;
                return Ok(InstallOutcome::Queued);
            }
            bootstrap_profile(&profile)?;
        }
        upgrade_package(path).map(|installed| InstallOutcome::Installed(Box::new(installed)))
    })();
    shutdown();
    result
}

fn install_path(path: &Path) -> Result<package::Installed, AppError> {
    ensure_services()?;
    let installed = upgrade_package(path)?;
    if installed.enabled {
        if let Err(cause) = backend::activate(&installed.manifest.id) {
            log::warn!("Installed plugin activation will retry on next use: {cause}");
        }
    } else {
        backend::retire(&installed.manifest.id);
    }
    Ok(installed)
}

/// The startup install notices, handed once to a visible, focused explorer.
pub fn take_pending_plugin_install_notices(
    label: &str,
    visible: bool,
    focused: bool,
) -> StartupInstallNotices {
    if !install_notice_window(label, visible, focused) {
        return StartupInstallNotices::default();
    }
    std::mem::take(
        &mut *PENDING_INSTALL_NOTICES
            .lock()
            .unwrap_or_else(|cause| cause.into_inner()),
    )
}

pub async fn list_installed_plugins() -> Result<Value, AppError> {
    crate::executor::spawn_blocking(|| {
        let _guard = read_lifecycle()?;
        serde_json::to_value(package::list(&root()?)?)
            .map_err(|error| AppError::Other(error.to_string()))
    })
    .await
    .map_err(|error| AppError::Other(error.to_string()))?
}

/// An enabled installed package that declares a host-queryable entry-lineage
/// provider in its manifest (`entryLineage`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryLineageProvider {
    pub package_id: String,
    pub id: String,
    pub title: String,
    pub method: String,
}

/// Enabled installed packages that declare `entryLineage`.
pub async fn list_entry_lineage_providers() -> Result<Vec<EntryLineageProvider>, AppError> {
    crate::executor::spawn_blocking(|| {
        let _guard = read_lifecycle()?;
        let providers = package::list(&root()?)?
            .into_iter()
            .filter(|entry| entry.enabled)
            .filter_map(|entry| {
                let lineage = entry.manifest.entry_lineage?;
                Some(EntryLineageProvider {
                    package_id: entry.manifest.id,
                    id: lineage.id,
                    title: lineage.title,
                    method: lineage.method,
                })
            })
            .collect();
        Ok(providers)
    })
    .await
    .map_err(|error| AppError::Other(error.to_string()))?
}

/// Queries an installed package's declared `entryLineage` backend method for
/// `directory`. Refuses packages that are disabled, removed, or do not declare
/// `entryLineage`.
pub async fn query_entry_lineage(
    origin_label: String,
    package_id: String,
    directory: String,
) -> Result<Value, AppError> {
    let entered = std::time::SystemTime::now();
    crate::executor::spawn_blocking(move || {
        retry_services();
        let _guard = read_lifecycle()?;
        let method = package::list(&root()?)?
            .into_iter()
            .find(|entry| entry.manifest.id == package_id && entry.enabled)
            .and_then(|entry| entry.manifest.entry_lineage)
            .map(|lineage| lineage.method)
            .ok_or_else(|| {
                AppError::Other(
                    "Plugin package is disabled, removed, or does not declare entry lineage".into(),
                )
            })?;
        let _lease = backend::CallLease::acquire_method(&package_id, &method)?;
        drop(_guard);
        backend::call_admitted(
            &package_id,
            &method,
            serde_json::json!({ "directory": directory }),
            &origin_label,
            entered,
            &_lease,
        )
    })
    .await
    .map_err(|error| AppError::WorkerFailed(error.to_string()))?
}

/// `origin_label` names the calling window.
pub async fn plugin_backend_invoke(
    origin_label: String,
    package_id: String,
    method: String,
    params: Value,
) -> Result<Value, AppError> {
    let entered = std::time::SystemTime::now();
    crate::executor::spawn_blocking(move || {
        retry_services();
        let _guard = read_lifecycle()?;
        if !package::list(&root()?)?
            .iter()
            .any(|entry| entry.manifest.id == package_id && entry.enabled)
        {
            return Err(AppError::Other(
                "Plugin package is disabled or removed".into(),
            ));
        }
        let _lease = backend::CallLease::acquire_method(&package_id, &method)?;
        drop(_guard);
        backend::call_admitted(
            &package_id,
            &method,
            params,
            &origin_label,
            entered,
            &_lease,
        )
    })
    .await
    .map_err(|error| AppError::WorkerFailed(error.to_string()))?
}

pub async fn plugin_jobs_snapshot(label: String) -> Result<Value, AppError> {
    crate::executor::spawn_blocking(move || {
        retry_services();
        job_bridge::snapshot(&label)
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}
pub async fn plugin_job_reveal(job_key: String) -> Result<Value, AppError> {
    crate::executor::spawn_blocking(move || {
        serde_json::to_value(job_bridge::latest_reveal(&job_key)?)
            .map_err(|e| AppError::Other(e.to_string()))
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}
pub async fn plugin_job_cancel(job_key: String) -> Result<Value, AppError> {
    crate::executor::spawn_blocking(move || {
        ensure_services()?;
        job_bridge::cancel(&job_key)
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}
pub async fn plugin_job_resume(job_key: String) -> Result<Value, AppError> {
    crate::executor::spawn_blocking(move || {
        ensure_services()?;
        job_bridge::resume(&job_key)
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}
pub async fn plugin_job_dismiss(job_key: String) -> Result<Value, AppError> {
    crate::executor::spawn_blocking(move || {
        ensure_services()?;
        job_bridge::dismiss(&job_key)
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}

/// The shell emits `plugins:changed` when this succeeds.
pub async fn install_plugin(path: String) -> Result<Value, AppError> {
    // Phase 1 of #1592: a package path that is not valid text is refused; the
    // decoded text (never the wire string) names the package.
    let path = crate::wire_path::native_text(&path)?.into_owned();
    crate::executor::spawn_blocking(move || {
        serde_json::to_value(install_path(Path::new(&path))?)
            .map_err(|error| AppError::Other(error.to_string()))
    })
    .await
    .map_err(|error| AppError::Other(error.to_string()))?
}

/// The shell emits `plugins:changed` when this succeeds.
pub async fn uninstall_plugin(id: String) -> Result<(), AppError> {
    crate::executor::spawn_blocking(move || {
        ensure_services()?;
        let root = root()?;
        lifecycle::uninstall(
            &lifecycle::Profile {
                root: &root,
                store: service_host::store()?,
            },
            &id,
        )
    })
    .await
    .map_err(|error| AppError::Other(error.to_string()))?
}

pub fn serve_asset(path: &str) -> Result<(Vec<u8>, &'static str), AppError> {
    package::frontend_asset(&root()?, path)
}

/// The shell emits `plugins:changed` when this succeeds.
pub async fn set_plugin_package_enabled(id: String, enabled: bool) -> Result<(), AppError> {
    crate::executor::spawn_blocking(move || {
        ensure_services()?;
        let root = root()?;
        lifecycle::set_enabled(
            &lifecycle::Profile {
                root: &root,
                store: service_host::store()?,
            },
            &id,
            enabled,
        )
    })
    .await
    .map_err(|cause| AppError::WorkerFailed(cause.to_string()))?
}

#[cfg(test)]
mod error_delivery_tests {
    use super::{install_notice_window, StartupInstallNotices, StartupInstalledPlugin};

    #[test]
    fn startup_notices_keep_the_latest_version_per_package() {
        let mut notices = StartupInstallNotices::default();
        assert!(notices.is_empty());
        for (id, name, version) in [
            ("trace", "Trace", "1.0.0"),
            ("image-generation", "Image Generation", "1.0.0"),
            ("trace", "Trace", "1.1.0"),
        ] {
            notices.record_installed(StartupInstalledPlugin {
                id: id.into(),
                name: name.into(),
                version: version.into(),
            });
        }
        let notices = serde_json::to_value(std::mem::take(&mut notices)).unwrap();
        assert_eq!(notices["installed"][0]["version"], "1.1.0");
        assert_eq!(notices["installed"][1]["name"], "Image Generation");
        assert_eq!(notices["installed"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn only_visible_explorers_can_consume_installation_errors() {
        assert!(install_notice_window("main", true, true));
        assert!(install_notice_window("explorer-1", true, true));
        assert!(install_notice_window("explorer-warm-1", true, true));
        assert!(!install_notice_window("explorer-warm-1", false, true));
        assert!(!install_notice_window("main", false, true));
        assert!(!install_notice_window("main", true, false));
        assert!(!install_notice_window("file-picker-1", true, true));
    }
}

pub async fn ai_operations_snapshot() -> Result<Value, AppError> {
    crate::executor::spawn_blocking(|| {
        retry_services();
        ai_operations::snapshot()
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}
pub async fn ai_operation_resolve(
    consumer_package: String,
    operation_id: String,
    action: String,
) -> Result<Value, AppError> {
    crate::executor::spawn_blocking(move || {
        ensure_services()?;
        ai_operations::resolve(&consumer_package, &operation_id, &action)
    })
    .await
    .map_err(|e| AppError::WorkerFailed(e.to_string()))?
}

/// The committed package controls legacy settings compatibility, never a renderer flag.
pub(crate) fn image_source_mode_at(profile: &Path) -> Result<u8, AppError> {
    Ok(package::list(&profile.join("installed-plugins"))?
        .into_iter()
        .find(|p| {
            p.enabled
                && p.manifest.id == "xnmp.trace-explorer"
                && p.manifest.contributions.iter().any(|c| c == "openai-image")
        })
        .map(|p| if p.manifest.sdk_version < 3 { 1 } else { 2 })
        .unwrap_or(0))
}

#[cfg(test)]
mod launch_mode_tests {
    use super::*;

    #[test]
    fn the_file_picker_portal_never_takes_plugin_profile_ownership() {
        // Refused before the profile directory is even resolved, so no
        // lease is opened, whatever this process's global service state.
        let refused = bootstrap_services_in(true).unwrap_err().to_string();
        assert!(refused.contains(PICKER_PROCESS), "{refused}");
    }
}
