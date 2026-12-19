//! Quick Open's recursive search: `explorer-platform`'s streaming search, the
//! one the WebView uses (`start_streaming_search`), so the walk, its skip
//! rules, the deferred build-output pass and the backend score are shared.
//! Ranking on top of it is `domain::quick_open`.
//!
//! Each search gets its own channel, so a stream can only ever carry its own
//! search's events: the WebView's id correlation (#1581) holds by
//! construction. Dropping the [`Stream`], or the future [`start`] returns at
//! any point, cancels the backend walk (#600, #615): the cancellation guard
//! is created on the platform runtime together with the search, so a start
//! that resolves after its caller left still cancels the orphan.
//!
//! A root's recursive listing is cached only while a recursive native watch
//! covers it (#651, #1007): [`Coverage`] is `explorer-platform`'s
//! [`SearchCacheWatch`], held to the one root Quick Open last searched.
//! Searching another root releases the previous one, so the shell keeps at
//! most one recursive watch (they share inotify's `max_user_watches` with
//! the directory watches) and a stale root's listings are dropped.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Mutex};

use explorer_platform::files::search_watch::{
    CacheInvalidation, GlobalSearchCache, SearchCacheWatch,
};
use explorer_platform::search::{self, SearchCacheCoverage, SearchResultsEvent, SearchResultsSink};
use futures::channel::mpsc;

use crate::domain::quick_open::{BackendHit, RESULT_LIMIT};

/// Quick Open's cache coverage: the platform watch over the last searched
/// root only.
pub struct Coverage<C: CacheInvalidation = GlobalSearchCache> {
    watch: SearchCacheWatch<C>,
    root: Mutex<Option<PathBuf>>,
}

impl<C: CacheInvalidation> Coverage<C> {
    pub fn new(watch: SearchCacheWatch<C>) -> Self {
        Self {
            watch,
            root: Mutex::new(None),
        }
    }

    /// Makes `root` the searched root, releasing the previous one (its
    /// recursive watch and cached listings).
    fn retarget(&self, root: &Path) {
        let mut current = self.root.lock().unwrap_or_else(|p| p.into_inner());
        if current.as_deref() == Some(root) {
            return;
        }
        if let Some(old) = current.replace(root.to_path_buf()) {
            self.watch.release(&old);
        }
    }

