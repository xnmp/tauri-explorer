//! Directory listing with caching; each listing is one complete snapshot (#738).
//! Issue: tauri-explorer-jag7, tauri-explorer-3b5s

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use super::directory_cache::{DirectoryCache, Lookup, PreparedSnapshot};
use super::directory_wire::{encode_arena_slice, encode_listing, NoExtra};
use super::{DirectoryListing, FileEntry, FileKind};
use crate::error::AppError;
use crate::load_diagnostics::{self, encoded_reply, Phase, TraceHandle};
use crate::renderer_owner::Owner;
use explorer_core::{
    DirArena, MtimeFormatter, OsVfs, ScanMode, ScanOptions, ScanPhase, SortSpec, Vfs,
};

// ===================
// Directory Listing Cache
// ===================

static DIR_CACHE: OnceLock<Mutex<DirectoryCache>> = OnceLock::new();

fn get_dir_cache() -> &'static Mutex<DirectoryCache> {
    DIR_CACHE.get_or_init(|| Mutex::new(DirectoryCache::default()))
}

/// Invalidate cache for a specific directory (internal sync helper, callable
/// from non-async contexts like the filesystem watcher callback).
pub(crate) fn invalidate_dir_cache_sync(path: &str) {
    if let Ok(mut cache) = get_dir_cache().lock() {
        cache.invalidate(path);
    }
}

/// Returns true when the directory has no entries visible under the given
/// `include_hidden` rule; see `explorer_platform::files::emptiness`. An
/// undecodable path is not empty, so a folder isn't optimistically ghosted.
#[tauri::command]
pub async fn is_directory_empty(path: String, include_hidden: bool) -> Result<bool, AppError> {
    // read_dir is blocking work; keep it off the async executor.
    super::run_blocking(move || {
        Ok(crate::wire_path::decode(&path).is_ok_and(|dir| {
            explorer_platform::files::emptiness::directory_is_empty(&dir, include_hidden)
        }))
    })
    .await
}

/// List directory contents.
/// Directories are sorted before files, and items are sorted case-insensitively by name.
/// The reply is the binary listing form of `directory_wire.rs`.
#[tauri::command]
pub async fn list_directory(path: String) -> Result<tauri::ipc::Response, AppError> {
    let listing = read_directory(path).await?;
    Ok(tauri::ipc::Response::new(encode_listing(
        &listing,
        NoExtra {},
    )))
}

/// [`list_directory`]'s listing before it is encoded for the webview.
pub async fn read_directory(path: String) -> Result<DirectoryListing, AppError> {
    let path = super::run_blocking(move || Ok(super::directory_identity::resolve(&path))).await?;
    list_directory_with(path, |dir_path| scan_directory_with_diagnostics(dir_path)).await
}

async fn list_directory_with<F>(path: String, scan: F) -> Result<DirectoryListing, AppError>
where
    F: FnOnce(&PathBuf) -> ScanResult + Send + 'static,
{
    let t_start = std::time::Instant::now();
    log::debug!("directory list_directory requested: path={path:?}");

    let lookup = get_dir_cache()
        .lock()
        .map_err(|e| AppError::Other(format!("dir cache lock poisoned: {e}")))?
        .lookup(&path, Instant::now());
    let permit = match lookup {
        Lookup::Hit(entries) => {
            log::debug!(
                "directory list_directory cache hit: path={path:?}, entries={}",
                entries.len()
            );
            return Ok(DirectoryListing { path, entries });
        }
        Lookup::Miss(permit) => permit,
    };

    let dir_path = crate::wire_path::decode(&path)?.into_owned();

    // jwalk + per-entry stat calls are blocking work; keep them off the async
    // executor. `is_empty` is left unresolved (`None`) here: probing it costs one
    // `read_dir` per subdirectory (~2-3x the listing syscalls in folder-heavy
    // directories) purely to dim empty-folder icons. The frontend resolves
    // emptiness lazily for visible directories via `is_directory_empty` (#129);
    // Miller columns already do their own on-demand probing.
    let (snapshot, scan_diagnostics) = super::run_blocking(move || {
        let (entries, diagnostics) = scan(&dir_path)?;
        Ok((PreparedSnapshot::new(Arc::new(entries)), diagnostics))
    })
    .await
    .inspect_err(|error| {
        log::warn!("directory list_directory failed: path={path:?}, error={error}");
    })?;
    let entries = snapshot.entries();

    let elapsed = t_start.elapsed();
    if scan_diagnostics.error_count > 0 {
        log::warn!(
            "directory list_directory completed with scan errors: path={path:?}, entries={}, scan_errors={}, samples={:?}, elapsed={elapsed:?}",
            entries.len(),
            scan_diagnostics.error_count,
            scan_diagnostics.samples,
        );
    } else if elapsed.as_millis() > 100 {
        log::warn!(
            "directory list_directory slow: path={path:?}, entries={}, elapsed={:?}",
            entries.len(),
            elapsed
        );
    } else {
        log::debug!(
            "directory list_directory completed: path={path:?}, entries={}, elapsed={:?}",
            entries.len(),
            elapsed
        );
    }

    {
        let mut cache = get_dir_cache()
            .lock()
            .map_err(|e| AppError::Other(format!("dir cache lock poisoned: {e}")))?;
        if scan_diagnostics.error_count == 0 {
            cache.publish(permit, snapshot, Instant::now());
        } else {
            // Partial results remain useful to this caller, but must not mask
            // a transient unreadable child for the next request's entire TTL.
            cache.discard(permit);
        }
    }

    Ok(DirectoryListing { path, entries })
}

