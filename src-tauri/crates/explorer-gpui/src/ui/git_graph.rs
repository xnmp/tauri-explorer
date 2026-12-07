//! The commit graph view (`GitGraphView.svelte` and `components/git-graph/`):
//! a virtualized table of commits with lanes, ref chips, author, date and
//! hash; selection with a changed-files detail panel; a branch / path filter
//! bar; the commit context menu with its confirmations; F5 fetch, line
//! stepping and session undo. It replaces the file list in the pane that
//! toggled it (`git.showGraph`).
//!
//! State lives in [`GraphState`] (ticketed loads) and
//! `model::git_graph_ops` (mutations, undo ledger). The view reloads only
//! from the shared repository watch (`DirWatcher::watch_repo`), after its own
//! mutations, and on filter changes; it has no other refresh path.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{display_shortcut, CommandId};
use crate::domain::git_graph::{
    detached_head_indicator, format_graph_date, group_ref_chips, is_branch_shown, palette_color,
    remote_only_branch_names, toggle_all_branches, toggle_branch_in_filter, DateStyle,
    LineDirection, PaletteAction, RefChips, RowGeometry, Vertex, UNCOMMITTED_OID,
};
use crate::domain::wire::{self, native};
use crate::model::git_graph::{self as model, GraphState, MoreOutcome};
use crate::model::git_graph_ops::{self as ops, undo_description, GitUndoAction, GraphOp, Reset};
use crate::model::watch::WatchGuard;
use crate::ui::actions::GIT_GRAPH;
use crate::ui::app_state::AppState;
use crate::ui::pane::ToastKind;
use crate::ui::theme::Tokens;

/// `GRAPH_ROW_HEIGHT` / `GRAPH_LANE_WIDTH` (`git-graph-view.ts`).
pub const ROW_HEIGHT: f32 = 28.0;
pub const LANE_WIDTH: f32 = 14.0;
/// Rows from the end of the loaded history at which the next page loads.
const PREFETCH_ROWS: usize = 60;
/// Coalesces a burst of repository changes into one reload.
const REPO_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
pub enum GraphEvent {
    Toast(ToastKind, String),
    /// The graph changed the repository; badges and the SCM panel follow.
    RepoChanged,
    /// The palette's live Git targets changed (#1236).
    TargetsChanged,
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
    DeleteBranch(String),
    DeleteTag(String),
    StashApply(String),
    StashPop(String),
    CopyHash(String),
    CopySubject(String),
}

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
    DeleteBranch(String),
    DeleteTag(String),
    Undo(GitUndoAction),
}

pub struct GitGraphView {
    graph: GraphState,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    load_task: Option<Task<()>>,
    /// The status scan behind the uncommitted row.
    working_task: Option<Task<()>>,
    cancel: Option<Arc<AtomicBool>>,
    more_task: Option<Task<()>>,
    detail_task: Option<Task<()>>,
    /// Held by the running mutation; the next one waits for it.
    ops: Rc<futures::lock::Mutex<()>>,
    fetching: bool,
    _watch: Option<(WatchGuard, Task<()>)>,
    modal: Option<Modal>,
    filter_open: bool,
    path_input: Option<(Entity<InputState>, Subscription)>,
}

impl EventEmitter<GraphEvent> for GitGraphView {}

