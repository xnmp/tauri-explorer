//! Rust-authoritative per-pane `PaneModel` sessions, sub-8 KiB incremental delta
//! pushes over `tauri::ipc::Channel`, and pull-based raw `TEL1` range reads (#2007).
//!
//! All Tauri wire/channel types live here in `explorer-tauri`, keeping
//! `explorer_core::PaneModel` and `DirArena` 100% UI- and transport-agnostic.

use crate::error::AppError;
use crate::files::dir_listing::{
    resolve_observed_directory_for_pane, scan_directory_arena_with_mode,
};
use crate::files::directory_wire::encode_arena_slice;
use crate::load_diagnostics::TraceHandle;
use crate::renderer_owner::{self, Owner};
use explorer_core::{
    DirArena, PaneDelta, PaneModel, ReconcileOutcome, ScanMode, SortDirection, SortField, SortSpec,
    StatusTotals, MAX_CHANNEL_DELTA_BYTES,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::ipc::Channel;

/// Message pushed to a pane over `tauri::ipc::Channel`.
/// Every variant is verified via an exact zero-alloc JSON byte counter to stay
/// strictly below Tauri 2.12's 8,192-byte inline threshold (`MAX_CHANNEL_DELTA_BYTES = 6,144`),
/// avoiding `eval`+`fetch` round-trips.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PaneChannelEvent {
    /// Small incremental change applied in-place on the frontend `entries` facade.
    Delta(PaneDelta),
    /// Bulk change (> 6 KiB); tiny (~90 B) notice prompting a raw-byte `TEL1` pull.
    Invalidate {
        path: String,
        revision: u64,
        totals: StatusTotals,
    },
}

trait EventSink: Clone + Send + 'static {
    fn send_event(&self, event: PaneChannelEvent) -> bool;
}

impl EventSink for Channel<PaneChannelEvent> {
    fn send_event(&self, event: PaneChannelEvent) -> bool {
        self.send(event).is_ok()
    }
}

/// Zero-allocation `io::Write` counting exact serialized JSON byte length.
struct ByteCounter(usize);

impl io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Measure exact serialized JSON length of `event` and downgrade `Delta` to
/// `Invalidate` if escaping/overhead ever exceeds `max_bytes`.
fn enforce_channel_json_budget(event: PaneChannelEvent, max_bytes: usize) -> PaneChannelEvent {
    let PaneChannelEvent::Delta(delta) = event else {
        return event;
    };
    let candidate = PaneChannelEvent::Delta(delta);
    let mut counter = ByteCounter(0);
    if serde_json::to_writer(&mut counter, &candidate).is_ok() && counter.0 <= max_bytes {
        return candidate;
    }
    let PaneChannelEvent::Delta(delta) = candidate else {
        unreachable!();
    };
    PaneChannelEvent::Invalidate {
        path: delta.path,
        revision: delta.revision,
        totals: delta.totals,
    }
}

struct LivePaneSession<S: EventSink> {
    owner: Owner,
    model: PaneModel,
    channel: S,
    applied_dir_seq: u64,
}

type SharedSession<S> = Arc<Mutex<LivePaneSession<S>>>;

/// Thin registry map guarded by a short-lived outer mutex. Heavy operations
/// (`PaneModel` sort/filter/reconcile, `TEL1` encoding, IPC `Channel::send`)
/// run outside this mutex so one pane never stalls other panes or `fs_watcher`.
struct PaneSessionRegistry<S: EventSink> {
    sessions: HashMap<String, (String, Owner, SharedSession<S>)>,
    /// Latest open/close generation token per `pane_id`; prevents a slow
    /// superseded `pane_open_session` or a closed pane from committing stale state.
    pane_tokens: HashMap<String, u64>,
    /// Tokens belonging to opens currently in flight (never pruned while active).
    in_flight_opens: HashSet<(String, u64)>,
    /// Monotonic per-directory scan sequence; bounded to active/in-flight dirs.
    dir_seqs: HashMap<String, u64>,
    next_seq: u64,
}

impl<S: EventSink> Default for PaneSessionRegistry<S> {
    fn default() -> Self {
        Self {
            sessions: HashMap::new(),
            pane_tokens: HashMap::new(),
            in_flight_opens: HashSet::new(),
            dir_seqs: HashMap::new(),
            next_seq: 0,
        }
    }
}

