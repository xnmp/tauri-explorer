//! The lines navigation and preview loading leave in the app log (L:497):
//! the requested path, operation, error and elapsed time, worded as the
//! WebView's native side words them (`dir_listing.rs`,
//! `src/lib/api/files.ts`). Navigation request and outcome are `info!`, the
//! default level; failures are `warn!`.

use std::time::Duration;

/// A navigation's listing was requested.
pub fn navigation_requested(path: &str) -> String {
    format!("navigation list_directory_fresh requested: path={path:?}")
}

/// A navigation's listing landed.
pub fn navigation_completed(path: &str, entries: usize, elapsed: Duration) -> String {
    format!(
        "navigation list_directory_fresh completed: path={path:?}, entries={entries}, elapsed={elapsed:?}"
    )
}

/// A navigation's listing failed.
pub fn navigation_failed(path: &str, error: &str, elapsed: Duration) -> String {
    format!(
        "navigation list_directory_fresh failed: path={path:?}, error={error}, elapsed={elapsed:?}"
    )
}

/// A preview's content could not be read (`preview <operation> failed`).
pub fn preview_failed(operation: &str, path: &str, error: &str, elapsed: Duration) -> String {
    format!("preview {operation} failed: path={path:?}, error={error}, elapsed={elapsed:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_carries_the_path_error_and_elapsed_time() {
        let t = Duration::from_millis(12);
        assert_eq!(
            navigation_requested("/a b"),
            "navigation list_directory_fresh requested: path=\"/a b\""
        );
        let done = navigation_completed("/a", 3, t);
        assert!(done.contains("path=\"/a\"") && done.contains("entries=3"));
        assert!(done.contains("elapsed=12ms"));
        let failed = navigation_failed("/a", "denied", t);
        assert!(failed.contains("error=denied") && failed.contains("elapsed=12ms"));
        let preview = preview_failed("read_text_file", "/a.txt", "too large", t);
        assert!(preview.starts_with("preview read_text_file failed:"));
        assert!(preview.contains("path=\"/a.txt\"") && preview.contains("error=too large"));
    }

    #[test]
    fn a_path_with_quotes_is_escaped_not_split() {
        assert!(navigation_requested("/a\"b").contains("path=\"/a\\\"b\""));
    }
}