impl Focusable for GitGraphView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn copy(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

impl GitGraphView {
    /// A graph of the repository whose work tree is `root` (wire).
    pub fn new(root: &str, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            graph: GraphState::new(root),
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            load_task: None,
            working_task: None,
            cancel: None,
            more_task: None,
            detail_task: None,
            ops: Rc::default(),
            fetching: false,
            _watch: None,
            modal: None,
            filter_open: false,
            path_input: None,
        };
        view.watch(cx);
        view.reload(cx);
        view
    }

    pub fn state(&self) -> &GraphState {
        &self.graph
    }

    pub fn root(&self) -> &str {
        self.graph.root()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// The open prompt's input (tests type into it).
    pub fn prompt_input(&self) -> Option<Entity<InputState>> {
        match &self.modal {
            Some(Modal::Prompt { input, .. }) => Some(input.clone()),
            _ => None,
        }
    }

    pub fn path_filter_input(&self) -> Option<Entity<InputState>> {
        self.path_input.as_ref().map(|(i, _)| i.clone())
    }

    // ── Loading ───────────────────────────────────────────────────────────

    fn watch(&mut self, cx: &mut Context<Self>) {
        let watcher = AppState::get(cx).watcher.clone();
        let Some((guard, mut rx)) = watcher.watch_repo(&native(self.graph.root())) else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                cx.background_executor().timer(REPO_DEBOUNCE).await;
                while rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        });
        self._watch = Some((guard, task));
    }

    /// Reloads history, refs and the working tree; supersedes every load in
    /// flight (and cancels the previous walk).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.more_task = None;
        let (ticket, limit) = self.graph.request_reload();
        let root = self.graph.root().to_string();
        let filter = self.graph.filter.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancelled.clone());
        let job = cx
            .background_executor()
            .spawn(async move { model::load_history(&root, &filter, limit, &cancelled) });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if this.graph.apply_reload(ticket, result, AppState::now_ms()) {
                    this.cancel = None;
                    this.load_working(ticket, cx);
                    if let Some((t, oid)) = this.graph.reload_detail() {
                        this.load_detail(t, oid, cx);
                    }
                    cx.emit(GraphEvent::TargetsChanged);
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// The status scan for the uncommitted row, after the history painted
    /// (A:013). A newer reload drops it.
    fn load_working(&mut self, ticket: u64, cx: &mut Context<Self>) {
        let root = self.graph.root().to_string();
        let job = cx
            .background_executor()
            .spawn(async move { model::load_working(&root) });
        self.working_task = Some(cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |this, cx| {
                if this.graph.apply_working(ticket, files) {
                    cx.emit(GraphEvent::TargetsChanged);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some((ticket, cursor)) = self.graph.request_more() else {
            return;
        };
        let root = self.graph.root().to_string();
        let filter = self.graph.filter.clone();
        let refs = self.graph.refs().cloned().unwrap_or_default();
        let job = cx.background_executor().spawn(async move {
            model::load_more(&root, &filter, &refs, &cursor, &AtomicBool::new(false))
        });
        self.more_task = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                match this.graph.apply_more(ticket, result) {
                    MoreOutcome::Appended => cx.emit(GraphEvent::TargetsChanged),
                    MoreOutcome::ReloadNeeded => this.reload(cx),
                    MoreOutcome::Ignored | MoreOutcome::Failed => {}
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn load_detail(&mut self, ticket: u64, oid: String, cx: &mut Context<Self>) {
        let root = self.graph.root().to_string();
        let job_oid = oid.clone();
        let job = cx
            .background_executor()
            .spawn(async move { model::load_commit_files(&root, &job_oid) });
        self.detail_task = Some(cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |this, cx| {
                if this.graph.apply_detail(ticket, &oid, files) {
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    // ── Selection ─────────────────────────────────────────────────────────

    pub fn select(&mut self, oid: &str, cx: &mut Context<Self>) {
        if let Some(ticket) = self.graph.select(oid) {
            self.load_detail(ticket, oid.to_string(), cx);
        }
        if let Some(row) = self.graph.selected_row() {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn after_move(&mut self, moved: Option<(usize, Option<u64>)>, cx: &mut Context<Self>) {
        let Some((row, ticket)) = moved else {
            return;
        };
        if let Some(ticket) = ticket {
            let oid = self.graph.rows()[row].oid.clone();
            self.load_detail(ticket, oid, cx);
        }
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// `gitGraph.selectOlderOnLine` / `selectNewerOnLine` (#530).
    pub fn step_on_line(&mut self, direction: LineDirection, cx: &mut Context<Self>) {
        let moved = self.graph.step_on_line(direction);
        self.after_move(moved, cx);
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            if e.keystroke.key == "escape" {
                self.modal = None;
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        let m = &e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let page = 10;
        let moved = match e.keystroke.key.as_str() {
            "down" => self.graph.move_selection(1),
            "up" => self.graph.move_selection(-1),
            "pagedown" => self.graph.move_selection(page),
            "pageup" => self.graph.move_selection(-page),
            "home" => self.graph.move_selection(isize::MIN / 2),
            "end" => self.graph.move_selection(isize::MAX / 2),
            "escape" => {
                if self.graph.detail().is_none() {
                    return;
                }
                self.graph.close_detail();
                cx.notify();
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.after_move(moved, cx);
        cx.stop_propagation();
    }

    // ── Mutations ─────────────────────────────────────────────────────────

    /// Runs `op` after any earlier one, toasts the outcome, then reloads the
    /// graph and announces the change (always: a conflicting operation still
    /// mutates the repository).
    pub fn run_op(&mut self, op: GraphOp, cx: &mut Context<Self>) {
        self.modal = None;
        let root = self.graph.root().to_string();
        let ops_lock = self.ops.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _turn = ops_lock.lock().await;
            let job_op = op.clone();
            let job_root = root.clone();
            let result = background
                .spawn(async move { ops::run(&job_root, &job_op, &AtomicBool::new(false)) })
                .await;
            // The repository changed whether or not the graph is still shown,
            // so the receipt goes to the app-wide ledger regardless.
            if let Ok(Some(receipt)) = &result {
                let receipt = receipt.clone();
                cx.update(|cx| cx.global_mut::<AppState>().git_undo.record(&root, receipt));
            }
            this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        let kind = match op {
                            GraphOp::Undo(_) => ToastKind::Info,
                            _ => ToastKind::Success,
                        };
                        cx.emit(GraphEvent::Toast(kind, op.success_message()));
                    }
                    Err(e) => cx.emit(GraphEvent::Toast(ToastKind::Error, e)),
                }
                if op == GraphOp::Fetch {
                    this.fetching = false;
                }
                cx.emit(GraphEvent::RepoChanged);
                this.reload(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// F5 (#370, #417): fetch from every remote, then reload. Guarded
    /// against overlap; failures toast git's message and still reload.
    pub fn refresh_with_fetch(&mut self, cx: &mut Context<Self>) {
        if self.fetching {
            return;
        }
        self.fetching = true;
        cx.emit(GraphEvent::Toast(
            ToastKind::Info,
            "Refreshing graph\u{2026}".into(),
        ));
        self.run_op(GraphOp::Fetch, cx);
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

    fn on_menu(&mut self, cmd: &MenuCmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd.clone() {
            MenuCmd::CreateBranch(oid) => self.open_prompt(PromptKind::Branch { oid }, window, cx),
            MenuCmd::CreateTag(oid) => self.open_prompt(PromptKind::Tag { oid }, window, cx),
            MenuCmd::Rename(old) => self.open_prompt(PromptKind::Rename { old }, window, cx),
            MenuCmd::Checkout { branch, oid } => {
                self.run_op(GraphOp::Checkout(branch.unwrap_or(oid)), cx)
            }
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
            MenuCmd::DeleteBranch(name) => self.modal = Some(Modal::DeleteBranch(name)),
            MenuCmd::DeleteTag(name) => self.modal = Some(Modal::DeleteTag(name)),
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
    pub fn file_filter(&self) -> &str {
        &self.graph.filter.file_path
    }

    pub fn toggle_filter_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_open = !self.filter_open;
        if self.filter_open && self.path_input.is_none() {
            let input = cx.new(|cx| {
                let mut s =
                    InputState::new(window, cx).placeholder("Filter commits by file path\u{2026}");
                s.set_value(self.graph.filter.file_path.clone(), window, cx);
                s
            });
            let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let value = input.read(cx).value().to_string();
                    if value != this.graph.filter.file_path {
                        this.graph.filter.file_path = value;
                        this.reload(cx);
                    }
                }
            });
            self.path_input = Some((input, sub));
        }
        match self.path_input.as_ref().filter(|_| self.filter_open) {
            Some((input, _)) => input.clone().update(cx, |s, cx| s.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    fn all_branch_names(&self) -> Vec<String> {
        self.graph
            .refs()
            .map(|r| r.branch_entries().into_iter().map(|b| b.name).collect())
            .unwrap_or_default()
    }

    fn set_filter(&mut self, f: impl FnOnce(&mut model::GraphFilter), cx: &mut Context<Self>) {
        f(&mut self.graph.filter);
        self.reload(cx);
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    fn lanes_width(&self, tk: &Tokens) -> Pixels {
        tk.px(LANE_WIDTH * self.graph.layout().lane_count.max(1) as f32 + 8.0)
    }

    fn render_row(&self, ix: usize, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let mono = crate::ui::theme::mono_font(cx);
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
        let synthetic = commit.oid == UNCOMMITTED_OID;
        let chips = group_ref_chips(
            self.graph.decorations(&commit.oid),
            self.graph.head_branch(),
        );
        let merge = commit.parents.len() > 1;
        let lanes = lanes_canvas(geometry, vertex, synthetic, commit.stash.is_some(), *tk);
        let oid = commit.oid.clone();
        let menu = (!synthetic).then(|| MenuModel {
            commit: commit.clone(),
            chips: chips.clone(),
            focus: self.focus.clone(),
        });
        let hover = tk.c(|t| t.hover);
        let row_id = SharedString::from(format!("graph-row-{}", commit.oid));
        let summary_color = if merge {
            tk.c(|t| t.text_secondary)
        } else {
            tk.c(|t| t.text_primary)
        };
        let date = if synthetic {
            String::new()
        } else {
            format_graph_date(
                commit.author_time,
                AppState::now_ms(),
                DateStyle::from_env(),
            )
        };
        // `.references-button` ("···", Show all references): on rows with
        // refs, a menu of the row's references and its commit actions.
        let labels = reference_labels(&chips, commit.stash.as_deref());
        let refs_button = (!synthetic && !labels.is_empty())
            .then(|| menu.clone())
            .flatten()
            .map(|model| {
                use gpui_kit::component::button::{Button, ButtonVariants as _};
                use gpui_kit::component::menu::DropdownMenu as _;
                div()
                    .id(SharedString::from(format!("graph-refs-{}", commit.oid)))
                    .test_support()
                    .flex_none()
                    .child(
                        Button::new(SharedString::from(format!(
                            "graph-refs-button-{}",
                            commit.oid
                        )))
                        .ghost()
                        .compact()
                        .label("\u{b7}\u{b7}\u{b7}")
                        .text_color(tk.c(|t| t.text_tertiary))
                        .tooltip("Show all references")
                        .dropdown_menu(move |menu, window, cx| {
                            let mut menu = menu.action_context(model.focus.clone());
                            for label in &labels {
                                menu = menu.label(label.clone());
                            }
                            commit_menu(&model, menu.separator(), window, cx)
                        }),
                    )
            });
        // Rows must span the list: uniform_list sizes items to their
        // content otherwise, and the columns stop lining up with the header.
        let row = div()
            .id(row_id)
            .test_support()
            .w_full()
            .flex()
            .items_center()
            .h(tk.px(ROW_HEIGHT))
            .pr(tk.px(8.))
            .gap(tk.px(8.))
            .text_size(tk.px(12.))
            .when(selected, |d| {
                d.bg(tk.c(|t| t.selection().over(t.background)))
            })
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                    this.focus(w, cx);
                    this.select(&oid, cx);
                }),
            )
            .child(
                div()
                    .flex_none()
                    .w(self.lanes_width(tk))
                    .h_full()
                    .child(lanes),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(tk.px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(tk.px(4.))
                            .overflow_hidden()
                            .children(render_chips(&chips, commit.stash.as_deref(), tk))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(summary_color)
                                    .when(synthetic, |d| d.italic())
                                    .child(
                                        commit.summary.clone().test_text(commit.summary.clone()),
                                    ),
                            ),
                    )
                    .children(refs_button),
            )
            // `.author`, `.date`: right-aligned tertiary text, 120px and
            // 84px; `.oid` monospace tertiary.
            .child(
                div()
                    .flex_none()
                    .w(tk.px(120.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_right()
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(commit.author_name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .w(tk.px(84.))
                    .whitespace_nowrap()
                    .text_right()
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(date.clone().test_text(date)),
            )
            .child(
                div()
                    .flex_none()
                    .w(tk.px(60.))
                    .font_family(mono.clone())
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(if synthetic {
                        String::new()
                    } else {
                        commit.short_oid.clone()
                    }),
            );
        match menu {
            Some(model) => row
                .context_menu(move |menu, window, cx| commit_menu(&model, menu, window, cx))
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// `GitGraphHeader.svelte`: one 26px row of caption-size semibold
    /// tertiary column labels over a divider, the branch filter as an icon
    /// in the lanes column (`.branch-filter-btn`, accent while filtering),
    /// Author and Date right-aligned. The WebView has no title row and no
    /// Filter button; a detached HEAD shows its badge after the icon.
    fn render_header(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let detached = detached_head_indicator(self.graph.detached(), self.graph.head_oid());
        let path = self.graph.filter.file_path.trim().to_string();
        let filtered = self.graph.filter != model::GraphFilter::default();
        let branches = self.graph.filter.branches.as_ref().map(|b| b.len());
        let hover_bg = tk.c(|t| t.hover);
        let hover_fg = tk.c(|t| t.text_primary);
        div()
            .id("graph-header")
            .test_support()
            .relative()
            .flex()
            .items_center()
            .gap(tk.px(8.))
            .pr(tk.px(8.))
            .h(tk.px(26.))
            .flex_none()
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .text_size(tk.px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_tertiary))
            .child(
                div()
                    .flex_none()
                    .w(self.lanes_width(tk))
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
                            .when(filtered, |d| d.text_color(tk.c(|t| t.accent)))
                            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Filter branches")
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                this.toggle_filter_bar(w, cx)
                            }))
                            .child(
                                gpui_kit::component::Icon::new(
                                    gpui_kit::assets::IconName::GitBranch,
                                )
                                .with_size(tk.px(12.)),
                            )
                            .children(
                                branches.map(|n| {
                                    div().font_weight(FontWeight::BOLD).child(n.to_string())
                                }),
                            ),
                    )
                    .children(detached.map(|(label, title)| {
                        let title: SharedString = title.into();
                        div()
                            .id("graph-detached")
                            .test_support()
                            .px(tk.px(6.))
                            .rounded(px(4.))
                            .bg(tk.c(|t| t.critical))
                            .text_color(white())
                            .font_weight(FontWeight::BOLD)
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(title.clone())
                                    .build(w, cx)
                            })
                            .child(label.clone().test_text(label))
                    })),
            )
            .child(
                div()
                    .id("graph-header-message")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child({
                        let label = if path.is_empty() {
                            "Message".to_string()
                        } else {
                            format!("Path: {path}")
                        };
                        label.clone().test_text(label)
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .w(tk.px(120.))
                    .text_right()
                    .child("Author"),
            )
            .child(div().flex_none().w(tk.px(84.)).text_right().child("Date"))
            .child(div().flex_none().w(tk.px(60.)).child("Commit"))
            .into_any_element()
    }

    fn check_row(
        &self,
        CheckRow {
            id,
            label,
            checked,
            disabled,
        }: CheckRow,
        tk: &Tokens,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accent = tk.c(|t| t.accent);
        div()
            .id(SharedString::from(id))
            .test_support()
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .h(tk.px(22.))
            .text_size(tk.px(12.))
            .when(disabled, |d| d.opacity(0.5))
            .when(!disabled, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on(this, cx)))
            })
            .child(
                div()
                    .size(tk.px(12.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(tk.c(|t| t.text_secondary))
                    .when(checked, |d| d.bg(accent)),
            )
            .child(label.clone().test_text(label))
            .into_any_element()
    }

    fn render_filter_bar(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.filter_open {
            return None;
        }
        let refs = self.graph.refs().cloned().unwrap_or_default();
        let entries = refs.branch_entries();
        let remote_only = remote_only_branch_names(&entries);
        let filter = self.graph.filter.clone();
        let mut rows: Vec<AnyElement> = vec![
            self.check_row(
                CheckRow {
                    id: "graph-filter-local".into(),
                    label: "Local branches only".into(),
                    checked: filter.local_only,
                    disabled: false,
                },
                tk,
                |this, cx| this.set_filter(|f| f.local_only = !f.local_only, cx),
                cx,
            ),
            self.check_row(
                CheckRow {
                    id: "graph-filter-hide-remote".into(),
                    label: "Hide remote-only branches".into(),
                    checked: filter.hide_remote_only,
                    disabled: false,
                },
                tk,
                |this, cx| this.set_filter(|f| f.hide_remote_only = !f.hide_remote_only, cx),
                cx,
            ),
            self.check_row(
                CheckRow {
                    id: "graph-filter-all".into(),
                    label: "All branches".into(),
                    checked: filter.branches.is_none(),
                    disabled: false,
                },
                tk,
                |this, cx| {
                    let next = toggle_all_branches(this.graph.filter.branches.as_deref());
                    this.set_filter(|f| f.branches = next, cx)
                },
                cx,
            ),
        ];
        for entry in entries {
            let hidden = filter.hide_remote_only && remote_only.contains(&entry.name);
            let shown = is_branch_shown(&entry.name, filter.branches.as_deref(), hidden);
            let name = entry.name.clone();
            rows.push(self.check_row(
                CheckRow {
                    id: format!("graph-filter-branch-{}", entry.name),
                    label: entry.name.clone(),
                    checked: shown,
                    disabled: hidden,
                },
                tk,
                move |this, cx| {
                    let all = this.all_branch_names();
                    let next =
                        toggle_branch_in_filter(this.graph.filter.branches.as_deref(), &all, &name);
                    this.set_filter(|f| f.branches = next, cx)
                },
                cx,
            ));
        }
        Some(
            div()
                .id("graph-filter-bar")
                .test_support()
                .flex()
                .flex_col()
                .gap(tk.px(4.))
                .p(tk.px(8.))
                .max_h(tk.px(260.))
                .overflow_y_scroll()
                .border_b_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card_secondary))
                .children(
                    self.path_input
                        .as_ref()
                        .map(|(i, _)| Input::new(i).cleanable(true)),
                )
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_detail(&self, tk: &Tokens, mono: SharedString) -> Option<AnyElement> {
        let detail = self.graph.detail()?;
        let commit = self.graph.rows().iter().find(|r| r.oid == detail.oid)?;
        let synthetic = commit.oid == UNCOMMITTED_OID;
        let files: AnyElement = match &detail.files {
            None => div()
                .text_color(tk.c(|t| t.text_secondary))
                .child("Loading changed files\u{2026}")
                .into_any_element(),
            Some(Err(e)) => div()
                .text_color(tk.c(|t| t.critical))
                .child(e.clone())
                .into_any_element(),
            Some(Ok(files)) => div()
                .flex()
                .flex_col()
                .children(files.iter().map(|f| {
                    let text = format!("{} {}", f.status, wire::display(&f.path));
                    // One line (#500): the folder part truncates first, and
                    // the name keeps its width until it alone overflows
                    // (`flex-shrink: 0; max-width: 100%`).
                    let (dir, name) = split_path(&f.path);
                    div()
                        .id(SharedString::from(format!("graph-file-{}", f.path)))
                        .test_support()
                        .flex()
                        .gap(tk.px(8.))
                        .h(tk.px(20.))
                        .min_w_0()
                        .child(
                            div()
                                .flex_none()
                                .w(tk.px(14.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(tk.c(|t| t.accent))
                                .child(f.status.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .font_family(mono.clone())
                                .child(
                                    div()
                                        .flex_shrink(1.)
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(wire::display(dir)),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "graph-file-name-{}",
                                            f.path
                                        )))
                                        .test_support()
                                        .flex_none()
                                        .max_w_full()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(wire::display(name).test_text(text)),
                                ),
                        )
                }))
                .into_any_element(),
        };
        let meta = if synthetic {
            "Working tree".to_string()
        } else {
            format!(
                "{} \u{00b7} {} <{}> \u{00b7} {}",
                commit.oid,
                commit.author_name,
                commit.author_email,
                format_graph_date(
                    commit.author_time,
                    AppState::now_ms(),
                    DateStyle::from_env()
                )
            )
        };
        Some(
            div()
                .id("graph-detail")
                .test_support()
                .flex_none()
                .h(tk.px(200.))
                .flex()
                .flex_col()
                .gap(tk.px(6.))
                .p(tk.px(10.))
                .border_t_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card_secondary))
                .text_size(tk.px(12.))
                .overflow_y_scroll()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(commit.summary.clone()),
                )
                .child(
                    div()
                        .text_size(tk.px(11.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(meta),
                )
                .child(files)
                .into_any_element(),
        )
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
                    .child(title),
            )
            .children(desc.map(|d| {
                div()
                    .text_size(tk.px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(d)
            }))
            .into_any_element()
    }

    fn render_modal(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.modal.as_ref()?;
        let cancel = self.modal_button(
            ModalButton {
                id: "graph-modal-cancel",
                title: "Cancel",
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
                        Input::new(input).into_any_element(),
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
            Modal::DeleteBranch(name) => {
                let (a, b) = (name.clone(), name.clone());
                (
                    format!("Delete branch '{name}'"),
                    vec![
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
                    ],
                )
            }
            Modal::DeleteTag(name) => {
                let n = name.clone();
                // The user's binding for undo, which may be rebound or unbound.
                let undo = match crate::ui::actions::shortcut(cx, CommandId::GitGraphUndo) {
                    Some(keys) => display_shortcut(&keys),
                    None => "Git Graph: Undo Last Operation".to_string(),
                };
                (
                    format!("Delete tag '{name}'?"),
                    vec![
                        div()
                            .text_size(tk.px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(format!(
                                "The tag can be restored with {undo} while this session remains open."
                            ))
                            .into_any_element(),
                        self.modal_button(
                            ModalButton { id: "graph-delete-tag", title: "Delete", desc: None, danger: true },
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
                            .text_size(tk.px(11.))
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
                    div()
                        .id("graph-modal")
                        .test_support()
                        .w(tk.px(360.))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .gap(tk.px(8.))
                        .p(tk.px(14.))
                        .rounded(px(8.))
                        .bg(tk.c(|t| t.acrylic.over(t.background)))
                        .border_1()
                        .border_color(tk.c(|t| t.divider))
                        .shadow_xl()
                        .text_size(tk.px(12.))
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
struct CheckRow {
    id: String,
    label: String,
    checked: bool,
    disabled: bool,
}

/// One button of a graph modal.
struct ModalButton {
    id: &'static str,
    title: &'static str,
    desc: Option<String>,
    danger: bool,
}

/// What the row's context menu is built from.
#[derive(Clone)]
struct MenuModel {
    commit: crate::domain::git_graph::GraphCommit,
    chips: RefChips,
    focus: FocusHandle,
}

fn item(cmd: MenuCmd) -> Box<dyn Action> {
    Box::new(GraphMenu(cmd))
}

/// The commit context menu (`GitGraphCommitMenu.svelte`, row-scoped).
fn commit_menu(
    m: &MenuModel,
    menu: PopupMenu,
    _: &mut Window,
    _: &mut Context<PopupMenu>,
) -> PopupMenu {
    let c = &m.commit;
    let oid = c.oid.clone();
    let menu = menu.action_context(m.focus.clone());
    if let Some(stash) = &c.stash {
        return menu
            .menu(
                format!("Apply Stash {stash}"),
                item(MenuCmd::StashApply(stash.clone())),
            )
            .menu(
                format!("Pop Stash {stash}"),
                item(MenuCmd::StashPop(stash.clone())),
            )
            .separator()
            .menu("Copy Commit Hash", item(MenuCmd::CopyHash(oid)));
    }
    let checkout_branch = m.chips.heads.first().map(|h| h.name.clone());
    let mut menu = menu
        .menu(
            "Create Branch\u{2026}",
            item(MenuCmd::CreateBranch(oid.clone())),
        )
        .menu("Create Tag\u{2026}", item(MenuCmd::CreateTag(oid.clone())))
        .separator();
    for remote in &m.chips.remotes {
        menu = menu.menu(
            format!("Checkout {} (tracking {})", remote.branch, remote.name),
            item(MenuCmd::CheckoutTracking {
                remote: remote.remote.clone(),
                branch: remote.branch.clone(),
            }),
        );
    }
    let checkout_label = match &checkout_branch {
        Some(b) => format!("Checkout {b}"),
        None => "Checkout (detached)".into(),
    };
    menu = menu
        .menu(
            checkout_label,
            item(MenuCmd::Checkout {
                branch: checkout_branch.clone(),
                oid: oid.clone(),
            }),
        )
        .menu("Cherry-pick", item(MenuCmd::CherryPick(oid.clone())))
        .menu("Revert", item(MenuCmd::Revert(oid.clone())))
        .separator()
        .menu(
            "Merge into current branch",
            item(MenuCmd::Merge(
                checkout_branch.unwrap_or_else(|| oid.clone()),
            )),
        )
        .menu(
            "Rebase current branch on this Commit",
            item(MenuCmd::Rebase(oid.clone())),
        )
        .menu(
            "Reset current branch to this Commit\u{2026}",
            item(MenuCmd::Reset {
                oid: oid.clone(),
                summary: c.summary.clone(),
            }),
        );
    for head in &m.chips.heads {
        menu = menu.menu(
            format!("Rename Branch '{}'\u{2026}", head.name),
            item(MenuCmd::Rename(head.name.clone())),
        );
    }
    let deletable: Vec<_> = m.chips.heads.iter().filter(|h| !h.active).collect();
    if !deletable.is_empty() || !m.chips.tags.is_empty() {
        menu = menu.separator();
        for head in deletable {
            menu = menu.menu(
                format!("Delete Branch '{}'\u{2026}", head.name),
                item(MenuCmd::DeleteBranch(head.name.clone())),
            );
        }
        for tag in &m.chips.tags {
            menu = menu.menu(
                format!("Delete Tag '{tag}'\u{2026}"),
                item(MenuCmd::DeleteTag(tag.clone())),
            );
        }
    }
    menu.separator()
        .menu("Copy Commit Hash", item(MenuCmd::CopyHash(oid)))
        .menu(
            "Copy Commit Subject",
            item(MenuCmd::CopySubject(c.summary.clone())),
        )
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

/// `.ref`: an outlined pill, `1px 6px` padding, 8px radius, caption-size
/// semibold text at a 1.5 line height. `outline` is `.ref-active`'s accent
/// ring on the checked-out branch.
fn chip(
    id: String,
    text: String,
    style: ChipStyle,
    outline: Option<Hsla>,
    subs: Vec<AnyElement>,
    tk: &Tokens,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .test_support()
        .flex_none()
        .flex()
        .items_center()
        .px(tk.px(6.))
        .py(tk.px(1.))
        .rounded(tk.px(8.))
        .border_1()
        .when(style.dashed, |d| d.border_dashed())
        .border_color(outline.unwrap_or(style.border))
        .bg(style.fill)
        .text_color(style.text)
        .text_size(tk.px(11.))
        .line_height(relative(1.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.clone().test_text(text))
        .children(subs)
        .into_any_element()
}

fn render_chips(chips: &RefChips, stash: Option<&str>, tk: &Tokens) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let accent = tk.c(|t| t.accent);
    if let Some(s) = stash {
        out.push(chip(
            format!("graph-ref-stash-{s}"),
            s.to_string(),
            ChipStyle::hue(0x64748b, 0x64748b, false),
            None,
            Vec::new(),
            tk,
        ));
    }
    if chips.is_head && !chips.heads.iter().any(|h| h.active) {
        // `.ref-head`: accent at 20% with an accent outline.
        out.push(chip(
            "graph-ref-head".into(),
            "HEAD".into(),
            ChipStyle {
                fill: accent.opacity(0.2),
                text: accent,
                border: accent,
                dashed: false,
            },
            None,
            Vec::new(),
            tk,
        ));
    }
    for head in &chips.heads {
        // `.ref-remote-sub`: each remote at this commit as a small blue
        // pill inside the branch chip.
        let subs = head
            .remotes
            .iter()
            .map(|remote| {
                let mut fill: Hsla = rgb(0x3b82f6).into();
                fill.a = 0.18;
                div()
                    .ml(tk.px(4.))
                    .px(tk.px(4.))
                    .rounded(tk.px(6.))
                    .bg(fill)
                    .text_color(rgb(0x3b82f6))
                    .font_weight(FontWeight::NORMAL)
                    .child(remote.clone().test_text(remote.clone()))
                    .into_any_element()
            })
            .collect();
        out.push(chip(
            format!("graph-ref-branch-{}", head.name),
            head.name.clone(),
            ChipStyle::hue(0x10b981, 0x10b981, false),
            head.active.then_some(accent),
            subs,
            tk,
        ));
    }
    for remote in &chips.remotes {
        out.push(chip(
            format!("graph-ref-remote-{}", remote.name),
            remote.name.clone(),
            ChipStyle::hue(0x3b82f6, 0x3b82f6, true),
            None,
            Vec::new(),
            tk,
        ));
    }
    for tag in &chips.tags {
        out.push(chip(
            format!("graph-ref-tag-{tag}"),
            tag.clone(),
            ChipStyle::hue(0xf59e0b, 0xd97706, false),
            None,
            Vec::new(),
            tk,
        ));
    }
    out
}

/// The "Show all references" list (`GitGraphCommitMenu.svelte`, kind
/// `references`): every ref on the row, each naming what it is.
fn reference_labels(chips: &RefChips, stash: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(s) = stash {
        out.push(format!("Stash: {s}"));
    }
    for head in &chips.heads {
        let remotes = if head.remotes.is_empty() {
            String::new()
        } else {
            format!(
                " ({})",
                head.remotes
                    .iter()
                    .map(|r| format!("{r}/{}", head.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        out.push(format!("Branch: {}{remotes}", head.name));
    }
    for remote in &chips.remotes {
        out.push(format!("Remote: {}", remote.name));
    }
    for tag in &chips.tags {
        out.push(format!("Tag: {tag}"));
    }
    out
}

/// Paints one row's line halves and its commit dot, clipped to the row so
/// adjacent rows join into continuous lines. Lane changes are cubic curves
/// with vertical tangents at both ends (`branchPath`).
fn lanes_canvas(
    geometry: RowGeometry,
    vertex: Vertex,
    synthetic: bool,
    stash: bool,
    tk: Tokens,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let h = bounds.size.height;
                let lane_w = tk.px(LANE_WIDTH);
                let x =
                    |lane: usize| bounds.origin.x + tk.px(4.) + lane_w * lane as f32 + lane_w / 2.;
                let mid = bounds.origin.y + h / 2.;
                let stroke = tk.px(2.);
                let mut draw = |from: Point<Pixels>, to: Point<Pixels>, color: usize| {
                    let mut path = PathBuilder::stroke(stroke);
                    path.move_to(from);
                    if from.x == to.x {
                        path.line_to(to);
                    } else {
                        let d = h * 0.8;
                        path.cubic_bezier_to(to, point(from.x, from.y + d), point(to.x, to.y - d));
                    }
                    if let Ok(p) = path.build() {
                        window.paint_path(p, rgb(palette_color(color)));
                    }
                };
                for s in &geometry.from_above {
                    draw(
                        point(x(s.from_lane), mid - h),
                        point(x(s.to_lane), mid),
                        s.color,
                    );
                }
                for s in &geometry.to_below {
                    draw(
                        point(x(s.from_lane), mid),
                        point(x(s.to_lane), mid + h),
                        s.color,
                    );
                }
                let r = tk.px(4.);
                let dot = Bounds::new(point(x(vertex.lane) - r, mid - r), size(r * 2., r * 2.));
                let color: Hsla = rgb(palette_color(vertex.color)).into();
                let hollow = synthetic || stash;
                let fill_color = if hollow {
                    tk.c(|t| t.background)
                } else {
                    color
                };
                window.paint_quad(
                    fill(dot, fill_color)
                        .corner_radii(if stash { px(1.) } else { r })
                        .border_widths(px(if hollow { 2. } else { 0. }))
                        .border_color(color),
                );
            });
        },
    )
    .size_full()
}

impl Render for GitGraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let _ = window;
        let count = self.graph.rows().len();
        let body: AnyElement = if self.graph.pending() {
            div()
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
            uniform_list(
                "git-graph-rows",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    if range.end + PREFETCH_ROWS >= this.graph.rows().len() && this.graph.has_more()
                    {
                        this.load_more(cx);
                    }
                    range
                        .map(|ix| this.render_row(ix, &tk2, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        div()
            .id("git-graph")
            .test_support()
            .key_context(GIT_GRAPH)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(tk.c(|t| t.background))
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, a: &GraphMenu, w, cx| this.on_menu(&a.0, w, cx)))
            .child(self.render_header(&tk, cx))
            .children(self.render_filter_bar(&tk, cx))
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .children(self.render_detail(&tk, crate::ui::theme::mono_font(cx)))
            .children(self.render_modal(&tk, cx))
    }
}

/// A repo-relative path as its folder part (with the trailing `/`) and its
/// name: `dir + name == path`, as `splitPathForDisplay` keeps it.
fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    }
}