impl<S: EventSink> PaneSessionRegistry<S> {
    fn alloc_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.saturating_add(1);
        self.next_seq
    }

    fn begin_open(&mut self, pane_id: &str) -> u64 {
        let token = self.alloc_seq();
        self.pane_tokens.insert(pane_id.to_owned(), token);
        self.in_flight_opens.insert((pane_id.to_owned(), token));
        token
    }

    fn finish_open_attempt(&mut self, pane_id: &str, open_token: u64) {
        self.in_flight_opens
            .remove(&(pane_id.to_owned(), open_token));
    }

    /// Record a directory change sequence ONLY if at least one pane observes
    /// `dir_path` or has an open in flight; keeps `dir_seqs` bounded.
    fn record_dir_change(&mut self, dir_path: &str) -> Option<u64> {
        let has_subs = self.has_active_subscribers(dir_path);
        if !has_subs && self.in_flight_opens.is_empty() {
            return None;
        }
        let seq = self.alloc_seq();
        self.dir_seqs.insert(dir_path.to_owned(), seq);
        self.prune_dir_seqs();
        has_subs.then_some(seq)
    }

    fn prune_dir_seqs(&mut self) {
        if self.dir_seqs.len() <= 256 || !self.in_flight_opens.is_empty() {
            return;
        }
        let active_dirs: HashSet<String> = self
            .sessions
            .values()
            .filter(|(_, owner, _)| owner.active())
            .map(|(path, _, _)| path.clone())
            .collect();
        self.dir_seqs.retain(|path, _| active_dirs.contains(path));
    }

    fn current_dir_seq(&self, dir_path: &str) -> u64 {
        self.dir_seqs.get(dir_path).copied().unwrap_or(0)
    }

    /// Commit a freshly scanned `PaneModel` only if `open_token` is still current
    /// and `owner` is still active. Returns `Ok(needs_follow_up_rescan)` if
    /// committed, or `Err` if superseded/retired.
    fn commit_open(
        &mut self,
        pane_id: String,
        open_token: u64,
        owner: Owner,
        model: PaneModel,
        channel: S,
        scan_dir_seq: u64,
    ) -> Result<bool, AppError> {
        self.finish_open_attempt(&pane_id, open_token);
        if !owner.active() {
            return Err(AppError::Other(
                "Native resource renderer was replaced".into(),
            ));
        }
        if self.pane_tokens.get(&pane_id).copied() != Some(open_token) {
            return Err(AppError::Other(
                "Pane session open was superseded or closed".into(),
            ));
        }
        let resolved_path = model.path_wire().to_owned();
        let latest_dir_seq = self.current_dir_seq(&resolved_path);
        let needs_follow_up = latest_dir_seq > scan_dir_seq;
        // Prune retired renderer sessions opportunistically.
        self.sessions.retain(|_, (_, o, _)| o.active());
        self.sessions.insert(
            pane_id,
            (
                resolved_path,
                owner.clone(),
                Arc::new(Mutex::new(LivePaneSession {
                    owner,
                    model,
                    channel,
                    applied_dir_seq: scan_dir_seq,
                })),
            ),
        );
        self.prune_dir_seqs();
        Ok(needs_follow_up)
    }

    fn close(&mut self, pane_id: &str) {
        let token = self.alloc_seq();
        self.pane_tokens.insert(pane_id.to_owned(), token);
        self.sessions.remove(pane_id);
        if self.pane_tokens.len() > self.sessions.len().saturating_add(128) {
            let in_flight_panes: HashSet<&str> = self
                .in_flight_opens
                .iter()
                .map(|(id, _)| id.as_str())
                .collect();
            self.pane_tokens.retain(|id, _| {
                self.sessions.contains_key(id) || in_flight_panes.contains(id.as_str())
            });
        }
        self.prune_dir_seqs();
    }

    fn lookup_active(&mut self, pane_id: &str) -> Result<SharedSession<S>, AppError> {
        let status = self
            .sessions
            .get(pane_id)
            .map(|(_, owner, session)| (owner.active(), Arc::clone(session)));
        match status {
            None => Err(AppError::NotFound(format!(
                "Pane session not found: {pane_id}"
            ))),
            Some((false, _)) => {
                self.sessions.remove(pane_id);
                Err(AppError::Other(
                    "Native resource renderer was replaced".into(),
                ))
            }
            Some((true, session)) => Ok(session),
        }
    }

    fn has_active_subscribers(&self, dir_path: &str) -> bool {
        self.sessions
            .values()
            .any(|(path, owner, _)| owner.active() && path == dir_path)
    }

    /// Snapshot matching pane handles under the short outer lock, then release
    /// it before reconciling and sending IPC events.
    fn matching_sessions(&mut self, dir_path: &str) -> Vec<(String, SharedSession<S>)> {
        let mut retired = Vec::new();
        let mut out = Vec::new();
        for (pane_id, (path, owner, session)) in &self.sessions {
            if !owner.active() {
                retired.push(pane_id.clone());
                continue;
            }
            if path == dir_path {
                out.push((pane_id.clone(), Arc::clone(session)));
            }
        }
        for pane_id in retired {
            self.sessions.remove(&pane_id);
        }
        out
    }

    fn remove_if_same(&mut self, pane_id: &str, target: &SharedSession<S>) {
        if let Some((_, _, current)) = self.sessions.get(pane_id) {
            if Arc::ptr_eq(current, target) {
                self.sessions.remove(pane_id);
            }
        }
    }
}

