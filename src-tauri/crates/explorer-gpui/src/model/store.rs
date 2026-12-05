//! Persisted user state: bookmarks, frecency history and keybinding
//! overrides.
//!
//! The WebView shell keeps these in `localStorage`, which a native process
//! cannot read; this shell persists the same shapes as JSON under the user
//! config directory (`tauri-explorer/gpui-state.json`). Settings are not
//! here: both shells share `settings.json` (`model/settings_file.rs`); an
//! old file's `settings` object only seeds a missing `settings.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::keybindings::Overrides;
use crate::domain::paths;

pub const MAX_FRECENCY_ENTRIES: usize = 200;
pub const MAX_ACCESSES_PER_ENTRY: usize = 10;
const MS_PER_HOUR: f64 = 3_600_000.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub path: String,
    /// Unix milliseconds, oldest first.
    pub accesses: Vec<i64>,
    #[serde(default, rename = "dismissedFromRecent")]
    pub dismissed: bool,
}

/// `computeFrecencyScore`: Σ 1 / (hours since access + 1).
pub fn frecency_score(accesses: &[i64], now_ms: i64) -> f64 {
    accesses
        .iter()
        .map(|&ts| 1.0 / (((now_ms - ts) as f64 / MS_PER_HOUR).max(0.0) + 1.0))
        .sum()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Store {
    /// Settings persisted here before `settings.json` was shared; read once
    /// to seed a missing `settings.json`, then dropped.
    #[serde(rename = "settings", skip_serializing_if = "Option::is_none")]
    pub legacy_settings: Option<serde_json::Value>,
    pub bookmarks: Vec<String>,
    /// System bookmark rows the user removed ("Downloads", …).
    pub hidden_system_folders: Vec<String>,
    pub frecency: Vec<FrecencyEntry>,
    /// Keybinding overrides in the WebView's `explorer-keybindings` shape:
    /// command id → shortcut ("Ctrl+Shift+C") or `null` (unbound).
    #[serde(deserialize_with = "lenient_overrides")]
    pub keybindings: Overrides,
}

/// Keeps every well-typed entry of a keybinding map: a hand-edited entry
/// of the wrong type is dropped instead of failing the whole store (which
/// would reset bookmarks and history).
fn lenient_overrides<'de, D: Deserializer<'de>>(d: D) -> Result<Overrides, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let Some(map) = value.as_object() else {
        return Ok(Overrides::new());
    };
    Ok(map
        .iter()
        .filter_map(|(k, v)| match v {
            serde_json::Value::Null => Some((k.clone(), None)),
            serde_json::Value::String(s) => Some((k.clone(), Some(s.clone()))),
            _ => None,
        })
        .collect())
}

/// Default system bookmark rows, in order, with their accent colours
/// (`domain/quick-access.ts`).
pub const SYSTEM_FOLDERS: &[(&str, &str)] = &[
    ("Downloads", "#0078d4"),
    ("Documents", "#2b579a"),
    ("Pictures", "#008272"),
    ("Videos", "#a855f7"),
    ("Music", "#f472b6"),
];

