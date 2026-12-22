//! The commit graph view (`GitGraphView.svelte` and `components/git-graph/`):
//! a virtualized table of commits with lanes, stretched merge edges, lineage
//! tracing, ref chips, branch-status badges, author/date/commit/parent columns,
//! manual column & gutter resizing, inline commit details with per-file diffs
//! and uncommitted-changes staging/commit panel, fork-point merge-base jump,
//! chip-scoped and scroll-anchored reference menus, F5 fetch + branch sync,
//! snapshot caching, line stepping and session undo. It replaces the file list
//! in the pane that toggled it (`git.showGraph`).
//!
//! State lives in [`GraphState`] and `model::git_graph_ops` (mutations, undo
//! ledger); each load is a task the view owns, dropped by the load that
//! supersedes it. The view reloads only from its repository's watch lease
//! ([`lease_cached_repos`]), after its own mutations, and on filter changes;
//! it has no other refresh path.

mod detail;
mod filter;
mod menus;
mod pr;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::channel::{mpsc, oneshot};
use futures::StreamExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
#[cfg(any(test, feature = "test-support"))]
use gpui_kit::component::scroll::ScrollbarHandle as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{display_shortcut, CommandId};
use crate::domain::git_avatar::AvatarKey;
use crate::domain::git_graph::{
    auto_graph_width, avatar_fallback, detached_head_indicator, format_graph_date_locale,
    group_ref_chips, lane_centre_x, minimum_graph_table_width, palette_color, pitched_row_height,
    row_text_opacity, row_trace_state, segment_style, stretched_edge, vertex_marks, BranchStatus,
    GraphColumnWidths, GraphCommit, LineDirection, LineageTrace, MarkFill, OpenPrBase,
    PaletteAction, RefChips, RowGeometry, RowTraceState, Segment, StretchedEdge, Vertex,
    AUTHOR_COL_RESIZE, COMMIT_COL_WIDTH, DATE_COL_RESIZE, GRAPH_COL_RESIZE, GRAPH_LANES_EXTRA,
    GRAPH_ROW_FONT_PX, PARENT_COL_WIDTH, UNCOMMITTED_DASH, UNCOMMITTED_OID,
};
use crate::domain::git_network::{is_cancellation, pull_offer_text};
use crate::domain::panel_resize::{ResizeKey, ResizeSize};
use crate::domain::wire::native;
use crate::model::git_graph::{self as model, GraphFilter, GraphState, MoreOutcome};
use crate::model::git_graph_ops::{self as ops, undo_description, GitUndoAction, GraphOp, Reset};
use crate::model::mutations::ClientId;
use crate::ui::actions::GIT_GRAPH;
use crate::ui::app_state::{AppState, BlockingPool};
use crate::ui::field::{Field, TextField};
use crate::ui::git_network::{self, NetJob};
use crate::ui::pane::ToastKind;
use crate::ui::theme::Tokens;
use crate::ui::watch_slot::WatchSlot;

use self::filter::MergeBaseState;
use self::menus::MenuScope;
use crate::ui::tooltip::TooltipExt as _;

/// `GRAPH_ROW_HEIGHT` / `GRAPH_LANE_WIDTH` (`git-graph-view.ts`).
pub const ROW_HEIGHT: f32 = 28.0;
pub const LANE_WIDTH: f32 = 14.0;
/// Rows from the end of the loaded history at which the next page loads.
const PREFETCH_ROWS: usize = 60;
/// Coalesces a burst of repository changes into one reload.
const REPO_DEBOUNCE: Duration = Duration::from_millis(300);
/// Default file-path filter debounce in production (`#1281`).
const PATH_DEBOUNCE: Duration = Duration::from_millis(200);

/// Waits out a repository-change burst that began with an event just
/// received, calling `heard` for that event and for each later one as it
/// arrives, and returns the floor the refresh's status scan must postdate
/// (`model::status_scan`, A:203): the first event's arrival, or the end of
/// the wait when more changes came during it.
///
/// `heard` is where a watcher invalidates the graph snapshot cache: on
/// arrival, never after the wait, so one change invalidates before any
/// reload stamps its read, and no debounce ending later can
/// refuse a snapshot read after the change (L:505).
pub async fn change_floor(
    rx: &mut crate::model::watch::Changes,
    cx: &mut AsyncApp,
    mut heard: impl FnMut(&mut AsyncApp),
) -> std::time::Instant {
    use futures::FutureExt as _;
    let seen = std::time::Instant::now();
    heard(cx);
    let mut more = false;
    let mut wait = cx.background_executor().timer(REPO_DEBOUNCE).fuse();
    loop {
        futures::select_biased! {
            event = rx.next() => match event {
                Some(()) => {
                    more = true;
                    heard(cx);
                }
                None => break,
            },
            () = wait => break,
        }
    }
    if more {
        std::time::Instant::now()
    } else {
        seen
    }
}

/// The filter a new graph of `root` starts with: the repository's saved one.
fn saved_filter(root: &str, state: &AppState) -> GraphFilter {
    let saved = state.store.git_graph.repo_filters.get(root).cloned();
    let saved = saved.unwrap_or_default();
    GraphFilter {
        branches: saved.branches,
        local_only: saved.local_only,
        hide_remote_only: saved.hide_remote_only,
        file_path: String::new(),
    }
}

/// Reads what `root`'s commit graph and Source Control panel show first
/// (#287, `domain/git-warm.ts`), each while its feature is on, unless it is
/// held already. Dropping the task cancels the walk.
pub fn warm(root: &str, cx: &mut App) -> Task<()> {
    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    let root = root.to_string();
    let state = AppState::get(cx);
    let (pool, scans) = (state.blocking, state.status_scans.clone());
    let filter = saved_filter(&root, state);
    let graph = state.settings.enable_git_graph;
    let status = state.settings.show_git_status && scans.last(&root).is_none();
    let cache = &mut cx.global_mut::<AppState>().git_graph_cache;
    let read = (graph && cache.get(&root, &filter).is_none()).then(|| cache.begin_read(&root));
    let background = cx.background_executor().clone();
    let Some(read) = read else {
        if !status {
            return Task::ready(());
        }
        let scan = pool.spawn(&background, move || {
            drop(scans.scan(&root, std::time::Instant::now()));
        });
        return cx.spawn(async move |_| scan.await);
    };
    // The read holds the repository's lease, and starts once it listens, so
    // the lease has no reason to evict what the read caches.
    lease_cached_repos(cx);
    let leased = AppState::get(cx)
        .git_graph_leases
        .get(&root)
        .map(WatchSlot::landed);
    cx.spawn(async move |cx| {
        if let Some(leased) = leased {
            leased.await;
        }
        let cancel = CancelOnDrop(Arc::default());
        let history = background.spawn({
            let (root, filter, cancelled) = (root.clone(), filter.clone(), cancel.0.clone());
            async move { model::load_history(&root, &filter, model::PAGE_SIZE, &cancelled) }
        });
        let Ok(mut snapshot) = history.await else {
            return; // The graph says why when it opens.
        };
        let scan = move || model::load_working_shared(&scans, &root, std::time::Instant::now());
        snapshot.working = Some(pool.spawn(&background, scan).await);
        cx.update(|cx| {
            let cache = &mut cx.global_mut::<AppState>().git_graph_cache;
            cache.put(&read, &filter, snapshot);
            lease_cached_repos(cx);
        });
    })
}

/// Keeps one repository watch (a lease) per root the snapshot cache holds,
/// is being read for or an open graph shows, and lets go of the others (#505,
/// `git-cache-lifetime`). It is the one watch of a repository's graphs: a
/// change evicts every snapshot of the repository, then wakes the graphs
/// showing it, so a remount may paint a cached graph without reloading. A
/// snapshot cached before its lease listened (the lease slower, or refused
/// and asked for again here) is evicted when the lease lands, since it heard
/// nothing before.
pub fn lease_cached_repos(cx: &mut App) {
    let state = AppState::get(cx);
    let mut roots = state.git_graph_cache.roots();
    roots.extend(state.git_graph_cache.reading());
    roots.extend(state.git_graph_views.values().map(|(root, _)| root.clone()));
    let watcher = state.watcher.clone();
    let mut leases = std::mem::take(&mut cx.global_mut::<AppState>().git_graph_leases);
    crate::ui::watch_slot::reconcile(&mut leases, roots, |root| {
        // Registered off the UI thread (PV-a2-W1).
        let registration =
            AppState::spawn_registration(cx, watcher.repo_registration(&native(root)));
        let watched = root.to_string();
        WatchSlot::new(registration, |reg| {
            cx.spawn(async move |cx| {
                let evict = |cx: &mut App| {
                    cx.global_mut::<AppState>()
                        .git_graph_cache
                        .evict_repo(&watched);
                    cx.defer(lease_cached_repos);
                };
                let Some((_guard, mut rx)) = reg.watch().await else {
                    return;
                };
                // What the cache holds of the root now was read before
                // this lease listened.
                cx.update(|cx| {
                    if AppState::get(cx).git_graph_cache.roots().contains(&watched) {
                        evict(cx);
                    }
                });
                while rx.next().await.is_some() {
                    cx.update(|cx| {
                        evict(cx);
                        for (root, changed) in AppState::get(cx).git_graph_views.values() {
                            if *root == watched {
                                let _ = changed.unbounded_send(());
                            }
                        }
                    });
                }
            })
        })
    });
    cx.global_mut::<AppState>().git_graph_leases = leases;
}

#[derive(Debug, Clone)]
pub enum GraphEvent {
    Toast(ToastKind, String),
    /// The graph changed the repository; badges and the SCM panel follow.
    RepoChanged,
    /// The palette's live Git targets changed (#1236).
    TargetsChanged,
    /// A committed file was clicked while the preview pane is open: its
    /// diff shows there (`toggleFileDiff`, #366).
    OpenCommitDiff {
        root: String,
        oid: String,
        path: String,
    },
}

/// A commit context menu entry.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuCmd {
    CreateBranch(String),
    CreateTag(String),
    /// Attach to `branch`, or detach at `oid`.
    Checkout {
        branch: Option<String>,
        oid: String,
    },
    CheckoutTracking {
        remote: String,
        branch: String,
    },
    CherryPick(String),
    Revert(String),
    Merge(String),
    Rebase(String),
    Reset {
        oid: String,
        summary: String,
    },
    Rename(String),
    /// Delete a local branch; `remotes` track a branch of the same name
    /// ("Delete + remote", #371).
    DeleteBranch {
        name: String,
        remotes: Vec<String>,
    },
    /// `git push <remote> --delete <branch>` for a remote chip (#371).
    DeleteRemoteBranch {
        remote: String,
        branch: String,
    },
    DeleteTag(String),
    /// "Create pull request…" for a local branch (#1847).
    CreatePr(String),
    StashApply(String),
    StashPop(String),
    CopyHash(String),
    CopySubject(String),
}

type MouseDownHandler = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct GraphMenu(pub MenuCmd);

#[derive(Debug, Clone, PartialEq)]
enum PromptKind {
    Branch { oid: String },
    Tag { oid: String },
    Rename { old: String },
}