#[cfg(test)]
#[path = "../../test_support/directory_listing.rs"]
mod listing_contracts;

/// Sort entries: directories first, then by explorer-core's Name order (the
/// WebView's `Intl.Collator` order, #2073), so the frontend's already-sorted
/// check accepts the listing as is.
// pub: exercised directly by the `sort_entries` criterion bench
// (src-tauri/benches/sort_entries.rs).
pub fn sort_entries(entries: &mut [FileEntry]) {
    use rayon::slice::ParallelSliceMut;
    // Sort positions, so each name's collation key (built only for names the
    // ASCII rank table cannot order) stays addressed by its position.
    let keys = explorer_core::NameKeys::default();
    let names = explorer_core::NameSortKeys::new(
        explorer_core::NameCollator::system(),
        entries.len(),
        &keys,
    );
    let mut order: Vec<usize> = (0..entries.len()).collect();
    {
        let entries = &*entries;
        // `false < true`, so directories (is_not_directory = false) sort first.
        let cmp = |&a: &usize, &b: &usize| {
            let (ea, eb) = (&entries[a], &entries[b]);
            let a_file = !matches!(ea.kind, FileKind::Directory);
            let b_file = !matches!(eb.kind, FileKind::Directory);
            a_file
                .cmp(&b_file)
                .then_with(|| names.compare_wire(a, &ea.name, b, &eb.name))
        };
        // Both sorts are stable, so they order identically. The parallel one
        // cut a 500k-entry sort from ~150 ms to ~84 ms (#1417); below the
        // threshold a thread-pool hop costs more than it saves.
        if order.len() >= PARALLEL_SORT_ENTRIES {
            order.par_sort_by(cmp);
        } else {
            order.sort_by(cmp);
        }
    }
    apply_order(entries, &order);
}

/// Rearranges `items` so `items[i]` is the old `items[order[i]]`, following
/// each cycle of the permutation with swaps.
fn apply_order<T>(items: &mut [T], order: &[usize]) {
    let mut placed = vec![false; items.len()];
    for start in 0..items.len() {
        let mut current = start;
        while !placed[current] {
            placed[current] = true;
            let next = order[current];
            if next == start {
                break;
            }
            items.swap(current, next);
            current = next;
        }
    }
}

const PARALLEL_SORT_ENTRIES: usize = 8_192;

/// Scan a directory using jwalk for parallel metadata reading.
/// Returns entries sorted (directories first, then by name).
// pub: exercised directly by the `scan_directory_parallel` criterion bench
// (src-tauri/benches/scan_directory_parallel.rs).
pub fn scan_directory_parallel(dir_path: &Path) -> Result<Vec<FileEntry>, AppError> {
    scan_directory_with_diagnostics(dir_path).map(|(entries, _)| entries)
}

#[cfg(test)]
const MAX_SCAN_ERROR_SAMPLES: usize = 3;

#[derive(Default)]
struct ScanDiagnostics {
    error_count: usize,
    samples: Vec<String>,
}

#[cfg(test)]
impl ScanDiagnostics {
    fn record(&mut self, error: impl std::fmt::Display) {
        self.error_count += 1;
        if self.samples.len() < MAX_SCAN_ERROR_SAMPLES {
            self.samples.push(error.to_string());
        }
    }
}

/// Scan a directory while retaining bounded details for entries that could not
/// be read or statted. A partial listing remains usable, but callers can log
/// why it may be incomplete instead of reporting a misleading clean success.
type ScanResult = Result<(Vec<FileEntry>, ScanDiagnostics), AppError>;

