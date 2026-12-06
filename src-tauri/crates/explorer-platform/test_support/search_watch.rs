//! `SearchCacheWatch` contracts (#2046): a shell without directory leases
//! keeps Quick Open's recursive listings honest through this coverage alone.
//! Native watchers are the `NativeHarness` double, so faults and events are
//! injected deterministically.

use super::*;
use crate::files::watch_observation::test_doubles::NativeHarness;
use notify::event::{CreateKind, EventKind};
use notify::Event;
use std::cell::Cell;
use std::time::{Duration, Instant};

type Cache = Arc<SearchEntryCache<String>>;

fn watch() -> (SearchCacheWatch<Cache>, Cache, NativeHarness) {
    let cache: Cache = Arc::new(SearchEntryCache::new());
    let native = NativeHarness::default();
    let watch = SearchCacheWatch::with_factory(cache.clone(), native.factory());
    (watch, cache, native)
}

/// Loads `root`'s listing through the cache, counting real walks.
fn listing(cache: &Cache, root: &Path, walks: &Cell<usize>) -> Arc<Vec<String>> {
    cache.get_or_load(root, || {
        walks.set(walks.get() + 1);
        let mut names: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    })
}

fn create(path: &Path) -> Event {
    Event::new(EventKind::Create(CreateKind::File)).add_path(path.to_path_buf())
}

#[test]
fn a_searched_root_is_covered_and_a_change_under_it_refreshes_its_listing() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("before.txt"), "").unwrap();
    let (watch, cache, native) = watch();
    let walks = Cell::new(0);

    assert!(!watch.is_watched(root.path()), "nothing searched yet");
    assert!(watch.ensure_watched(root.path()));
    assert!(watch.is_watched(root.path()));
    assert_eq!(*listing(&cache, root.path(), &walks), ["before.txt"]);
    assert_eq!(*listing(&cache, root.path(), &walks), ["before.txt"]);
    assert_eq!(walks.get(), 1, "a covered listing is reused");

    let added = root.path().join("after.txt");
    std::fs::write(&added, "").unwrap();
    native.emit(native.latest_generation(), Ok(create(&added)));
    assert_eq!(
        *listing(&cache, root.path(), &walks),
        ["after.txt", "before.txt"],
        "the change invalidated the cached listing"
    );
    assert_eq!(walks.get(), 2);
    // Repeated demand for a covered root needs no new registration.
    assert!(watch.ensure_watched(root.path()));
    assert_eq!(native.watch_count(root.path()), 1);
}

#[test]
fn a_root_that_cannot_be_watched_is_not_covered_until_recovery() {
    let root = tempfile::tempdir().unwrap();
    let (watch, _cache, native) = watch();
    native.exhaust_watch_limit_once(root.path());

    assert!(!watch.ensure_watched(root.path()));
    assert!(!watch.is_watched(root.path()));

    // The worker retries the failed root on its own backoff.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !watch.is_watched(root.path()) {
        assert!(Instant::now() < deadline, "recovery never covered the root");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(watch.ensure_watched(root.path()));
}

#[test]
fn a_native_fault_withdraws_coverage_and_drops_the_listing() {
    let root = tempfile::tempdir().unwrap();
    let (watch, cache, native) = watch();
    let walks = Cell::new(0);
    assert!(watch.ensure_watched(root.path()));
    listing(&cache, root.path(), &walks);

    native.emit(
        native.latest_generation(),
        Err(notify::Error::generic("injected fault")),
    );
    // Recovery may already be reinstalling the watch, but the gap's listing
    // was dropped synchronously with the fault.
    listing(&cache, root.path(), &walks);
    assert_eq!(walks.get(), 2, "the lost root's listing was dropped");
}

#[test]
fn release_ends_coverage_and_drops_the_listing() {
    let root = tempfile::tempdir().unwrap();
    let (watch, cache, _native) = watch();
    let walks = Cell::new(0);
    assert!(watch.ensure_watched(root.path()));
    listing(&cache, root.path(), &walks);

    watch.release(root.path());
    assert!(!watch.is_watched(root.path()));
    listing(&cache, root.path(), &walks);
    assert_eq!(walks.get(), 2);
    // Releasing an unknown root is harmless.
    watch.release(&root.path().join("never-searched"));
}

#[test]
fn a_cancelled_search_covers_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (watch, _cache, native) = watch();
    let cancelled = Arc::new(AtomicBool::new(true));
    assert!(!watch.ensure_watched_cancellable(root.path(), cancelled));
    assert!(!watch.is_watched(root.path()));
    assert_eq!(native.watch_count(root.path()), 0);
}

#[test]
fn global_cache_coverage_is_the_trait_object_quick_open_takes() {
    let root = tempfile::tempdir().unwrap();
    let watch: &'static SearchCacheWatch = Box::leak(Box::new(SearchCacheWatch::with_factory(
        GlobalSearchCache,
        NativeHarness::default().factory(),
    )));
    let coverage: &'static dyn SearchCacheCoverage = watch;
    assert!(coverage.ensure_watched(root.path()));
    assert!(coverage.is_watched(root.path()));
}