enum Modal {
    Prompt {
        kind: PromptKind,
        input: Entity<InputState>,
        _sub: Subscription,
    },
    Reset {
        oid: String,
        summary: String,
    },
    DeleteBranch {
        name: String,
        remotes: Vec<String>,
    },
    DeleteTag(String),
    Undo(GitUndoAction),
    /// After checking out `branch` whose upstream is `behind` commits ahead
    /// (#377).
    PullOffer {
        branch: String,
        behind: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeColumn {
    Graph,
    Author,
    Date,
}

impl ResizeColumn {
    fn spec(self) -> ResizeSize {
        match self {
            ResizeColumn::Graph => GRAPH_COL_RESIZE,
            ResizeColumn::Author => AUTHOR_COL_RESIZE,
            ResizeColumn::Date => DATE_COL_RESIZE,
        }
    }

    fn inverted(self) -> bool {
        matches!(self, ResizeColumn::Author | ResizeColumn::Date)
    }

    fn handle_index(self) -> usize {
        match self {
            ResizeColumn::Graph => 0,
            ResizeColumn::Author => 1,
            ResizeColumn::Date => 2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ResizeDrag {
    column: ResizeColumn,
    start_x: f32,
    start_width: f32,
    current_width: f32,
    scale: f32,
}

/// Recorded bounds of rendered commit rows, for one-click backdrop right-click
/// (#263).
#[derive(Debug, Clone)]
struct PaintedRow {
    oid: String,
    bounds: Bounds<Pixels>,
}

pub struct GitGraphView {
    graph: GraphState,
    focus: FocusHandle,
    list: ListState,
    hscroll: ScrollHandle,
    detail_files_scroll: ScrollHandle,
    filter_list_scroll: ScrollHandle,
    /// Measured viewport width/height and origin of the graph root in window
    /// pixels (updated during prepaint).
    root_origin: Point<Pixels>,
    pane_width: f32,
    pane_height: f32,
    painted_rows: Rc<RefCell<Vec<PaintedRow>>>,
    /// The reload: history, then the status scan behind the uncommitted row.
    load_task: Option<Task<()>>,
    status_task: Option<Task<()>>,
    authors_task: Option<Task<()>>,
    cancel: Option<Arc<AtomicBool>>,
    more_task: Option<Task<()>>,
    detail_task: Option<Task<()>>,
    diff_task: Option<Task<()>>,
    merge_base: MergeBaseState,
    /// The fork-point lookup behind [`MergeBaseState::Busy`].
    merge_base_task: Option<Task<()>>,
    path_debounce_task: Option<Task<()>>,
    path_debounce_delay: Duration,
    #[cfg(any(test, feature = "test-support"))]
    merge_base_latency: Duration,
    /// Held by the running mutation; the next one waits for it.
    ops: Rc<futures::lock::Mutex<()>>,
    fetching: bool,
    /// The window whose toasts report an operation that outlives this view
    /// (hidden before it ended), as the WebView's window-level toasts do.
    toast_client: Option<ClientId>,
    /// The pane showing it: its PR dialog takes the keyboard only while
    /// that pane's tab is shown (`ui::modal::owner_shown`).
    owner: Option<AnyWeakEntity>,
    /// Reloads on the changes its repository's lease hears.
    _watch: Task<()>,
    /// Redraws the network-operation banner (`ui::git_network`).
    _network: Subscription,
    /// GitHub PR badges, dropdown and dialog (`pr.rs`).
    pr: pr::PrPanel,
    /// Follows the repository's PR mutations (`ui::git_pr`).
    _prs: Subscription,
    /// The avatar preferences (shown, Gravatar consent) the rows last drew
    /// with: when they change, this view's waiting lookups are cancelled.
    avatar_prefs: (bool, bool),
    /// Cancels this view's waiting avatar lookups when it goes away.
    _avatars: Subscription,
    modal: Option<Modal>,
    overlay_menu: Option<menus::OpenOverlay>,
    filter_open: bool,
    path_input: Option<(Entity<InputState>, Subscription)>,
    branch_search_input: Option<(Entity<InputState>, Subscription)>,
    branch_query: String,
    first_merge_ref: Option<String>,
    second_merge_ref: Option<String>,
    merge_picker_open: Option<u8>,
    commit_input: Option<(Entity<TextareaState>, Subscription)>,
    commit_error: Option<String>,
    committing: bool,
    /// The commit box's vertical resize state (`ui::field::AreaResize`).
    commit_resize: Entity<crate::ui::field::AreaResize>,
    _commit_resize_sub: Subscription,
    hovered_oid: Option<String>,
    #[cfg(any(test, feature = "test-support"))]
    hydrated_from_cache: bool,
    /// The floor of the next reload's status scan (A:203): when its
    /// repository change was seen. `None`: the reload's own request time.
    change_floor: Option<std::time::Instant>,
    resize_drag: Option<ResizeDrag>,
    handle_focus: [FocusHandle; 3],
}

impl EventEmitter<GraphEvent> for GitGraphView {}

impl Focusable for GitGraphView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// An outcome to report: its toast's kind and text.
type Toast = (ToastKind, String);

/// Shows an operation's outcome through the graph while it is shown, and
/// through window `client`'s toasts once it is gone, so "Pull done" or an
/// error still reaches the user who hid the graph meanwhile.
fn report(
    this: &WeakEntity<GitGraphView>,
    client: Option<ClientId>,
    toasts: Vec<Toast>,
    cx: &mut AsyncApp,
) {
    let shown = this
        .update(cx, |_, cx| {
            for (kind, text) in &toasts {
                cx.emit(GraphEvent::Toast(*kind, text.clone()));
            }
        })
        .is_ok();
    if let (false, Some(client)) = (shown, client) {
        cx.update(|cx| {
            for (kind, text) in toasts {
                crate::ui::mutations::toast(client, kind, text, cx);
            }
        });
    }
}

/// Runs blocking `job`, a mutation, off the UI thread once every earlier one
/// of the view's `turns` ended.
async fn in_turn<T: Send + 'static>(
    turns: &futures::lock::Mutex<()>,
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
    cx: &AsyncApp,
) -> Result<T, String> {
    let _turn = turns.lock().await;
    cx.background_executor().spawn(async move { job() }).await
}

/// Keeps an undoable mutation's receipt. The repository changed whether or
/// not its graph is still shown, so it goes to the app-wide ledger.
fn record_undo(root: &str, receipt: Option<GitUndoAction>, cx: &mut AsyncApp) {
    if let Some(receipt) = receipt {
        cx.update(|cx| cx.global_mut::<AppState>().git_undo.record(root, receipt));
    }
}

fn copy(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

impl GitGraphView {
    /// A graph of the repository whose work tree is `root` (wire).
    pub fn new(root: &str, cx: &mut Context<Self>) -> Self {
        let state = AppState::get(cx);
        let initial_filter = saved_filter(root, state);
        let path_debounce_delay = match state.blocking {
            BlockingPool::Platform => PATH_DEBOUNCE,
            BlockingPool::Executor => Duration::ZERO,
        };
        let cached = cx
            .global_mut::<AppState>()
            .git_graph_cache
            .get(root, &initial_filter);
        let (graph, hydrated) = match cached {
            Some(snap) => (
                GraphState::from_cached(root, initial_filter, snap, AppState::now_ms()),
                true,
            ),
            None => {
                let mut g = GraphState::new(root);
                g.filter = initial_filter;
                (g, false)
            }
        };
        let row_count = graph.rows().len();
        let list = ListState::new(row_count, ListAlignment::Top, px(240.));
        let commit_resize = cx.new(|_| crate::ui::field::AreaResize::default());
        let commit_resize_sub = cx.observe(&commit_resize, |this, _, cx| {
            this.invalidate_selected();
            cx.notify();
        });
        let mut view = Self {
            graph,
            focus: cx.focus_handle(),
            list,
            hscroll: ScrollHandle::new(),
            detail_files_scroll: ScrollHandle::new(),
            filter_list_scroll: ScrollHandle::new(),
            root_origin: Point::default(),
            pane_width: 1200.0,
            pane_height: 800.0,
            painted_rows: Rc::default(),
            load_task: None,
            status_task: None,
            authors_task: None,
            cancel: None,
            more_task: None,
            detail_task: None,
            diff_task: None,
            merge_base: MergeBaseState::Idle,
            merge_base_task: None,
            path_debounce_task: None,
            path_debounce_delay,
            #[cfg(any(test, feature = "test-support"))]
            merge_base_latency: Duration::ZERO,
            ops: Rc::default(),
            fetching: false,
            toast_client: None,
            owner: None,
            _watch: Task::ready(()),
            _network: cx.observe_global::<git_network::GitNetwork>(|_, cx| cx.notify()),
            pr: pr::PrPanel::new(root, cx),
            _prs: cx.observe_global::<crate::ui::git_pr::GitPrs>(|this, cx| this.sync_pr_repo(cx)),
            avatar_prefs: (false, false),
            _avatars: {
                let viewer = cx.entity_id();
                crate::ui::git_pr::show(root, cx);
                let shown = root.to_string();
                cx.on_release(move |_, cx| {
                    crate::ui::avatars::forget(viewer, cx);
                    crate::ui::git_pr::hide(&shown, cx);
                    cx.global_mut::<AppState>().git_graph_views.remove(&viewer);
                    // Its lease goes unless the cache or another graph keeps it.
                    cx.defer(lease_cached_repos);
                })
            },
            modal: None,
            overlay_menu: None,
            filter_open: false,
            path_input: None,
            branch_search_input: None,
            branch_query: String::new(),
            first_merge_ref: None,
            second_merge_ref: None,
            merge_picker_open: None,
            commit_input: None,
            commit_error: None,
            committing: false,
            commit_resize,
            _commit_resize_sub: commit_resize_sub,
            hovered_oid: None,
            #[cfg(any(test, feature = "test-support"))]
            hydrated_from_cache: hydrated,
            change_floor: None,
            resize_drag: None,
            handle_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
        };
        view.load_branch_statuses(cx);
        view.load_branch_authors(cx);
        // A valid cached snapshot paints frame 0 and needs no reload (#505):
        // its repository's lease evicted it on any change while no graph
        // showed it (a lease still registering heard nothing), every mutation
        // evicts it too, and from here on the lease wakes this view.
        let leased = AppState::get(cx)
            .git_graph_leases
            .get(root)
            .is_some_and(WatchSlot::listening);
        let current = hydrated && leased;
        if current {
            view.reload_pr_badges(cx);
        }
        view._watch = Self::watch(root, !current, cx);
        view
    }

    pub fn state(&self) -> &GraphState {
        &self.graph
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn hydrated_from_cache(&self) -> bool {
        self.hydrated_from_cache
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn trace_computations(&self) -> usize {
        self.graph.trace_computations()
    }

    pub fn root(&self) -> &str {
        self.graph.root()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Focuses one of the column resize handles (`"graph"`, `"author"`, `"date"`)
    /// for keyboard resizing (tests and accessibility).
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_resize_handle(&self, which: &str, window: &mut Window, cx: &mut App) {
        let ix = match which {
            "graph" => 0,
            "author" => 1,
            "date" => 2,
            _ => return,
        };
        self.handle_focus[ix].focus(window, cx);
    }

    /// Sets open PR metadata for base-update merge muting (#527, tests & GG2).
    pub fn set_open_prs(&mut self, prs: Vec<OpenPrBase>, cx: &mut Context<Self>) {
        self.graph.set_open_prs(prs);
        cx.notify();
    }

    /// Directly injects branch statuses (for presentational badge tests, #1081).
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_branch_statuses(
        &mut self,
        statuses: model::BranchStatusSnapshot,
        cx: &mut Context<Self>,
    ) {
        self.graph.apply_branch_statuses(statuses);
        cx.notify();
    }

    /// Current trace classification for `oid`: `Some("lit")`, `Some("dim")`,
    /// or `None` when branch tracing is off or no row is hovered/selected.
    /// Delegates to the exact same [`row_trace_state`] domain function and
    /// cached trace that `render_row` draws.
    #[cfg(any(test, feature = "test-support"))]
    pub fn row_trace_state(&self, oid: &str, cx: &App) -> Option<&'static str> {
        if !AppState::get(cx).store.git_graph.branch_tracing {
            return None;
        }
        let row = self.graph.position_of(oid)?;
        let trace = self.graph.cached_trace();
        row_trace_state(row, trace.as_deref()).map(RowTraceState::as_str)
    }

    /// Effective text opacity for `oid` (1.0 normal, 0.5 generic merge muted,
    /// 0.32 base-update merge muted; #458, #527). Delegates to the exact same
    /// [`row_text_opacity`] domain function that `render_row` draws.
    #[cfg(any(test, feature = "test-support"))]
    pub fn row_text_opacity(&self, oid: &str, cx: &App) -> Option<f32> {
        let commit = self.graph.rows().iter().find(|r| r.oid == oid)?;
        let prefs = AppState::get(cx).store.git_graph.clone();
        Some(row_text_opacity(
            commit,
            self.graph.base_update_merges(),
            prefs.mute_merges,
            prefs.mute_base_update_merges,
        ))
    }

    /// Effective graph gutter width in design pixels (auto lane-derived until
    /// manually resized).
    pub fn effective_graph_width(&self, cx: &App) -> f32 {
        if let Some(drag) = self.resize_drag.filter(|d| d.column == ResizeColumn::Graph) {
            return drag.current_width;
        }
        AppState::get(cx)
            .store
            .git_graph
            .graph_width
            .map(|w| GRAPH_COL_RESIZE.clamp(w))
            .unwrap_or_else(|| auto_graph_width(self.graph.layout().lane_count, LANE_WIDTH))
    }

    pub fn effective_author_width(&self, cx: &App) -> f32 {
        if let Some(drag) = self
            .resize_drag
            .filter(|d| d.column == ResizeColumn::Author)
        {
            return drag.current_width;
        }
        AUTHOR_COL_RESIZE.clamp(AppState::get(cx).store.git_graph.author_width)
    }

    pub fn effective_date_width(&self, cx: &App) -> f32 {
        if let Some(drag) = self.resize_drag.filter(|d| d.column == ResizeColumn::Date) {
            return drag.current_width;
        }
        DATE_COL_RESIZE.clamp(AppState::get(cx).store.git_graph.date_width)
    }

    /// Scroll the changed-files list inside an open detail panel to the bottom
    /// (for overflow testing, #510).
    #[cfg(any(test, feature = "test-support"))]
    pub fn scroll_detail_files_to_bottom(&self) {
        let max_y = f32::from(self.detail_files_scroll.max_offset().y);
        self.detail_files_scroll
            .set_offset(point(px(0.), px(-max_y)));
    }

    /// Scroll the horizontal table scroller (tests & #1082).
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_horizontal_scroll(&mut self, left: f32, cx: &mut Context<Self>) {
        let max_x = f32::from(self.hscroll.max_offset().x).max(0.0);
        let clamped = left.clamp(0.0, max_x);
        self.hscroll.set_offset(point(px(-clamped), px(0.)));
        self.notify_scroll_position(cx);
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn horizontal_scroll_left(&self) -> f32 {
        -f32::from(self.hscroll.offset().x)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn horizontal_max_scroll(&self) -> f32 {
        f32::from(self.hscroll.max_offset().x).max(0.0)
    }

    /// Scroll the vertical commit list by a pixel delta (tests & #1082).
    #[cfg(any(test, feature = "test-support"))]
    pub fn scroll_vertical_by(&mut self, delta_y: f32, cx: &mut Context<Self>) {
        let current = self.list.offset();
        let next_y = (f32::from(current.y) - delta_y).min(0.0);
        self.list.set_offset(point(current.x, px(next_y)));
        self.notify_scroll_position(cx);
        cx.notify();
    }

    /// Simulates hovering a commit row for lineage tracing tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_hovered_oid(&mut self, oid: Option<String>, cx: &mut Context<Self>) {
        self.hovered_oid = oid;
        cx.notify();
    }

    /// The open prompt's input (tests type into it).
    #[cfg(any(test, feature = "test-support"))]
    pub fn prompt_input(&self) -> Option<Entity<InputState>> {
        match &self.modal {
            Some(Modal::Prompt { input, .. }) => Some(input.clone()),
            _ => None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn path_filter_input(&self) -> Option<Entity<InputState>> {
        self.path_input.as_ref().map(|(i, _)| i.clone())
    }

    pub(super) fn sync_list_reset(&mut self) {
        self.list.reset(self.list_len());
    }

    /// The list's items: the rows, then the "Loading more…" row while the
    /// next page loads.
    fn list_len(&self) -> usize {
        self.graph.rows().len() + usize::from(self.graph.loading_more())
    }

    pub(super) fn invalidate_row_height(&mut self, row: usize) {
        if row < self.graph.rows().len() {
            self.list.splice(row..row + 1, 1);
        }
    }

    /// The selected row's details opened, closed or changed.
    pub(super) fn invalidate_selected(&mut self) {
        if let Some(row) = self.graph.selected_row() {
            self.invalidate_row_height(row);
        }
    }

    pub(super) fn reveal_row(&mut self, row: usize) -> bool {
        if row >= self.graph.rows().len() {
            return false;
        }
        if let Some(bounds) = self.list.bounds_for_item(row) {
            let vp = self.list.viewport_bounds();
            if bounds.top() >= vp.top() && bounds.bottom() <= vp.bottom() {
                return false;
            }
            self.list.scroll_to_reveal_item(row);
            return true;
        }
        let top_ix = self.list.logical_scroll_top().item_ix;
        let anchor = if row > top_ix {
            row.saturating_sub(8)
        } else {
            row
        };
        self.list.scroll_to(ListOffset {
            item_ix: anchor,
            offset_in_item: px(0.),
        });
        true
    }

    pub(super) fn dismiss_anchored_menu(&mut self) {
        if self
            .overlay_menu
            .as_deref()
            .is_some_and(|m| m.anchor().is_some())
        {
            self.overlay_menu = None;
        }
    }

    pub(super) fn clamp_hscroll_after_layout_change(&mut self) {
        let max_x = f32::from(self.hscroll.max_offset().x).max(0.0);
        let cur = -f32::from(self.hscroll.offset().x);
        if cur > max_x {
            self.hscroll.set_offset(point(px(-max_x), px(0.)));
        }
    }

    /// Synchronizes the cached lineage trace once per hover/selection/layout
    /// change instead of walking history inside every visible `render_row`.
    fn sync_cached_trace(&mut self, cx: &App) {
        let enabled = AppState::get(cx).store.git_graph.branch_tracing;
        let target = self
            .hovered_oid
            .clone()
            .or_else(|| self.graph.selected().map(str::to_string));
        self.graph.sync_trace(target.as_deref(), enabled);
    }

    /// Reports this graph's operation outcomes to window `client` once
    /// the graph is gone; `owner` is the pane showing it.
    pub fn with_toast_client(mut self, client: ClientId, owner: AnyWeakEntity) -> Self {
        self.toast_client = Some(client);
        self.owner = Some(owner);
        self
    }

    // ── Loading ───────────────────────────────────────────────────────────

    /// Follows the watch lease of the repository at `root`: reads it once the
    /// lease registered when `reload` (watched before it is read, as a pane's
    /// folder is, so a change while the registration runs is not missed), then
    /// again after every burst of changes.
    fn watch(root: &str, reload: bool, cx: &mut Context<Self>) -> Task<()> {
        let (changed, mut changes) = mpsc::unbounded();
        let viewer = cx.entity_id();
        cx.global_mut::<AppState>()
            .git_graph_views
            .insert(viewer, (root.to_string(), changed));
        lease_cached_repos(cx);
        let lease = AppState::get(cx).git_graph_leases.get(root);
        let landed = lease.filter(|_| reload).map(WatchSlot::landed);
        cx.spawn(async move |this, cx| {
            if let Some(landed) = landed {
                landed.await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    return;
                }
            }
            while changes.next().await.is_some() {
                // The lease evicted the snapshots as it heard the change.
                let seen = change_floor(&mut changes, cx, |_| {}).await;
                let reloaded = this.update(cx, |this, cx| {
                    this.change_floor = Some(seen);
                    this.reload(cx);
                });
                if reloaded.is_err() {
                    break;
                }
            }
        })
    }

    /// Runs blocking `job` on the repository off the UI thread and hands its
    /// result to `land`. The task owns the read: dropped (a newer read takes
    /// its place, the view closes), it never lands.
    fn read<T: Send + 'static>(
        &self,
        job: impl FnOnce(&str) -> T + Send + 'static,
        land: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let root = self.graph.root().to_string();
        let job = cx.background_executor().spawn(async move { job(&root) });
        cx.spawn(async move |this, cx| {
            let value = job.await;
            this.update(cx, |this, cx| {
                land(this, value, cx);
                cx.notify();
            })
            .ok();
        })
    }

    fn load_branch_statuses(&mut self, cx: &mut Context<Self>) {
        self.status_task = Some(self.read(
            model::load_branch_statuses,
            |this, statuses, _| this.graph.apply_branch_statuses(statuses),
            cx,
        ));
    }

    fn load_branch_authors(&mut self, cx: &mut Context<Self>) {
        self.authors_task = Some(self.read(
            model::load_branch_authors,
            |this, authors, _| this.graph.apply_branch_authors(authors),
            cx,
        ));
    }

    /// Reloads history, refs and the working tree; supersedes every load in
    /// flight (and cancels the previous walk and any pending merge-base lookup).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.cancel_merge_base();
        drop(self.load_history(cx));
    }

    /// [`Self::reload`], keeping a merge-base lookup. Resolves once the
    /// history is on screen; the status scan for the uncommitted row follows
    /// it (A:013), and once that landed the complete snapshot goes into
    /// `AppState::git_graph_cache` (#505).
    fn load_history(&mut self, cx: &mut Context<Self>) -> oneshot::Receiver<()> {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.reload_pr_badges(cx);
        self.more_task = None;
        let limit = self.graph.begin_reload();
        let floor = self
            .change_floor
            .take()
            .unwrap_or_else(std::time::Instant::now);
        let root = self.graph.root().to_string();
        let filter = self.graph.filter.clone();
        let state = cx.global_mut::<AppState>();
        state.git_graph_cache.log_loads += 1;
        // Before the read: a change seen while it runs means its snapshot
        // must not be cached.
        let read = state.git_graph_cache.begin_read(&root);
        let (pool, scans) = (state.blocking, state.status_scans.clone());
        let background = cx.background_executor().clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancelled.clone());
        let history = background.spawn({
            let (root, filter) = (root.clone(), filter.clone());
            async move { model::load_history(&root, &filter, limit, &cancelled) }
        });
        let (shown, on_shown) = oneshot::channel();
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let history = history.await;
            let loaded = this.update(cx, |this, cx| this.apply_history(history, cx));
            let _ = shown.send(());
            if !loaded.unwrap_or(false) {
                return;
            }
            let scan = move || model::load_working_shared(&scans, &root, floor);
            let files = pool.spawn(&background, scan).await;
            this.update(cx, |this, cx| {
                let prev_len = this.graph.rows().len();
                this.graph.apply_working(files);
                let new_len = this.graph.rows().len();
                if new_len != prev_len {
                    this.list.splice(0..prev_len, new_len);
                } else if this.graph.selected() == Some(UNCOMMITTED_OID) {
                    this.invalidate_row_height(0);
                }
                if let Some(snapshot) = this.graph.cacheable_snapshot() {
                    let cache = &mut cx.global_mut::<AppState>().git_graph_cache;
                    cache.put(&read, &filter, snapshot);
                    lease_cached_repos(cx);
                }
                cx.emit(GraphEvent::TargetsChanged);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
        on_shown
    }

    /// Shows a reload's history; false when it failed.
    fn apply_history(
        &mut self,
        history: Result<model::Snapshot, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.cancel = None;
        let loaded = history.is_ok();
        let prev_len = self.graph.rows().len();
        self.graph.apply_reload(history, AppState::now_ms());
        self.list.splice(0..prev_len, self.graph.rows().len());
        self.load_branch_statuses(cx);
        self.load_branch_authors(cx);
        if let Some(oid) = self.graph.reload_detail() {
            self.load_detail(oid, cx);
        }
        cx.emit(GraphEvent::TargetsChanged);
        cx.notify();
        loaded
    }

    /// Loads the next page, unless one is loading or there is none. Resolves
    /// once it landed.
    fn load_more(&mut self, cx: &mut Context<Self>) -> Option<oneshot::Receiver<()>> {
        let cursor = self.graph.request_more()?;
        let rows = self.graph.rows().len();
        self.list.splice(rows..rows, 1);
        cx.notify();
        let filter = self.graph.filter.clone();
        let refs = self.graph.refs().cloned().unwrap_or_default();
        let (landed, on_landed) = oneshot::channel();
        self.more_task = Some(self.read(
            move |root| model::load_more(root, &filter, &refs, &cursor, &AtomicBool::new(false)),
            |this, page, cx| {
                let prev_len = this.graph.rows().len();
                let before = this.list.item_count();
                let outcome = this.graph.apply_more(page);
                // From the old end on: the new page, without the "Loading
                // more…" row.
                let from = prev_len.min(before);
                this.list.splice(from..before, this.list_len() - from);
                match outcome {
                    MoreOutcome::Appended => cx.emit(GraphEvent::TargetsChanged),
                    MoreOutcome::ReloadNeeded => {
                        // A jump paging through it stays, to say it failed.
                        if !this.merge_base_busy() {
                            this.cancel_merge_base();
                        }
                        drop(this.load_history(cx));
                    }
                    MoreOutcome::Failed => {}
                }
                let _ = landed.send(());
            },
            cx,
        ));
        Some(on_landed)
    }

    fn load_detail(&mut self, oid: String, cx: &mut Context<Self>) {
        let root = self.graph.root().to_string();
        let commit_files = &mut cx.global_mut::<AppState>().git_commit_files;
        if let Some(files) = commit_files.get(&root, &oid) {
            self.detail_task = None;
            self.show_files(&oid, Ok(files));
            cx.notify();
            return;
        }
        commit_files.loads += 1;
        let job_oid = oid.clone();
        self.detail_task = Some(self.read(
            move |root| model::load_commit_files(root, &job_oid),
            move |this, files, cx| {
                if let Ok(files) = &files {
                    cx.global_mut::<AppState>()
                        .git_commit_files
                        .put(&root, &oid, files.clone());
                }
                this.show_files(&oid, files);
            },
            cx,
        ));
    }

    fn show_files(&mut self, oid: &str, files: Result<Vec<model::ChangedFile>, String>) {
        if self.graph.apply_detail(oid, files) {
            self.invalidate_selected();
            if let Some(row) = self.graph.selected_row() {
                self.reveal_row(row);
            }
        }
    }

    // ── Selection ─────────────────────────────────────────────────────────

    pub fn select(&mut self, oid: &str, cx: &mut Context<Self>) {
        self.cancel_merge_base();
        self.select_without_cancelling_merge_base(oid, cx);
    }

    pub(super) fn select_without_cancelling_merge_base(
        &mut self,
        oid: &str,
        cx: &mut Context<Self>,
    ) {
        self.close_pr_detail();
        self.invalidate_selected();
        if self.graph.select(oid) {
            self.load_detail(oid.to_string(), cx);
        }
        self.invalidate_selected();
        if let Some(row) = self.graph.selected_row() {
            self.reveal_row(row);
        }
        cx.notify();
    }

    /// Click semantics on a commit row: clicking the already-open row closes
    /// its inline detail panel; clicking another row opens it (#221).
    pub fn toggle_select(&mut self, oid: &str, cx: &mut Context<Self>) {
        if self.graph.selected() != Some(oid) || self.graph.detail().is_none() {
            self.select(oid, cx);
            return;
        }
        self.cancel_merge_base();
        self.close_pr_detail();
        self.invalidate_selected();
        self.graph.deselect();
        cx.notify();
    }

    fn after_move(
        &mut self,
        prev_row: Option<usize>,
        moved: Option<(usize, bool)>,
        cx: &mut Context<Self>,
    ) {
        let Some((row, load)) = moved else {
            return;
        };
        self.cancel_merge_base();
        if let Some(prev) = prev_row {
            self.invalidate_row_height(prev);
        }
        if load {
            let oid = self.graph.rows()[row].oid.clone();
            self.load_detail(oid, cx);
        }
        self.invalidate_row_height(row);
        if self.reveal_row(row) {
            self.dismiss_anchored_menu();
        }
        if row + PREFETCH_ROWS >= self.graph.rows().len() && self.graph.has_more() {
            drop(self.load_more(cx));
        }
        cx.notify();
    }

    /// `gitGraph.selectOlderOnLine` / `selectNewerOnLine` (#530).
    pub fn step_on_line(&mut self, direction: LineDirection, cx: &mut Context<Self>) {
        let prev = self.graph.selected_row();
        let moved = self.graph.step_on_line(direction);
        self.after_move(prev, moved, cx);
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            if e.keystroke.key == "escape" {
                self.modal = None;
                self.focus(window, cx);
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if self.overlay_menu.is_some() && e.keystroke.key == "escape" {
            self.overlay_menu = None;
            self.focus(window, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.filter_open && e.keystroke.key == "escape" {
            self.filter_open = false;
            self.merge_picker_open = None;
            self.focus(window, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let m = &e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let prev = self.graph.selected_row();
        let page = 10;
        let moved = match e.keystroke.key.as_str() {
            "down" => self.graph.move_selection(1),
            "up" => self.graph.move_selection(-1),
            "pagedown" => self.graph.move_selection(page),
            "pageup" => self.graph.move_selection(-page),
            "home" => self.graph.move_selection(isize::MIN / 2),
            "end" => self.graph.move_selection(isize::MAX / 2),
            "enter" => {
                // Enter on a commit row selects/opens it without leaking to
                // the retained file list (#1082).
                if let Some(oid) = self
                    .graph
                    .selected()
                    .map(str::to_string)
                    .or_else(|| self.graph.rows().first().map(|r| r.oid.clone()))
                {
                    self.select(&oid, cx);
                }
                cx.stop_propagation();
                return;
            }
            "escape" => {
                if self.graph.detail().is_none() {
                    return;
                }
                self.close_inline_detail(cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.after_move(prev, moved, cx);
        cx.stop_propagation();
    }

    // ── Column & gutter resize (#341, graph-gutter-resize) ────────────────

    fn begin_resize(
        &mut self,
        column: ResizeColumn,
        start_x: f32,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let start_width = match column {
            ResizeColumn::Graph => self.effective_graph_width(cx),
            ResizeColumn::Author => self.effective_author_width(cx),
            ResizeColumn::Date => self.effective_date_width(cx),
        };
        self.resize_drag = Some(ResizeDrag {
            column,
            start_x,
            start_width,
            current_width: start_width,
            scale: if scale > 0.0 { scale } else { 1.0 },
        });
        cx.notify();
    }

    fn update_resize(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.resize_drag else {
            return;
        };
        let raw_delta = x - drag.start_x;
        let delta = if drag.column.inverted() {
            -raw_delta
        } else {
            raw_delta
        };
        drag.current_width = drag
            .column
            .spec()
            .dragged(drag.start_width, delta, drag.scale);
        cx.notify();
    }

    fn commit_resize(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.resize_drag.take() else {
            return;
        };
        self.persist_column_width(drag.column, drag.current_width, cx);
        self.clamp_hscroll_after_layout_change();
        cx.notify();
    }

    fn persist_column_width(&self, column: ResizeColumn, width: f32, cx: &mut App) {
        let clamped = column.spec().clamp(width);
        AppState::update_store(cx, |store| match column {
            ResizeColumn::Graph => store.git_graph.graph_width = Some(clamped),
            ResizeColumn::Author => store.git_graph.author_width = clamped,
            ResizeColumn::Date => store.git_graph.date_width = clamped,
        });
    }

    fn handle_resize_key(
        &mut self,
        column: ResizeColumn,
        e: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = ResizeKey::from_key(e.keystroke.key.as_str()) else {
            return;
        };
        let current = match column {
            ResizeColumn::Graph => self.effective_graph_width(cx),
            ResizeColumn::Author => self.effective_author_width(cx),
            ResizeColumn::Date => self.effective_date_width(cx),
        };
        let effective_key = if column.inverted() {
            match key {
                ResizeKey::Left => ResizeKey::Right,
                ResizeKey::Right => ResizeKey::Left,
                other => other,
            }
        } else {
            key
        };
        let next = column.spec().after_key(current, effective_key);
        self.persist_column_width(column, next, cx);
        self.clamp_hscroll_after_layout_change();
        cx.notify();
        cx.stop_propagation();
    }

    pub(super) fn open_menu_at_point(
        &mut self,
        pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let hit_oid = self
            .painted_rows
            .borrow()
            .iter()
            .find(|r| r.bounds.contains(&pos))
            .map(|r| r.oid.clone());
        let Some(oid) = hit_oid.filter(|o| o != UNCOMMITTED_OID) else {
            return false;
        };
        let Some(commit) = self.graph.rows().iter().find(|r| r.oid == oid).cloned() else {
            return false;
        };
        let chips = group_ref_chips(
            self.graph.decorations(&commit.oid),
            self.graph.head_branch(),
        );
        self.open_commit_menu(commit, chips, MenuScope::Row, pos, false, window, cx);
        true
    }

    // ── Mutations ─────────────────────────────────────────────────────────

    /// Runs `work`, a mutation of the repository at the root it is given, to
    /// its end even when the graph closes meanwhile. Then it toasts what
    /// `work` reports, hands the view its value, reloads the graph and
    /// announces the change, whatever the outcome (a conflicting operation
    /// still mutates the repository).
    fn mutate<T: 'static>(
        &mut self,
        work: impl AsyncFnOnce(&str, &mut AsyncApp) -> (Vec<Toast>, T) + 'static,
        landed: impl FnOnce(&mut Self, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.overlay_menu = None;
        self.cancel_merge_base();
        let root = self.graph.root().to_string();
        let client = self.toast_client;
        cx.spawn(async move |this, cx| {
            let (toasts, value) = work(&root, cx).await;
            cx.update(|cx| {
                cx.global_mut::<AppState>()
                    .git_graph_cache
                    .evict_repo(&root)
            });
            report(&this, client, toasts, cx);
            this.update(cx, |this, cx| {
                landed(this, value);
                cx.emit(GraphEvent::RepoChanged);
                this.reload(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Runs `op` after any earlier one ([`Self::mutate`]).
    pub fn run_op(&mut self, op: GraphOp, cx: &mut Context<Self>) {
        self.run_op_then(op, None, cx);
    }

    /// [`Self::run_op`]; once it succeeded, offers a pull when the upstream
    /// of `offer_pull` is ahead (#377). A pull acts on the current branch, so
    /// only a branch checkout offers one.
    fn run_op_then(&mut self, op: GraphOp, offer_pull: Option<String>, cx: &mut Context<Self>) {
        let turns = self.ops.clone();
        let kind = match op {
            GraphOp::Undo(_) => ToastKind::Info,
            _ => ToastKind::Success,
        };
        let done = (kind, op.success_message());
        self.mutate(
            async move |root, cx| {
                let job_root = root.to_string();
                let job = move || {
                    let receipt = ops::run(&job_root, &op)?;
                    let offer = offer_pull.and_then(|branch| {
                        let behind = ops::behind_upstream(&job_root, &branch)?;
                        (behind > 0).then_some((branch, behind))
                    });
                    Ok((receipt, offer))
                };
                match in_turn(&turns, job, cx).await {
                    Ok((receipt, offer)) => {
                        record_undo(root, receipt, cx);
                        (vec![done], offer)
                    }
                    Err(e) => (vec![(ToastKind::Error, e)], None),
                }
            },
            |this, offer| {
                if let Some((branch, behind)) = offer {
                    this.modal = Some(Modal::PullOffer { branch, behind });
                }
            },
            cx,
        );
    }

    /// F5 (#370, #417, #432, #1590, #528): fetch from every remote as the
    /// cancellable network operation (and sync local branches when
    /// `f5SyncsLocalBranches` is on and the fetch completed), then reload.
    /// Guarded against overlap; failures toast git's message, a cancel toasts
    /// "Git fetch cancelled", and both still reload.
    pub fn refresh_with_fetch(&mut self, cx: &mut Context<Self>) {
        if self.fetching {
            return;
        }
        self.fetching = true;
        cx.emit(GraphEvent::Toast(
            ToastKind::Info,
            "Refreshing graph\u{2026}".into(),
        ));
        let sync_branches = AppState::get(cx).settings.f5_syncs_local_branches;
        self.mutate(
            async move |root, cx| {
                let result = git_network::run_job(root.to_string(), NetJob::Fetch, cx).await;
                // Optional F5 local-branch sync (#432, #1590): fast-forward every
                // free local branch strictly behind its upstream without touching
                // branches checked out/rebased/bisected in any worktree. Skipped
                // after a failed or cancelled fetch.
                let sync = if sync_branches && result.is_ok() {
                    let root = root.to_string();
                    let work = async move { ops::sync_local_branches(&root) };
                    Some(cx.background_executor().spawn(work).await)
                } else {
                    None
                };
                let fetched = || (ToastKind::Success, "Fetched from remotes".to_string());
                let toasts = match (result, sync) {
                    (Ok(_), Some(Ok(sync))) => {
                        let mut toasts = Vec::new();
                        if !sync.diverged.is_empty() {
                            toasts.push((
                                ToastKind::Error,
                                format!("Diverged (not synced): {}", sync.diverged.join(", ")),
                            ));
                        }
                        toasts.push(match sync.fast_forwarded.len() {
                            0 => fetched(),
                            1 => (ToastKind::Success, "Fast-forwarded 1 branch".into()),
                            n => (ToastKind::Success, format!("Fast-forwarded {n} branches")),
                        });
                        toasts
                    }
                    (Ok(_), None) => vec![fetched()],
                    (Err(e), _) if is_cancellation(&e) => {
                        vec![(ToastKind::Info, "Git fetch cancelled".into())]
                    }
                    (Ok(_), Some(Err(e))) | (Err(e), _) => vec![(ToastKind::Error, e)],
                };
                (toasts, ())
            },
            |this, ()| this.fetching = false,
            cx,
        );
    }

    /// "Pull" of the post-checkout offer (#377, #528): a fast-forward pull
    /// of the checked-out branch as the cancellable network operation; its
    /// undo receipt is recorded even when a cancel came too late to stop it.
    fn pull(&mut self, cx: &mut Context<Self>) {
        self.network_mutation(
            "Pull done".into(),
            async |root, cx| git_network::run_job(root.into(), NetJob::Pull, cx).await,
            cx,
        );
    }

    /// "Delete Remote Branch '{remote}/{branch}'" (#371, #528).
    fn delete_remote_branch(&mut self, remote: String, branch: String, cx: &mut Context<Self>) {
        let done = format!("Delete {remote}/{branch} done");
        let job = NetJob::DeleteRemote { remote, branch };
        self.network_mutation(
            done,
            async move |root, cx| git_network::run_job(root.into(), job, cx).await,
            cx,
        );
    }

    /// "Delete + remote" (#371): deletes the local branch (recording its undo
    /// receipt before any push, so a failed push never strands it), then the
    /// branch of the same name on each remote, one cancellable push at a time.
    fn delete_branch_and_remotes(
        &mut self,
        name: String,
        remotes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let turns = self.ops.clone();
        self.network_mutation(
            format!("Delete branch '{name}' done"),
            async move |root, cx| {
                let (job_root, op) = (
                    root.to_string(),
                    GraphOp::DeleteBranch {
                        name: name.clone(),
                        force: false,
                    },
                );
                let receipt = in_turn(&turns, move || ops::run(&job_root, &op), cx).await?;
                record_undo(root, receipt, cx);
                for remote in remotes {
                    let job = NetJob::DeleteRemote {
                        remote,
                        branch: name.clone(),
                    };
                    git_network::run_job(root.into(), job, cx).await?;
                }
                Ok(None)
            },
            cx,
        );
    }

    /// Runs `work`, a network mutation ([`Self::mutate`]), the way the
    /// WebView's `run(label)` does: records its undo receipt, toasts `done`
    /// on success, a cancellation as information and anything else as an
    /// error.
    fn network_mutation(
        &mut self,
        done: String,
        work: impl AsyncFnOnce(&str, &mut AsyncApp) -> Result<Option<GitUndoAction>, String> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.mutate(
            async move |root, cx| {
                let toast = match work(root, cx).await {
                    Ok(receipt) => {
                        record_undo(root, receipt, cx);
                        (ToastKind::Success, done)
                    }
                    Err(e) if is_cancellation(&e) => (ToastKind::Info, e),
                    Err(e) => (ToastKind::Error, e),
                };
                (vec![toast], ())
            },
            |_, ()| {},
            cx,
        );
    }

    /// `gitGraph.undo` (#513): confirm the newest receipt of this repository.
    pub fn request_undo(&mut self, cx: &mut Context<Self>) {
        match AppState::get(cx).git_undo.peek(self.graph.root()).cloned() {
            Some(action) => self.modal = Some(Modal::Undo(action)),
            None => cx.emit(GraphEvent::Toast(
                ToastKind::Info,
                "Nothing to undo in this git graph".into(),
            )),
        }
        cx.notify();
    }

    fn confirm_undo(&mut self, shown: GitUndoAction, cx: &mut Context<Self>) {
        self.modal = None;
        let root = self.graph.root().to_string();
        let taken = cx.global_mut::<AppState>().git_undo.take_if(&root, &shown);
        match taken {
            Some(action) => self.run_op(GraphOp::Undo(action), cx),
            None => cx.emit(GraphEvent::Toast(
                ToastKind::Error,
                "Git undo history changed while confirmation was open".into(),
            )),
        }
        cx.notify();
    }

    /// Runs a palette target (#520) against this graph.
    pub fn run_palette(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        let op = match action {
            PaletteAction::CheckoutBranch(b) | PaletteAction::CheckoutCommit(b) => {
                GraphOp::Checkout(b)
            }
            PaletteAction::MergeBranch(b) => GraphOp::Merge(b),
            PaletteAction::CherryPick(oid) => GraphOp::CherryPick(oid),
            PaletteAction::Rebase(oid) => GraphOp::Rebase(oid),
            PaletteAction::StashApply(s) => GraphOp::StashApply(s),
            PaletteAction::StashPop(s) => GraphOp::StashPop(s),
            PaletteAction::JumpToCommit(oid) => {
                self.select(&oid, cx);
                return;
            }
        };
        self.run_op(op, cx);
    }

    fn open_prompt(&mut self, kind: PromptKind, window: &mut Window, cx: &mut Context<Self>) {
        let (placeholder, value) = match &kind {
            PromptKind::Branch { .. } => ("feature/my-branch", String::new()),
            PromptKind::Tag { .. } => ("v1.2.3", String::new()),
            PromptKind::Rename { old } => ("", old.clone()),
        };
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(placeholder);
            s.set_value(value, window, cx);
            s
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.confirm_prompt(window, cx);
            }
        });
        self.modal = Some(Modal::Prompt {
            kind,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn confirm_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Prompt { kind, input, .. }) = self.modal.take() else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        self.focus(window, cx);
        cx.notify();
        if name.is_empty() {
            return;
        }
        let op = match kind {
            PromptKind::Branch { oid } => GraphOp::CreateBranch { name, oid },
            PromptKind::Tag { oid } => GraphOp::CreateTag { name, oid },
            PromptKind::Rename { old } => {
                if name == old {
                    return;
                }
                GraphOp::RenameBranch { old, new: name }
            }
        };
        self.run_op(op, cx);
    }

    pub(super) fn on_menu(&mut self, cmd: &MenuCmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd.clone() {
            MenuCmd::CreateBranch(oid) => self.open_prompt(PromptKind::Branch { oid }, window, cx),
            MenuCmd::CreateTag(oid) => self.open_prompt(PromptKind::Tag { oid }, window, cx),
            MenuCmd::Rename(old) => self.open_prompt(PromptKind::Rename { old }, window, cx),
            MenuCmd::Checkout { branch, oid } => match branch {
                Some(branch) => {
                    self.run_op_then(GraphOp::Checkout(branch.clone()), Some(branch), cx)
                }
                None => self.run_op(GraphOp::Checkout(oid), cx),
            },
            MenuCmd::CheckoutTracking { remote, branch } => {
                self.run_op(GraphOp::CheckoutTracking { remote, branch }, cx)
            }
            MenuCmd::CherryPick(oid) => self.run_op(GraphOp::CherryPick(oid), cx),
            MenuCmd::Revert(oid) => self.run_op(GraphOp::Revert(oid), cx),
            MenuCmd::Merge(target) => self.run_op(GraphOp::Merge(target), cx),
            MenuCmd::Rebase(oid) => self.run_op(GraphOp::Rebase(oid), cx),
            MenuCmd::StashApply(s) => self.run_op(GraphOp::StashApply(s), cx),
            MenuCmd::StashPop(s) => self.run_op(GraphOp::StashPop(s), cx),
            MenuCmd::Reset { oid, summary } => self.modal = Some(Modal::Reset { oid, summary }),
            MenuCmd::DeleteBranch { name, remotes } => {
                self.modal = Some(Modal::DeleteBranch { name, remotes })
            }
            MenuCmd::DeleteRemoteBranch { remote, branch } => {
                self.delete_remote_branch(remote, branch, cx)
            }
            MenuCmd::DeleteTag(name) => self.modal = Some(Modal::DeleteTag(name)),
            MenuCmd::CreatePr(branch) => self.open_create_pr(branch, window, cx),
            MenuCmd::CopyHash(oid) => {
                copy(&oid, cx);
                cx.emit(GraphEvent::Toast(
                    ToastKind::Info,
                    "Copied commit hash".into(),
                ));
            }
            MenuCmd::CopySubject(s) => {
                copy(&s, cx);
                cx.emit(GraphEvent::Toast(
                    ToastKind::Info,
                    "Copied commit subject".into(),
                ));
            }
        }
        cx.notify();
    }

    // ── Filters ───────────────────────────────────────────────────────────

    /// "Show history for <path>" from the SCM panel (#518): the graph
    /// filtered to `path`, with the filter bar open showing it.
    pub fn show_file_history(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if path.trim().is_empty() {
            return;
        }
        self.graph.filter.file_path = path.to_string();
        self.path_input = None;
        self.filter_open = false;
        self.toggle_filter_bar(window, cx);
        self.reload(cx);
    }

    /// The file path the history is filtered to ("" for all).
    #[cfg(any(test, feature = "test-support"))]
    pub fn file_filter(&self) -> &str {
        &self.graph.filter.file_path
    }

    pub fn toggle_filter_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_open = !self.filter_open;
        if !self.filter_open {
            self.merge_picker_open = None;
        }
        if self.filter_open {
            if self.path_input.is_none() {
                let input = cx.new(|cx| {
                    let mut s = InputState::new(window, cx)
                        .placeholder("Filter commits by file path\u{2026}");
                    s.set_value(self.graph.filter.file_path.clone(), window, cx);
                    s
                });
                let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let value = input.read(cx).value().to_string();
                        if value != this.graph.filter.file_path {
                            this.schedule_path_filter_reload(value, cx);
                        }
                    }
                });
                self.path_input = Some((input, sub));
            }
            if self.branch_search_input.is_none() {
                let input = cx.new(|cx| {
                    let mut s = InputState::new(window, cx).placeholder("Filter branches\u{2026}");
                    s.set_value(self.branch_query.clone(), window, cx);
                    s
                });
                let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        this.branch_query = input.read(cx).value().to_string();
                        cx.notify();
                    }
                });
                self.branch_search_input = Some((input, sub));
            }
        }
        // `autofocus` on `.bf-search` (`GitGraphBranchFilter.svelte:131-140`).
        match self
            .branch_search_input
            .as_ref()
            .filter(|_| self.filter_open)
        {
            Some((input, _)) => input.clone().update(cx, |s, cx| s.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    pub(super) fn all_branch_names(&self) -> Vec<String> {
        self.graph
            .refs()
            .map(|r| r.branch_entries().into_iter().map(|b| b.name).collect())
            .unwrap_or_default()
    }

    /// Changes the branch filter, which is kept per repository.
    pub(super) fn set_filter(
        &mut self,
        f: impl FnOnce(&mut model::GraphFilter),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.graph.filter);
        self.persist_repo_filter(cx);
        self.reload(cx);
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    fn lanes_width(&self, tk: &Tokens, cx: &App) -> Pixels {
        tk.px(self.effective_graph_width(cx) + GRAPH_LANES_EXTRA)
    }

    fn column_widths(&self, cx: &App) -> GraphColumnWidths {
        let prefs = AppState::get(cx).store.git_graph.clone();
        GraphColumnWidths {
            graph: self.effective_graph_width(cx),
            author: prefs.show_author.then(|| self.effective_author_width(cx)),
            date: prefs.show_date.then(|| self.effective_date_width(cx)),
            commit: prefs.show_commit,
            parent: prefs.show_parent,
        }
    }

    fn table_width_px(&self, tk: &Tokens, cx: &App) -> Pixels {
        let min_design = minimum_graph_table_width(&self.column_widths(cx));
        let min_px = f32::from(tk.px(min_design));
        // `.graph-scroller { overflow-y: scroll }` reserves the scrollbar's
        // gutter, so the table (and header) are that much narrower than the
        // pane (`GitGraphView.svelte` `viewportWidth`).
        let gutter = f32::from(tk.px(tk.t.scrollbar().gutter));
        px((self.pane_width - gutter).max(min_px))
    }

    fn render_row(
        &mut self,
        ix: usize,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // `.oid { font-family: var(--font-mono, monospace) }`, and no
        // stylesheet defines `--font-mono`: CSS's generic monospace as
        // WebKit resolves it (PIX-2(c): the theme's family drew a sans
        // fallback where it is not installed).
        let mono = crate::ui::theme::css_monospace(cx);
        let commit = self.graph.rows()[ix].clone();
        let vertex = self
            .graph
            .layout()
            .vertices
            .get(ix)
            .copied()
            .unwrap_or(Vertex { lane: 0, color: 0 });
        let geometry = self.graph.geometry(ix).cloned().unwrap_or_default();
        let selected = self.graph.selected() == Some(commit.oid.as_str());
        // One inline expansion at a time: commit details or a PR dropdown.
        let expanded_oid = self
            .graph
            .detail()
            .map(|d| d.oid.clone())
            .or_else(|| self.pr.detail_oid().map(str::to_string));
        let expanded = expanded_oid.as_deref() == Some(commit.oid.as_str());
        let prev_expanded = ix > 0
            && expanded_oid
                .as_deref()
                .is_some_and(|open| self.graph.rows().get(ix - 1).is_some_and(|p| p.oid == open));
        let synthetic = commit.oid == UNCOMMITTED_OID;
        let chips = group_ref_chips(
            self.graph.decorations(&commit.oid),
            self.graph.head_branch(),
        );
        let prefs = AppState::get(cx).store.git_graph.clone();
        let text_opacity = row_text_opacity(
            &commit,
            self.graph.base_update_merges(),
            prefs.mute_merges,
            prefs.mute_base_update_merges,
        );
        let trace = self.graph.cached_trace();
        let row_dimmed = row_trace_state(ix, trace.as_deref()).is_some_and(RowTraceState::is_dim);
        // `.commit-row[data-trace="dim"] { opacity: 0.2 }` fades the row's
        // text and chips, not the lanes: those are the graph's own underlay in
        // the WebView and keep the lit/dim stroke they were drawn with.
        let row_alpha = if row_dimmed { 0.2 } else { 1.0 };
        let lanes = lanes_canvas(
            ix,
            geometry.clone(),
            vertex,
            synthetic,
            commit.stash.is_some(),
            expanded,
            prev_expanded,
            trace,
            (
                px(pitched_row_height(
                    ix.saturating_sub(1),
                    ROW_HEIGHT,
                    tk.scale,
                )),
                px(pitched_row_height(ix + 1, ROW_HEIGHT, tk.scale)),
            ),
            *tk,
        );
        let oid = commit.oid.clone();
        let hover_oid = commit.oid.clone();
        let hover_bg = tk.c(|t| t.hover);
        let row_id = SharedString::from(format!("graph-row-{}", commit.oid));
        let date = if synthetic {
            String::new()
        } else {
            format_graph_date_locale(
                commit.author_time,
                AppState::now_ms(),
                model::system_date_locale(),
            )
        };
        let has_refs = !synthetic
            && (commit.stash.is_some()
                || !chips.heads.is_empty()
                || !chips.remotes.is_empty()
                || !chips.tags.is_empty());
        let refs_button = has_refs.then(|| {
            let c = commit.clone();
            let ch = chips.clone();
            div()
                .id(SharedString::from(format!("graph-refs-{}", commit.oid)))
                .test_support()
                .flex_none()
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "graph-refs-button-{}",
                            commit.oid
                        )))
                        .test_support()
                        .px(tk.px(4.))
                        .rounded(tk.px(4.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .gtk_tooltip("Show all references")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_references_menu(
                                    c.clone(),
                                    ch.clone(),
                                    ev.position,
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child("\u{b7}\u{b7}\u{b7}"),
                )
        });

        let rendered_chips = self.render_chips(&commit, &chips, commit.stash.as_deref(), tk, cx);
        let painted_rows = self.painted_rows.clone();
        let track_oid = commit.oid.clone();
        let author_w = self.effective_author_width(cx);
        let date_w = self.effective_date_width(cx);
        let lanes_w = self.lanes_width(tk, cx);
        let parent_text = if synthetic {
            String::new()
        } else if commit.parents.is_empty() {
            "\u{2014}".to_string()
        } else {
            commit
                .parents
                .iter()
                .map(|p| p.chars().take(7).collect::<String>())
                .collect::<Vec<_>>()
                .join(" ")
        };

        // `.commit-row.selected` is the accent at 12% (14% on HEAD's row)
        // and `.is-head` at 6%, each over the graph's body (PIX-4(c)).
        let row_bg = match (selected, chips.is_head) {
            (true, head) => Some(tk.c(|t| t.accent).opacity(if head { 0.14 } else { 0.12 })),
            (false, true) => Some(tk.c(|t| t.accent).opacity(0.06)),
            (false, false) => None,
        };

        // A row's metadata columns: right-aligned tertiary text.
        let meta_cell = |name: &str, width: Pixels| {
            div()
                .id(SharedString::from(format!("graph-{name}-{}", commit.oid)))
                .flex_none()
                .w(width)
                .text_right()
                .text_color(tk.c(|t| t.text_tertiary))
                .opacity(text_opacity * row_alpha)
        };
        let commit_row = div()
            .id(row_id)
            .test_support()
            .relative()
            .w_full()
            .flex()
            .items_center()
            .h(px(pitched_row_height(ix, ROW_HEIGHT, tk.scale)))
            .pr(tk.px(14.))
            .gap(tk.px(8.))
            // `.commit-row { font-size: var(--font-size-body) }`
            // (`GitGraphCommitRow.svelte`): 14px, not the 12px of the
            // first port.
            .text_size(tk.text_px(GRAPH_ROW_FONT_PX))
            .when_some(row_bg, |d, c| d.bg(c))
            .when(!selected, |d| d.hover(move |s| s.bg(hover_bg)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered_oid = Some(hover_oid.clone());
                } else if this.hovered_oid.as_deref() == Some(hover_oid.as_str()) {
                    this.hovered_oid = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                    this.dismiss_overlay_menu(cx);
                    this.focus(w, cx);
                    this.toggle_select(&oid, cx);
                }),
            )
            .when(!synthetic, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    Self::menu_opener(&commit, &chips, MenuScope::Row, cx),
                )
            })
            // Record this row's screen bounds for one-click backdrop right-click (#263).
            .child(
                canvas(
                    move |bounds, _, _| {
                        painted_rows.borrow_mut().push(PaintedRow {
                            oid: track_oid.clone(),
                            bounds,
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .id(SharedString::from(format!("graph-lanes-{}", commit.oid)))
                    .test_support()
                    .flex_none()
                    .w(lanes_w)
                    .h_full()
                    .overflow_hidden()
                    .child(lanes),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .when(row_dimmed, |d| d.opacity(row_alpha))
                    // `.message-cell, .message-content { gap: 8px }`.
                    .gap(tk.px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .overflow_hidden()
                            .children(rendered_chips)
                            .child(
                                div()
                                    .id(SharedString::from(format!("graph-summary-{}", commit.oid)))
                                    .test_support()
                                    .gtk_tooltip(commit.summary.clone())
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(tk.c(|t| t.text_primary))
                                    .opacity(text_opacity)
                                    .when(synthetic, |d| {
                                        d.italic().text_color(tk.c(|t| t.text_tertiary))
                                    })
                                    .child(
                                        commit.summary.clone().test_text(commit.summary.clone()),
                                    ),
                            ),
                    )
                    .children(refs_button),
            )
            // `GitAuthorAvatar`'s local fallback (GG3-8): a 20px circle in
            // the author's colour with a white 10px bold initial. It is a
            // flex sibling of the message cell, so at narrow widths it
            // borrows from the message, never the table minimum.
            .when(prefs.show_avatars && !synthetic, |d| {
                let avatar = avatar_fallback(&commit.author_name, &commit.author_email);
                let initial = avatar.initial.clone();
                // The resolved image (ADR 0027) replaces the initials; until
                // it lands, and whenever the lookup fails, the row keeps
                // its deterministic fallback.
                let image = crate::ui::avatars::request(
                    &AvatarKey::new(&commit.author_email, prefs.gravatar_enabled),
                    cx.entity_id(),
                    cx,
                );
                d.child(
                    div()
                        .id(SharedString::from(format!("graph-avatar-{}", commit.oid)))
                        .test_support()
                        .flex_none()
                        .when(row_dimmed, |d| d.opacity(row_alpha))
                        .size(tk.px(20.))
                        .rounded_full()
                        .overflow_hidden()
                        .when(image.is_none(), |d| d.bg(rgb(avatar.color)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(white())
                        .text_size(tk.text_px(10.))
                        .line_height(tk.px(20.))
                        .font_weight(FontWeight::BOLD)
                        .gtk_tooltip(if commit.author_name.is_empty() {
                            commit.author_email.clone()
                        } else {
                            commit.author_name.clone()
                        })
                        .child(match image {
                            Some(image) => img(ImageSource::Render(image))
                                .size(tk.px(20.))
                                .rounded_full()
                                .object_fit(ObjectFit::Cover)
                                .id(SharedString::from(format!(
                                    "graph-avatar-image-{}",
                                    commit.oid
                                )))
                                .test_support()
                                .into_any_element(),
                            None => initial.clone().test_text(initial).into_any_element(),
                        }),
                )
            })
            .when(prefs.show_author && !synthetic, |d| {
                d.child(
                    meta_cell("author", tk.px(author_w))
                        .test_support()
                        .truncate()
                        .child(commit.author_name.clone()),
                )
            })
            .when(prefs.show_date && !synthetic, |d| {
                d.child(
                    meta_cell("date", tk.px(date_w))
                        .test_support()
                        .truncate()
                        // `.date { font-variant-numeric: tabular-nums }`.
                        .font_features(crate::ui::theme::tabular_nums())
                        .child(date.clone().test_text(date)),
                )
            })
            .when(prefs.show_commit && !synthetic, |d| {
                d.child(
                    meta_cell("oid", tk.px(COMMIT_COL_WIDTH))
                        .test_support()
                        .ml(tk.px(8.))
                        .font_family(mono.clone())
                        .child(commit.short_oid.clone()),
                )
            })
            .when(prefs.show_parent && !synthetic, |d| {
                d.child(
                    meta_cell("parent", tk.px(PARENT_COL_WIDTH))
                        .test_support()
                        .ml(tk.px(8.))
                        .truncate()
                        .font_family(mono.clone())
                        .child(parent_text.clone().test_text(parent_text)),
                )
            });

        if !expanded {
            return commit_row.into_any_element();
        }

        // Inline commit detail directly below the expanded commit row (#221),
        // with stretched lane lines in the left gutter honoring #390.
        let inline_detail = match self.render_pr_detail(&commit.oid, tk, cx) {
            Some(pr_detail) => Some(pr_detail),
            None => self.render_inline_detail(&commit, tk, window, cx),
        };
        let stretch_lanes = expanded_lanes_canvas(
            ix,
            geometry,
            self.graph.cached_trace(),
            pitched_row_height(ix, ROW_HEIGHT, tk.scale),
            *tk,
        );
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(commit_row)
            .when_some(inline_detail, |d, detail_el| {
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .items_stretch()
                        .child(
                            div()
                                .flex_none()
                                .w(lanes_w)
                                .overflow_hidden()
                                .child(stretch_lanes),
                        )
                        .child(detail_el),
                )
            })
            .into_any_element()
    }

    /// The right click that opens the commit menu of a row or one of its chips.
    fn menu_opener(
        commit: &GraphCommit,
        chips: &RefChips,
        scope: MenuScope,
        cx: &Context<Self>,
    ) -> MouseDownHandler {
        let (commit, chips) = (commit.clone(), chips.clone());
        Box::new(cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
            this.open_commit_menu(
                commit.clone(),
                chips.clone(),
                scope.clone(),
                ev.position,
                false,
                window,
                cx,
            );
            cx.stop_propagation();
        }))
    }

    fn render_chips(
        &self,
        commit: &GraphCommit,
        chips: &RefChips,
        stash: Option<&str>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let accent = tk.c(|t| t.accent);
        if let Some(s) = stash {
            // `.ref-stash { font-family: var(--font-mono, monospace) }`; no
            // stylesheet defines `--font-mono`, so CSS's generic monospace.
            let mono = crate::ui::theme::css_monospace(cx);
            out.push(
                chip_div(
                    format!("graph-ref-stash-{s}"),
                    s.to_string(),
                    ChipStyle::hue(0x64748b, 0x64748b, false),
                    None,
                    None,
                    Vec::new(),
                    tk,
                )
                .font_family(mono)
                .test_support()
                .into_any_element(),
            );
        }
        if chips.is_head && !chips.heads.iter().any(|h| h.active) {
            out.push(
                chip_div(
                    "graph-ref-head".into(),
                    "HEAD".into(),
                    ChipStyle {
                        fill: accent.opacity(0.2),
                        text: accent,
                        border: accent,
                        dashed: false,
                    },
                    None,
                    None,
                    Vec::new(),
                    tk,
                )
                .test_support()
                .into_any_element(),
            );
        }
        for head in &chips.heads {
            let subs = head
                .remotes
                .iter()
                .map(|remote| {
                    let mut fill: Hsla = rgb(0x3b82f6).into();
                    fill.a = 0.18;
                    let at = format!("{remote}/{}", head.name);
                    div()
                        .id(SharedString::from(format!("graph-ref-sub-{at}")))
                        .test_support()
                        .gtk_tooltip(format!("{at} is at this commit"))
                        .ml(tk.px(4.))
                        .px(tk.px(4.))
                        .rounded(tk.px(6.))
                        .bg(fill)
                        .text_color(rgb(0x3b82f6))
                        .child(remote.clone().test_text(remote.clone()))
                        .into_any_element()
                })
                .collect();
            out.push(
                chip_div(
                    format!("graph-ref-branch-{}", head.name),
                    head.name.clone(),
                    ChipStyle::hue(0x10b981, 0x10b981, false),
                    head.active.then_some(accent),
                    None,
                    subs,
                    tk,
                )
                .test_support()
                .on_mouse_down(
                    MouseButton::Right,
                    Self::menu_opener(commit, chips, MenuScope::Branch(head.name.clone()), cx),
                )
                .into_any_element(),
            );
            if let Some(badge) = self.graph.status_badge(&head.name) {
                out.push(render_status_badge(&head.name, badge, tk));
            }
            out.extend(self.render_pr_badges_for_head(&commit.oid, &head.name, tk, cx));
        }
        for remote in &chips.remotes {
            out.push(
                chip_div(
                    format!("graph-ref-remote-{}", remote.name),
                    remote.name.clone(),
                    ChipStyle::hue(0x3b82f6, 0x3b82f6, true),
                    None,
                    Some(
                        div()
                            .id(SharedString::from(format!(
                                "graph-ref-cloud-{}",
                                remote.name
                            )))
                            .test_support()
                            .mr(tk.px(3.))
                            .mt(tk.px(2.))
                            .child(crate::ui::icons::artwork_image(
                                crate::ui::icons::glyph(
                                    "graph-remote-cloud",
                                    crate::domain::theme::Rgba(0x3b, 0x82, 0xf6, 255),
                                ),
                                (9. * tk.scale).round(),
                            ))
                            .into_any_element(),
                    ),
                    Vec::new(),
                    tk,
                )
                .gtk_tooltip(format!(
                    "Remote-only branch \u{2014} no local branch tracks {}. Right-click to checkout.",
                    remote.name
                ))
                .test_support()
                .on_mouse_down(
                    MouseButton::Right,
                    Self::menu_opener(commit, chips, MenuScope::Remote(remote.clone()), cx),
                )
                .into_any_element(),
            );
            if let Some(badge) = self.graph.status_badge(&remote.name) {
                out.push(render_status_badge(&remote.name, badge, tk));
            }
            out.extend(self.render_pr_badge_for_remote(&commit.oid, &remote.branch, chips, tk, cx));
        }
        for tag in &chips.tags {
            out.push(
                chip_div(
                    format!("graph-ref-tag-{tag}"),
                    tag.clone(),
                    ChipStyle::hue(0xf59e0b, 0xd97706, false),
                    None,
                    None,
                    Vec::new(),
                    tk,
                )
                .test_support()
                .on_mouse_down(
                    MouseButton::Right,
                    Self::menu_opener(commit, chips, MenuScope::Tag(tag.clone()), cx),
                )
                .into_any_element(),
            );
        }
        out
    }

    /// `.col-handle::after { top: 5px; bottom: 5px }` inside the handle's
    /// containing block: the 26px header for the graph handle, the label's
    /// 11px line (`line-height: 1.5`, 16.5px) for the in-cell author and
    /// date handles, so theirs is a 6.5px tick (PIX-4(c)).
    fn render_resize_handle(
        &self,
        id: &'static str,
        column: ResizeColumn,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block = match column {
            ResizeColumn::Graph => 26.,
            _ => 11. * 1.5,
        };
        let active = self.resize_drag.is_some_and(|d| d.column == column);
        let accent = tk.c(|t| t.accent);
        let divider = tk.c(|t| t.divider);
        let scale = tk.scale;
        let handle_focus = self.handle_focus[column.handle_index()].clone();
        div()
            .id(id)
            .test_support()
            .track_focus(&handle_focus)
            .flex_none()
            .w(tk.px(9.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
                    this.handle_focus[column.handle_index()].focus(w, cx);
                    this.begin_resize(column, f32::from(ev.position.x), scale, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                this.handle_resize_key(column, e, cx);
            }))
            .child(
                div()
                    .w(if active { px(2.) } else { px(1.) })
                    .h(px((block - 10.) * tk.scale))
                    .bg(if active { accent } else { divider }),
            )
            .into_any_element()
    }

    /// `GitGraphHeader.svelte`: one 26px row of caption-size semibold
    /// tertiary column labels over a divider, the branch filter icon in the
    /// lanes column, resize handles, and right-click column menu.
    fn render_header(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let detached = detached_head_indicator(self.graph.detached(), self.graph.head_oid());
        let path = self.graph.filter.file_path.trim().to_string();
        let filtered = self.graph.filter != model::GraphFilter::default();
        let branches = self.graph.filter.branches.as_ref().map(|b| b.len());
        let hover_bg = tk.c(|t| t.hover);
        let hover_fg = tk.c(|t| t.text_primary);
        let prefs = AppState::get(cx).store.git_graph.clone();
        let lanes_w = self.lanes_width(tk, cx);
        let author_w = self.effective_author_width(cx);
        let date_w = self.effective_date_width(cx);
        let msg_label = match &self.merge_base {
            MergeBaseState::Found(label) => label.clone(),
            _ if !path.is_empty() => format!("Path: {path}"),
            _ => "Message".to_string(),
        };

        div()
            .id("graph-header")
            .test_support()
            .relative()
            .w_full()
            .flex()
            .items_center()
            .gap(tk.px(8.))
            .pr(tk.px(14.))
            .h(tk.px(26.))
            .flex_none()
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .text_size(tk.text_px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_tertiary))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.open_column_menu(ev.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id("graph-header-lanes")
                    .test_support()
                    .relative()
                    .flex_none()
                    .w(lanes_w)
                    .h_full()
                    .pl(tk.px(6.))
                    .flex()
                    .items_center()
                    .gap(tk.px(4.))
                    .child(
                        div()
                            .id("graph-filter-toggle")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(3.))
                            .h(tk.px(20.))
                            .px(tk.px(4.))
                            .rounded(tk.px(4.))
                            .cursor_pointer()
                            .when(filtered, |d| d.text_color(tk.c(|t| t.accent)))
                            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                            .gtk_tooltip("Filter branches")
                            .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                this.toggle_filter_bar(w, cx)
                            }))
                            .child(
                                gpui_kit::component::Icon::new(
                                    gpui_kit::assets::IconName::GitBranch,
                                )
                                .with_size(tk.px(12.)),
                            )
                            .children(branches.map(|n| {
                                div()
                                    .id("graph-filter-count")
                                    .test_support()
                                    .font_weight(FontWeight::BOLD)
                                    .child(n.to_string().test_text(n.to_string()))
                            })),
                    )
                    .children(detached.map(|(label, title)| {
                        let title: SharedString = title.into();
                        div()
                            .id("graph-detached")
                            .test_support()
                            // `.detached-banner { letter-spacing: 0.04em }` at
                            // `--font-size-caption`.
                            .letter_spacing(tk.tracking(0.04, 11.))
                            .px(tk.px(6.))
                            .rounded(px(4.))
                            .bg(tk.c(|t| t.critical))
                            .text_color(white())
                            .font_weight(FontWeight::BOLD)
                            .gtk_tooltip(title.clone())
                            .child(label.clone().test_text(label))
                    }))
                    .child(div().absolute().top_0().bottom_0().right(tk.px(-3.)).child(
                        self.render_resize_handle("handle-graph", ResizeColumn::Graph, tk, cx),
                    )),
            )
            .child(
                div()
                    .id("graph-header-message")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(msg_label.clone().test_text(msg_label)),
            )
            .when(prefs.show_author, |d| {
                d.child(
                    div()
                        .id("graph-header-author")
                        .test_support()
                        .relative()
                        .flex_none()
                        .w(tk.px(author_w))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(div().absolute().top_0().bottom_0().left(tk.px(-9.)).child(
                            self.render_resize_handle(
                                "handle-author",
                                ResizeColumn::Author,
                                tk,
                                cx,
                            ),
                        ))
                        .child("Author"),
                )
            })
            .when(prefs.show_date, |d| {
                d.child(
                    div()
                        .id("graph-header-date")
                        .test_support()
                        .relative()
                        .flex_none()
                        .w(tk.px(date_w))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(div().absolute().top_0().bottom_0().left(tk.px(-9.)).child(
                            self.render_resize_handle("handle-date", ResizeColumn::Date, tk, cx),
                        ))
                        .child("Date"),
                )
            })
            .when(prefs.show_commit, |d| {
                d.child(
                    div()
                        .id("graph-header-commit")
                        .test_support()
                        .flex_none()
                        .w(tk.px(COMMIT_COL_WIDTH))
                        .ml(tk.px(8.))
                        .text_right()
                        .child("Commit"),
                )
            })
            .when(prefs.show_parent, |d| {
                d.child(
                    div()
                        .id("graph-header-parent")
                        .test_support()
                        .flex_none()
                        .w(tk.px(PARENT_COL_WIDTH))
                        .ml(tk.px(8.))
                        .text_right()
                        .child("Parent"),
                )
            })
            .into_any_element()
    }

    pub(super) fn check_row(
        &self,
        CheckRow {
            id,
            label,
            title,
            checked,
            disabled,
        }: CheckRow,
        tk: &Tokens,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        filter_row(tk)
            .id(SharedString::from(id))
            .test_support()
            .gtk_tooltip(title)
            .when(disabled, |d| d.opacity(0.5))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on(this, cx)))
            })
            .child(crate::ui::markdown::native_checkbox(checked, 12., tk))
            .child(label.clone().test_text(label))
            .into_any_element()
    }

    fn modal_button(
        &self,
        ModalButton {
            id,
            title,
            desc,
            danger,
        }: ModalButton,
        tk: &Tokens,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .test_support()
            .flex()
            .flex_col()
            .px(tk.px(10.))
            .py(tk.px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(if danger {
                tk.c(|t| t.critical)
            } else {
                tk.c(|t| t.divider)
            })
            .hover(|s| s.opacity(0.85))
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| on(this, w, cx)))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(danger, |d| d.text_color(tk.c(|t| t.critical)))
                    .child(title.test_text(title)),
            )
            .children(desc.map(|d| {
                div()
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(d.clone().test_text(d))
            }))
            .into_any_element()
    }

    /// The running network operation of this repository
    /// (`GitGraphBanners.svelte` `.network-operation-banner`, #528): its
    /// progress text and, while it can still be stopped, Cancel.
    fn render_network_banner(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let op = git_network::active(cx).filter(|op| op.repo == self.graph.root())?;
        let banner = op.banner();
        let card = tk.c(|t| t.card.over(t.background));
        let accent = tk.c(|t| t.accent);
        let button = op.shows_cancel().then(|| {
            let caption = op.cancel_caption();
            let cancelling = op.cancelling;
            div()
                .id("graph-network-cancel")
                .test_support()
                .relative()
                .min_w(tk.px(64.))
                .min_h(tk.px(28.))
                .px(tk.px(10.))
                .py(tk.px(3.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(tk.px(4.))
                .border_1()
                .border_color(tk.c(|t| t.divider))
                .bg(card)
                .text_color(tk.c(|t| t.text_primary))
                // A <button>: letter-spacing: normal (UA stylesheet).
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .font_weight(FontWeight::SEMIBOLD)
                .when(cancelling, |d| d.opacity(0.65))
                .when(!cancelling, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.border_color(accent))
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                            git_network::cancel_active(cx);
                        }))
                })
                .child(caption.test_text(caption))
                .into_any_element()
        });
        Some(
            div()
                .id("graph-network-banner")
                .test_support()
                .flex_none()
                .w_full()
                .min_h(tk.px(40.))
                .flex()
                .items_center()
                .justify_center()
                .gap(tk.px(12.))
                .text_size(tk.text_px(11.))
                .text_color(tk.c(|t| t.text_secondary))
                .bg(tk.c(|t| t.accent.mix(t.card.over(t.background), 9.0)))
                .border_b_1()
                .border_color(tk.c(|t| t.accent.mix(t.divider.over(t.background), 32.0)))
                .child(div().child(banner.clone().test_text(banner)))
                .children(button)
                .into_any_element(),
        )
    }

    fn render_modal(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.modal.as_ref()?;
        let cancel = self.modal_button(
            ModalButton {
                id: "graph-modal-cancel",
                title: if matches!(modal, Modal::PullOffer { .. }) {
                    "Not now"
                } else {
                    "Cancel"
                },
                desc: None,
                danger: false,
            },
            tk,
            |this, w, cx| {
                this.modal = None;
                this.focus(w, cx);
                cx.notify();
            },
            cx,
        );
        let (title, body): (String, Vec<AnyElement>) = match modal {
            Modal::Prompt { kind, input, .. } => {
                let (title, ok) = match kind {
                    PromptKind::Branch { .. } => ("New branch name".to_string(), "Create branch"),
                    PromptKind::Tag { .. } => ("New tag name".to_string(), "Create tag"),
                    PromptKind::Rename { old } => (format!("Rename branch '{old}'"), "Rename"),
                };
                (
                    title,
                    vec![
                        // `.prompt-input` (`GitGraphDialogs.svelte:319-333`).
                        TextField::new("graph-prompt-input", Field::GraphPrompt, input)
                            .w_full()
                            .into_any_element(),
                        self.modal_button(
                            ModalButton {
                                id: "graph-modal-ok",
                                title: ok,
                                desc: None,
                                danger: false,
                            },
                            tk,
                            |this, w, cx| this.confirm_prompt(w, cx),
                            cx,
                        ),
                    ],
                )
            }
            Modal::Reset { oid, summary } => {
                let mut body = Vec::new();
                for (id, mode, title, desc) in [
                    (
                        "graph-reset-soft",
                        Reset::Soft,
                        "Soft",
                        "keep changes & index",
                    ),
                    (
                        "graph-reset-mixed",
                        Reset::Mixed,
                        "Mixed",
                        "keep changes, reset index",
                    ),
                    (
                        "graph-reset-hard",
                        Reset::Hard,
                        "Hard",
                        "discard all changes",
                    ),
                ] {
                    let oid = oid.clone();
                    body.push(self.modal_button(
                        ModalButton {
                            id,
                            title,
                            desc: Some(desc.into()),
                            danger: mode == Reset::Hard,
                        },
                        tk,
                        move |this, _, cx| {
                            this.run_op(
                                GraphOp::Reset {
                                    oid: oid.clone(),
                                    mode,
                                },
                                cx,
                            )
                        },
                        cx,
                    ));
                }
                (
                    format!("Reset current branch to \u{201c}{summary}\u{201d}"),
                    body,
                )
            }
            Modal::DeleteBranch { name, remotes } => {
                let (a, b) = (name.clone(), name.clone());
                let mut body = vec![
                    self.modal_button(
                        ModalButton {
                            id: "graph-delete-branch",
                            title: "Delete",
                            desc: Some("refuse if unmerged".into()),
                            danger: false,
                        },
                        tk,
                        move |this, _, cx| {
                            this.run_op(
                                GraphOp::DeleteBranch {
                                    name: a.clone(),
                                    force: false,
                                },
                                cx,
                            )
                        },
                        cx,
                    ),
                    self.modal_button(
                        ModalButton {
                            id: "graph-force-delete-branch",
                            title: "Force delete",
                            desc: Some("even if unmerged".into()),
                            danger: true,
                        },
                        tk,
                        move |this, _, cx| {
                            this.run_op(
                                GraphOp::DeleteBranch {
                                    name: b.clone(),
                                    force: true,
                                },
                                cx,
                            )
                        },
                        cx,
                    ),
                ];
                if !remotes.is_empty() {
                    let (n, r) = (name.clone(), remotes.clone());
                    body.push(self.modal_button(
                        ModalButton {
                            id: "graph-delete-branch-and-remote",
                            title: "Delete + remote",
                            desc: Some(remotes.join(", ")),
                            danger: true,
                        },
                        tk,
                        move |this, _, cx| this.delete_branch_and_remotes(n.clone(), r.clone(), cx),
                        cx,
                    ));
                }
                (format!("Delete branch '{name}'"), body)
            }
            Modal::PullOffer { branch, behind } => {
                let text = pull_offer_text(branch, *behind);
                (
                    text,
                    vec![self.modal_button(
                        ModalButton {
                            id: "graph-pull-confirm",
                            title: "Pull",
                            desc: None,
                            danger: false,
                        },
                        tk,
                        |this, _, cx| this.pull(cx),
                        cx,
                    )],
                )
            }
            Modal::DeleteTag(name) => {
                let n = name.clone();
                let undo = match crate::ui::actions::shortcut(cx, CommandId::GitGraphUndo) {
                    Some(keys) => display_shortcut(&keys),
                    None => "Git Graph: Undo Last Operation".to_string(),
                };
                (
                    format!("Delete tag '{name}'?"),
                    vec![
                        div()
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(format!(
                                "The tag can be restored with {undo} while this session remains open."
                            ))
                            .into_any_element(),
                        self.modal_button(
                            ModalButton {
                                id: "graph-delete-tag",
                                title: "Delete",
                                desc: None,
                                danger: true,
                            },
                            tk,
                            move |this, _, cx| this.run_op(GraphOp::DeleteTag(n.clone()), cx),
                            cx,
                        ),
                    ],
                )
            }
            Modal::Undo(action) => {
                let shown = action.clone();
                (
                    format!("Undo {}?", undo_description(action)),
                    vec![
                        div()
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(
                                "The repository will be checked again before anything changes. \
                                 Undo is refused if refs, HEAD, or the working tree no longer \
                                 match the completed operation.",
                            )
                            .into_any_element(),
                        self.modal_button(
                            ModalButton {
                                id: "graph-undo-confirm",
                                title: "Undo",
                                desc: None,
                                danger: false,
                            },
                            tk,
                            move |this, _, cx| this.confirm_undo(shown.clone(), cx),
                            cx,
                        ),
                    ],
                )
            }
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .pt(tk.px(60.))
                .bg(black().opacity(0.15))
                .occlude()
                .child(
                    crate::ui::modal::paint(
                        div()
                            .id("graph-modal")
                            .test_support()
                            .w(tk.px(360.))
                            .h_auto()
                            .flex()
                            .flex_col()
                            .gap(tk.px(8.))
                            .p(tk.px(14.))
                            .text_size(tk.text_px(12.)),
                        crate::ui::modal::Card::Modal,
                        tk,
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.clone().test_text(title)),
                    )
                    .children(body)
                    .child(cancel),
                )
                .into_any_element(),
        )
    }
}