/// Reconcile every matching pane outside the global registry lock, sending
/// `Channel` events only after per-pane locks are released.
fn reconcile_matching_sessions<S: EventSink>(
    registry_mutex: &Mutex<PaneSessionRegistry<S>>,
    dir_path: &str,
    scan_dir_seq: u64,
    arena: Arc<DirArena>,
    delta_byte_budget: usize,
) {
    let targets = {
        let Ok(mut guard) = registry_mutex.lock() else {
            return;
        };
        guard.matching_sessions(dir_path)
    };

    let mut failed_panes: Vec<(String, SharedSession<S>)> = Vec::new();
    for (pane_id, session_arc) in targets {
        let delivery = {
            let Ok(mut session) = session_arc.lock() else {
                continue;
            };
            if !session.owner.active() {
                failed_panes.push((pane_id, Arc::clone(&session_arc)));
                continue;
            }
            if session.model.path_wire() != dir_path || scan_dir_seq < session.applied_dir_seq {
                continue;
            }
            session.applied_dir_seq = scan_dir_seq;
            let raw_event = match session
                .model
                .reconcile_arena(Arc::clone(&arena), delta_byte_budget)
            {
                ReconcileOutcome::Unchanged => continue,
                ReconcileOutcome::Delta(delta) => PaneChannelEvent::Delta(delta),
                ReconcileOutcome::Invalidate {
                    path,
                    revision,
                    totals,
                } => PaneChannelEvent::Invalidate {
                    path,
                    revision,
                    totals,
                },
            };
            let event = enforce_channel_json_budget(raw_event, delta_byte_budget);
            (session.channel.clone(), event)
        };
        // Send over IPC Channel with zero mutexes held.
        if !delivery.0.send_event(delivery.1) {
            failed_panes.push((pane_id, session_arc));
        }
    }

    if !failed_panes.is_empty() {
        if let Ok(mut guard) = registry_mutex.lock() {
            for (pane_id, session_arc) in failed_panes {
                guard.remove_if_same(&pane_id, &session_arc);
            }
        }
    }
}

static PANE_SESSIONS: OnceLock<Mutex<PaneSessionRegistry<Channel<PaneChannelEvent>>>> =
    OnceLock::new();

fn sessions() -> &'static Mutex<PaneSessionRegistry<Channel<PaneChannelEvent>>> {
    PANE_SESSIONS.get_or_init(|| Mutex::new(PaneSessionRegistry::default()))
}

#[derive(Serialize)]
struct OpenSessionHeader<'a> {
    watch_lease: &'a super::directory_watches::Lease,
    pane_revision: u64,
    totals: StatusTotals,
}

#[derive(Serialize)]
struct ViewUpdateHeader {
    pane_revision: u64,
    totals: StatusTotals,
}

#[derive(Serialize)]
struct RangeHeader {
    pane_revision: u64,
    offset: usize,
    total_visible: usize,
    totals: StatusTotals,
}

