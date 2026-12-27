//! Window-wide lazy row metadata (`domain::lazy_cache`): the Details
//! Resolution column's image header sizes, every view's empty-folder
//! ghosting and the Tiles folder previews. A row asks while it is drawn; the read runs off the UI thread,
//! and when it lands only the views that asked are notified.

use std::future::Future;
use std::hash::Hash;

use explorer_platform::files::photo_info::{self, PhotoInfo};
use gpui_kit::{App, EntityId, Global};

use crate::domain::image_resolution::Key;
use crate::domain::lazy_cache::{LazyCache, Lookup};
use crate::ui::app_state::AppState;

/// Answers kept per kind besides those in use: more than a window shows at once.
const CAPACITY: usize = 4096;

struct Lazy<K, V>(LazyCache<K, V, EntityId>);

impl<K: 'static, V: 'static> Global for Lazy<K, V> {}

/// `key`'s answer, starting `read` when nobody has asked yet.
fn request<K, V, F>(key: &K, viewer: EntityId, cx: &mut App, read: impl FnOnce(K) -> F) -> Lookup<V>
where
    K: Hash + Eq + Clone + 'static,
    V: Clone + 'static,
    F: Future<Output = V> + 'static,
{
    if !cx.has_global::<Lazy<K, V>>() {
        cx.set_global(Lazy::<K, V>(LazyCache::new(CAPACITY)));
    }
    let now = cx.background_executor().now();
    let (lookup, start) = cx.global_mut::<Lazy<K, V>>().0.request(key, viewer, now);
    if start {
        let key = key.clone();
        // Counted as platform work in flight, so headless tests settle
        // until it lands.
        let work = crate::ui::mutations::tracked(read(key.clone()), cx);
        cx.spawn(async move |cx| {
            let value = work.await;
            cx.update(|cx| {
                let now = cx.background_executor().now();
                let waiters = cx.global_mut::<Lazy<K, V>>().0.finish(key, value, now);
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

/// A photo's shown size and the date it was taken, from its header.
pub fn photo_info(key: &Key, viewer: EntityId, cx: &mut App) -> Lookup<PhotoInfo> {
    request(key, viewer, cx, |key| {
        crate::model::platform::spawn(photo_info::get_photo_info(key.path))
    })
}

/// A video's playback length in seconds through the platform's
/// `media_duration` (the Details Length column, #995), per content version:
/// a rewrite (modified time to the nanosecond, or size) asks again.
pub fn media_length(key: &Key, viewer: EntityId, cx: &mut App) -> Lookup<Option<f64>> {
    request(key, viewer, cx, |key| {
        let read = crate::model::platform::spawn(
            explorer_platform::media_duration::get_media_durations(vec![key.path]),
        );
        async move {
            read.await
                .ok()
                .and_then(|lengths| lengths.into_iter().next().flatten())
        }
    })
}

/// How long an OS recent-files answer stands before a read asks again
/// (`OS_TTL_MS`): an open made in another application shows up later.
const OS_TTL_MS: i64 = 60_000;

/// One path's OS answer within one TTL window.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct OsKey {
    path: String,
    window: i64,
}

/// When the OS last saw `path` opened (#1526, `os_recent`, read-only and
/// local), epoch ms.
pub fn os_opened(path: &str, viewer: EntityId, cx: &mut App) -> Lookup<Option<i64>> {
    let key = OsKey {
        path: path.to_string(),
        window: AppState::now_ms().div_euclid(OS_TTL_MS),
    };
    request(&key, viewer, cx, |key| {
        let read =
            crate::model::platform::spawn(explorer_platform::os_recent::opened_times(vec![key
                .path
                .clone()]));
        async move {
            read.await
                .ok()
                .and_then(|times| times.get(&key.path).copied())
        }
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
    /// (generation, per-folder count), bumped when this app changes the
    /// folder's contents (#678): the listing that shows the folder need not
    /// change, so its modified time there can be stale.
    pub epoch: (u64, u64),
}

/// Per-folder emptiness epochs ([`EmptyKey::epoch`]). When the map is
/// trimmed the generation advances, so no folder's epoch can repeat one an
/// older answer was cached under.
#[derive(Default)]
struct EmptyEpochs {
    generation: u64,
    folders: std::collections::HashMap<String, u64>,
}

impl Global for EmptyEpochs {}

/// The key for `path` at its listed `version` under `show_hidden`.
pub fn empty_key(
    path: String,
    show_hidden: bool,
    version: (Option<i64>, u32),
    cx: &App,
) -> EmptyKey {
    let epoch = cx.try_global::<EmptyEpochs>().map_or((0, 0), |e| {
        (e.generation, e.folders.get(&path).copied().unwrap_or(0))
    });
    EmptyKey {
        path,
        show_hidden,
        version,
        epoch,
    }
}

/// This app changed the contents of `dirs`: ask about their emptiness
/// again, and repaint so the views that show them do.
pub fn contents_changed<'a>(dirs: impl IntoIterator<Item = &'a str>, cx: &mut App) {
    let epochs = cx.default_global::<EmptyEpochs>();
    let mut any = false;
    for dir in dirs {
        *epochs.folders.entry(dir.to_string()).or_default() += 1;
        any = true;
    }
    // Bounded: trimming starts a new generation, which only costs re-reads.
    if epochs.folders.len() > 4096 {
        epochs.folders.clear();
        epochs.generation += 1;
    }
    if any {
        cx.refresh_windows();
    }
}

/// Whether a folder has no entry visible under its key's hidden-file rule,
/// through the platform probe the app's `is_directory_empty` runs; an
/// unreadable folder counts as not empty.
pub fn empty_folder(key: &EmptyKey, viewer: EntityId, cx: &mut App) -> Lookup<bool> {
    let blocking = cx.global::<AppState>().blocking;
    let executor = cx.background_executor().clone();
    request(key, viewer, cx, move |key| {
        blocking.spawn(&executor, move || {
            explorer_platform::files::emptiness::directory_is_empty(
                &crate::domain::wire::native(&key.path),
                key.show_hidden,
            )
        })
    })
}

/// A known answer for `key`, without asking.
pub fn known_empty(key: &EmptyKey, cx: &App) -> Option<bool> {
    cx.try_global::<Lazy<EmptyKey, bool>>()
        .and_then(|l| l.0.peek(key))
}

/// A folder's preview images.
pub type Preview = std::sync::Arc<Vec<crate::domain::folder_preview::PreviewImage>>;

/// The images a folder's tile previews (`get_folder_preview`), per folder
/// version and contents epoch (an [`EmptyKey`]: the folder's listed modified
/// time, and this app's own changes inside it). Empty when it has none or
/// cannot be read: the tile keeps its plain folder icon.
pub fn folder_preview(key: &EmptyKey, viewer: EntityId, cx: &mut App) -> Lookup<Preview> {
    request(key, viewer, cx, |key| {
        crate::model::thumbnails::folder_preview(key.path)
    })
}

/// The preview cached under `key`, without asking.
pub fn known_folder_preview(key: &EmptyKey, cx: &App) -> Option<Preview> {
    cx.try_global::<Lazy<EmptyKey, Preview>>()
        .and_then(|l| l.0.peek(key))
}
