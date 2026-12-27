//! Rust-authoritative per-pane directory model, refresh/debounce policy, and
//! sub-8 KiB incremental delta reconciliation (#2007).
//!
//! Keeps all types UI-agnostic: `explorer-tauri` serializes [`PaneDelta`] over
//! Tauri's `Channel` (strictly capped below Tauri 2.12's 8,192-byte JSON inline
//! threshold so pushes never trigger an `eval`+`fetch` round-trip), while any
//! future in-process shell (e.g. GPUI) can read [`PaneModel::arena`] and
//! [`PaneModel::visible_order`] directly with zero serialization.

use crate::dir_arena::{DirArena, SortSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Safe upper bound for inline Channel JSON pushes (Tauri 2.12 switches from
/// direct delivery to `eval`+`fetch` at 8,192 bytes).
pub const MAX_CHANNEL_DELTA_BYTES: usize = 6_144;

/// Aggregate directory metrics computed in Rust so StatusBar does not need a
/// full client-side entry array in windowed mode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusTotals {
    pub total_entries: usize,
    pub visible_entries: usize,
    pub dir_count: usize,
    pub file_count: usize,
    pub total_bytes: u64,
}

/// Entry kind matching `FileKind` in `src-tauri/src/files/mod.rs` and `domain/file.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Directory,
}

/// Compact representation of a single added or updated entry in a [`PaneDelta`].
/// Field names match `FileEntry` in `src/lib/domain/file.ts` for zero-friction
/// facade reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeltaEntry {
    pub name: String,
    pub path: String,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: String,
    /// Nanoseconds past `modified`'s whole second, omitted when 0 (#2046):
    /// with `size` it versions the entry's content.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub modified_nanos: u32,
    pub is_symlink: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symlink_target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_empty: Option<bool>,
    pub is_git_repo: bool,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Incremental directory update keyed by canonical wire path (ADR 0031).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneDelta {
    pub path: String,
    pub revision: u64,
    pub added: Vec<DeltaEntry>,
    pub removed: Vec<String>,
    pub updated: Vec<DeltaEntry>,
    pub totals: StatusTotals,
}

/// Outcome of reconciling a [`PaneModel`] against a newly scanned [`DirArena`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileOutcome {
    /// No visible entry was added, removed, or changed; skip IPC notification.
    Unchanged,
    /// Small change fitting safely below [`MAX_CHANNEL_DELTA_BYTES`].
    Delta(PaneDelta),
    /// Bulk change exceeding the inline Channel budget; send tiny invalidation
    /// so the consumer pulls raw `TEL1` bytes.
    Invalidate {
        path: String,
        revision: u64,
        totals: StatusTotals,
    },
}

/// Rust-authoritative directory state for one explorer pane.
#[derive(Debug, Clone)]
pub struct PaneModel {
    revision: u64,
    arena: Arc<DirArena>,
    sort: SortSpec,
    show_hidden: bool,
    filter: String,
    visible_order: Vec<u32>,
    totals: StatusTotals,
}

impl PaneModel {
    pub fn new(arena: Arc<DirArena>, sort: SortSpec, show_hidden: bool, filter: String) -> Self {
        let mut model = Self {
            revision: 1,
            arena,
            sort,
            show_hidden,
            filter,
            visible_order: Vec::new(),
            totals: StatusTotals::default(),
        };
        model.rebuild_projection();
        model
    }

