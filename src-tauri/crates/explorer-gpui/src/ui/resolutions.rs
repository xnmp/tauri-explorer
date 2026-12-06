//! Window-wide lazy row metadata (`domain::lazy_cache`): the Details
//! Resolution column's image header sizes and every view's empty-folder
//! ghosting. A row asks while it is drawn; the read runs off the UI thread,
//! and when it lands only the views that asked are notified.

use std::future::Future;
use std::hash::Hash;

use gpui_kit::{App, EntityId, Global};

use crate::domain::image_resolution::Key;
use crate::domain::lazy_cache::{LazyCache, Lookup};
use crate::ui::app_state::AppState;

/// Answers kept per kind: far more than any window shows at once.
const CAPACITY: usize = 4096;

struct Lazy<K, V>(LazyCache<K, V, EntityId>);

impl<K: 'static, V: 'static> Global for Lazy<K, V> {}

/// `key`'s answer, starting `read` when nobody has asked yet.
fn request<K, V, F>(key: &K, viewer: EntityId, cx: &mut App, read: impl FnOnce(K) -> F) -> Lookup<V>
where
    K: Hash + Eq + Clone + 'static,
    V: Copy + 'static,
    F: Future<Output = V> + 'static,
{
    if !cx.has_global::<Lazy<K, V>>() {
        cx.set_global(Lazy::<K, V>(LazyCache::new(CAPACITY)));
    }
    let (lookup, start) = cx.global_mut::<Lazy<K, V>>().0.request(key, viewer);
    if start {
        let key = key.clone();
        let work = read(key.clone());
        cx.spawn(async move |cx| {
            let value = work.await;
            cx.update(|cx| {
                let waiters = cx.global_mut::<Lazy<K, V>>().0.finish(key, value);
                for viewer in waiters {
                    cx.notify(viewer);
                }
            });
        })
        .detach();
    }
    lookup
}

/// An image's header size through `explorer_platform::files::image_resolution`.
pub fn resolution(key: &Key, viewer: EntityId, cx: &mut App) -> Lookup<Option<(u32, u32)>> {
    request(key, viewer, cx, |key| {
        let read = crate::model::platform::spawn(
            explorer_platform::files::image_resolution::get_image_resolution(key.path),
        );
        async move { read.await.map(|r| (r.width, r.height)) }
    })
}

/// A folder at one version (its own modified time, which an entry added or
/// removed changes) under one hidden-file setting (`EmptyFolderResolver`
/// keys by `showHidden`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmptyKey {
    pub path: String,
    pub show_hidden: bool,
    pub version: (Option<i64>, u32),
}

/// Whether a folder has no entry visible under its key's hidden-file rule
/// (`is_directory_empty`), through explorer-core's listing; an unreadable
/// folder counts as not empty.
pub fn empty_folder(key: &EmptyKey, viewer: EntityId, cx: &mut App) -> Lookup<bool> {
    let blocking = cx.global::<AppState>().blocking;
    let executor = cx.background_executor().clone();
    request(key, viewer, cx, move |key| {
        blocking.spawn(&executor, move || {
            crate::ui::pane::has_no_visible_entries(&key.path, key.show_hidden) == Some(true)
        })
    })
}

/// A known answer for `key`, without asking.
pub fn known_empty(key: &EmptyKey, cx: &App) -> Option<bool> {
    cx.try_global::<Lazy<EmptyKey, bool>>()
        .and_then(|l| l.0.peek(key))
}
