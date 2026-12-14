//! Durable history shared by ordinary and portal processes.
use crate::error::AppError;
use explorer_platform::shared_history::{model, store};
use model::{CommandAccesses, Mutation, Seed, Snapshot};
use std::path::Path;
async fn blocking<T: Send + 'static>(
    work: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        work(&store::default_path()?).map_err(AppError::Other)
    })
    .await
    .map_err(|error| AppError::WorkerFailed(error.to_string()))?
}
#[tauri::command]
pub async fn shared_history_read(seed: Seed) -> Result<Snapshot, AppError> {
    blocking(move |path| store::access(path, Some(seed), None)).await
}
#[tauri::command]
pub async fn shared_history_mutate(operation: Mutation) -> Result<(), AppError> {
    blocking(move |path| store::access(path, None, Some(operation)).map(|_| ())).await
}
#[tauri::command]
pub async fn list_command_history(
    seed: Vec<CommandAccesses>,
) -> Result<Vec<CommandAccesses>, AppError> {
    blocking(move |path| store::list_command_history(path, seed)).await
}
#[tauri::command]
pub async fn record_command_access(
    id: String,
    timestamp: f64,
) -> Result<Vec<CommandAccesses>, AppError> {
    blocking(move |path| store::record_command_access(path, id, timestamp)).await
}