fn scan_directory_with_diagnostics(dir_path: &Path) -> ScanResult {
    scan_directory_traced(dir_path, &TraceHandle::none())
}

/// [`scan_directory_with_diagnostics`] that records each phase on a slow-load
/// trace (#1022), so a stuck scan can say whether it is waiting on the
/// directory's own stat, enumeration, or an individual entry.
fn scan_directory_traced(dir_path: &Path, trace: &TraceHandle) -> ScanResult {
    scan_directory_parallel_for_listing(dir_path, dir_path, trace)
}

/// Network and WSL UNC paths may turn each file stat into a remote round trip.
/// `is_git_repo` only decorates folder icons, so listings skip that optional
/// per-entry probe there while preserving it for local directories.
fn should_probe_git_repos(dir_path: &Path) -> bool {
    let path = crate::wire_path::encode_path(dir_path);
    !(path.starts_with("\\\\") || path.starts_with("//"))
}

/// Scan a directory directly into an [`explorer_core::DirArena`] via `OsVfs`
/// (Linux `getdents64` + parallel `fstatat`, portable parallel scan elsewhere),
/// recording load-diagnostic phases on `trace` at their exact OS boundaries.
pub(crate) fn scan_directory_arena_with_mode(
    dir_path: &Path,
    listing_root: &Path,
    mode: ScanMode,
    trace: &TraceHandle,
) -> Result<(DirArena, explorer_core::ScanDiagnostics), AppError> {
    let probe_git_repos = should_probe_git_repos(listing_root);
    trace.git_repo_probe(probe_git_repos);
    let dir_path_wire = crate::wire_path::encode_path(dir_path).into_owned();
    let phase_observer = trace.id().map(|_| {
        let phase_trace = trace.clone();
        Arc::new(move |phase: ScanPhase| match phase {
            ScanPhase::RootMetadata => phase_trace.enter(Phase::RootMetadata),
            ScanPhase::ReadDir => phase_trace.enter(Phase::ReadDir),
            ScanPhase::EntryMetadata => phase_trace.enter(Phase::EntryMetadata),
        }) as explorer_core::ScanPhaseObserver
    });
    let options = ScanOptions {
        mode,
        probe_git_repos,
        git_repo_validator: probe_git_repos.then(|| {
            Arc::new(|p: &Path| git2::Repository::open(p).is_ok())
                as explorer_core::GitRepoValidator
        }),
        phase_observer,
    };
    let (arena, diag) = OsVfs.scan_dir(&dir_path_wire, &options)?;
    if trace.id().is_some() {
        let len = arena.len();
        let symlinks = (0..len as u32)
            .filter(|&idx| arena.row_unchecked(idx).is_symlink())
            .count();
        trace.record_bulk_counts(
            len + diag.error_count,
            len + diag.error_count,
            len,
            diag.error_count,
            symlinks,
        );
    }
    Ok((arena, diag))
}

/// Materialize sorted `FileEntry` records from a [`DirArena`] for legacy Rust callers
/// and the `scan_directory_parallel` Criterion benchmark.
pub(crate) fn arena_to_entries(arena: &DirArena, order: &[u32]) -> Vec<FileEntry> {
    use rayon::prelude::*;
    let build_one = |fmt: &mut MtimeFormatter, idx: u32| {
        let row = arena.row_unchecked(idx);
        FileEntry {
            name: row.name_wire().into_owned(),
            path: row.path_wire(),
            kind: if row.is_dir() {
                FileKind::Directory
            } else {
                FileKind::File
            },
            size: row.size(),
            modified: row
                .mtime_secs()
                .map(|s| fmt.format_string(s))
                .unwrap_or_default(),
            modified_nanos: row.mtime_subsec_nanos(),
            is_symlink: row.is_symlink(),
            symlink_target: row.symlink_target().map(str::to_owned),
            is_empty: row.is_empty(),
            is_git_repo: row.is_git_repo(),
        }
    };
    if order.len() >= 1_024 {
        order
            .par_iter()
            .map_init(MtimeFormatter::new, |fmt, &idx| build_one(fmt, idx))
            .collect()
    } else {
        let mut fmt = MtimeFormatter::new();
        order.iter().map(|&idx| build_one(&mut fmt, idx)).collect()
    }
}