impl Store {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("tauri-explorer").join("gpui-state.json"))
    }

    /// Loads, tolerating a missing or malformed file (defaults instead).
    pub fn load(path: &Path) -> Self {
        let mut store: Store = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        store.frecency.truncate(MAX_FRECENCY_ENTRIES);
        store
    }

    /// Atomic write (temp file + rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(tmp, path)
    }

    pub fn is_bookmarked(&self, path: &str) -> bool {
        self.bookmarks.iter().any(|b| b == path)
    }

    pub fn add_bookmark(&mut self, path: &str) -> bool {
        if self.is_bookmarked(path) {
            return false;
        }
        self.bookmarks.push(path.to_string());
        true
    }

    pub fn remove_bookmark(&mut self, path: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b != path);
        before != self.bookmarks.len()
    }

    /// Visible system rows as `(label, path, colour)` under `home`.
    pub fn system_folders(&self, home: &str) -> Vec<(&'static str, String, &'static str)> {
        SYSTEM_FOLDERS
            .iter()
            .filter(|(label, _)| !self.hidden_system_folders.iter().any(|h| h == label))
            .map(|&(label, color)| (label, paths::join(home, label), color))
            .collect()
    }

    pub fn record_access(&mut self, path: &str, now_ms: i64) {
        match self.frecency.iter_mut().find(|e| e.path == path) {
            Some(entry) => {
                entry.accesses.push(now_ms);
                entry.dismissed = false;
                let excess = entry.accesses.len().saturating_sub(MAX_ACCESSES_PER_ENTRY);
                entry.accesses.drain(..excess);
            }
            None => {
                self.frecency.push(FrecencyEntry {
                    path: path.to_string(),
                    accesses: vec![now_ms],
                    dismissed: false,
                });
                if self.frecency.len() > MAX_FRECENCY_ENTRIES {
                    // Evict the lowest-scoring entry.
                    if let Some((i, _)) = self.frecency.iter().enumerate().min_by(|a, b| {
                        frecency_score(&a.1.accesses, now_ms)
                            .total_cmp(&frecency_score(&b.1.accesses, now_ms))
                    }) {
                        self.frecency.remove(i);
                    }
                }
            }
        }
    }

    pub fn frecency_of(&self, path: &str, now_ms: i64) -> f64 {
        self.frecency
            .iter()
            .find(|e| e.path == path)
            .map_or(0.0, |e| frecency_score(&e.accesses, now_ms))
    }

    pub fn dismiss_recent(&mut self, path: &str) {
        if let Some(e) = self.frecency.iter_mut().find(|e| e.path == path) {
            e.dismissed = true;
        }
    }

    /// Sidebar "Recent": frecency-ranked folders, excluding bookmarks, system
    /// rows, home, filesystem roots and dismissed entries.
    pub fn recent_folders(&self, home: &str, now_ms: i64, recent_count: usize) -> Vec<String> {
        let system: Vec<String> = SYSTEM_FOLDERS
            .iter()
            .map(|(l, _)| paths::join(home, l))
            .collect();
        let mut ranked: Vec<(f64, &str)> = self
            .frecency
            .iter()
            .filter(|e| !e.dismissed)
            .filter(|e| e.path != home && paths::parent(&e.path).is_some())
            .filter(|e| !self.is_bookmarked(&e.path) && !system.contains(&e.path))
            .map(|e| (frecency_score(&e.accesses, now_ms), e.path.as_str()))
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        ranked
            .into_iter()
            .take(recent_count)
            .map(|(_, p)| p.to_string())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    #[test]
    fn frecency_weights_recent_accesses() {
        assert_eq!(frecency_score(&[0], 0), 1.0);
        assert!((frecency_score(&[0], HOUR) - 0.5).abs() < 1e-9);
        assert_eq!(
            frecency_score(&[10], 0),
            1.0,
            "future accesses clamp to now"
        );
    }

    #[test]
    fn recent_excludes_home_bookmarks_and_dismissed() {
        let mut s = Store::default();
        for p in [
            "/home/u",
            "/home/u/a",
            "/home/u/b",
            "/home/u/Downloads",
            "/",
            "/home/u/c",
        ] {
            s.record_access(p, 0);
        }
        s.record_access("/home/u/b", 0);
        s.add_bookmark("/home/u/c");
        s.dismiss_recent("/home/u/a");
        assert_eq!(s.recent_folders("/home/u", HOUR, 6), ["/home/u/b"]);
        s.record_access("/home/u/a", HOUR);
        assert_eq!(
            s.recent_folders("/home/u", HOUR, 6),
            ["/home/u/a", "/home/u/b"],
            "re-access un-dismisses and outranks"
        );
    }

    #[test]
    fn access_lists_are_capped() {
        let mut s = Store::default();
        for t in 0..25 {
            s.record_access("/x", t);
        }
        assert_eq!(s.frecency[0].accesses.len(), MAX_ACCESSES_PER_ENTRY);
        assert_eq!(s.frecency[0].accesses[0], 15);
        for i in 0..(MAX_FRECENCY_ENTRIES + 5) {
            s.record_access(&format!("/d{i}"), 1_000_000);
        }
        assert_eq!(s.frecency.len(), MAX_FRECENCY_ENTRIES);
    }

    #[test]
    fn round_trip_and_malformed_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/state.json");
        let mut s = Store::default();
        s.add_bookmark("/x");
        s.keybindings
            .insert("edit.copy".into(), Some("Ctrl+Shift+C".into()));
        s.keybindings.insert("edit.paste".into(), None);
        s.save(&path).unwrap();
        let loaded = Store::load(&path);
        assert_eq!(loaded, s);
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Store::load(&path), Store::default());
    }

    #[test]
    fn a_bad_keybinding_entry_does_not_reset_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            br#"{"bookmarks":["/b"],"keybindings":{"edit.copy":"Ctrl+K","edit.cut":42,"edit.paste":null}}"#,
        )
        .unwrap();
        let loaded = Store::load(&path);
        assert_eq!(loaded.bookmarks, ["/b"]);
        assert_eq!(loaded.keybindings.len(), 2);
        assert_eq!(loaded.keybindings["edit.copy"].as_deref(), Some("Ctrl+K"));
        assert_eq!(loaded.keybindings["edit.paste"], None);
        std::fs::write(&path, br#"{"bookmarks":["/b"],"keybindings":"nope"}"#).unwrap();
        assert_eq!(Store::load(&path).bookmarks, ["/b"]);
    }

    #[test]
    fn legacy_settings_are_read_but_not_written_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, br#"{"settings":{"showHidden":true},"bookmarks":[]}"#).unwrap();
        let mut loaded = Store::load(&path);
        assert_eq!(
            loaded.legacy_settings,
            Some(serde_json::json!({"showHidden": true}))
        );
        loaded.legacy_settings = None;
        loaded.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("settings"), "{text}");
    }

    #[test]
    fn system_rows_and_bookmarks() {
        let mut s = Store::default();
        s.hidden_system_folders.push("Music".into());
        let rows = s.system_folders("/home/u");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].1, "/home/u/Downloads");
        assert!(s.add_bookmark("/p") && !s.add_bookmark("/p"));
        assert!(s.remove_bookmark("/p") && !s.remove_bookmark("/p"));
    }
}
