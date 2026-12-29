//! Recursive search-cache coverage (#651, #2046).
//!
//! Quick Open reuses a root's recursive listing only while a recursive native
//! watch covers that root, so every change under it reaches the cache
//! ([`crate::search::SearchCacheCoverage`]). This module is that watch:
//!
//! - [`recursive_observation`] turns a recursive [`Observation`]'s notices into
//!   cache invalidations: a change invalidates the listings that contain its
//!   path, a lost or invalidated root drops that root's listings.
//! - [`SearchCacheWatch`] is a complete coverage for a shell without directory
//!   leases (the GPUI shell): it owns a [`SearchObservation`] over the native
//!   `notify` watcher and covers a root from the first search of it that is not
//!   cancelled until [`SearchCacheWatch::release`]. Recursive watches are a
//!   bounded OS resource (inotify's `max_user_watches` is shared with the
//!   shell's own directory watches), so the shell must release a root when it
//!   stops searching it, as the app does when a pane's lease ends.
//!
//! The Tauri app admits a root only while one of its panes' directory leases
//! covers it, so it composes the same [`SearchObservation`] and
//! [`recursive_observation`] inside its lease registry
//! (`src-tauri/src/files/fs_watcher.rs`) instead of using [`SearchCacheWatch`].

use super::search_observation::SearchObservation;
use super::watch_observation::{Callback, Factory, Mode, Notice, Observation};
use crate::search::SearchCacheCoverage;
use crate::search_cache::SearchEntryCache;
use notify::Watcher;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Where a recursive watch's notices invalidate cached listings.
pub trait CacheInvalidation: Clone + Send + Sync + 'static {
    /// `path` changed: drop every listing that contains it.
    fn changed(&self, path: &Path);
    /// Coverage of `root` was lost or replaced: drop its listings.
    fn root(&self, path: &Path);
}

/// Quick Open's process-wide listing cache (`search::SEARCH_ENTRY_CACHE`).
#[derive(Clone, Copy, Debug, Default)]
pub struct GlobalSearchCache;

impl CacheInvalidation for GlobalSearchCache {
    fn changed(&self, path: &Path) {
        crate::search::invalidate_search_cache_for_change(path);
    }
    fn root(&self, path: &Path) {
        crate::search::invalidate_search_cache_root(path);
    }
}

/// A private listing cache (tests, or a shell that keeps its own).
impl<T: Send + Sync + 'static> CacheInvalidation for Arc<SearchEntryCache<T>> {
    fn changed(&self, path: &Path) {
        self.invalidate_for_change(path);
    }
    fn root(&self, path: &Path) {
        self.invalidate_root(path);
    }
}

/// The platform's native watcher (`notify`'s recommended backend).
pub fn native_watcher(callback: Callback) -> notify::Result<Box<dyn Watcher + Send>> {
    notify::recommended_watcher(callback)
        .map(|watcher| Box::new(watcher) as Box<dyn Watcher + Send>)
}

/// A recursive observation whose notices invalidate `cache`. `wake` runs when
/// a fault needs recovery; [`SearchObservation`]'s worker already hears of it
/// and recovers by itself, so a shell without other maintenance passes a no-op.
pub fn recursive_observation<C: CacheInvalidation>(
    factory: Factory,
    cache: C,
    wake: impl Fn() + Send + Sync + 'static,
) -> Observation {
    Observation::new(
        Mode::Recursive,
        factory,
        Arc::new(move |notice| match notice {
            Notice::Wake => wake(),
            Notice::Changed { path, .. } => cache.changed(&path),
            // A gap in coverage: advance the root's revision before the native
            // generation advertises coverage again, so a walk from the gap
            // cannot publish into the recovered cache.
            Notice::Lost(roots) | Notice::Invalidated(roots) => {
                for root in roots {
                    cache.root(&root);
                }
            }
            Notice::Restored { .. } => {}
        }),
    )
}

/// Recursive search-cache coverage for a shell without directory leases.
/// A root is covered from the first uncancelled search of it (once the native
/// watch installs; a failed install keeps retrying) until [`Self::release`];
/// native faults withdraw coverage until the worker's recovery reinstalls it.
/// Nothing is released automatically: the owner decides when a root stops
/// being searched (for example when the Quick Open root changes) and must call
/// [`Self::release`] then, or a searched root such as the home folder keeps a
/// recursive watch over its whole tree.
pub struct SearchCacheWatch<C: CacheInvalidation = GlobalSearchCache> {
    search: SearchObservation,
    cache: C,
}

impl SearchCacheWatch<GlobalSearchCache> {
    /// Coverage for Quick Open's process-wide cache over the native watcher.
    pub fn new() -> Self {
        Self::with_factory(GlobalSearchCache, Box::new(native_watcher))
    }
}

impl Default for SearchCacheWatch<GlobalSearchCache> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: CacheInvalidation> SearchCacheWatch<C> {
    /// Coverage invalidating `cache`, over watchers made by `factory`.
    pub fn with_factory(cache: C, factory: Factory) -> Self {
        Self {
            search: SearchObservation::new(recursive_observation(factory, cache.clone(), || {})),
            cache,
        }
    }

    /// Stop covering `root` and drop its cached listings.
    pub fn release(&self, root: &Path) {
        self.search.remove(root);
        self.cache.root(root);
    }
}

impl<C: CacheInvalidation> SearchCacheCoverage for SearchCacheWatch<C> {
    fn ensure_watched(&self, root: &Path) -> bool {
        self.ensure_watched_cancellable(root, Arc::new(AtomicBool::new(false)))
    }

    fn ensure_watched_cancellable(&self, root: &Path, cancelled: Arc<AtomicBool>) -> bool {
        if cancelled.load(Ordering::Acquire) {
            return false;
        }
        // Recursive registration can walk millions of directories: it runs on
        // the observation's worker, and only this caller waits for it.
        self.search.prepare_cancellable(root, cancelled).wait() && self.search.healthy(root)
    }

    fn is_watched(&self, root: &Path) -> bool {
        self.search.healthy(root)
    }
}

#[cfg(test)]
#[path = "../../test_support/search_watch.rs"]
mod tests;