fn parse_sort(field: Option<&str>, direction: Option<&str>) -> SortSpec {
    let field = match field.unwrap_or("name") {
        "size" => SortField::Size,
        "modified" => SortField::Modified,
        "type" => SortField::Type,
        _ => SortField::Name,
    };
    let direction = match direction.unwrap_or("asc") {
        "desc" => SortDirection::Desc,
        _ => SortDirection::Asc,
    };
    SortSpec { field, direction }
}

/// RAII cleanup ensuring an in-flight open token is unmarked even on error/cancellation.
struct OpenTokenGuard {
    pane_id: String,
    token: u64,
    armed: bool,
}

impl OpenTokenGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for OpenTokenGuard {
    fn drop(&mut self) {
        if self.armed {
            if let Ok(mut guard) = sessions().lock() {
                guard.finish_open_attempt(&self.pane_id, self.token);
            }
        }
    }
}

/// Open (or re-bind) a Rust-authoritative `PaneModel` session for `pane_id`.
///
/// Acquires renderer ownership + filesystem watch before scanning (ADR 0014),
/// scans into a contiguous `DirArena`, registers `PaneModel` for sub-8 KiB
/// watcher deltas, and returns the sorted/filtered listing as raw `TEL1` bytes.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn pane_open_session(
    window: tauri::Window,
    pane_id: String,
    path: String,
    session_id: String,
    sort_field: Option<String>,
    sort_dir: Option<String>,
    show_hidden: Option<bool>,
    filter: Option<String>,
    on_event: Channel<PaneChannelEvent>,
) -> Result<tauri::ipc::Response, AppError> {
    let owner = renderer_owner::acquire_owner(&window, &session_id)?;
    let sort = parse_sort(sort_field.as_deref(), sort_dir.as_deref());
    let show_hidden = show_hidden.unwrap_or(false);
    let filter = filter.unwrap_or_default();

    let (open_token, pre_scan_seq) = {
        let mut guard = sessions()
            .lock()
            .map_err(|e| AppError::Other(format!("pane sessions lock poisoned: {e}")))?;
        let token = guard.begin_open(&pane_id);
        let seq = guard.alloc_seq();
        (token, seq)
    };
    let mut token_guard = OpenTokenGuard {
        pane_id: pane_id.clone(),
        token: open_token,
        armed: true,
    };

    let (arena, pending_lease) = resolve_observed_directory_for_pane(
        owner.clone(),
        path,
        ScanMode::Full,
        TraceHandle::none(),
    )
    .await?;

    let resolved_path = arena.dir_path_wire().to_owned();
    let lease_snapshot = pending_lease.lease().clone();
    let (model, bytes) = super::run_blocking(move || {
        let model = PaneModel::new(arena, sort, show_hidden, filter);
        let bytes = encode_arena_slice(
            model.arena(),
            model.visible_order(),
            OpenSessionHeader {
                watch_lease: &lease_snapshot,
                pane_revision: model.revision(),
                totals: model.totals(),
            },
        );
        Ok((model, bytes))
    })
    .await?;

    let needs_follow_up = {
        let mut guard = sessions()
            .lock()
            .map_err(|e| AppError::Other(format!("pane sessions lock poisoned: {e}")))?;
        token_guard.disarm();
        // If `commit_open` returns Err (superseded/retired), `pending_lease` drops
        // automatically and releases the watch lease cleanly.
        guard.commit_open(pane_id, open_token, owner, model, on_event, pre_scan_seq)?
    };
    // Ownership of the watch lease transfers to the webview only after commit succeeds.
    let _lease = pending_lease.take();

    if needs_follow_up {
        notify_directory_changed(resolved_path);
    }

    Ok(tauri::ipc::Response::new(bytes))
}

/// Close and drop a pane's Rust `PaneModel` session.
#[tauri::command]
pub async fn pane_close_session(pane_id: String) -> Result<(), AppError> {
    let mut guard = sessions()
        .lock()
        .map_err(|e| AppError::Other(format!("pane sessions lock poisoned: {e}")))?;
    guard.close(&pane_id);
    Ok(())
}