/// One checkbox row of the filter bar.
pub(super) struct CheckRow {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) title: SharedString,
    pub(super) checked: bool,
    pub(super) disabled: bool,
}

/// One button of a graph modal.
struct ModalButton {
    id: &'static str,
    title: &'static str,
    desc: Option<String>,
    danger: bool,
}

/// A `.ref` chip's colours: `color-mix(hue 15%, transparent)` fill, the
/// hue's 40% outline and the hue (or its darker text shade) as text.
#[derive(Clone, Copy)]
struct ChipStyle {
    fill: Hsla,
    text: Hsla,
    border: Hsla,
    dashed: bool,
}

impl ChipStyle {
    /// `.ref-branch` (#10b981), `.ref-remote` (#3b82f6, dashed),
    /// `.ref-tag` (#f59e0b, text #d97706), `.ref-stash` (#64748b).
    fn hue(hue: u32, text: u32, dashed: bool) -> ChipStyle {
        let c = |a: f32| {
            let mut h: Hsla = rgb(hue).into();
            h.a = a;
            h
        };
        ChipStyle {
            fill: c(0.15),
            text: rgb(text).into(),
            border: c(0.4),
            dashed,
        }
    }
}

/// `.graph-load-more` (`GitGraphView.svelte:714-721,811-819`, #433): the
/// item after the last row while the next page loads, 28px, a 13px spinner
/// and "Loading more…" centred 8px apart in `--text-secondary`. Nothing
/// once the page has landed (the list drops the item on that frame).
fn load_more_row(loading: bool, tk: &Tokens) -> AnyElement {
    if !loading {
        return div().into_any_element();
    }
    let label = "Loading more\u{2026}";
    div()
        .id("git-graph-loading-more")
        .test_support()
        .h(tk.px(28.))
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(tk.px(8.))
        .text_size(tk.text_px(crate::ui::theme::BODY_FONT_SIZE))
        .text_color(tk.c(|t| t.text_secondary))
        .child(crate::ui::spinner::spinner(
            "git-graph-loading-more-spinner",
            crate::ui::spinner::Size::GraphMore,
            tk,
        ))
        .child(label.test_text(label))
        .into_any_element()
}

