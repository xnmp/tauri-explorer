//! OS clipboard commands. The ordered file-clipboard worker, its coordinator
//! and the per-OS backends live in the platform crate
//! (`explorer_platform::clipboard`); these commands wrap it, emit
//! `app://clipboard-sync` for accepted publications, and build report
//! attachments (`report.rs`).

mod report;

use crate::error::AppError;
use explorer_platform::clipboard as platform;
pub use platform::FileClipboardSnapshot;
use tauri::Emitter;

/// Dispatch the private Wayland clipboard owner mode (#927) before
/// initializing the application.
pub fn run_owner_mode() -> Option<i32> {
    platform::run_owner_mode()
}

#[tauri::command]
pub async fn clipboard_read_text() -> Result<String, AppError> {
    platform::clipboard_read_text().await
}

/// Check if the clipboard contains image data.
#[tauri::command]
pub async fn clipboard_has_image() -> Result<bool, AppError> {
    platform::clipboard_has_image().await
}

/// Report attachments include clipboard screenshots and copied video files.
#[tauri::command]
pub async fn clipboard_has_report_attachment() -> Result<bool, AppError> {
    let paths = platform::clipboard_snapshot()
        .await
        .map(FileClipboardSnapshot::into_paths)
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        report::has_report_attachment(&paths, platform::reader().as_ref())
    })
    .await
    .map_err(|error| AppError::Other(format!("Clipboard task failed: {error}")))?
}

#[tauri::command]
pub async fn clipboard_read_report_attachment(
) -> Result<crate::user_report::ReportAttachment, crate::user_report::SubmitReportError> {
    // A failed file-list probe must not hide either the image or its error.
    let paths = platform::clipboard_snapshot()
        .await
        .map(FileClipboardSnapshot::into_paths)
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        report::read_report_attachment(&paths, platform::reader().as_ref())
    })
    .await
    .map_err(|error| {
        crate::user_report::SubmitReportError::new(
            "clipboard_unavailable",
            format!("Clipboard task failed: {error}"),
        )
    })?
}

/// Paste clipboard image data to a file in the given directory.
/// Returns the path of the created file, or an error.
#[tauri::command]
pub async fn clipboard_paste_image(directory: String) -> Result<String, AppError> {
    // Hook builds can hold accepted work for a native screenshot. Clipboard
    // reading, encoding and writing below still use the real platform backend.
    #[cfg(feature = "e2e-hooks")]
    if let Some(delay) = std::env::var("TAURI_EXPLORER_E2E_CLIPBOARD_IMAGE_DELAY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        tokio::time::sleep(std::time::Duration::from_millis(delay.min(10_000))).await;
    }
    platform::clipboard_paste_image(directory).await
}

#[tauri::command]
pub async fn clipboard_publish(
    app: tauri::AppHandle,
    entries: Vec<serde_json::Value>,
    operation: String,
) -> Result<FileClipboardSnapshot, AppError> {
    platform::clipboard_publish(entries, operation, move |revision| {
        if let Err(error) = app.emit(
            "app://clipboard-sync",
            serde_json::json!({ "revision": revision }),
        ) {
            log::warn!("clipboard publication event failed: {error}");
        }
    })
    .await
}

#[tauri::command]
pub async fn clipboard_snapshot() -> Result<FileClipboardSnapshot, AppError> {
    platform::clipboard_snapshot().await
}

#[tauri::command]
pub async fn clipboard_compare_and_clear(revision: u64) -> Result<bool, AppError> {
    platform::clipboard_compare_and_clear(revision).await
}

#[tauri::command]
pub async fn clipboard_rekey(
    revision: u64,
    old_path: String,
    entry: serde_json::Value,
) -> Result<Option<FileClipboardSnapshot>, AppError> {
    platform::clipboard_rekey(revision, old_path, entry).await
}

/// Claim the Cut at `revision` so exactly one paste moves it. A complete move
/// then clears it with `clipboard_compare_and_clear`; an unfinished one
/// returns it with `clipboard_release_cut`.
#[tauri::command]
pub async fn clipboard_claim_cut(revision: u64) -> Result<bool, AppError> {
    platform::clipboard_claim_cut(revision).await
}

#[tauri::command]
pub async fn clipboard_release_cut(revision: u64) -> Result<bool, AppError> {
    platform::clipboard_release_cut(revision).await
}

#[cfg(test)]
mod tests {
    /// #1592: a listed non-UTF-8 name exports its exact byte as `%FF`, and
    /// importing that URI yields the listed wire path, which opens the file.
    // APFS rejects invalid UTF-8 filenames before the operation can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_listed_raw_name_round_trips_through_file_uris_exactly() {
        use explorer_platform::clipboard::file_uri::{
            gnome_copied_files, parse_file_uris, parse_gnome_copied_files, paths_to_uris,
            percent_encode_path,
        };
        use std::os::unix::ffi::OsStrExt;
        let root = tempfile::tempdir().unwrap();
        let native = root
            .path()
            .join(std::ffi::OsStr::from_bytes(b"bad\xff.txt"));
        std::fs::write(&native, b"raw bytes").unwrap();
        std::fs::write(root.path().join("bad\u{FFFD}.txt"), b"bystander").unwrap();
        let root_wire = crate::wire_path::encode_path(root.path()).into_owned();
        let listing = tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(
            root_wire.clone(),
        ))
        .unwrap();
        let mut listed: Vec<String> = listing.entries.iter().map(|e| e.path.clone()).collect();
        listed.sort();
        let uris = paths_to_uris(&listed);
        let root_uri = format!("file://{}", percent_encode_path(&root_wire));
        assert_eq!(
            uris,
            vec![
                format!("{root_uri}/bad%FF.txt"),
                format!("{root_uri}/bad%EF%BF%BD.txt"),
            ]
        );
        assert_eq!(parse_file_uris(&uris.join("\n")), listed);
        assert_eq!(parse_gnome_copied_files(&gnome_copied_files(&uris)), listed);
        let imported = parse_file_uris(&uris[0]);
        let opened = crate::wire_path::decode(&imported[0]).unwrap();
        assert_eq!(std::fs::read(opened).unwrap(), b"raw bytes");
    }
}
