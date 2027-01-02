//! The Size column's folders (#2635): the ones on screen are measured one at a
//! time, and a walk stops when its folder is no longer among them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::*;
use crate::domain::folder_sizes::{FolderSizes, Modified};

#[derive(Default)]
struct Sizes(FolderSizes);

impl Global for Sizes {}

/// What this app changed inside `dirs` shows in the sizes of the folders
/// around it.
pub(crate) fn contents_changed<'a>(dirs: impl IntoIterator<Item = &'a str>, cx: &mut App) {
    let sizes = &mut cx.default_global::<Sizes>().0;
    dirs.into_iter().for_each(|dir| sizes.changed(dir));
}

/// A folder being walked, until dropped.
struct Walking {
    path: String,
    stop: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Walking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct DrawnFolders {
    /// This frame's, from the top.
    drawn: Vec<(String, Modified)>,
    walking: Option<Walking>,
}

impl PaneView {
    /// Measures what this frame is about to draw, once it has.
    pub(super) fn follow_drawn_folders(&mut self, cx: &mut Context<Self>) {
        self.folder_sizes.drawn.clear();
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = pane.update(cx, |pane, cx| pane.measure_next_folder(cx));
        });
    }

    /// The Size column draws the rows `range`.
    pub(super) fn drew_sizes_of(&mut self, range: &std::ops::Range<usize>, cx: &App) {
        if !AppState::get(cx).settings.folder_sizes || self.in_bin() {
            return;
        }
        let creating = usize::from(self.is_creating());
        let folder = |ix: usize| match self.view_row(ix.checked_sub(creating)?)? {
            ViewRow::Entry { pos, .. } => {
                let row = (self.state.row(pos)).filter(|r| r.is_dir() && !r.is_symlink())?;
                let modified = (row.mtime_secs(), row.mtime_subsec_nanos());
                Some((row.path_wire(), modified))
            }
            ViewRow::Note(_) => None,
        };
        // The list may draw its first row alone to see how high it is: the
        // rows on screen come last.
        self.folder_sizes.drawn = range.clone().filter_map(folder).collect();
    }

    /// The Size cell of a folder that has been measured.
    pub(super) fn folder_size_of(&self, texts: &RowTexts, cx: &App) -> Option<String> {
        let on = texts.is_dir && !texts.is_symlink && AppState::get(cx).settings.folder_sizes;
        let sizes = cx.try_global::<Sizes>().filter(|_| on)?;
        sizes.0.bytes(&texts.path).map(format_size)
    }

    /// F5 measures again.
    pub(super) fn refresh_folder_sizes(cx: &mut App) {
        cx.default_global::<Sizes>().0.all_changed();
    }

    fn measure_next_folder(&mut self, cx: &mut Context<Self>) {
        let drawn = std::mem::take(&mut self.folder_sizes.drawn);
        if let Some(walking) = &self.folder_sizes.walking {
            if drawn.iter().any(|(path, _)| *path == walking.path) {
                return;
            }
            self.folder_sizes.walking = None;
        }
        let now = cx.background_executor().now();
        let sizes = &mut cx.default_global::<Sizes>().0;
        let Some(walk) =
            (drawn.iter()).find_map(|(path, modified)| sizes.due(path, *modified, now))
        else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (dir, stopped) = (wire::native(&walk.path), stop.clone());
        let measured = AppState::spawn_blocking(cx, move || {
            explorer_platform::files::folder_size::folder_size(&dir, &stopped)
        });
        self.folder_sizes.walking = Some(Walking {
            path: walk.path.clone(),
            stop,
            _task: cx.spawn(async move |pane, cx| {
                let bytes = measured.await;
                let _ = pane.update(cx, |pane, cx| {
                    let now = cx.background_executor().now();
                    cx.default_global::<Sizes>().0.finish(walk, bytes, now);
                    pane.folder_sizes.walking = None;
                    // The next one starts with the frame that shows this one.
                    cx.notify();
                });
            }),
        });
    }
}