/// The outlined box shared by a row's ref chips and status badges.
fn pill(id: String, border: Hsla, dashed: bool, tk: &Tokens) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex_none()
        .px(tk.px(6.))
        .py(tk.px(1.))
        .rounded(tk.px(8.))
        .border_1()
        .when(dashed, |d| d.border_dashed())
        .border_color(border)
        .text_size(tk.text_px(11.))
        .line_height(relative(1.5))
}

/// A `.ref` chip. `lead` is drawn before the name (the remote-only cloud);
/// `outline` marks the checked-out branch (`.ref-active { outline: 1px solid
/// var(--accent) }`): a ring flush outside the chip's own border, which
/// keeps its colour. Both are literal 1px lines, as WebKit snaps them to
/// the device grid; absolute insets start inside the border, so the ring's
/// box is a literal -2px (a zoom-scaled inset rounded to 3 at 140% and
/// left a gap that read as a double ring).
fn chip_div(
    id: String,
    text: String,
    style: ChipStyle,
    outline: Option<Hsla>,
    lead: Option<AnyElement>,
    subs: Vec<AnyElement>,
    tk: &Tokens,
) -> Stateful<Div> {
    pill(id, style.border, style.dashed, tk)
        .relative()
        .flex()
        .items_center()
        .bg(style.fill)
        .text_color(style.text)
        .font_weight(FontWeight::SEMIBOLD)
        .children(outline.map(|ring| {
            div()
                .id("graph-ref-active-ring")
                .test_support()
                .absolute()
                .top(px(-2.))
                .bottom(px(-2.))
                .left(px(-2.))
                .right(px(-2.))
                .rounded(tk.px(8.) + px(1.))
                .border_1()
                .border_color(ring)
        }))
        .children(lead)
        .child(text.clone().test_text(text))
        .children(subs)
}