    /// The root currently covered (tests).
    pub fn root(&self) -> Option<PathBuf> {
        self.root.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl<C: CacheInvalidation> Coverage<C> {
    /// A watch installed for `root` after another root took over (two
    /// windows searching at once) is released at once: it would otherwise
    /// never be released.
    fn settle(&self, root: &Path, covered: bool) -> bool {
        let current = self.root.lock().unwrap_or_else(|p| p.into_inner());
        if current.as_deref() == Some(root) {
            covered
        } else {
            self.watch.release(root);
            false
        }
    }
}

impl<C: CacheInvalidation> SearchCacheCoverage for Coverage<C> {
    fn ensure_watched(&self, root: &Path) -> bool {
        self.retarget(root);
        let covered = self.watch.ensure_watched(root);
        self.settle(root, covered)
    }

    fn ensure_watched_cancellable(&self, root: &Path, cancelled: Arc<AtomicBool>) -> bool {
        self.retarget(root);
        let covered = self.watch.ensure_watched_cancellable(root, cancelled);
        self.settle(root, covered)
    }

    fn is_watched(&self, root: &Path) -> bool {
        self.watch.is_watched(root)
    }
}

static COVERAGE: LazyLock<Coverage> = LazyLock::new(|| Coverage::new(SearchCacheWatch::new()));

/// One published snapshot: the backend's current top hits.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub results: Vec<BackendHit>,
    /// The final snapshot (`done`); later ones never arrive.
    pub done: bool,
    pub total_scanned: usize,
}

/// A running search. Dropping it cancels the walk.
pub struct Stream {
    pub events: mpsc::UnboundedReceiver<Batch>,
    search: SearchGuard,
}

impl Stream {
    /// The backend search id (for tests and diagnostics).
    pub fn search_id(&self) -> u64 {
        self.search.0
    }
}

/// Cancels its backend search when dropped.
struct SearchGuard(u64);

impl Drop for SearchGuard {
    fn drop(&mut self) {
        cancel(self.0);
    }
}

fn cancel(search_id: u64) {
    // A registry flag: the future is ready at once, on any thread.
    let _ = futures::executor::block_on(search::cancel_search(search_id));
}

struct ChannelSink(mpsc::UnboundedSender<Batch>);

impl SearchResultsSink for ChannelSink {
    fn publish(&self, event: SearchResultsEvent) {
        let id = event.search_id;
        let batch = Batch {
            results: event
                .results
                .into_iter()
                .map(|r| BackendHit {
                    is_dir: r.kind == "directory",
                    path: r.path,
                    name: r.name,
                    score: r.score,
                })
                .collect(),
            done: event.done,
            total_scanned: event.total_scanned,
        };
        // Nobody listens any more: stop the walk at its next entry.
        if self.0.unbounded_send(batch).is_err() {
            cancel(id);
        }
    }
}

/// Starts a streaming search for `query` under `root` (a wire path), capped
/// at [`RESULT_LIMIT`] rows. Fails for a missing root or one that is not a
/// folder (the Recycle Bin's `trash://`).
pub fn start(query: String, root: String) -> impl Future<Output = Result<Stream, String>> {
    let (tx, events) = mpsc::unbounded();
    let started = crate::model::platform::spawn(async move {
        search::start_streaming_search(ChannelSink(tx), &*COVERAGE, query, root, RESULT_LIMIT, None)
            .await
            .map(SearchGuard)
            .map_err(|e| e.to_string())
    });
    async move {
        let search = started.await?;
        Ok(Stream { events, search })
    }
}

/// A file picker's search (`PickerQuickOpen.svelte`: `fuzzySearch(query,
/// root, 30, { extensions, directoriesOnly })`): one answer, filtered
/// before its cap.
pub fn picker_search(
    query: String,
    root: String,
    extensions: Vec<String>,
    directories_only: bool,
) -> impl Future<Output = Result<Vec<BackendHit>, String>> {
    // The platform takes the filter as the WebView sends it.
    let filter = serde_json::from_value::<search::SearchFilter>(serde_json::json!({
        "extensions": extensions,
        "directoriesOnly": directories_only,
    }))
    .ok();
    crate::model::platform::spawn(async move {
        let found = search::fuzzy_search(query, root, 30, filter, &*COVERAGE).await;
        found.map_err(|e| e.to_string()).map(|response| {
            let hits = response.results.into_iter().map(|r| BackendHit {
                is_dir: r.kind == "directory",
                path: r.path,
                name: r.name,
                score: r.score,
            });
            hits.collect()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt as _;

    mod coverage {
        use std::cell::Cell;
        use std::path::Path;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        use explorer_platform::files::search_watch::SearchCacheWatch;
        use explorer_platform::files::watch_observation::test_doubles::NativeHarness;
        use explorer_platform::search::SearchCacheCoverage as _;
        use explorer_platform::search_cache::SearchEntryCache;
        use notify::event::{CreateKind, EventKind};

        use super::super::Coverage;

        type Cache = Arc<SearchEntryCache<String>>;

        fn coverage() -> (Coverage<Cache>, Cache, NativeHarness) {
            let cache: Cache = Arc::new(SearchEntryCache::new());
            let native = NativeHarness::default();
            let watch = SearchCacheWatch::with_factory(cache.clone(), native.factory());
            (Coverage::new(watch), cache, native)
        }

        fn listing(cache: &Cache, root: &Path, walks: &Cell<usize>) -> Vec<String> {
            let mut names = cache
                .get_or_load(root, || {
                    walks.set(walks.get() + 1);
                    std::fs::read_dir(root)
                        .unwrap()
                        .map(|e| e.unwrap().file_name().to_str().unwrap().to_string())
                        .collect()
                })
                .to_vec();
            names.sort();
            names
        }

        /// A searched root's listing is reused until an external change
        /// under it, which the recursive watch turns into an invalidation.
        #[test]
        fn an_external_change_invalidates_the_cached_listing() {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("before.txt"), "").unwrap();
            let (coverage, cache, native) = coverage();
            let walks = Cell::new(0);
            assert!(
                coverage.ensure_watched(root.path()),
                "covered once searched"
            );
            assert_eq!(listing(&cache, root.path(), &walks), ["before.txt"]);
            assert_eq!(listing(&cache, root.path(), &walks), ["before.txt"]);
            assert_eq!(walks.get(), 1, "the covered listing is reused");

            let added = root.path().join("after.txt");
            std::fs::write(&added, "").unwrap();
            native.emit(
                native.latest_generation(),
                Ok(notify::Event::new(EventKind::Create(CreateKind::File)).add_path(added)),
            );
            assert_eq!(
                listing(&cache, root.path(), &walks),
                ["after.txt", "before.txt"],
                "another program's change reached the cache"
            );
            assert_eq!(walks.get(), 2);
        }

        /// Two windows searching at once: a watch that finishes installing
        /// for a root another search has already replaced is released, not
        /// leaked.
        #[test]
        fn a_watch_installed_for_a_replaced_root_is_released() {
            use explorer_platform::search::SearchCacheCoverage as _;
            let a = tempfile::tempdir().unwrap();
            let b = tempfile::tempdir().unwrap();
            let (coverage, _cache, _native) = coverage();
            coverage.retarget(a.path());
            coverage.retarget(b.path());
            let covered = coverage.watch.ensure_watched(a.path());
            assert!(covered, "the late install for a went through");
            assert!(
                !coverage.settle(a.path(), covered),
                "a is no longer the root"
            );
            assert!(!coverage.is_watched(a.path()), "and its watch was released");
        }

        /// R:files-03: a root whose recursive watch could not be installed
        /// is not covered, so its listings are walked fresh, never served
        /// from a cache nothing would invalidate.
        #[test]
        fn a_root_whose_watch_failed_is_not_covered() {
            use explorer_platform::files::watch_observation::test_doubles::Failure;
            let root = tempfile::tempdir().unwrap();
            let (coverage, _cache, native) = coverage();
            native.fail_watch_once(root.path(), Failure::WatchLimit);
            assert!(!coverage.ensure_watched(root.path()), "not covered");
            assert!(!coverage.is_watched(root.path()));
        }

        /// R:files-04 (#1007): cancelling a search reaches watch admission,
        /// not only the walk: a cancelled search stops waiting on a slow
        /// recursive registration at once, and the watch that registration
        /// finishes later is not kept as coverage.
        #[test]
        fn a_cancelled_search_leaves_a_slow_registration_and_keeps_no_coverage() {
            let root = tempfile::tempdir().unwrap();
            let (coverage, _cache, native) = coverage();
            let coverage = Arc::new(coverage);
            let (entered, release) = native.block_successful_watch_once(root.path());
            let cancelled = Arc::new(AtomicBool::new(false));
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            std::thread::spawn({
                let (coverage, cancelled) = (coverage.clone(), cancelled.clone());
                let path = root.path().to_path_buf();
                move || {
                    let _ = done_tx.send(coverage.ensure_watched_cancellable(&path, cancelled));
                }
            });
            entered
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the registration started");
            cancelled.store(true, Ordering::Release);
            // Still blocked: the cancelled waiter must not wait for it. A
            // bounded wait, so a waiter that does fails the test instead of
            // hanging it (the gate is released either way).
            let returned = done_rx.recv_timeout(std::time::Duration::from_secs(5));
            release.send(()).unwrap();
            let covered = returned.expect("a cancelled waiter returns without the registration");
            assert!(!covered, "a cancelled search is not covered");
            // Let the observation's worker finish the late registration.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < deadline && coverage.is_watched(root.path()) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert!(
                !coverage.is_watched(root.path()),
                "the late registration did not become coverage"
            );
        }

        /// `LN:search-watch-isolation`: a recursive search registration stuck
        /// in the kernel holds up no pane. While Quick Open's watch of one
        /// root is blocked mid-registration, another folder still registers
        /// with the panes' watcher and hears an external write, and the
        /// cache lists another root at once.
        #[test]
        fn a_blocked_search_registration_delays_no_other_folder() {
            use crate::model::watch::{DirWatcher as _, NotifyWatcher};
            let searched = tempfile::tempdir().unwrap();
            let other = tempfile::tempdir().unwrap();
            std::fs::write(other.path().join("seen.txt"), "").unwrap();
            let (coverage, cache, native) = coverage();
            let coverage = Arc::new(coverage);
            let (entered, release) = native.block_successful_watch_once(searched.path());
            let blocked = std::thread::spawn({
                let (coverage, root) = (coverage.clone(), searched.path().to_path_buf());
                move || coverage.ensure_watched(&root)
            });
            entered
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the registration started and is held");

            let (tx, rx) = std::sync::mpsc::channel();
            let dir = other.path().to_path_buf();
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                let watched = NotifyWatcher.watch(&dir);
                let listed = std::fs::read_dir(&dir).map(|d| d.count());
                let _ = tx.send((watched, listed, started.elapsed()));
            });
            let landed = rx.recv_timeout(std::time::Duration::from_secs(5));
            let walks = Cell::new(0);
            let names = listing(&cache, other.path(), &walks);
            release.send(()).unwrap();
            blocked.join().unwrap();

            let (watched, listed, took) =
                landed.expect("another folder registers while one is held");
            assert!(took < std::time::Duration::from_secs(2), "{took:?}");
            assert_eq!(listed.unwrap(), 1);
            assert_eq!(names, ["seen.txt"], "the cache lists another root");
            let (_guard, mut changes) = watched.expect("the other folder is watched");
            std::fs::write(other.path().join("new.txt"), "x").unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while changes.try_recv().is_err() {
                assert!(std::time::Instant::now() < deadline, "no change heard");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }

        /// Searching another root releases the previous one: its watch ends
        /// and its listings are dropped, so at most one recursive watch is
        /// held. Searching the same root again keeps it.
        #[test]
        fn searching_another_root_releases_the_previous_one() {
            let a = tempfile::tempdir().unwrap();
            let b = tempfile::tempdir().unwrap();
            let (coverage, cache, _native) = coverage();
            let walks = Cell::new(0);
            assert!(coverage.ensure_watched(a.path()));
            listing(&cache, a.path(), &walks);
            assert!(coverage.ensure_watched(a.path()), "same root: kept");
            assert!(coverage.is_watched(a.path()));
            assert!(coverage.ensure_watched(b.path()));
            assert_eq!(coverage.root().as_deref(), Some(b.path()));
            assert!(!coverage.is_watched(a.path()), "a's watch was released");
            assert!(coverage.is_watched(b.path()));
            listing(&cache, a.path(), &walks);
            assert_eq!(walks.get(), 2, "a's cached listing was dropped");
        }
    }
    use std::fs;
    use std::time::Duration;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for dir in [
            "src/components",
            ".git/objects",
            "node_modules/react",
            "docs",
        ] {
            fs::create_dir_all(p.join(dir)).unwrap();
        }
        for f in [
            "src/main.rs",
            "src/components/button.rs",
            ".git/objects/main.rs",
            "node_modules/react/main.js",
            "README.md",
            ".hidden_main.rs",
        ] {
            fs::write(p.join(f), b"").unwrap();
        }
        d
    }

    fn root(d: &tempfile::TempDir) -> String {
        crate::domain::wire::to_wire(&crate::domain::wire::canonicalize(d.path()).unwrap())
    }

    /// Runs a search to its final snapshot, within 10 s.
    fn final_batch(query: &str, root: &str) -> Batch {
        let (tx, rx) = std::sync::mpsc::channel();
        let (query, root) = (query.to_string(), root.to_string());
        std::thread::spawn(move || {
            futures::executor::block_on(async move {
                let mut stream = start(query, root).await.expect("started");
                while let Some(batch) = stream.events.next().await {
                    if batch.done {
                        tx.send(batch).ok();
                        return;
                    }
                }
            })
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("a final batch")
    }

    fn relative(batch: &Batch, root: &str) -> Vec<String> {
        batch
            .results
            .iter()
            .map(|h| h.path.strip_prefix(root).unwrap().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn the_shared_walk_skips_hidden_and_vcs_and_ranks_build_output_last() {
        let d = tree();
        let root = root(&d);
        let batch = final_batch("main", &root);
        let found = relative(&batch, &root);
        assert!(found.contains(&"/src/main.rs".to_string()), "{found:?}");
        assert!(!found
            .iter()
            .any(|n| n.contains(".git") || n.contains(".hidden")));
        let deferred = found.iter().position(|n| n.contains("node_modules"));
        let primary = found.iter().position(|n| n == "/src/main.rs");
        assert!(deferred.is_some() && primary < deferred, "{found:?}");
        assert!(batch.total_scanned > 0);
    }

    #[test]
    fn a_missing_or_virtual_root_fails_to_start() {
        let err = |root: &str| futures::executor::block_on(start("x".into(), root.into())).err();
        assert!(err("/definitely/missing/root").is_some());
        assert!(err("trash://").is_some());
    }

    /// Dropping the stream mid-walk cancels the backend search: its worker
    /// suppresses the completion instead of publishing it (#600).
    #[test]
    fn dropping_the_stream_cancels_the_walk() {
        let d = tree();
        let root = root(&d);
        let gate = search::install_stream_gate_for_test(&crate::domain::wire::native(&root));
        let stream = futures::executor::block_on(start("main".into(), root)).unwrap();
        let id = stream.search_id();
        gate.started.wait();
        drop(stream);
        gate.release.wait();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let phases: Vec<_> = search::stream_trace::phases(id)
                .iter()
                .map(|p| p.name)
                .collect();
            if phases.contains(&"completion-suppressed") {
                assert!(!phases.contains(&"completion-published"), "{phases:?}");
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "never settled: {phases:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
