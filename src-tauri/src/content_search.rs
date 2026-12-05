//! Content search commands. The ripgrep-backed search lives in the platform
//! crate (`explorer_platform::content_search`); results stream to the
//! renderer as `content-search-results` events.
use crate::error::AppError;
use explorer_platform::content_search as platform;
use tauri::{AppHandle, Emitter};

/// Start a streaming content search using ripgrep.
/// Returns search ID immediately, emits results via 'content-search-results' events.
#[tauri::command]
pub async fn start_content_search(
    app: AppHandle,
    query: String,
    root: String,
    case_sensitive: bool,
    regex_mode: bool,
    max_results: usize,
) -> Result<u64, AppError> {
    platform::start_content_search(
        query,
        root,
        case_sensitive,
        regex_mode,
        max_results,
        move |event| {
            let _ = app.emit("content-search-results", event);
        },
    )
    .await
}

/// Cancel an active content search.
#[tauri::command]
pub async fn cancel_content_search(search_id: u64) -> Result<(), AppError> {
    platform::cancel_content_search(search_id).await
}

// Only the Linux raw-name test stays app-side (it reads the app listing);
// the portable tests moved to explorer-platform (#2027).
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::platform;

    /// #1592: a match in a non-UTF-8 file reports the listing's wire path,
    /// and that path opens the matched file (not its lossy look-alike).
    // APFS rejects invalid UTF-8 filenames before the operation can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_match_in_a_raw_name_reports_the_listed_wire_path() {
        use std::os::unix::ffi::OsStrExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(std::ffi::OsStr::from_bytes(b"dir\xfe"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")),
            "needle raw",
        )
        .unwrap();
        std::fs::write(dir.join("bad\u{FFFD}.txt"), "bystander").unwrap();
        let dir_wire = crate::wire_path::encode_path(&dir).into_owned();
        let listed =
            tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(dir_wire))
                .unwrap()
                .entries
                .iter()
                .find(|entry| entry.name == "bad\u{EFFF}.txt")
                .unwrap()
                .path
                .clone();
        // The search the command starts, observed through its event sink.
        let (sender, events) = std::sync::mpsc::channel();
        tauri::async_runtime::block_on(platform::start_content_search(
            "needle".into(),
            crate::wire_path::encode_path(root.path()).into_owned(),
            false,
            false,
            10,
            move |event| {
                let _ = sender.send(event);
            },
        ))
        .unwrap();
        let mut results = Vec::new();
        for event in events.iter() {
            assert_eq!(event.error, None);
            results.extend(
                event
                    .results
                    .into_iter()
                    .map(|result| (result.path, result.relative_path)),
            );
            if event.done {
                break;
            }
        }
        assert_eq!(
            results,
            vec![(listed.clone(), "dir\u{EFFE}/bad\u{EFFF}.txt".to_owned())]
        );
        let opened = crate::wire_path::decode(&listed).unwrap();
        assert_eq!(std::fs::read(opened).unwrap(), b"needle raw");
    }
}