/// Re-sort / re-filter an existing `PaneModel` in Rust off the async executor
/// without rescanning disk or holding the global registry lock.
#[tauri::command]
pub async fn pane_update_view(
    pane_id: String,
    sort_field: Option<String>,
    sort_dir: Option<String>,
    show_hidden: Option<bool>,
    filter: Option<String>,
) -> Result<tauri::ipc::Response, AppError> {
    let sort = parse_sort(sort_field.as_deref(), sort_dir.as_deref());
    let show_hidden = show_hidden.unwrap_or(false);
    let filter = filter.unwrap_or_default();

    let session_arc = {
        let mut guard = sessions()
            .lock()
            .map_err(|e| AppError::Other(format!("pane sessions lock poisoned: {e}")))?;
        guard.lookup_active(&pane_id)?
    };

    let bytes = super::run_blocking(move || {
        let mut session = session_arc
            .lock()
            .map_err(|e| AppError::Other(format!("pane session lock poisoned: {e}")))?;
        if !session.owner.active() {
            return Err(AppError::Other(
                "Native resource renderer was replaced".into(),
            ));
        }
        session.model.update_view(sort, show_hidden, filter);
        Ok(encode_arena_slice(
            session.model.arena(),
            session.model.visible_order(),
            ViewUpdateHeader {
                pane_revision: session.model.revision(),
                totals: session.model.totals(),
            },
        ))
    })
    .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Phase 2 pull-based raw-byte `TEL1` range read for windowed `DetailsView` scrolling.
#[tauri::command]
pub async fn pane_read_range(
    pane_id: String,
    offset: usize,
    limit: usize,
) -> Result<tauri::ipc::Response, AppError> {
    let session_arc = {
        let mut guard = sessions()
            .lock()
            .map_err(|e| AppError::Other(format!("pane sessions lock poisoned: {e}")))?;
        guard.lookup_active(&pane_id)?
    };

    let bytes = super::run_blocking(move || {
        let session = session_arc
            .lock()
            .map_err(|e| AppError::Other(format!("pane session lock poisoned: {e}")))?;
        if !session.owner.active() {
            return Err(AppError::Other(
                "Native resource renderer was replaced".into(),
            ));
        }
        let indices = session.model.range_indices(offset, limit);
        Ok(encode_arena_slice(
            session.model.arena(),
            indices,
            RangeHeader {
                pane_revision: session.model.revision(),
                offset,
                total_visible: session.model.visible_order().len(),
                totals: session.model.totals(),
            },
        ))
    })
    .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Phase 2 explicit wire-path query primitive for `Ctrl+A` / plugin materialization.
#[tauri::command]
pub async fn pane_query_paths(
    pane_id: String,
    offset: usize,
    limit: usize,
) -> Result<Vec<String>, AppError> {
    let session_arc = {
        let mut guard = sessions()
            .lock()
            .map_err(|e| AppError::Other(format!("pane sessions lock poisoned: {e}")))?;
        guard.lookup_active(&pane_id)?
    };

    super::run_blocking(move || {
        let session = session_arc
            .lock()
            .map_err(|e| AppError::Other(format!("pane session lock poisoned: {e}")))?;
        if !session.owner.active() {
            return Err(AppError::Other(
                "Native resource renderer was replaced".into(),
            ));
        }
        Ok(session.model.query_wire_paths(offset, limit))
    })
    .await
}

/// Called by `fs_watcher` when a watched directory flushes ready changes.
///
/// Fast-paths immediately when no active `PaneModel` observes `dir_path`.
/// Otherwise scans `dir_path` ONCE into a shared `Arc<DirArena>`, reconciles
/// every matching pane off the global registry lock, and pushes verified
/// sub-8 KiB `Delta` or `Invalidate` notices.
pub(crate) fn notify_directory_changed(dir_path: String) {
    let scan_dir_seq = {
        let Ok(mut guard) = sessions().lock() else {
            return;
        };
        match guard.record_dir_change(&dir_path) {
            Some(seq) => seq,
            None => return,
        }
    };

    tauri::async_runtime::spawn_blocking(move || {
        let Ok(decoded) = crate::wire_path::decode(&dir_path) else {
            return;
        };
        let Ok((arena, _diag)) = scan_directory_arena_with_mode(
            &decoded,
            &decoded,
            ScanMode::Full,
            &TraceHandle::none(),
        ) else {
            return;
        };
        reconcile_matching_sessions(
            sessions(),
            &dir_path,
            scan_dir_seq,
            Arc::new(arena),
            MAX_CHANNEL_DELTA_BYTES,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use explorer_core::{MemoryVfs, ScanOptions, Vfs};

    #[derive(Clone, Default)]
    struct TestSink {
        events: Arc<Mutex<Vec<PaneChannelEvent>>>,
    }

    impl TestSink {
        fn take(&self) -> Vec<PaneChannelEvent> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    impl EventSink for TestSink {
        fn send_event(&self, event: PaneChannelEvent) -> bool {
            self.events.lock().unwrap().push(event);
            true
        }
    }

    fn make_arena(path: &str, files: &[(&str, u64)]) -> Arc<DirArena> {
        let vfs = MemoryVfs::default();
        vfs.create_dir(path);
        for &(name, size) in files {
            vfs.upsert_file(path, name, size, 1_700_000_000);
        }
        let (arena, _) = vfs.scan_dir(path, &ScanOptions::default()).unwrap();
        Arc::new(arena)
    }

    #[test]
    fn superseded_or_closed_open_cannot_commit_stale_session() {
        let mut reg = PaneSessionRegistry::<TestSink>::default();
        let owner = Owner::default();
        let t1 = reg.begin_open("pane-1");
        let t2 = reg.begin_open("pane-1");
        let sink1 = TestSink::default();
        let sink2 = TestSink::default();

        let model_b = PaneModel::new(
            make_arena("/b", &[("b.txt", 1)]),
            SortSpec::default(),
            false,
            String::new(),
        );
        assert!(reg
            .commit_open("pane-1".into(), t2, owner.clone(), model_b, sink2, 2)
            .is_ok());

        let model_a = PaneModel::new(
            make_arena("/a", &[("a.txt", 1)]),
            SortSpec::default(),
            false,
            String::new(),
        );
        assert!(reg
            .commit_open("pane-1".into(), t1, owner.clone(), model_a, sink1, 1)
            .is_err());

        let s = reg.lookup_active("pane-1").unwrap();
        assert_eq!(s.lock().unwrap().model.path_wire(), "/b");

        // Closing while an open is in flight also fences the late commit.
        let t3 = reg.begin_open("pane-1");
        reg.close("pane-1");
        let model_c = PaneModel::new(
            make_arena("/c", &[("c.txt", 1)]),
            SortSpec::default(),
            false,
            String::new(),
        );
        assert!(reg
            .commit_open("pane-1".into(), t3, owner, model_c, TestSink::default(), 3)
            .is_err());
        assert!(reg.lookup_active("pane-1").is_err());
    }

    #[test]
    fn out_of_order_watcher_scan_cannot_roll_back_pane_model() {
        let reg_mutex = Mutex::new(PaneSessionRegistry::<TestSink>::default());
        let owner = Owner::default();
        let sink = TestSink::default();
        let (seq_older, seq_newer) = {
            let mut reg = reg_mutex.lock().unwrap();
            let tok = reg.begin_open("pane-1");
            let initial = make_arena("/dir", &[("a.txt", 10)]);
            let model = PaneModel::new(initial, SortSpec::default(), false, String::new());
            reg.commit_open("pane-1".into(), tok, owner, model, sink.clone(), 1)
                .unwrap();
            let s1 = reg.record_dir_change("/dir").unwrap();
            let s2 = reg.record_dir_change("/dir").unwrap();
            (s1, s2)
        };

        // Newer scan arrives first: adds b.txt and c.txt.
        let newer_arena = make_arena("/dir", &[("a.txt", 10), ("b.txt", 20), ("c.txt", 30)]);
        reconcile_matching_sessions(
            &reg_mutex,
            "/dir",
            seq_newer,
            newer_arena,
            MAX_CHANNEL_DELTA_BYTES,
        );
        assert_eq!(sink.take().len(), 1);

        // Older scan arrives late (missing c.txt): MUST be ignored!
        let older_arena = make_arena("/dir", &[("a.txt", 10), ("b.txt", 20)]);
        reconcile_matching_sessions(
            &reg_mutex,
            "/dir",
            seq_older,
            older_arena,
            MAX_CHANNEL_DELTA_BYTES,
        );
        assert!(sink.take().is_empty());
        let session = reg_mutex.lock().unwrap().lookup_active("pane-1").unwrap();
        assert_eq!(
            session.lock().unwrap().model.query_wire_paths(0, 10),
            ["a.txt", "b.txt", "c.txt"]
                .map(|name| format!(
                    "{}{name}",
                    explorer_core::dir_arena::compute_path_prefix("/dir")
                ))
                .to_vec()
        );
    }

    #[test]
    fn json_escape_expansion_downgrades_delta_to_invalidate_within_budget() {
        let reg_mutex = Mutex::new(PaneSessionRegistry::<TestSink>::default());
        let owner = Owner::default();
        let sink = TestSink::default();
        let deep_win_dir =
            "C:\\a\\b\\c\\d\\e\\f\\g\\h\\i\\j\\k\\l\\m\\n\\o\\p\\q\\r\\s\\t\\u\\v\\w\\x";
        let seq = {
            let mut reg = reg_mutex.lock().unwrap();
            let tok = reg.begin_open("pane-1");
            let vfs = MemoryVfs::default();
            vfs.create_dir(deep_win_dir);
            for i in 0..100 {
                vfs.upsert_file(
                    deep_win_dir,
                    &format!("f{i:03}.txt"),
                    i as u64,
                    1_700_000_000,
                );
            }
            let (arena, _) = vfs.scan_dir(deep_win_dir, &ScanOptions::default()).unwrap();
            let model = PaneModel::new(Arc::new(arena), SortSpec::default(), false, String::new());
            reg.commit_open("pane-1".into(), tok, owner, model, sink.clone(), 1)
                .unwrap();
            reg.record_dir_change(deep_win_dir).unwrap()
        };

        // Remove all 100 files in a deep backslash-heavy directory.
        let empty_arena = make_arena(deep_win_dir, &[]);
        reconcile_matching_sessions(
            &reg_mutex,
            deep_win_dir,
            seq,
            empty_arena,
            MAX_CHANNEL_DELTA_BYTES,
        );

        let events = sink.take();
        assert_eq!(events.len(), 1);
        let serialized = serde_json::to_vec(&events[0]).unwrap();
        assert!(
            serialized.len() <= MAX_CHANNEL_DELTA_BYTES,
            "Every pushed event must stay <= MAX_CHANNEL_DELTA_BYTES ({MAX_CHANNEL_DELTA_BYTES}), got {} bytes",
            serialized.len()
        );
        assert!(matches!(events[0], PaneChannelEvent::Invalidate { .. }));
    }

    #[test]
    fn mid_open_watcher_event_flags_follow_up_rescan() {
        let mut reg = PaneSessionRegistry::<TestSink>::default();
        let owner = Owner::default();
        let tok = reg.begin_open("pane-1");
        let pre_scan_seq = reg.alloc_seq();

        // Watcher event recorded while `pane_open_session` is in flight.
        let _ = reg.record_dir_change("/dir");

        let model = PaneModel::new(
            make_arena("/dir", &[("a.txt", 1)]),
            SortSpec::default(),
            false,
            String::new(),
        );
        let needs_follow_up = reg
            .commit_open(
                "pane-1".into(),
                tok,
                owner,
                model,
                TestSink::default(),
                pre_scan_seq,
            )
            .unwrap();
        assert!(needs_follow_up);
    }

    #[test]
    fn closing_other_panes_never_prunes_in_flight_open_token() {
        let mut reg = PaneSessionRegistry::<TestSink>::default();
        let owner = Owner::default();
        let in_flight_tok = reg.begin_open("slow-pane");
        for i in 0..160 {
            let id = format!("ephemeral-{i}");
            let _ = reg.begin_open(&id);
            reg.close(&id);
        }
        let model = PaneModel::new(
            make_arena("/slow", &[("a.txt", 1)]),
            SortSpec::default(),
            false,
            String::new(),
        );
        assert!(reg
            .commit_open(
                "slow-pane".into(),
                in_flight_tok,
                owner,
                model,
                TestSink::default(),
                1
            )
            .is_ok());
    }
}
