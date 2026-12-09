//! Config autoreload's change source (ADR 0004, `config_watch.rs` in the
//! platform): which shared config files changed outside this process.
//!
//! The app uses the platform's watcher, [`PlatformConfigWatcher`]: it
//! watches the config folder, follows symlinked `settings.json` (and the
//! other reloadable files) to their canonical targets, re-resolves retargeted
//! links every two seconds and keeps every surviving watch across an inotify
//! ancestor retirement (#604, #626, #938). It reports config-relative names
//! (`settings.json`, `bookmarks.json`, `themes/x.css`, …); [`reload_for`]
//! decides what this shell does with each. Tests announce names through
//! [`ManualConfigWatcher`], since GPUI's deterministic scheduler cannot run
//! with a foreign watcher thread unless the test opts in.
//!
//! `start_config_watcher` is the platform's process-wide wrapper over the
//! same watcher: it watches the platform's own config folder, debounces and
//! can start once per process. The shell watches the folder its
//! `settings.json` lives in (a test's temp folder, for one) and debounces
//! itself, so it takes the per-instance `watch_config_changes` underneath.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

use crate::model::watch::WatchGuard;

/// Config-relative names of changed files, one message per change.
pub type ConfigChanges = UnboundedReceiver<String>;

pub trait ConfigWatcher {
    /// Watches the config folder `dir`. `None` when the platform refuses;
    /// the app then runs without autoreload.
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, ConfigChanges)>;
}

/// What a change to a config file means to this shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reload {
    /// `settings.json`, shared with the WebView: re-read and adopt.
    Settings,
    /// A user colour theme (`themes/*.css`): re-read the theme catalog.
    Themes,
    /// A user layout (`layouts/*.css`): re-read the layout catalog, which
    /// re-applies it live in every window (`docs/layout-themes.md`).
    Layouts,
    /// `folder-views.json`, shared with the WebView: re-read the per-folder
    /// overrides.
    FolderViews,
    /// A file this shell does not read. The WebView's `bookmarks.json`
    /// and `ai-connections.json` have no reader here: bookmarks, recent folders and keybinding
    /// overrides live in this shell's own `gpui-state.json`, which only this
    /// process writes (the platform does not report it).
    Ignored,
}

pub fn reload_for(name: &str) -> Reload {
    match name {
        crate::model::settings_file::FILE_NAME => Reload::Settings,
        name if name.starts_with("themes/") && name.ends_with(".css") => Reload::Themes,
        // The folder itself (created, removed, renamed).
        "themes" => Reload::Themes,
        name if name.starts_with("layouts/") && name.ends_with(".css") => Reload::Layouts,
        "layouts" => Reload::Layouts,
        crate::ui::app_state::FOLDER_VIEWS_FILE => Reload::FolderViews,
        _ => Reload::Ignored,
    }
}

/// The platform's config watcher (`config_watch::watch_config_changes`) on
/// the canonical folder: a watch on a symlinked folder path sees nothing.
/// Dropping the guard stops it, waiting a bounded time for its worker.
pub struct PlatformConfigWatcher;

impl ConfigWatcher for PlatformConfigWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, ConfigChanges)> {
        let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let (tx, rx) = unbounded::<String>();
        let harness = explorer_platform::config_watch::watch_config_changes(dir, move |name| {
            let _ = tx.unbounded_send(name);
        })
        .inspect_err(|e| eprintln!("explorer-gpui: config autoreload disabled: {e}"))
        .ok()?;
        Some((WatchGuard::new(Box::new(harness)), rx))
    }
}

type Watch = (PathBuf, UnboundedSender<String>);

/// Test source: changes are announced with [`ManualConfigWatcher::changed`].
#[derive(Clone, Default)]
pub struct ManualConfigWatcher {
    watches: Rc<RefCell<Vec<Watch>>>,
}

impl ManualConfigWatcher {
    /// Announces that `name` changed; returns how many live watches heard it.
    pub fn changed(&self, name: &str) -> usize {
        let mut watches = self.watches.borrow_mut();
        watches.retain(|(_, tx)| !tx.is_closed());
        watches
            .iter()
            .filter(|(_, tx)| tx.unbounded_send(name.to_string()).is_ok())
            .count()
    }

    /// The folders watched (live or not).
    pub fn watched(&self) -> Vec<PathBuf> {
        self.watches
            .borrow()
            .iter()
            .map(|(p, _)| p.clone())
            .collect()
    }
}

impl ConfigWatcher for ManualConfigWatcher {
    fn watch(&self, dir: &Path) -> Option<(WatchGuard, ConfigChanges)> {
        let (tx, rx) = unbounded();
        self.watches.borrow_mut().push((dir.to_path_buf(), tx));
        Some((WatchGuard::new(Box::new(())), rx))
    }
}

#[cfg(test)]
mod tests {
    use super::{reload_for, Reload};

    #[test]
    fn settings_json_user_themes_layouts_and_folder_views_reload_and_nothing_else() {
        assert_eq!(reload_for("settings.json"), Reload::Settings);
        assert_eq!(reload_for("themes/mine.css"), Reload::Themes);
        assert_eq!(reload_for("themes"), Reload::Themes);
        assert_eq!(reload_for("layouts/wide.css"), Reload::Layouts);
        assert_eq!(reload_for("layouts"), Reload::Layouts);
        assert_eq!(reload_for("folder-views.json"), Reload::FolderViews);
        for other in [
            "bookmarks.json",
            "ai-connections.json",
            "themes/readme.txt",
            "layouts/notes.txt",
            "gpui-state.json",
        ] {
            assert_eq!(reload_for(other), Reload::Ignored, "{other}");
        }
    }
}
