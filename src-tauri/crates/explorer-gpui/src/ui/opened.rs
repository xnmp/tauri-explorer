//! Date opened (#1525, #1526): the app's open history merged with the OS's
//! recent-files record, newest wins (`open-history-combined.svelte.ts`).
//! The history loads on the first read and saves 500 ms after a change;
//! both run off the UI thread through `AppState::open_history_file`.

use std::time::Duration;

use gpui_kit::App;

use crate::domain::open_history::Op;
use crate::ui::app_state::AppState;

/// Coalescing delay for saves (`saveDelayMs`).
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// When `path` (a wire path) was last opened, by this app or (with
/// `osRecentSources` on) another application; `None` while unknown. A row
/// reading it asks for what is missing; `viewer` is told when it lands.
pub fn last_opened(path: &str, viewer: gpui_kit::EntityId, cx: &mut App) -> Option<i64> {
    ensure_loaded(cx);
    let app = AppState::get(cx).open_history.last_opened(path);
    let os = if AppState::get(cx).settings.os_recent_sources {
        match crate::ui::resolutions::os_opened(path, viewer, cx) {
            crate::domain::lazy_cache::Lookup::Ready(t) => t,
            crate::domain::lazy_cache::Lookup::Pending => None,
        }
    } else {
        None
    };
    crate::domain::open_history::newest(app, os)
}

/// A file was handed to another program successfully (`onFileLaunched`):
/// directory navigation is not an open.
pub fn record(path: &str, cx: &mut App) {
    change(
        Op::Open {
            path: path.to_string(),
            at: AppState::now_ms(),
        },
        cx,
    );
}

/// An in-app rename or move: the entry, and a folder's descendants, keep
/// their Date opened (`moveOpenHistory`, #1525).
pub fn moved(from: &str, to: &str, cx: &mut App) {
    if from != to {
        change(
            Op::Move {
                from: from.to_string(),
                to: to.to_string(),
            },
            cx,
        );
    }
}

/// Deleted or trashed paths leave the history (`forgetOpenHistory`), so a
/// new file at the same path never inherits an old Date opened.
pub fn forgotten(paths: Vec<String>, cx: &mut App) {
    if !paths.is_empty() {
        change(Op::Forget { paths }, cx);
    }
}

fn change(op: Op, cx: &mut App) {
    ensure_loaded(cx);
    cx.global_mut::<AppState>().open_history.change(op);
    cx.refresh_windows();
    if cx.global_mut::<AppState>().open_history.schedule() {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            cx.update(|cx| {
                cx.global_mut::<AppState>().open_history.delay_elapsed();
                save(cx);
            });
        })
        .detach();
    }
}

fn ensure_loaded(cx: &mut App) {
    if !cx.global_mut::<AppState>().open_history.begin_load() {
        return;
    }
    let read = (AppState::get(cx).open_history_file.read)();
    let read = crate::ui::mutations::tracked(read, cx);
    cx.spawn(async move |cx| {
        // Unreadable reads as empty: the history never fails a listing.
        let stored = read.await.unwrap_or_default();
        cx.update(|cx| {
            cx.global_mut::<AppState>().open_history.loaded(&stored);
            cx.refresh_windows();
            save(cx);
        });
    })
    .detach();
}

/// Writes pending changes, merged over what is stored now.
fn save(cx: &mut App) {
    let Some(replay) = cx.global_mut::<AppState>().open_history.begin_save() else {
        return;
    };
    let file = AppState::get(cx).open_history_file.clone();
    let work = crate::ui::mutations::tracked(
        async move {
            let stored = (file.read)().await.unwrap_or_default();
            (stored, file)
        },
        cx,
    );
    cx.spawn(async move |cx| {
        let (stored, file) = work.await;
        let doc = cx.update(|cx| AppState::get(cx).open_history.document(&stored, &replay));
        let text = crate::domain::open_history::serialize(&doc);
        let written = cx.update(|cx| crate::ui::mutations::tracked((file.write)(text), cx));
        let ok = written.await.is_ok();
        cx.update(|cx| {
            let again = cx
                .global_mut::<AppState>()
                .open_history
                .saved(doc, replay, ok);
            cx.refresh_windows();
            if again {
                save(cx);
            }
        });
    })
    .detach();
}