    #[inline]
    pub fn path_wire(&self) -> &str {
        self.arena.dir_path_wire()
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[inline]
    pub fn arena(&self) -> &Arc<DirArena> {
        &self.arena
    }

    #[inline]
    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    #[inline]
    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    #[inline]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    #[inline]
    pub fn visible_order(&self) -> &[u32] {
        &self.visible_order
    }

    #[inline]
    pub fn totals(&self) -> StatusTotals {
        self.totals
    }

    /// Re-sort / re-filter in-place without rescanning the filesystem.
    pub fn update_view(&mut self, sort: SortSpec, show_hidden: bool, filter: String) -> bool {
        if self.sort == sort && self.show_hidden == show_hidden && self.filter == filter {
            return false;
        }
        self.sort = sort;
        self.show_hidden = show_hidden;
        self.filter = filter;
        self.revision += 1;
        self.rebuild_projection();
        true
    }

    /// Borrowed slice of visible arena indices for windowed range reads (`pane_read_range`).
    pub fn range_indices(&self, offset: usize, limit: usize) -> &[u32] {
        if offset >= self.visible_order.len() || limit == 0 {
            return &[];
        }
        let end = offset.saturating_add(limit).min(self.visible_order.len());
        &self.visible_order[offset..end]
    }

    /// Explicit wire-path query primitive (`pane_query_paths`) for `Ctrl+A` / plugin
    /// materialization in windowed mode.
    pub fn query_wire_paths(&self, offset: usize, limit: usize) -> Vec<String> {
        self.range_indices(offset, limit)
            .iter()
            .map(|&idx| self.arena.row_unchecked(idx).path_wire())
            .collect()
    }

    /// Reconcile against a freshly scanned [`DirArena`] for the same directory,
    /// computing an incremental [`PaneDelta`] bounded by `max_delta_bytes`.
    pub fn reconcile_arena(
        &mut self,
        new_arena: Arc<DirArena>,
        max_delta_bytes: usize,
    ) -> ReconcileOutcome {
        let old_arena = Arc::clone(&self.arena);
        let old_visible = std::mem::take(&mut self.visible_order);

        self.arena = new_arena;
        self.rebuild_projection();

        // Build lookup over old visible entries by raw name bytes (canonical identity
        // within a single directory, avoiding path-prefix allocations during diffing).
        let mut old_by_name: HashMap<&[u8], u32> = HashMap::with_capacity(old_visible.len());
        for &idx in &old_visible {
            old_by_name.insert(old_arena.name_bytes(idx as usize), idx);
        }

        let mut added = Vec::new();
        let mut updated = Vec::new();
        let mut estimated_bytes = 220usize + estimate_json_string_bytes(self.path_wire());
        let mut exceeded = false;

        for &new_idx in &self.visible_order {
            let name_bytes = self.arena.name_bytes(new_idx as usize);
            match old_by_name.remove(name_bytes) {
                None => {
                    if !exceeded {
                        let entry = self.build_delta_entry(new_idx);
                        estimated_bytes += estimate_delta_entry_bytes(&entry);
                        if estimated_bytes > max_delta_bytes {
                            exceeded = true;
                        } else {
                            added.push(entry);
                        }
                    }
                }
                Some(old_idx) => {
                    if !exceeded
                        && !entries_metadata_equal(&old_arena, old_idx, &self.arena, new_idx)
                    {
                        let entry = self.build_delta_entry(new_idx);
                        estimated_bytes += estimate_delta_entry_bytes(&entry);
                        if estimated_bytes > max_delta_bytes {
                            exceeded = true;
                        } else {
                            updated.push(entry);
                        }
                    }
                }
            }
        }

        let mut removed = Vec::new();
        for (_, old_idx) in old_by_name {
            if !exceeded {
                let path = old_arena.row_unchecked(old_idx).path_wire();
                estimated_bytes += estimate_json_string_bytes(&path) + 3;
                if estimated_bytes > max_delta_bytes {
                    exceeded = true;
                } else {
                    removed.push(path);
                }
            } else {
                break;
            }
        }

        if !exceeded && added.is_empty() && removed.is_empty() && updated.is_empty() {
            return ReconcileOutcome::Unchanged;
        }

        self.revision += 1;
        if exceeded {
            ReconcileOutcome::Invalidate {
                path: self.path_wire().to_owned(),
                revision: self.revision,
                totals: self.totals,
            }
        } else {
            ReconcileOutcome::Delta(PaneDelta {
                path: self.path_wire().to_owned(),
                revision: self.revision,
                added,
                removed,
                updated,
                totals: self.totals,
            })
        }
    }

    /// Shows `next`, another reading of the same folder in the same view
    /// (made on the thread that read it). Whether any shown entry was added,
    /// removed or changed, as [`Self::reconcile_arena`] tells it, without
    /// describing what.
    pub fn replace(&mut self, next: Self) -> bool {
        // The order is total, so equal entries are at equal places.
        let changed = self.visible_order.len() != next.visible_order.len()
            || self
                .visible_order
                .iter()
                .zip(&next.visible_order)
                .any(|(&a, &b)| {
                    self.arena.name_bytes(a as usize) != next.arena.name_bytes(b as usize)
                        || !entries_metadata_equal(&self.arena, a, &next.arena, b)
                });
        *self = Self {
            revision: self.revision + u64::from(changed),
            ..next
        };
        changed
    }

    fn build_delta_entry(&self, idx: u32) -> DeltaEntry {
        let row = self.arena.row_unchecked(idx);
        DeltaEntry {
            name: row.name_wire().into_owned(),
            path: row.path_wire(),
            kind: if row.is_dir() {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            size: row.size(),
            modified: row.formatted_modified(),
            modified_nanos: row.mtime_subsec_nanos(),
            is_symlink: row.is_symlink(),
            symlink_target: row.symlink_target().map(str::to_owned),
            is_empty: row.is_empty(),
            is_git_repo: row.is_git_repo(),
        }
    }

    fn rebuild_projection(&mut self) {
        let mut visible = self.arena.filter_indices(self.show_hidden, &self.filter);
        self.arena.sort_indices(self.sort, &mut visible);

        let mut dir_count = 0usize;
        let mut file_count = 0usize;
        let mut total_bytes = 0u64;
        for &idx in &visible {
            let row = self.arena.row_unchecked(idx);
            if row.is_dir() {
                dir_count += 1;
            } else {
                file_count += 1;
                total_bytes = total_bytes.saturating_add(row.size());
            }
        }
        self.totals = StatusTotals {
            total_entries: self.arena.len(),
            visible_entries: visible.len(),
            dir_count,
            file_count,
            total_bytes,
        };
        self.visible_order = visible;
    }
}

fn entries_metadata_equal(a: &DirArena, ai: u32, b: &DirArena, bi: u32) -> bool {
    let ra = a.row_unchecked(ai);
    let rb = b.row_unchecked(bi);
    ra.is_dir() == rb.is_dir()
        && ra.is_symlink() == rb.is_symlink()
        && ra.is_git_repo() == rb.is_git_repo()
        && ra.is_empty() == rb.is_empty()
        && ra.size() == rb.size()
        && ra.mtime_secs() == rb.mtime_secs()
        && ra.mtime_subsec_nanos() == rb.mtime_subsec_nanos()
        && ra.symlink_target() == rb.symlink_target()
}

fn estimate_json_string_bytes(s: &str) -> usize {
    let mut extra = 2usize; // surrounding quotes
    for b in s.bytes() {
        extra += match b {
            b'"' | b'\\' => 2,
            0x00..=0x1f => 6,
            _ => 1,
        };
    }
    extra
}

fn estimate_delta_entry_bytes(entry: &DeltaEntry) -> usize {
    160 + estimate_json_string_bytes(&entry.name)
        + estimate_json_string_bytes(&entry.path)
        + entry.modified.len()
        + if entry.modified_nanos == 0 { 0 } else { 30 }
        + entry
            .symlink_target
            .as_ref()
            .map_or(0, |s| estimate_json_string_bytes(s) + 22)
}

// ============================================================================
// Pure Refresh / Debounce / Adaptive Storm Policy (testable with synthetic clocks)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeSource {
    Watcher,
    Mutation,
}

/// Deterministic refresh/debounce scheduler preserving the invariants of
/// `refresh-manager.ts` and `fs_watcher.rs`:
/// - Trailing debounce (300ms) capped by `MAX_WAIT` (1500ms) so continuous
///   writes cannot starve updates (#1593).
/// - Mutation events bypass watcher storm throttling with a fixed 150ms ceiling.
/// - Delayed notifications whose `observed_at_ms` predates the last scan start
///   are dropped so trailing listings never trigger a redundant third refresh.
/// - Adaptive storm interval scales between 2s and 8s based on EWMA scan time.
#[derive(Debug, Clone)]
pub struct RefreshPolicy {
    debounce: Duration,
    max_wait: Duration,
    mutation_deadline: Duration,
    min_storm_interval: Duration,
    max_storm_interval: Duration,
    ewma_scan_ms: f64,
    last_scan_started_at_ms: u64,
    last_refresh_at: Option<Instant>,
    pending: Option<PendingEvent>,
}

#[derive(Debug, Clone, Copy)]
struct PendingEvent {
    source: ChangeSource,
    first_at: Instant,
    last_at: Instant,
    mutation_first_at: Option<Instant>,
    max_observed_at_ms: u64,
}

impl Default for RefreshPolicy {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(300),
            max_wait: Duration::from_millis(1500),
            mutation_deadline: Duration::from_millis(150),
            min_storm_interval: Duration::from_millis(2000),
            max_storm_interval: Duration::from_millis(8000),
            ewma_scan_ms: 0.0,
            last_scan_started_at_ms: 0,
            last_refresh_at: None,
            pending: None,
        }
    }
}

