//! Writes of the JSON config files this shell shares with the WebView
//! (`settings.json`, `folder-views.json`, `manual-hidden.json`): per-key
//! merges through the platform's writer, `explorer_platform::config_merge`
//! (#2093), never a whole document. The merge takes the config folder's
//! `.config-merge.lock` (the WebView's merges of all three take the same
//! one), re-reads the file, applies only the keys sent, and renames with a
//! compare-and-retry against other writers.
//!
//! Merges are per top-level key, the platform's documented limit: an
//! object-valued key (a folder's entry, `navBarButtons`) is sent whole, so
//! two writers changing the same key within one watcher debounce: the last
//! one wins. A file that is unreadable, not a JSON object or over 4 MiB is
//! refused, never replaced. A missing or blank `settings.json` takes the
//! change's `seed`; the per-folder files ([`KeyedDocument`]) carry none.
//! Plugin storage goes through the platform's async
//! `config::merge_config_file` (`model::image_jobs::PlatformKeys`).
//!
//! The merge blocks while another process's merge holds the lock (one read,
//! flush and rename) and flushes the file and folder: call it where that
//! wait is acceptable, never while holding a lock another merge waits on.

use std::collections::BTreeSet;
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

/// A per-folder file shared with the WebView (`folder-views.json`,
/// `manual-hidden.json`; its `keyed-config-document.ts`, #2130): the file is
/// the truth. Writes send only the folders changed, reads are empty merges
/// (`AppState`'s `sync_keyed`), a missing file is no folders, so deleting it
/// is a reset, and a refused file (corrupt, blank) is never adopted.
pub trait KeyedDocument: PartialEq {
    /// The file's text as this shell reads it: anything but an object is
    /// no folders.
    fn parse(text: &str) -> Self;
    /// The document as the file's object, keyed by folder.
    fn object(&self) -> Map<String, Value>;
    /// The folder a key of the file names: other spellings of a folder
    /// fold into one key.
    fn fold(key: &str) -> String {
        key.to_string()
    }
}

/// A shared document as the live state holds it (`folder_views`).
impl<T: KeyedDocument> KeyedDocument for std::sync::Arc<T> {
    fn parse(text: &str) -> Self {
        std::sync::Arc::new(T::parse(text))
    }
    fn object(&self) -> Map<String, Value> {
        (**self).object()
    }
    fn fold(key: &str) -> String {
        T::fold(key)
    }
}

/// The keys whose values differ between `a` and `b`.
pub fn changed_keys(a: &Map<String, Value>, b: &Map<String, Value>) -> BTreeSet<String> {
    a.keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect()
}

/// The merge of `keys` at their values in `doc` (#2130): each is set, or
/// removed when `doc` has none, and so is every key of the file (`file_keys`,
/// as written) that is another spelling of one ([`KeyedDocument::fold`]).
/// Other keys are not sent, so another writer's folders are kept. No seed: a
/// missing file takes only these keys, and a blank one is refused.
pub fn changes_for_keys<T: KeyedDocument>(
    doc: &T,
    keys: &BTreeSet<String>,
    file_keys: &[String],
) -> ConfigChanges {
    let object = doc.object();
    let mut changes = ConfigChanges::default();
    for key in file_keys {
        if keys.contains(&T::fold(key)) && !keys.contains(key) {
            changes.remove.push(key.clone());
        }
    }
    for key in keys {
        match object.get(key) {
            Some(value) => {
                changes.set.insert(key.clone(), value.clone());
            }
            None => changes.remove.push(key.clone()),
        }
    }
    changes
}