/// Trunk-aware branch-status badge beside its branch chip (#1081).
fn render_status_badge(
    branch_name: &str,
    badge: crate::domain::git_graph::BranchStatusBadge,
    tk: &Tokens,
) -> AnyElement {
    let (fg, border_hue, dashed) = match badge.status {
        BranchStatus::Merged => (rgb(0xa371f7).into(), 0xa371f7, false),
        BranchStatus::SquashMerged => (rgb(0x8957e5).into(), 0x8957e5, true),
        BranchStatus::Stale => (tk.c(|t| t.text_secondary), 0x8b949e, false),
        BranchStatus::Unknown => (tk.c(|t| t.text_secondary), 0x8b949e, false),
    };
    let mut border: Hsla = rgb(border_hue).into();
    border.a = 0.45;
    let title: SharedString = badge.title.into();
    pill(format!("graph-status-{branch_name}"), border, dashed, tk)
        .test_support()
        .text_color(fg)
        .font_weight(FontWeight::MEDIUM)
        .gtk_tooltip(title.clone())
        .child(badge.label.test_text(badge.label))
        .into_any_element()
}

/// A segment's stroke ([`segment_style`]) as a colour and whether it dashes.
fn segment_stroke(
    top_row: usize,
    seg: &Segment,
    lit_edges: Option<&std::collections::HashSet<(usize, usize, usize, usize)>>,
) -> (Hsla, bool) {
    let lit = lit_edges.map(|lit| lit.contains(&(top_row, seg.from_lane, seg.to_lane, seg.color)));
    let style = segment_style(seg, lit);
    let mut c: Hsla = rgb(style.rgb).into();
    c.a = style.alpha;
    (c, style.dashed)
}