/// Scan a readable directory using the policy for its user-visible listing
/// root. Keeping the root separate makes the UNC policy testable without a
/// live network share while production passes the same path for both values.
fn scan_directory_parallel_for_listing(
    dir_path: &Path,
    listing_root: &Path,
    trace: &TraceHandle,
) -> ScanResult {
    let (arena, core_diag) =
        scan_directory_arena_with_mode(dir_path, listing_root, ScanMode::Full, trace)?;
    trace.enter(Phase::Sort);
    let mut order: Vec<u32> = (0..arena.len() as u32).collect();
    arena.sort_indices(SortSpec::default(), &mut order);
    let entries = arena_to_entries(&arena, &order);
    let diagnostics = ScanDiagnostics {
        error_count: core_diag.error_count,
        samples: core_diag.samples,
    };
    Ok((entries, diagnostics))
}

struct ArenaListing {
    arena: Arc<DirArena>,
    order: Vec<u32>,
}

async fn fresh_arena_listing(path: String, trace: TraceHandle) -> Result<ArenaListing, AppError> {
    trace.enter(Phase::BlockingQueue);
    let resolve_trace = trace.clone();
    let path = super::run_blocking(move || {
        resolve_trace.enter(Phase::ResolvePath);
        Ok(super::directory_identity::resolve(&path))
    })
    .await?;
    arena_listing_for_lease(path, ScanMode::Full, trace).await
}

async fn arena_listing_for_lease(
    path: String,
    mode: ScanMode,
    trace: TraceHandle,
) -> Result<ArenaListing, AppError> {
    let started_at = Instant::now();
    let dir_path = crate::wire_path::decode(&path)?.into_owned();
    trace.enter(Phase::BlockingQueue);
    let scan_trace = trace.clone();
    let (arena, order, diag) = super::run_blocking(move || {
        let (arena, diag) =
            scan_directory_arena_with_mode(&dir_path, &dir_path, mode, &scan_trace)?;
        scan_trace.enter(Phase::Sort);
        let mut order: Vec<u32> = (0..arena.len() as u32).collect();
        arena.sort_indices(SortSpec::default(), &mut order);
        Ok((Arc::new(arena), order, diag))
    })
    .await?;
    if diag.error_count > 0 {
        log::warn!(
            "navigation arena listing completed with scan errors: path={path:?}, entries={}, scan_errors={}, samples={:?}, elapsed={:?}",
            arena.len(),
            diag.error_count,
            diag.samples,
            started_at.elapsed()
        );
    }
    Ok(ArenaListing { arena, order })
}

/// Establish owned observation before scanning into a [`DirArena`] for `pane_sessions`.
/// Returns the guarded [`super::fs_watcher::PendingLease`] so callers release the watch
/// automatically if registration is superseded or cancelled before commit.
pub(super) async fn resolve_observed_directory_for_pane(
    owner: Owner,
    path: String,
    mode: ScanMode,
    trace: TraceHandle,
) -> Result<(Arc<DirArena>, super::fs_watcher::PendingLease), AppError> {
    let pending = super::fs_watcher::observe_directory(owner.clone(), path, trace.clone()).await?;
    let listing = arena_listing_for_lease(pending.path().to_owned(), mode, trace).await?;
    if !owner.active() {
        return Err(AppError::Other(
            "Native resource renderer was replaced".into(),
        ));
    }
    Ok((listing.arena, pending))
}

/// Read a fresh, complete snapshot for navigation or watcher reconciliation.
/// Scans directly into a contiguous `DirArena` and encodes `TEL1` without
/// allocating intermediate `Vec<FileEntry>` heap strings.
#[tauri::command]
pub async fn list_directory_fresh(
    app: tauri::AppHandle,
    path: String,
    trace_id: Option<String>,
    trace_watched: Option<bool>,
) -> Result<tauri::ipc::Response, AppError> {
    let scope = load_diagnostics::begin_listing(
        Some(&app),
        trace_id,
        &path,
        trace_watched.unwrap_or(false),
    );
    let trace = scope.handle();
    encoded_reply(scope, fresh_arena_listing(path, trace).await, |listing| {
        encode_arena_slice(&listing.arena, &listing.order, NoExtra {})
    })
}

#[cfg(test)]
async fn fresh_listing(path: String, trace: TraceHandle) -> Result<DirectoryListing, AppError> {
    // Waiting for a blocking-pool thread is distinct from resolving itself.
    trace.enter(Phase::BlockingQueue);
    let resolve_trace = trace.clone();
    let path = super::run_blocking(move || {
        resolve_trace.enter(Phase::ResolvePath);
        Ok(super::directory_identity::resolve(&path))
    })
    .await?;
    list_directory_for_lease(path, trace).await
}

