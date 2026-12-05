//! Tauri commands for installed plugin packages. The package lifecycle,
//! brokers, job bridge and AI operations queue live in
//! `explorer_platform::installed_plugins` (#2036); this module supplies the
//! `AppHandle` event sink, the window identities and `plugins:changed`.
use crate::error::AppError;
use explorer_platform::installed_plugins::{self as platform, PluginHost, StartupInstallNotices};
pub(crate) use explorer_platform::installed_plugins::{provenance, serve_asset, shutdown};
use serde_json::Value;
use std::sync::Arc;
use tauri::Emitter;

/// Broker, queue and job events reach every window through the app handle.
struct AppHost(tauri::AppHandle);

impl PluginHost for AppHost {
    fn emit(&self, event: &str, payload: Value) -> Result<(), String> {
        self.0
            .emit(event, payload)
            .map_err(|cause| cause.to_string())
    }
    fn config_file_changed(&self, filename: &str) {
        crate::config_watch::emit_config_file_changed(&self.0, filename);
    }
}

pub(super) fn initialize(app: tauri::AppHandle) -> Result<(), AppError> {
    platform::initialize(Arc::new(AppHost(app)))
}

pub(super) fn notify_pending_install_notices(window: &tauri::Window) {
    if platform::install_notices_pending_for(
        window.label(),
        window.is_visible().unwrap_or(false),
        window.is_focused().unwrap_or(false),
    ) {
        let _ = window.emit_to(window.label(), "plugins:changed", ());
    }
}

#[tauri::command]
pub async fn take_pending_plugin_install_notices(
    window: tauri::WebviewWindow,
) -> StartupInstallNotices {
    platform::take_pending_plugin_install_notices(
        window.label(),
        window.is_visible().unwrap_or(false),
        window.is_focused().unwrap_or(false),
    )
}

#[tauri::command]
pub async fn list_installed_plugins() -> Result<Value, AppError> {
    platform::list_installed_plugins().await
}

#[tauri::command]
pub async fn plugin_backend_invoke(
    window: tauri::WebviewWindow,
    package_id: String,
    method: String,
    params: Value,
) -> Result<Value, AppError> {
    platform::plugin_backend_invoke(window.label().to_owned(), package_id, method, params).await
}

#[tauri::command]
pub async fn plugin_jobs_snapshot(window: tauri::WebviewWindow) -> Result<Value, AppError> {
    platform::plugin_jobs_snapshot(window.label().to_owned()).await
}
#[tauri::command]
pub async fn plugin_job_reveal(job_key: String) -> Result<Value, AppError> {
    platform::plugin_job_reveal(job_key).await
}
#[tauri::command]
pub async fn plugin_job_cancel(job_key: String) -> Result<Value, AppError> {
    platform::plugin_job_cancel(job_key).await
}
#[tauri::command]
pub async fn plugin_job_resume(job_key: String) -> Result<Value, AppError> {
    platform::plugin_job_resume(job_key).await
}
#[tauri::command]
pub async fn plugin_job_dismiss(job_key: String) -> Result<Value, AppError> {
    platform::plugin_job_dismiss(job_key).await
}

#[tauri::command]
pub async fn install_plugin(app: tauri::AppHandle, path: String) -> Result<Value, AppError> {
    let result = platform::install_plugin(path).await;
    if result.is_ok() {
        let _ = app.emit("plugins:changed", ());
    }
    result
}

#[tauri::command]
pub async fn uninstall_plugin(app: tauri::AppHandle, id: String) -> Result<(), AppError> {
    let result = platform::uninstall_plugin(id).await;
    if result.is_ok() {
        let _ = app.emit("plugins:changed", ());
    }
    result
}

#[tauri::command]
pub async fn set_plugin_package_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> Result<(), AppError> {
    let result = platform::set_plugin_package_enabled(id, enabled).await;
    if result.is_ok() {
        let _ = app.emit("plugins:changed", ());
    }
    result
}

#[tauri::command]
pub async fn ai_operations_snapshot() -> Result<Value, AppError> {
    platform::ai_operations_snapshot().await
}
#[tauri::command]
pub async fn ai_operation_resolve(
    consumer_package: String,
    operation_id: String,
    action: String,
) -> Result<Value, AppError> {
    platform::ai_operation_resolve(consumer_package, operation_id, action).await
}
