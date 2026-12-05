//! Quick Open commands. Walking, ranking and the recursive listing cache live
//! in the platform crate (`explorer_platform::search`); the app supplies the
//! watcher coverage that keeps a cached listing honest and the
//! `search-results` event sink.
use crate::error::AppError;
use explorer_platform::search as platform;
pub(crate) use platform::{invalidate_search_cache_for_change, invalidate_search_cache_root};
pub use platform::{SearchFilter, SearchResponse, SearchResultsEvent};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Runtime};

/// A root's listing may be cached while `files::fs_watcher`'s recursive
/// search watch covers it.
pub(crate) struct WatchedSearchRoots;

impl platform::SearchCacheCoverage for WatchedSearchRoots {
    fn ensure_watched(&self, root: &Path) -> bool {
        crate::files::fs_watcher::ensure_search_cache_watched(root)
    }

    fn ensure_watched_cancellable(&self, root: &Path, cancelled: Arc<AtomicBool>) -> bool {
        crate::files::fs_watcher::ensure_search_cache_watched_cancellable(root, cancelled)
    }

    fn is_watched(&self, root: &Path) -> bool {
        crate::files::fs_watcher::is_search_cache_watched(root)
    }
}

/// Publishes streaming progress and completion as `search-results` events.
struct SearchResultsEvents<R: Runtime>(AppHandle<R>);

impl<R: Runtime> platform::SearchResultsSink for SearchResultsEvents<R> {
    fn publish(&self, event: SearchResultsEvent) {
        let _ = self.0.emit("search-results", event);
    }
}

/// Fuzzy search for files and directories recursively (non-streaming version).
#[tauri::command]
pub async fn fuzzy_search(
    query: String,
    root: String,
    limit: usize,
    filter: Option<SearchFilter>,
) -> Result<SearchResponse, AppError> {
    platform::fuzzy_search(query, root, limit, filter, &WatchedSearchRoots).await
}

/// Start a streaming fuzzy search that emits results incrementally.
/// Returns a search ID that can be used to cancel the search.
/// `boost_prefix` is an optional path prefix; results under it get a score bonus.
#[tauri::command]
pub async fn start_streaming_search(
    app: AppHandle,
    query: String,
    root: String,
    limit: usize,
    boost_prefix: Option<String>,
) -> Result<u64, AppError> {
    platform::start_streaming_search(
        SearchResultsEvents(app),
        &WatchedSearchRoots,
        query,
        root,
        limit,
        boost_prefix,
    )
    .await
}

/// Cancel an active streaming search.
#[tauri::command]
pub async fn cancel_search(search_id: u64) -> Result<(), AppError> {
    platform::cancel_search(search_id).await
}

// These drive the platform search through the app's real watcher coverage.
#[cfg(test)]
#[path = "../test_support/issue_651_search_integration.rs"]
mod issue_651_integration_tests;

#[cfg(test)]
#[path = "../test_support/issue_651_streaming_integration.rs"]
mod issue_651_streaming_integration_tests;

#[cfg(test)]
#[path = "../test_support/issue_1404_walk_pool_test.rs"]
mod issue_1404_walk_pool_tests;

// Only the Linux raw-name test stays app-side (it reads the app listing);
// the portable tests moved to explorer-platform (#2027).
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// Helper: create a visible subdirectory inside a tempdir (tempdir names
    /// start with `.tmp` which jwalk's `skip_hidden` would filter).
    fn visible_root(dir: &tempfile::TempDir) -> std::path::PathBuf {
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        root
    }

    /// #1592: Quick Open reports a non-UTF-8 file at the exact wire path the
    /// listing publishes, and that path opens the file rather than its lossy
    /// look-alike, which is reported separately.
    // APFS rejects invalid UTF-8 filenames before the operation can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn quick_open_reports_raw_names_at_their_listed_wire_paths() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempdir().unwrap();
        let root = visible_root(&dir);
        let nested = root.join(std::ffi::OsStr::from_bytes(b"dir\xfe"));
        fs::create_dir(&nested).unwrap();
        fs::write(
            nested.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")),
            "raw",
        )
        .unwrap();
        fs::write(nested.join("bad\u{FFFD}.txt"), "bystander").unwrap();
        let nested_wire = crate::wire_path::encode_path(&nested).into_owned();
        let mut listed: Vec<String> =
            tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(nested_wire))
                .unwrap()
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
        listed.sort();
        let root_wire = crate::wire_path::encode_path(&root).into_owned();
        let response =
            platform::fuzzy_search_sync("bad".into(), root_wire, 10, None, &WatchedSearchRoots)
                .unwrap();
        let mut found: Vec<(String, String, String)> = response
            .results
            .into_iter()
            .map(|result| (result.path, result.name, result.relative_path))
            .collect();
        found.sort();
        assert_eq!(
            found,
            vec![
                (
                    listed[0].clone(),
                    "bad\u{EFFF}.txt".to_owned(),
                    "dir\u{EFFE}/bad\u{EFFF}.txt".to_owned()
                ),
                (
                    listed[1].clone(),
                    "bad\u{FFFD}.txt".to_owned(),
                    "dir\u{EFFE}/bad\u{FFFD}.txt".to_owned()
                ),
            ]
        );
        let opened = crate::wire_path::decode(&found[0].0).unwrap();
        assert_eq!(fs::read(opened).unwrap(), b"raw");
    }
}