// Scan the identity admitted by a watch without resolving filesystem spelling
// again: a case-only rename between registration and scanning must not split
// the returned listing path from its lease/event path.
#[cfg(test)]
async fn list_directory_for_lease(
    path: String,
    trace: TraceHandle,
) -> Result<DirectoryListing, AppError> {
    let started_at = Instant::now();
    log::info!("navigation list_directory_fresh requested: path={path:?}");
    let dir_path = crate::wire_path::decode(&path)?.into_owned();

    #[cfg(debug_assertions)]
    let t_scan_start = Instant::now();
    // jwalk + per-entry stat calls are blocking work; keep them off the async executor.
    trace.enter(Phase::BlockingQueue);
    let scan_trace = trace.clone();
    let (all_entries, scan_diagnostics) =
        super::run_blocking(move || scan_directory_traced(&dir_path, &scan_trace))
            .await
            .inspect_err(|error| {
                log::warn!("navigation list_directory_fresh failed: path={path:?}, error={error}");
            })?;

    let total_count = all_entries.len();
    #[cfg(debug_assertions)]
    eprintln!(
        "[Perf] dir scan '{}': {} entries, scan+sort={:?}",
        path,
        total_count,
        t_scan_start.elapsed(),
    );

    // The scan leaves is_empty unset (`None`): probing it costs one read_dir per
    // subdirectory, so a 10k-dir scan would pay 10k read_dirs. The frontend
    // resolves emptiness lazily for visible directories via `is_directory_empty`
    // (#129), so a fresh snapshot does not probe emptiness here.
    if scan_diagnostics.error_count > 0 {
        log::warn!(
            "navigation list_directory_fresh completed with scan errors: path={path:?}, entries={total_count}, scan_errors={}, samples={:?}, elapsed={:?}",
            scan_diagnostics.error_count,
            scan_diagnostics.samples,
            started_at.elapsed()
        );
    }

    log::info!(
        "navigation list_directory_fresh completed: path={path:?}, entries={total_count}, elapsed={:?}",
        started_at.elapsed()
    );
    Ok(DirectoryListing {
        path,
        entries: Arc::new(all_entries),
    })
}

#[cfg(test)]
pub struct ObservedDirectoryListing {
    listing: DirectoryListing,
    watch_lease: super::directory_watches::Lease,
}

#[derive(Serialize)]
struct WatchLeaseHeader<'a> {
    watch_lease: &'a super::directory_watches::Lease,
}

#[cfg(test)]
impl ObservedDirectoryListing {
    /// The binary listing with its watch lease carried in the header.
    fn encode(&self) -> Vec<u8> {
        encode_listing(
            &self.listing,
            WatchLeaseHeader {
                watch_lease: &self.watch_lease,
            },
        )
    }
}

/// A watch lease admitted for a directory but not yet handed to the webview.
trait AdmittedLease {
    fn path(&self) -> &str;
    fn take(self) -> super::directory_watches::Lease;
}

impl AdmittedLease for super::fs_watcher::PendingLease {
    fn path(&self) -> &str {
        super::fs_watcher::PendingLease::path(self)
    }
    fn take(self) -> super::directory_watches::Lease {
        super::fs_watcher::PendingLease::take(self)
    }
}

/// Establish owned observation before scanning. The pending lease remains
/// guarded across the scan, so failed or canceled reads cannot leak demand.
/// The frontend retains its old directory lease until it accepts this result.
#[tauri::command]
pub async fn start_observed_directory(
    window: tauri::Window,
    path: String,
    session_id: String,
    trace_id: Option<String>,
    trace_watched: Option<bool>,
) -> Result<tauri::ipc::Response, AppError> {
    use tauri::Manager;
    let scope = load_diagnostics::begin_listing(
        Some(window.app_handle()),
        trace_id,
        &path,
        trace_watched.unwrap_or(false),
    );
    let trace = scope.handle();
    let result = observed_arena_listing(
        trace,
        || crate::renderer_owner::acquire_owner(&window, &session_id),
        |owner, trace| super::fs_watcher::observe_directory(owner, path, trace),
    )
    .await;
    encoded_reply(scope, result, |observed| {
        encode_arena_slice(
            &observed.listing.arena,
            &observed.listing.order,
            WatchLeaseHeader {
                watch_lease: &observed.watch_lease,
            },
        )
    })
}

struct ObservedArenaListing {
    listing: ArenaListing,
    watch_lease: super::directory_watches::Lease,
}