impl RefreshPolicy {
    /// Record that a directory scan began at `started_at_ms` (wall-clock ms).
    pub fn record_scan_started(&mut self, started_at_ms: u64) {
        self.last_scan_started_at_ms = self.last_scan_started_at_ms.max(started_at_ms);
    }

    /// Record scan completion duration (feeds EWMA adaptive storm interval).
    /// Preserves any pending change whose `max_observed_at_ms` arrived at or
    /// after `last_scan_started_at_ms` so mid-scan filesystem changes are never dropped.
    pub fn record_scan_completed(&mut self, now: Instant, duration_ms: f64) {
        self.last_refresh_at = Some(now);
        if let Some(p) = self.pending {
            if p.max_observed_at_ms < self.last_scan_started_at_ms {
                self.pending = None;
            }
        }
        if self.ewma_scan_ms == 0.0 {
            self.ewma_scan_ms = duration_ms;
        } else {
            self.ewma_scan_ms = 0.3 * duration_ms + 0.7 * self.ewma_scan_ms;
        }
    }

    /// Adaptive storm interval derived from EWMA scan duration.
    pub fn storm_interval(&self) -> Duration {
        let scaled_ms = (self.ewma_scan_ms * 10.0) as u64;
        Duration::from_millis(scaled_ms).clamp(self.min_storm_interval, self.max_storm_interval)
    }

