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
//! `ManualConfigWatcher`, since GPUI's deterministic scheduler cannot run
//! with a foreign watcher thread unless the test opts in.
//!
//! `start_config_watcher` is the platform's process-wide wrapper over the
//! same watcher: it watches the platform's own config folder, debounces and
//! can start once per process. The shell watches the folder its
//! `settings.json` lives in (a test's temp folder, for one) and debounces
//! itself, so it takes the per-instance `watch_config_changes` underneath.

use std::path::Path;

use futures::channel::mpsc::{unbounded, UnboundedReceiver};

use crate::model::watch::{PendingWatch, WatchGuard};

/// Config-relative names of changed files, one message per change.
pub type ConfigChanges = UnboundedReceiver<String>;

/// A config watch once registered.
pub type ConfigWatched = Option<(WatchGuard, ConfigChanges)>;

pub trait ConfigWatcher {
    /// Watches the config folder `dir`. `None` when the platform refuses;
    /// the app then runs without autoreload. Blocks on the folder (its
    /// canonical path, the platform's registrations): run it through
    /// [`ConfigWatcher::registration`] from the UI thread.
    fn watch(&self, dir: &Path) -> ConfigWatched;

    /// Creates `dir` if missing and watches it, as work for a blocking
    /// pool (PV-a2-W1: a config folder on a hung mount must not freeze
    /// the window).
    fn registration(&self, dir: &Path) -> PendingWatch<ConfigWatched>;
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
    /// `manual-hidden.json`, shared with the WebView: re-read the manually
    /// hidden entries.
    ManualHidden,
    /// `keybindings.json`, shared with the WebView: re-read the overrides.
    Keybindings,
    /// A file this shell does not read. The WebView's `bookmarks.json`
    /// and `ai-connections.json` have no reader here: bookmarks live in this
    /// shell's own `gpui-state.json`, which only this process writes (the
    /// platform does not report it).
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
        crate::ui::app_state::MANUAL_HIDDEN_FILE => Reload::ManualHidden,
        crate::model::keybindings_file::FILE_NAME => Reload::Keybindings,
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

    fn registration(&self, dir: &Path) -> PendingWatch<ConfigWatched> {
        let dir = dir.to_path_buf();
        PendingWatch::ready(move || {
            let _ = std::fs::create_dir_all(&dir);
            PlatformConfigWatcher.watch(&dir)
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
mod manual {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use futures::channel::mpsc::{unbounded, UnboundedSender};

    use super::{ConfigWatched, ConfigWatcher};
    use crate::model::watch::{PendingWatch, WatchGuard};

    type Watch = (PathBuf, UnboundedSender<String>);

    /// Test source: changes are announced with [`ManualConfigWatcher::changed`].
    #[derive(Clone, Default)]
    pub struct ManualConfigWatcher {
        inner: Arc<Mutex<ManualConfig>>,
    }

    #[derive(Default)]
    struct ManualConfig {
        watches: Vec<Watch>,
        /// While set, registrations wait on these gates (a hung mount).
        stalled: Option<Vec<futures::channel::oneshot::Sender<()>>>,
    }

    impl ManualConfigWatcher {
        fn inner(&self) -> std::sync::MutexGuard<'_, ManualConfig> {
            self.inner.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// Announces that `name` changed; returns how many live watches heard it.
        pub fn changed(&self, name: &str) -> usize {
            let mut inner = self.inner();
            inner.watches.retain(|(_, tx)| !tx.is_closed());
            inner
                .watches
                .iter()
                .filter(|(_, tx)| tx.unbounded_send(name.to_string()).is_ok())
                .count()
        }

        /// The folders watched (live or not).
        pub fn watched(&self) -> Vec<PathBuf> {
            self.inner()
                .watches
                .iter()
                .map(|(p, _)| p.clone())
                .collect()
        }

        /// Registrations hang, as on a hung mount, until
        /// [`ManualConfigWatcher::release`]; one made on the calling thread
        /// ([`ConfigWatcher::watch`]) would block it, which panics.
        pub fn stall(&self) {
            self.inner().stalled.get_or_insert_with(Vec::new);
        }

        /// Lets stalled registrations finish.
        pub fn release(&self) {
            let gates = self.inner().stalled.take().unwrap_or_default();
            for gate in gates {
                let _ = gate.send(());
            }
        }
    }

    impl ConfigWatcher for ManualConfigWatcher {
        fn watch(&self, dir: &Path) -> ConfigWatched {
            let mut inner = self.inner();
            assert!(
                inner.stalled.is_none(),
                "a hung config registration of {} would block the calling thread",
                dir.display()
            );
            let (tx, rx) = unbounded();
            inner.watches.push((dir.to_path_buf(), tx));
            Some((WatchGuard::new(Box::new(())), rx))
        }

        fn registration(&self, dir: &Path) -> PendingWatch<ConfigWatched> {
            let gate = self.inner().stalled.as_mut().map(|gates| {
                let (tx, rx) = futures::channel::oneshot::channel();
                gates.push(tx);
                rx
            });
            let (watcher, dir) = (self.clone(), dir.to_path_buf());
            PendingWatch {
                work: Box::new(move || {
                    let _ = std::fs::create_dir_all(&dir);
                    watcher.watch(&dir)
                }),
                gate,
                waits_on_test: false,
            }
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use manual::ManualConfigWatcher;

#[cfg(test)]
mod tests {
    use super::{reload_for, Reload};

    #[test]
    fn settings_json_user_themes_layouts_folder_views_hidden_entries_and_keybindings_reload_and_nothing_else(
    ) {
        assert_eq!(reload_for("settings.json"), Reload::Settings);
        assert_eq!(reload_for("themes/mine.css"), Reload::Themes);
        assert_eq!(reload_for("themes"), Reload::Themes);
        assert_eq!(reload_for("layouts/wide.css"), Reload::Layouts);
        assert_eq!(reload_for("layouts"), Reload::Layouts);
        assert_eq!(reload_for("folder-views.json"), Reload::FolderViews);
        assert_eq!(reload_for("manual-hidden.json"), Reload::ManualHidden);
        assert_eq!(reload_for("keybindings.json"), Reload::Keybindings);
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