async fn observed_arena_listing<L, F>(
    trace: TraceHandle,
    acquire: impl FnOnce() -> Result<Owner, AppError>,
    observe: impl FnOnce(Owner, TraceHandle) -> F,
) -> Result<ObservedArenaListing, AppError>
where
    L: AdmittedLease,
    F: std::future::Future<Output = Result<L, AppError>>,
{
    trace.enter(Phase::OwnerAcquire);
    let owner = acquire()?;
    let pending = observe(owner.clone(), trace.clone()).await?;
    let listing = arena_listing_for_lease(pending.path().to_owned(), ScanMode::Full, trace).await?;
    if !owner.active() {
        return Err(AppError::Other(
            "Native resource renderer was replaced".into(),
        ));
    }
    Ok(ObservedArenaListing {
        listing,
        watch_lease: pending.take(),
    })
}

/// The observed-listing sequence, with ownership and watch registration
/// injected so its phase order is testable without a window or watcher.
#[cfg(test)]
async fn observed_listing<L, F>(
    trace: TraceHandle,
    acquire: impl FnOnce() -> Result<Owner, AppError>,
    observe: impl FnOnce(Owner, TraceHandle) -> F,
) -> Result<ObservedDirectoryListing, AppError>
where
    L: AdmittedLease,
    F: std::future::Future<Output = Result<L, AppError>>,
{
    trace.enter(Phase::OwnerAcquire);
    let owner = acquire()?;
    let pending = observe(owner.clone(), trace.clone()).await?;
    let listing = list_directory_for_lease(pending.path().to_owned(), trace).await?;
    if !owner.active() {
        return Err(AppError::Other(
            "Native resource renderer was replaced".into(),
        ));
    }
    Ok(ObservedDirectoryListing {
        listing,
        watch_lease: pending.take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use tempfile::tempdir;

    fn entry(name: &str, kind: FileKind) -> FileEntry {
        FileEntry {
            name: name.into(),
            path: format!("/sorted/{name}"),
            kind,
            size: 0,
            modified: "2026-01-01T00:00:00".into(),
            modified_nanos: 0,
            is_symlink: false,
            symlink_target: None,
            is_empty: None,
            is_git_repo: false,
        }
    }

    /// #2073: listings arrive in the WebView's `Intl.Collator` Name order
    /// (directories first), every entry kept, for small and parallel sorts.
    #[test]
    fn sort_entries_uses_core_name_order_and_keeps_every_entry() {
        let names = [
            "zed",
            "Fig",
            "Éclair",
            "eagle",
            "résumé_2.pdf",
            "Résumé.pdf",
            "日本",
            "README",
            "readme",
        ];
        let mut small: Vec<FileEntry> = names.iter().map(|n| entry(n, FileKind::File)).collect();
        small.push(entry("Zdir", FileKind::Directory));
        small.push(entry("adir", FileKind::Directory));
        sort_entries(&mut small);
        let collator = explorer_core::NameCollator::system();
        let mut expected: Vec<&str> = names.to_vec();
        expected.sort_by(|a, b| collator.compare_wire(a, b));
        let got: Vec<&str> = small.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(got[..2], ["adir", "Zdir"]);
        assert_eq!(got[2..], expected[..]);
        assert!(got
            .iter()
            .all(|name| small.iter().any(|e| e.path == format!("/sorted/{name}"))));

        let count = PARALLEL_SORT_ENTRIES + 17;
        let mut large: Vec<FileEntry> = (0..count)
            .map(|i| {
                let stem = if i % 3 == 0 { "Élan" } else { "elan" };
                let kind = if i % 11 == 0 {
                    FileKind::Directory
                } else {
                    FileKind::File
                };
                entry(&format!("{stem}_{:05}", (i * 7919) % count), kind)
            })
            .collect();
        sort_entries(&mut large);
        assert_eq!(large.len(), count);
        for pair in large.windows(2) {
            let key = |e: &FileEntry| !matches!(e.kind, FileKind::Directory);
            let ord = key(&pair[0])
                .cmp(&key(&pair[1]))
                .then_with(|| collator.compare_wire(&pair[0].name, &pair[1].name));
            assert_eq!(
                ord,
                std::cmp::Ordering::Less,
                "{} then {}",
                pair[0].name,
                pair[1].name
            );
            assert_eq!(pair[0].path, format!("/sorted/{}", pair[0].name));
        }
    }

    #[test]
    fn observed_scan_preserves_the_admitted_path_identity() {
        let root = tempdir().unwrap();
        let directory = root.path().join("Folder");
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("entry.txt"), "observed contents").unwrap();
        let admitted = root
            .path()
            .join(".")
            .join("Folder")
            .to_string_lossy()
            .into_owned();
        let listing = tauri::async_runtime::block_on(list_directory_for_lease(
            admitted.clone(),
            TraceHandle::none(),
        ))
        .unwrap();
        assert_eq!(listing.path, admitted);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "entry.txt");
    }

    #[cfg(windows)]
    #[test]
    fn observed_scan_keeps_lease_spelling_after_case_only_rename() {
        let root = tempdir().unwrap();
        let directory = root.path().join("Folder");
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("entry.txt"), "observed contents").unwrap();
        let admitted = super::super::directory_identity::resolve(&directory.to_string_lossy());
        fs::rename(&directory, root.path().join("FOLDER")).unwrap();
        let listing = tauri::async_runtime::block_on(list_directory_for_lease(
            admitted.clone(),
            TraceHandle::none(),
        ))
        .unwrap();
        assert_eq!(listing.path, admitted);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "entry.txt");
    }

    #[test]
    fn observed_snapshot_keeps_its_lease_outside_the_transport_columns() {
        let observed = ObservedDirectoryListing {
            listing: DirectoryListing {
                path: "/watched".into(),
                entries: std::sync::Arc::new(Vec::new()),
            },
            watch_lease: super::super::directory_watches::Lease {
                id: "owned-lease".into(),
                path: "/watched".into(),
            },
        };
        let body = observed.encode();
        let header_len = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
        let header: serde_json::Value = serde_json::from_slice(&body[8..8 + header_len]).unwrap();
        assert_eq!(
            header["watch_lease"],
            serde_json::json!({ "id": "owned-lease", "path": "/watched" })
        );
        assert_eq!(header["count"], 0);
        assert_eq!(body.len(), 8 + header_len, "no rows, no columns");
    }

    #[test]
    fn test_list_directory() {
        let dir = tempdir().unwrap();
        File::create(dir.path().join("test.txt")).unwrap();
        fs::create_dir(dir.path().join("subdir")).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let result = rt
            .block_on(read_directory(dir.path().to_string_lossy().to_string()))
            .unwrap();

        assert_eq!(result.entries.len(), 2);
        assert!(matches!(result.entries[0].kind, FileKind::Directory));
        assert!(matches!(result.entries[1].kind, FileKind::File));
    }

    #[test]
    fn scan_reports_a_missing_root_as_a_typed_error() {
        let missing = tempdir().unwrap().path().join("missing");
        assert!(matches!(
            scan_directory_with_diagnostics(&missing),
            Err(AppError::NotFound(_))
        ));
    }

    /// The parallel scan never pays the per-subdirectory is_empty probe (its
    /// dominant per-entry cost). Emptiness is resolved lazily by the frontend
    /// via `is_directory_empty`, so scans leave `is_empty` as `None` (#129).
    #[test]
    fn scan_does_not_probe_is_empty() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("empty")).unwrap();
        fs::create_dir(dir.path().join("full")).unwrap();
        File::create(dir.path().join("full/child.txt")).unwrap();
        File::create(dir.path().join("plain.txt")).unwrap();

        let entries = scan_directory_parallel(dir.path()).unwrap();
        assert!(
            entries.iter().all(|e| e.is_empty.is_none()),
            "scan must not pay the is_empty probe"
        );
    }

    /// list_directory no longer resolves is_empty eagerly (#129): every entry's
    /// is_empty is left `None` and the frontend fills it on demand.
    #[test]
    fn list_directory_leaves_is_empty_unresolved() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("empty")).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let result = rt
            .block_on(read_directory(dir.path().to_string_lossy().to_string()))
            .unwrap();

        assert!(result.entries.iter().all(|e| e.is_empty.is_none()));
    }

    /// The dedicated command the frontend uses for lazy resolution still
    /// distinguishes empty from non-empty directories.
    #[test]
    fn is_directory_empty_command_resolves_emptiness() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("empty")).unwrap();
        fs::create_dir(dir.path().join("full")).unwrap();
        File::create(dir.path().join("full/child.txt")).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let empty = rt
            .block_on(is_directory_empty(
                dir.path().join("empty").to_string_lossy().to_string(),
                false,
            ))
            .unwrap();
        let full = rt
            .block_on(is_directory_empty(
                dir.path().join("full").to_string_lossy().to_string(),
                false,
            ))
            .unwrap();
        assert!(empty);
        assert!(!full);
    }

    /// Directories are flagged `is_git_repo` only when Git can open them as
    /// repositories. A stray `.git` entry must not decorate an ordinary
    /// folder as a repository (#609).
    #[test]
    fn scan_marks_only_valid_git_repositories() {
        let dir = tempdir().unwrap();

        // A valid normal repository.
        fs::create_dir(dir.path().join("repo-dir")).unwrap();
        git2::Repository::init(dir.path().join("repo-dir")).unwrap();

        // An Inbox-like folder with a stray `.git` file is not a repository.
        fs::create_dir(dir.path().join("Inbox")).unwrap();
        fs::write(dir.path().join("Inbox/.git"), "not a gitdir file\n").unwrap();

        // Plain folder: no `.git` at all.
        fs::create_dir(dir.path().join("plain")).unwrap();

        // A file at the top level too, to confirm files are never flagged.
        File::create(dir.path().join("plain.txt")).unwrap();

        let entries = scan_directory_parallel(dir.path()).unwrap();
        let by_name = |name: &str| entries.iter().find(|e| e.name == name).unwrap();

        assert!(
            by_name("repo-dir").is_git_repo,
            "a valid repository should be flagged"
        );
        assert!(
            !by_name("Inbox").is_git_repo,
            "an invalid `.git` entry must not flag Inbox as a repository"
        );
        assert!(
            !by_name("plain").is_git_repo,
            "plain folder must not be flagged"
        );
        assert!(
            !by_name("plain.txt").is_git_repo,
            "files are never flagged, even named oddly"
        );
    }

    /// A malformed gitdir marker is not enough to apply the repository badge.
    #[test]
    fn scan_rejects_malformed_gitdir_file() {
        let dir = tempdir().unwrap();
        let inbox = dir.path().join("Inbox");
        fs::create_dir(&inbox).unwrap();
        fs::write(inbox.join(".git"), "not a gitdir file\n").unwrap();

        let entries = scan_directory_parallel(dir.path()).unwrap();
        let inbox = entries.iter().find(|entry| entry.name == "Inbox").unwrap();

        assert!(
            !inbox.is_git_repo,
            "a malformed `.git` marker must not decorate Inbox as a repository"
        );
    }

    /// UNC roots cover both Windows network shares and WSL's 9P share. A
    /// directory listing must not add one `.git` stat per child there (#480).
    #[test]
    fn git_repo_detection_policy_skips_unc_listing_roots() {
        assert!(should_probe_git_repos(&PathBuf::from(
            "C:\\Users\\me\\repos"
        )));
        assert!(!should_probe_git_repos(&PathBuf::from(
            r"\\server\share\large-directory"
        )));
        assert!(!should_probe_git_repos(&PathBuf::from(
            r"\\wsl.localhost\Ubuntu\home\me\large-directory"
        )));
    }

    /// On Unix, backslashes are ordinary filename characters, which lets this
    /// exercise the public scan entry point with a synthetic UNC root instead
    /// of depending on a live network share (#480).
    #[cfg(not(windows))]
    #[test]
    fn unc_listing_path_skips_child_git_repo_detection() {
        let listing_root = PathBuf::from(format!(
            r"\\server\share\tauri-explorer-test-{}",
            std::process::id()
        ));
        fs::create_dir(&listing_root).unwrap();
        fs::create_dir(listing_root.join("repo")).unwrap();
        fs::create_dir(listing_root.join("repo/.git")).unwrap();

        let entries = scan_directory_parallel(&listing_root).unwrap();
        fs::remove_dir_all(&listing_root).unwrap();
        assert!(
            !entries
                .iter()
                .find(|entry| entry.name == "repo")
                .unwrap()
                .is_git_repo,
            "slow-mount listings must leave is_git_repo false rather than stat each child .git"
        );
    }

    /// Contract test mirroring `tests/contract/fs-ops.contract.test.ts`
    /// (mock side). Both build the `listing_order` scenario from the shared
    /// fixture and assert the same ordering contract: directories first, then
    /// case-insensitive by name, dotfiles included. If the mock's listing
    /// order drifts from this backend, one side fails.
    #[test]
    fn contract_listing_order_matches_fixture() {
        let fx: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/contract/fixtures/fs_ops.json"))
                .expect("fixture is valid JSON");
        let scenario = &fx["listing_order"];
        let as_strs = |key: &str| -> Vec<&str> {
            scenario[key]
                .as_array()
                .unwrap_or_else(|| panic!("fixture key {key} missing"))
                .iter()
                .map(|v| v.as_str().expect("fixture names are strings"))
                .collect()
        };

        let dir = tempdir().unwrap();
        for d in as_strs("input_dirs") {
            fs::create_dir(dir.path().join(d)).unwrap();
        }
        for f in as_strs("input_files") {
            fs::write(dir.path().join(f), "x").unwrap();
        }

        let rt = tokio::runtime::Runtime::new().unwrap();
        let listing = rt
            .block_on(read_directory(dir.path().to_string_lossy().to_string()))
            .unwrap();
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, as_strs("expected_order"));
    }
}