/// A lane stroke 2px wide, dashed `4 3` for the uncommitted connector.
fn lane_path(tk: &Tokens, dashed: bool) -> PathBuilder {
    let path = PathBuilder::stroke(tk.px(2.));
    if dashed {
        path.dash_array(&UNCOMMITTED_DASH.map(|d| tk.px(d)))
    } else {
        path
    }
}

/// Paints one row's line halves and its commit dot, clipped to the row so
/// adjacent rows join into continuous lines. Lane changes are cubic curves
/// with vertical tangents at both ends (`branchPath`). Honors #390 when
/// `expanded` or `prev_expanded` is true, and dims non-traced edges to 0.16
/// opacity when `trace` is active.
#[allow(clippy::too_many_arguments)]
fn lanes_canvas(
    row_ix: usize,
    geometry: RowGeometry,
    vertex: Vertex,
    synthetic: bool,
    stash: bool,
    expanded: bool,
    prev_expanded: bool,
    trace: Option<Arc<LineageTrace>>,
    (prev_h, next_h): (Pixels, Pixels),
    tk: Tokens,
) -> impl IntoElement {
    let dot_dimmed = trace.as_deref().is_some_and(|t| !t.rows.contains(&row_ix));
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let lit_edges = trace.as_ref().map(|t| &t.lit_edges);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let h = bounds.size.height;
                let x =
                    |lane: usize| bounds.origin.x + px(lane_centre_x(lane, LANE_WIDTH, tk.scale));
                let mid = bounds.origin.y + h / 2.;
                // Rows at a fractional pitch differ by a pixel, so a line
                // between two dots is one curve over their centres' gap,
                // and each row paints its own half of that same curve.
                let mut draw = |from: Point<Pixels>,
                                to: Point<Pixels>,
                                (color, dashed): (Hsla, bool)| {
                    let mut path = lane_path(&tk, dashed);
                    path.move_to(from);
                    if from.x == to.x {
                        path.line_to(to);
                    } else {
                        let d = (to.y - from.y) * 0.8;
                        path.cubic_bezier_to(to, point(from.x, from.y + d), point(to.x, to.y - d));
                    }
                    if let Ok(p) = path.build() {
                        window.paint_path(p, color);
                    }
                };
                // Distance to the dot above / below: centre to centre, except
                // across an inline expansion (the stretch canvas owns that).
                let above = if prev_expanded { h } else { (h + prev_h) / 2. };
                let below = if expanded { h } else { (h + next_h) / 2. };
                if row_ix > 0 {
                    for s in &geometry.from_above {
                        let color = segment_stroke(row_ix - 1, s, lit_edges);
                        if prev_expanded && s.merge_edge_first && s.from_lane != s.to_lane {
                            // #390: a stretched merge edge already crossed at the
                            // child dot above the expansion, so it enters vertically
                            // in its destination lane.
                            draw(
                                point(x(s.to_lane), mid - above),
                                point(x(s.to_lane), mid),
                                color,
                            );
                        } else {
                            draw(
                                point(x(s.from_lane), mid - above),
                                point(x(s.to_lane), mid),
                                color,
                            );
                        }
                    }
                }
                for s in &geometry.to_below {
                    let color = segment_stroke(row_ix, s, lit_edges);
                    if expanded && !s.merge_edge_first && s.from_lane != s.to_lane {
                        // #221: non-merge stretched edge stays vertical in its
                        // source lane through the expansion, crossing only at
                        // the destination.
                        draw(
                            point(x(s.from_lane), mid),
                            point(x(s.from_lane), mid + below),
                            color,
                        );
                    } else {
                        // Normal segment, or stretched merge edge (#390) which
                        // crosses out of the child dot immediately within the
                        // first row height.
                        draw(
                            point(x(s.from_lane), mid),
                            point(x(s.to_lane), mid + below),
                            color,
                        );
                    }
                }
                let mut color: Hsla = rgb(palette_color(vertex.color)).into();
                if dot_dimmed {
                    color.a = 0.2;
                }
                for mark in vertex_marks(synthetic, stash) {
                    // Unrounded: a 4.5 + 1 ring keeps its half pixel.
                    let r = px(mark.radius * tk.scale);
                    let ring = px(mark.ring * tk.scale);
                    let ink = |c: Option<u32>| -> Hsla {
                        let mut ink: Hsla = c.map_or(color, |c| rgb(c).into());
                        ink.a = color.a;
                        ink
                    };
                    let fill_color = match mark.fill {
                        MarkFill::Line => color,
                        MarkFill::Card => tk.c(|t| t.card),
                        MarkFill::None => transparent_black(),
                    };
                    let dot = Bounds::new(point(x(vertex.lane) - r, mid - r), size(r * 2., r * 2.));
                    window.paint_quad(
                        fill(dot, fill_color)
                            .corner_radii(r)
                            .border_widths(ring)
                            .border_color(ink(mark.stroke)),
                    );
                }
            });
        },
    )
    .size_full()
}

