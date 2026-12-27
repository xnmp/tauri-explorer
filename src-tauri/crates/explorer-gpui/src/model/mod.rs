//! Stateful, GPUI-free application model: panes, window topology and
//! filesystem mutations. Views hold these and render them.

pub mod ai;
pub mod app_icon;
pub mod app_log;
pub mod atomic_file;
pub mod avatars;
pub mod clipboard;
pub mod config_watch;
pub mod content_search;
pub mod crash;
pub mod entry_lineage;
pub mod file_view;
pub mod folders;
pub mod git;
pub mod git_graph;
pub mod git_graph_ops;
pub mod git_network;
pub mod github;
pub mod history;
pub mod html_raster;
pub mod image_crop;
pub mod image_jobs;
pub mod jobs;
pub mod keybindings_file;
pub mod launch;
pub mod parity_hold;
pub use explorer_platform::launch_args;
pub mod math_raster;
pub mod miller;
pub mod mutations;
pub mod open_history;
pub mod open_with;
pub mod pane;
pub mod pdf;
pub mod pdf_raster;
pub mod peek;
pub mod photos;
pub mod picture;
pub mod platform;
pub mod plugins;
pub mod preview;
pub mod quick_open;
pub mod raster_ipc;
pub mod recovery;
pub mod settings_file;
pub mod shared_config;
/// One shell per profile (W-R1); Linux only, like the Tauri shell's.
#[cfg(target_os = "linux")]
pub mod single_instance;
pub mod startup;
pub mod status_scan;
pub mod store;
pub mod svg_raster;
pub mod svg_worker;
pub mod terminal;
pub mod thumbnails;
pub mod trash;
pub mod user_report;
pub mod video;
pub mod wallpaper;
pub mod watch;
pub mod workspace;

/// Locks a `std` mutex, taking the guard back when another thread panicked
/// while holding it (`57613bf34`, #110): the guarded data stays valid, and
/// one worker's panic must not become a panic on every later lock, the UI
/// thread's included.
pub trait LockExt<T: ?Sized> {
    fn lock_or_recover(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T: ?Sized> LockExt<T> for std::sync::Mutex<T> {
    fn lock_or_recover(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A private `XDG_CACHE_HOME` for every lib test that reaches the shared
/// thumbnail and rendition caches, so tests never write to the user's.
#[cfg(test)]
pub(crate) mod test_cache {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    pub fn private_cache_home() -> &'static PathBuf {
        static HOME: OnceLock<PathBuf> = OnceLock::new();
        HOME.get_or_init(|| {
            let dir = tempfile::tempdir().expect("temp cache").keep();
            std::env::set_var("XDG_CACHE_HOME", &dir);
            dir
        })
    }
}