    /// Admit a filesystem change notification. Returns `false` if already covered
    /// by a scan that started after `observed_at_ms`.
    pub fn on_change(&mut self, source: ChangeSource, observed_at_ms: u64, now: Instant) -> bool {
        if observed_at_ms < self.last_scan_started_at_ms {
            return false;
        }
        match &mut self.pending {
            Some(p) => {
                p.last_at = p.last_at.max(now);
                p.max_observed_at_ms = p.max_observed_at_ms.max(observed_at_ms);
                if source == ChangeSource::Mutation {
                    p.source = ChangeSource::Mutation;
                    // Fix the mutation deadline at the first mutation; later watcher
                    // traffic cannot move it.
                    if p.mutation_first_at.is_none() {
                        p.mutation_first_at = Some(now);
                    }
                }
            }
            None => {
                self.pending = Some(PendingEvent {
                    source,
                    first_at: now,
                    last_at: now,
                    mutation_first_at: (source == ChangeSource::Mutation).then_some(now),
                    max_observed_at_ms: observed_at_ms,
                });
            }
        }
        true
    }

    /// Whether a refresh should execute at `now`.
    pub fn is_ready(&self, now: Instant) -> bool {
        let Some(p) = self.pending else {
            return false;
        };
        if p.source == ChangeSource::Mutation {
            let anchor = p.mutation_first_at.unwrap_or(p.first_at);
            return now.saturating_duration_since(anchor) >= self.mutation_deadline;
        }
        let debounced = now.saturating_duration_since(p.last_at) >= self.debounce
            || now.saturating_duration_since(p.first_at) >= self.max_wait;
        if !debounced {
            return false;
        }
        // Respect adaptive storm interval only when another refresh ran recently
        // AND `max_wait` hasn't forced a bounded-staleness flush.
        if let Some(last) = self.last_refresh_at {
            let since_last = now.saturating_duration_since(last);
            if since_last < self.storm_interval()
                && now.saturating_duration_since(p.first_at) < self.max_wait
            {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::{MemoryVfs, ScanOptions, Vfs};

    #[test]
    fn reconcile_computes_compact_delta_and_unchanged() {
        let vfs = MemoryVfs::new();
        vfs.create_dir("/work");
        vfs.upsert_file("/work", "a.txt", 10, 1000);
        vfs.upsert_file("/work", "b.txt", 20, 1000);

        let (arena1, _) = vfs.scan_dir("/work", &ScanOptions::default()).unwrap();
        let mut pane = PaneModel::new(Arc::new(arena1), SortSpec::default(), false, String::new());
        assert_eq!(pane.totals().visible_entries, 2);
        assert_eq!(pane.totals().total_bytes, 30);

        // Identical rescan yields Unchanged without bumping revision.
        let (arena_same, _) = vfs.scan_dir("/work", &ScanOptions::default()).unwrap();
        assert_eq!(
            pane.reconcile_arena(Arc::new(arena_same), MAX_CHANNEL_DELTA_BYTES),
            ReconcileOutcome::Unchanged
        );
        assert_eq!(pane.revision(), 1);

        // Add one, update one, remove one -> small Delta under 6 KiB.
        vfs.upsert_file("/work", "c.txt", 50, 2000);
        vfs.upsert_file("/work", "a.txt", 99, 2000);
        vfs.remove_entry("/work", "b.txt");
        let (arena2, _) = vfs.scan_dir("/work", &ScanOptions::default()).unwrap();
        let outcome = pane.reconcile_arena(Arc::new(arena2), MAX_CHANNEL_DELTA_BYTES);
        match outcome {
            ReconcileOutcome::Delta(delta) => {
                assert_eq!(delta.revision, 2);
                assert_eq!(delta.added.len(), 1);
                assert_eq!(delta.added[0].name, "c.txt");
                assert_eq!(delta.updated.len(), 1);
                assert_eq!(delta.updated[0].name, "a.txt");
                assert_eq!(delta.updated[0].size, 99);
                assert_eq!(
                    delta.removed,
                    vec![format!(
                        "{}b.txt",
                        crate::dir_arena::compute_path_prefix("/work")
                    )]
                );
                assert_eq!(delta.totals.total_bytes, 149);
            }
            other => panic!("expected Delta, got {other:?}"),
        }
    }

    #[test]
    fn a_newer_reading_says_whether_the_shown_rows_changed() {
        let vfs = MemoryVfs::new();
        vfs.create_dir("/work");
        vfs.upsert_file("/work", "a.txt", 10, 1000);
        vfs.upsert_file("/work", "b.txt", 20, 1000);
        let read = || {
            let (arena, _) = vfs.scan_dir("/work", &ScanOptions::default()).unwrap();
            PaneModel::new(Arc::new(arena), SortSpec::default(), false, String::new())
        };
        let mut pane = read();
        assert!(!pane.replace(read()), "the same entries");
        vfs.upsert_file("/work", ".hidden", 1, 1000);
        assert!(!pane.replace(read()), "a hidden entry is not shown");
        assert_eq!(pane.revision(), 1);
        assert_eq!(pane.totals().total_entries, 3);

        let shown = |pane: &PaneModel| -> Vec<(String, u64)> {
            let rows = pane.visible_order().iter();
            rows.map(|&i| pane.arena().row_unchecked(i))
                .map(|row| (row.name_wire().into_owned(), row.size()))
                .collect()
        };
        vfs.upsert_file("/work", "b.txt", 21, 1000);
        assert!(pane.replace(read()), "a changed entry");
        vfs.upsert_file("/work", "Aa.txt", 5, 1000);
        assert!(pane.replace(read()), "a new entry");
        vfs.remove_entry("/work", "a.txt");
        assert!(pane.replace(read()), "a removed entry");
        assert_eq!(pane.revision(), 4);
        assert_eq!(shown(&pane), [("Aa.txt".into(), 5), ("b.txt".into(), 21)]);
    }

    #[test]
    fn reconcile_falls_back_to_invalidate_above_channel_budget() {
        let vfs = MemoryVfs::new();
        vfs.create_dir("/bulk");
        let (empty, _) = vfs.scan_dir("/bulk", &ScanOptions::default()).unwrap();
        let mut pane = PaneModel::new(Arc::new(empty), SortSpec::default(), false, String::new());

        for i in 0..200 {
            vfs.upsert_file("/bulk", &format!("generated_file_{i:04}.txt"), 128, 3000);
        }
        let (filled, _) = vfs.scan_dir("/bulk", &ScanOptions::default()).unwrap();
        let outcome = pane.reconcile_arena(Arc::new(filled), MAX_CHANNEL_DELTA_BYTES);
        assert!(matches!(
            outcome,
            ReconcileOutcome::Invalidate {
                revision: 2,
                totals: StatusTotals {
                    visible_entries: 200,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn refresh_policy_drops_stale_events_and_prioritizes_mutations() {
        let t0 = Instant::now();
        let mut policy = RefreshPolicy::default();
        policy.record_scan_started(5_000);

        // Stale delayed notify event from before scan start is ignored.
        assert!(!policy.on_change(ChangeSource::Watcher, 4_999, t0));
        assert!(!policy.is_ready(t0 + Duration::from_secs(5)));

        // Fresh watcher event waits for debounce (300ms).
        assert!(policy.on_change(ChangeSource::Watcher, 5_100, t0));
        assert!(!policy.is_ready(t0 + Duration::from_millis(100)));
        assert!(policy.is_ready(t0 + Duration::from_millis(350)));

        // After completion, rapid watcher burst respects storm interval until MAX_WAIT,
        // whereas a Mutation bypasses the watcher storm interval after its fixed 150ms deadline
        // (and later watcher traffic cannot push that deadline out).
        policy.record_scan_completed(t0 + Duration::from_millis(350), 250.0);
        assert!(policy.on_change(
            ChangeSource::Watcher,
            5_500,
            t0 + Duration::from_millis(400)
        ));
        assert!(!policy.is_ready(t0 + Duration::from_millis(750)));
        assert!(policy.on_change(
            ChangeSource::Mutation,
            5_600,
            t0 + Duration::from_millis(500)
        ));
        assert!(!policy.is_ready(t0 + Duration::from_millis(600)));
        // Later watcher traffic must not shift the mutation deadline anchored at +500ms.
        assert!(policy.on_change(
            ChangeSource::Watcher,
            5_700,
            t0 + Duration::from_millis(620)
        ));
        assert!(policy.is_ready(t0 + Duration::from_millis(650)));
    }
}