/// Paints stretched lane continuations in the left gutter beside an open
/// inline detail panel, honoring `stretched_edge` (#221, #390).
fn expanded_lanes_canvas(
    row_ix: usize,
    geometry: RowGeometry,
    trace: Option<Arc<LineageTrace>>,
    row_h: f32,
    tk: Tokens,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let lit_edges = trace.as_ref().map(|t| &t.lit_edges);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let extra = f32::from(bounds.size.height);
                let x =
                    |lane: usize| bounds.origin.x + px(lane_centre_x(lane, LANE_WIDTH, tk.scale));
                // Convert row-local coordinates (where row top = 0, expansion
                // top = row_h, expansion bottom = row_h + extra) into canvas
                // coordinates (where expansion top = bounds.origin.y).
                let y = |local_y: f32| bounds.origin.y + px(local_y - row_h);
                let d = px(row_h * 0.8);
                for s in &geometry.to_below {
                    let (color, dashed) = segment_stroke(row_ix, s, lit_edges);
                    let mut path = lane_path(&tk, dashed);
                    match stretched_edge(*s, row_h, extra) {
                        StretchedEdge::Vertical { lane } => {
                            path.move_to(point(x(lane), y(row_h)));
                            path.line_to(point(x(lane), y(row_h + extra)));
                        }
                        StretchedEdge::CrossImmediately {
                            from_lane,
                            to_lane,
                            cross_start_y,
                            cross_end_y,
                            end_y,
                        } => {
                            let p1 = point(x(from_lane), y(cross_start_y));
                            let p2 = point(x(to_lane), y(cross_end_y));
                            path.move_to(p1);
                            path.cubic_bezier_to(p2, point(p1.x, p1.y + d), point(p2.x, p2.y - d));
                            path.line_to(point(x(to_lane), y(end_y)));
                        }
                        StretchedEdge::CrossAtDestination {
                            from_lane,
                            to_lane,
                            start_y,
                            cross_start_y,
                            end_y,
                        } => {
                            let p1 = point(x(from_lane), y(start_y));
                            let p_cross = point(x(from_lane), y(cross_start_y));
                            let p2 = point(x(to_lane), y(end_y));
                            path.move_to(p1);
                            path.line_to(p_cross);
                            path.cubic_bezier_to(
                                p2,
                                point(p_cross.x, p_cross.y + d),
                                point(p2.x, p2.y - d),
                            );
                        }
                        StretchedEdge::Normal { from_lane, to_lane } => {
                            let p1 = point(x(from_lane), y(row_h * 0.5));
                            let p2 = point(x(to_lane), y(row_h * 1.5));
                            path.move_to(p1);
                            path.cubic_bezier_to(p2, point(p1.x, p1.y + d), point(p2.x, p2.y - d));
                        }
                    }
                    if let Ok(p) = path.build() {
                        window.paint_path(p, color);
                    }
                }
            });
        },
    )
    .size_full()
}

