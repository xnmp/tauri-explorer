//! Writes of the JSON config files this shell shares with the WebView
//! (`settings.json`, `folder-views.json`, `manual-hidden.json`): per-key
//! merges through the platform's writer, `explorer_platform::config_merge`
//! (#2093), never a whole document. The merge takes the config folder's
//! `.config-merge.lock` (the WebView's `settings.json` and plugin storage
//! merges take the same one), re-reads the file, applies only the keys sent,
//! and renames with a compare-and-retry against other writers. The WebView
//! still writes `folder-views.json` and `manual-hidden.json` whole, without
//! the lock: only the compare-and-retry guards this shell's merge against
//! those writes, and the WebView's next whole write can revert a key this
//! shell merged.
//!
//! Merges are per top-level key, the platform's documented limit: an
//! object-valued key (a folder's entry, `navBarButtons`) is sent whole, built
//! from a read taken just before the merge's lock, so another writer's change
//! to a different entry of the same key in that window is lost. A file that is unreadable, not a JSON
//! object or over 4 MiB is refused, never replaced; a missing or blank one
//! takes the change's `seed`. Plugin storage goes through the platform's
//! async `config::merge_config_file` (`model::image_jobs::PlatformKeys`).
//!
//! The merge blocks while another process's merge holds the lock (one read,
//! flush and rename) and flushes the file and folder: call it where that
//! wait is acceptable, never while holding a lock another merge waits on.

use std::path::Path;

use explorer_platform::config_merge::{self, ConfigChanges, MergeError};
use serde_json::{Map, Value};

/// Applies `changes` to the JSON object in `path` and returns the file's
/// text afterwards (empty when a missing file was left missing). The config
/// folder, where the lock lives, and the folder of a symlink's target are
/// created first.
pub fn merge_at(path: &Path, changes: &ConfigChanges) -> Result<String, MergeError> {
    let target =
        explorer_platform::config::resolve_write_target(path).map_err(MergeError::Write)?;
    for folder in [path.parent(), target.parent()].into_iter().flatten() {
        std::fs::create_dir_all(folder).map_err(MergeError::Write)?;
    }
    config_merge::merge_write_at(path, changes)
}

/// The JSON object a merge returned; empty text (nothing written) and
/// anything else read as `{}`.
pub fn object_of_text(text: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(strip_bom(text)) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// `text` without a leading UTF-8 BOM (PowerShell 5, older Notepad). The
/// platform's merge accepts such a file and returns it as it is when the
/// merge changes nothing, so every reader of its text strips the BOM too.
pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}
