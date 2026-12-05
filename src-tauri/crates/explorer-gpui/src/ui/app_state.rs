//! Process-wide state shared by every window: the persisted store, the home
//! directory and the internal file clipboard.

use std::path::PathBuf;

use gpui_kit::{App, Global};

use crate::model::fs_ops::TransferMode;
use crate::model::store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    pub paths: Vec<PathBuf>,
    pub mode: TransferMode,
}

pub struct AppState {
    pub store: Store,
    store_path: Option<PathBuf>,
    pub home: String,
    pub clipboard: Option<FileClipboard>,
}

impl Global for AppState {}

impl AppState {
    pub fn new(store_path: Option<PathBuf>) -> Self {
        let store = store_path.as_deref().map(Store::load).unwrap_or_default();
        let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
        Self { store, store_path, home, clipboard: None }
    }

    pub fn get(cx: &App) -> &AppState {
        cx.global::<AppState>()
    }

    /// Mutates and persists the store.
    pub fn update_store(cx: &mut App, f: impl FnOnce(&mut Store)) {
        let state = cx.global_mut::<AppState>();
        f(&mut state.store);
        if let Some(path) = &state.store_path {
            if let Err(e) = state.store.save(path) {
                eprintln!("explorer-gpui: failed to save state: {e}");
            }
        }
    }

    pub fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}
