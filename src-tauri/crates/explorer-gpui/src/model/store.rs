//! Persisted user state: settings, bookmarks and frecency history.
//!
//! The WebView shell keeps these in `localStorage`, which a native process
//! cannot read; this shell persists the same shapes as JSON under the user
//! config directory (`tauri-explorer/gpui-state.json`). Sharing one store
//! between both shells is a D6 item in the parity ledger.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::navigation::ViewMode;
use crate::domain::paths;
use crate::domain::preview::{clamp_dock_size, DockMode, DockPosition};

pub const MAX_FRECENCY_ENTRIES: usize = 200;
pub const MAX_ACCESSES_PER_ENTRY: usize = 10;
const MS_PER_HOUR: f64 = 3_600_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub show_hidden: bool,
    pub confirm_delete: bool,
    pub view_mode: String,
    pub show_sidebar: bool,
    pub show_address_bar: bool,
    pub show_status_bar: bool,
    pub yazi_navigation: bool,
    pub zoom_level: u32,
    pub theme: ThemeMode,
    pub sidebar_width: f32,
    pub recent_items_count: usize,
    pub show_recycle_bin: bool,
    pub show_preview_pane: bool,
    /// Info rows under the preview (name, type, size, modified).
    pub show_preview_info: bool,
    /// `right`, `bottom`, `top` or `auto` ([`DockMode`]).
    pub preview_pane_position: String,
    /// Docked width at the right; 0 = default (280).
    pub preview_pane_width: f32,
    /// Docked height at the top or bottom; 0 = default (240).
    pub preview_pane_height: f32,
    /// Base font size for text, code and Markdown previews.
    pub preview_font_size: f32,
    /// Git status chips and tinted names in the file list (default off).
    pub show_git_status: bool,
}

impl Default for Settings {
    /// `DEFAULT_SETTINGS` in `src/lib/state/settings.svelte.ts`.
    fn default() -> Self {
        Self {
            show_hidden: false,
            confirm_delete: true,
            view_mode: "details".into(),
            show_sidebar: true,
            show_address_bar: true,
            show_status_bar: true,
            yazi_navigation: true,
            zoom_level: 100,
            theme: ThemeMode::Light,
            sidebar_width: 240.0,
            recent_items_count: 6,
            show_recycle_bin: true,
            show_preview_pane: false,
            show_preview_info: true,
            preview_pane_position: "right".into(),
            preview_pane_width: 0.0,
            preview_pane_height: 0.0,
            preview_font_size: 12.0,
            show_git_status: false,
        }
    }
}

impl Settings {
    pub fn view_mode(&self) -> ViewMode {
        match self.view_mode.as_str() {
            "list" => ViewMode::List,
            "tiles" => ViewMode::Tiles,
            _ => ViewMode::Details,
        }
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.view_mode = mode.label().to_lowercase();
    }

    /// Zoom 50..=200 in steps of 10.
    pub fn zoom_by(&mut self, delta: i32) {
        self.zoom_level = (self.zoom_level as i32 + delta).clamp(50, 200) as u32;
    }

    pub fn sanitize(&mut self) {
        self.zoom_level = self.zoom_level.clamp(50, 200) / 10 * 10;
        self.sidebar_width = self.sidebar_width.clamp(180.0, 400.0);
        self.recent_items_count = self.recent_items_count.min(50);
        self.preview_pane_position = self.dock_mode().as_str().into();
        for (stored, position) in [
            (&mut self.preview_pane_width, DockPosition::Right),
            (&mut self.preview_pane_height, DockPosition::Bottom),
        ] {
            if *stored != 0.0 {
                *stored = clamp_dock_size(position, *stored);
            }
        }
        if !(8.0..=28.0).contains(&self.preview_font_size) {
            self.preview_font_size = 12.0;
        }
    }

    pub fn dock_mode(&self) -> DockMode {
        DockMode::parse(&self.preview_pane_position)
    }
}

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
    pub settings: Settings,
    pub bookmarks: Vec<String>,
    /// System bookmark rows the user removed ("Downloads", …).
    pub hidden_system_folders: Vec<String>,
    pub frecency: Vec<FrecencyEntry>,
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
        store.settings.sanitize();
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
    pub fn recent_folders(&self, home: &str, now_ms: i64) -> Vec<String> {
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
            .take(self.settings.recent_items_count)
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
        assert_eq!(s.recent_folders("/home/u", HOUR), ["/home/u/b"]);
        s.record_access("/home/u/a", HOUR);
        assert_eq!(
            s.recent_folders("/home/u", HOUR),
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
        s.settings.set_view_mode(ViewMode::Tiles);
        s.add_bookmark("/x");
        s.save(&path).unwrap();
        let loaded = Store::load(&path);
        assert_eq!(loaded, s);
        assert_eq!(loaded.settings.view_mode(), ViewMode::Tiles);
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Store::load(&path), Store::default());
        std::fs::write(
            &path,
            br#"{"settings":{"zoomLevel":9999,"sidebarWidth":5}}"#,
        )
        .unwrap();
        let clamped = Store::load(&path);
        assert_eq!(clamped.settings.zoom_level, 200);
        assert_eq!(clamped.settings.sidebar_width, 180.0);
        assert!(
            clamped.settings.confirm_delete,
            "missing fields keep defaults"
        );
    }

    #[test]
    fn preview_settings_persist_and_malformed_values_are_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut s = Store::default();
        assert!(!s.settings.show_preview_pane && s.settings.show_preview_info);
        s.settings.show_preview_pane = true;
        s.settings.preview_pane_position = "bottom".into();
        s.settings.preview_pane_height = 333.0;
        s.save(&path).unwrap();
        assert_eq!(Store::load(&path), s);
        std::fs::write(
            &path,
            br#"{"settings":{"previewPanePosition":"sideways","previewPaneWidth":5000,"previewPaneHeight":0,"previewFontSize":-3}}"#,
        )
        .unwrap();
        let repaired = Store::load(&path).settings;
        assert_eq!(repaired.dock_mode(), DockMode::Right);
        assert_eq!(repaired.preview_pane_position, "right");
        assert_eq!(repaired.preview_pane_width, 600.0);
        assert_eq!(repaired.preview_pane_height, 0.0, "zero keeps the default");
        assert_eq!(repaired.preview_font_size, 12.0);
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
        let mut z = Settings::default();
        z.zoom_by(-100);
        assert_eq!(z.zoom_level, 50);
    }
}