impl Render for GitGraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        self.painted_rows.borrow_mut().clear();
        let graph_prefs = &AppState::get(cx).store.git_graph;
        let avatar_prefs = (graph_prefs.show_avatars, graph_prefs.gravatar_enabled);
        if avatar_prefs != self.avatar_prefs {
            // Hidden avatars start no lookups; a consent change asks again
            // under the new key.
            self.avatar_prefs = avatar_prefs;
            crate::ui::avatars::forget(cx.entity_id(), cx);
        }
        if avatar_prefs.0 {
            crate::ui::avatars::begin_frame(cx.entity_id(), cx);
        }
        self.sync_cached_trace(cx);
        // Check scroll-anchored menu dismissal on every render (#1082).
        self.notify_scroll_position(cx);

        let count = self.graph.rows().len();
        let table_w = self.table_width_px(&tk, cx);
        let body: AnyElement = if self.graph.pending() {
            div()
                .id("graph-loading")
                .test_support()
                .p(tk.px(16.))
                .text_color(tk.c(|t| t.text_secondary))
                .child("Loading history\u{2026}")
                .into_any_element()
        } else if let Some(e) = self.graph.load_error().filter(|_| count == 0) {
            let e = e.to_string();
            div()
                .id("graph-error")
                .test_support()
                .p(tk.px(16.))
                .text_color(tk.c(|t| t.critical))
                .child(e.clone().test_text(e))
                .into_any_element()
        } else if count == 0 {
            div()
                .id("graph-empty")
                .test_support()
                .p(tk.px(16.))
                .text_color(tk.c(|t| t.text_secondary))
                .child("No commits")
                .into_any_element()
        } else {
            let tk2 = tk;
            let list_el = list(
                self.list.clone(),
                cx.processor(move |this, ix: usize, window, cx| {
                    if ix >= this.graph.rows().len() {
                        return load_more_row(this.graph.loading_more(), &tk2);
                    }
                    if ix + PREFETCH_ROWS >= this.graph.rows().len() && this.graph.has_more() {
                        // After the list's layout: it adds the "Loading
                        // more…" item, and the list is borrowed while it
                        // lays out.
                        cx.defer_in(window, |this, _, cx| drop(this.load_more(cx)));
                    }
                    this.render_row(ix, &tk2, window, cx)
                }),
            )
            .flex_1()
            .w_full();
            list_el.into_any_element()
        };

        let entity = cx.entity().clone();
        let measure = canvas(
            move |bounds, _, cx| {
                let origin = bounds.origin;
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                entity.update(cx, |this, _| {
                    this.root_origin = origin;
                    if w > 0.0 {
                        this.pane_width = w;
                    }
                    if h > 0.0 {
                        this.pane_height = h;
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        div()
            .id("git-graph")
            .test_support()
            .key_context(GIT_GRAPH)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // No fill of its own: the pane's surface shows through
            // (`.git-graph-view`, PIX-3(d)).
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, a: &GraphMenu, w, cx| this.on_menu(&a.0, w, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.resize_drag.is_some() {
                    this.update_resize(f32::from(ev.position.x), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.resize_drag.is_some() {
                        this.commit_resize(cx);
                    }
                }),
            )
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                this.notify_scroll_position(cx);
            }))
            .child(measure)
            .children(self.render_pr_status(&tk, cx))
            .children(self.render_network_banner(&tk, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        // Horizontal scroll wraps header + rows together so columns
                        // stay pixel-aligned at every zoom and scrollLeft (#1082).
                        div()
                            .id("graph-table-scroll")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_x_scroll()
                            .track_scroll(&self.hscroll)
                            .child(
                                div()
                                    .w(table_w)
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .child(self.render_header(&tk, cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .child(body),
                                    ),
                            ),
                    )
                    .when(count > 0, |d| {
                        d.child(crate::ui::scrollbar::vertical(
                            "graph-vbar",
                            &self.list,
                            &tk,
                        ))
                    })
                    .child(crate::ui::scrollbar::horizontal(
                        "graph-hbar",
                        &self.hscroll,
                        &tk,
                    )),
            )
            .children(self.render_filter_popover(&tk, window, cx))
            .children(self.render_overlay_menu(&tk, cx))
            .children(self.render_modal(&tk, cx))
            .children(self.render_pr_dialog(&tk, cx))
    }
}

/// A repo-relative path as its folder part (with the trailing `/`) and its
/// name: `dir + name == path`, as `splitPathForDisplay` keeps it.
pub(super) fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    }
}

/// `.bf-row` / `.bf-opt` (`GitGraphBranchFilter.svelte`): a branch filter
/// row, body text on the 1.5 line, `padding: 3px 6px`, a 6px gap, the
/// `radius-sm` corners and the subtle hover fill.
pub(super) fn filter_row(tk: &Tokens) -> Div {
    let hover = tk.c(|t| t.hover);
    div()
        .flex()
        .items_center()
        .gap(tk.px(6.))
        .px(tk.px(6.))
        .py(tk.px(3.))
        .rounded(tk.px(crate::ui::modal::RADIUS_SM))
        .text_size(tk.text_px(14.))
        .line_height(tk.px(14. * 1.5))
        .text_color(tk.c(|t| t.text_primary))
        .hover(move |s| s.bg(hover))
}
