//! Preview pane renditions (#1054): the command and the asset-protocol scope
//! that serves them. Rendition generation and its cache live in the platform
//! crate (`explorer_platform::thumbnails::preview_rendition`).
use crate::error::AppError;
use explorer_platform::thumbnails::get_cache_dir;
use explorer_platform::thumbnails::preview_rendition as platform;
pub use platform::PreviewImageSource;
use std::fs;
use std::path::Path;

/// Lets `scope` serve the files directly inside `dir` (created if missing),
/// under both its given and its canonical spelling, because the scope matches
/// canonicalised request paths.
pub(crate) fn allow_rendition_directory(
    scope: &tauri::scope::fs::Scope,
    dir: &Path,
) -> Result<(), AppError> {
    fs::create_dir_all(dir)?;
    let allow = |path: &Path| {
        scope
            .allow_directory(path, false)
            .map_err(|e| AppError::Other(format!("Failed to allow the rendition directory: {e}")))
    };
    allow(dir)?;
    match fs::canonicalize(dir) {
        Ok(canonical) if canonical != dir => allow(&canonical),
        _ => Ok(()),
    }
}

/// Startup: lets the asset protocol serve renditions. The configured
/// `$HOME/**/*` scope does not match `~/.cache` on Unix (leading-dot rule), nor
/// a cache outside `$HOME`; without this every rendition would 403 and the
/// pane would fall back to the slow original.
pub(crate) fn allow_rendition_assets<R: tauri::Runtime, M: tauri::Manager<R>>(manager: &M) {
    let Some(cache_dir) = get_cache_dir() else {
        log::warn!("Preview renditions disabled: no cache directory");
        return;
    };
    let dir = platform::rendition_cache_dir(&cache_dir);
    if let Err(error) = allow_rendition_directory(&manager.asset_protocol_scope(), &dir) {
        log::warn!("Preview renditions cannot be served from {dir:?}: {error}");
    }
}

/// What the Preview pane should load for `path` on a surface needing at most
/// `max_edge` device pixels: the original, or a cached display-sized rendition.
#[tauri::command]
pub async fn get_preview_image(
    path: String,
    max_edge: u32,
) -> Result<PreviewImageSource, AppError> {
    platform::get_preview_image(path, max_edge).await
}

#[cfg(test)]
#[path = "../../test_support/preview_rendition_scope.rs"]
mod tests;
