//! A pane's Git layer: badge statuses for its folder, the repository watch
//! that refreshes them (and the SCM panel), and the per-pane SCM panel.
//! Badge loads run on the background executor and land through
//! [`GitBadges`]' tickets; a newer load also cancels the older git process.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::*;

use super::{PaneEvent, PaneView};
use crate::domain::git::{presentation, GitStatusCode, Presentation};
use crate::domain::wire::native;
use crate::model::git::{load_badges, scope, GitBadges, PeekBadges, PeekLoad};
use crate::ui::app_state::AppState;
use crate::ui::git_graph::{GitGraphView, GraphEvent};
use crate::ui::pane::ToastKind;
use crate::ui::scm::{ScmEvent, ScmPanel};
use crate::ui::watch_slot::{Landing, WatchSlot};

/// Coalesces a burst of repository changes (a checkout, a build) into one
/// status pass.
const REPO_DEBOUNCE: Duration = Duration::from_millis(300);

/// `git-warm.ts`'s `debounceMs`.
const WARM_DELAY: Duration = Duration::from_millis(250);

/// The pane's read-ahead of the repository it is in (#2291).
struct ReadAhead {
    root: String,
    read: crate::ui::git_graph::Ahead,
    task: Task<()>,
}

#[derive(Default)]
pub(super) struct PaneGit {
    badges: GitBadges,
    /// Open peek folders' statuses, each from its own repository.
    peek: PeekBadges,
    load: Option<Task<()>>,
    cancel: Option<Arc<AtomicBool>>,
    /// The repository entered last, and what its views show first.
    ahead: Option<ReadAhead>,
    /// The watched repository root and its watch.
    repo_watch: Option<(String, WatchSlot)>,
    /// Watches on the repositories open peek folders belong to, other than
    /// the pane's own: a stage or commit there refreshes their statuses.
    peek_watches: std::collections::HashMap<String, WatchSlot>,
    scm: Option<(Entity<ScmPanel>, Subscription)>,
    /// This pane's own Source Control choice (`TabPane.scmPanel`); `None`
    /// follows the `showScmPanel` setting.
    pub(super) scm_choice: Option<bool>,
    /// The commit graph shown in place of the file list.
    graph: Option<(Entity<GitGraphView>, Subscription)>,
    /// The repository of a graph hidden while the Git Commit Graph flag is
    /// off: saved with the pane and shown again with the flag (W-R4).
    hidden_graph: Option<String>,
    /// The graph was replaced or closed without a window at hand: the next
    /// render gives focus back if it went with the old graph.
    refocus: bool,
    /// The repository lookup a toggle started; dropping it cancels it.
    graph_lookup: Option<Task<()>>,
    /// When the repository watch last saw a change the next refresh
    /// answers: the SCM panel's status must come from a scan started since
    /// (`model::status_scan`, A:203). Every refresh consumes it, so one seen
    /// while the panel was hidden cannot weaken a later refresh's floor.
    change_seen: Option<std::time::Instant>,
}

impl PaneGit {
    fn cancel_load(&mut self) {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.load = None;
    }
}

impl Drop for PaneGit {
    fn drop(&mut self) {
        self.cancel_load();
    }
}

impl PaneView {
    fn git_enabled(cx: &App) -> bool {
        AppState::get(cx).settings.show_git_status
    }

    /// `getPaneScmVisible`: the pane's own choice, else `showScmPanel`.
    fn scm_wanted(&self, cx: &App) -> bool {
        self.git
            .scm_choice
            .unwrap_or(AppState::get(cx).settings.show_scm_panel)
    }

    /// Creates the panel a pane should show and has not built yet (a new
    /// pane following `showScmPanel`, or the setting turned on), and drops
    /// one it should no longer show.
    pub(super) fn sync_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Self::git_enabled(cx) && self.scm_wanted(cx) {
            if self.git.scm.is_none() {
                self.open_scm(window, cx); // the panel loads its folder
            }
        } else if !self.scm_wanted(cx) {
            self.git.scm = None;
        }
    }

    /// Reads the commit graph and Source Control ahead of their first
    /// opening, once the pane has stayed in a repository for [`WARM_DELAY`]
    /// (#287); once per repository entered. Leaving it drops the work.
    pub(super) fn read_git_ahead(&mut self, cx: &mut Context<Self>) {
        let root = self.repo_scope().map(|s| s.root.clone());
        if self.git.ahead.as_ref().map(|a| &a.root) == root.as_ref() {
            return;
        }
        self.git.ahead = root.map(|root| {
            let (entered, repo) = (std::time::Instant::now(), root.clone());
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WARM_DELAY).await;
                let read = cx.update(|cx| crate::ui::git_graph::read_ahead(&repo, entered, cx));
                let read = read.await;
                this.update(cx, |this, _| {
                    if let Some(ahead) = &mut this.git.ahead {
                        ahead.read = read;
                    }
                })
                .ok();
            });
            ReadAhead {
                root,
                read: Default::default(),
                task,
            }
        });
    }

    /// Reloads the badges for the pane's folder (and the SCM panel, when
    /// shown). With indicators off, drops everything instead.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let change_seen = self.git.change_seen.take();
        if !Self::git_enabled(cx) {
            self.git.cancel_load();
            self.git.badges.clear();
            self.git.peek.clear();
            self.git.peek_watches.clear();
            self.git.repo_watch = None;
            return;
        }
        for dir in self.git.peek.dirs() {
            self.refresh_peek_git(&dir, cx);
        }
        let dir = self.state.path().to_string();
        self.git.cancel_load();
        let ticket = self.git.badges.request(&dir);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.git.cancel = Some(cancelled.clone());
        let job = cx.background_executor().spawn({
            let dir = dir.clone();
            async move { load_badges(&dir, &cancelled) }
        });
        self.git.load = Some(cx.spawn(async move |this, cx| {
            let Ok(snapshot) = job.await else {
                return; // cancelled by a newer load
            };
            this.update(cx, |this, cx| {
                let root = snapshot.repo_root.clone();
                if this.git.badges.apply(ticket, snapshot) {
                    this.git.cancel = None;
                    this.watch_repo(root, cx);
                    cx.notify();
                }
            })
            .ok();
        }));
        if let Some((panel, _)) = &self.git.scm {
            if self.scm_wanted(cx) {
                let floor = change_seen.unwrap_or_else(std::time::Instant::now);
                panel.update(cx, |p, cx| p.load_since(&dir, floor, cx));
            }
        }
    }

    /// Watches the pane's repository so edits anywhere in it (and staging or
    /// commits from outside) refresh the badges and the SCM panel.
    fn watch_repo(&mut self, root: Option<String>, cx: &mut Context<Self>) {
        let same = match (&self.git.repo_watch, &root) {
            // A refused watch is asked for again.
            (Some((watched, slot)), Some(root)) => watched == root && !slot.refused(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.git.repo_watch = None;
        let Some(root) = root else {
            return;
        };
        // Registered off the UI thread (PV-a2-W1): the root's `stat` and the
        // recursive registration wait on a hung mount.
        let pending = AppState::get(cx).watcher.repo_registration(&native(&root));
        let registration = AppState::spawn_registration(cx, pending);
        let watched_root = root.clone();
        let slot = WatchSlot::new(registration, |reg| {
            cx.spawn(async move |this, cx| {
                let Some((_guard, mut rx)) = reg.watch().await else {
                    return;
                };
                // The root was found by reading the badges, so they are
                // read again now that it is watched.
                if this.update(cx, |this, cx| this.refresh_git(cx)).is_err() {
                    return;
                }
                while rx.next().await.is_some() {
                    // The snapshot cache is invalidated as each change is heard,
                    // not after the debounce (`change_floor`).
                    let seen = crate::ui::git_graph::change_floor(&mut rx, cx, |cx| {
                        cx.update(|cx| {
                            cx.global_mut::<AppState>()
                                .git_graph_cache
                                .evict_repo(&watched_root)
                        })
                    })
                    .await;
                    if this
                        .update(cx, |this, cx| {
                            this.git.change_seen = Some(seen);
                            // What was read ahead is out of date.
                            if let Some(ahead) = &mut this.git.ahead {
                                ahead.read = Default::default();
                                ahead.task = Task::ready(());
                            }
                            this.refresh_git(cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        self.git.repo_watch = Some((root, slot));
    }

    /// The Git status of the listed entry `name_wire` (`None` when clean,
    /// outside a repo or with indicators off, or while the listing on screen
    /// is not the folder the statuses were loaded for).
    pub fn git_status_of(&self, name_wire: &str) -> Option<GitStatusCode> {
        let listing = self.state.listing()?;
        self.git.badges.status(listing.path_wire(), name_wire)
    }

    pub(super) fn git_presentation(&self, name_wire: &str, cx: &App) -> Option<Presentation> {
        if !Self::git_enabled(cx) {
            return None;
        }
        presentation(self.git_status_of(name_wire))
    }

    /// A peeked entry's Git presentation: the status of `name_wire` in the
    /// peek folder `dir` that lists it.
    pub(super) fn peek_git_presentation(
        &self,
        dir: &str,
        name_wire: &str,
        cx: &App,
    ) -> Option<Presentation> {
        if !Self::git_enabled(cx) {
            return None;
        }
        presentation(self.git.peek.status(dir, name_wire))
    }

    /// Loads the statuses of open peek folder `dir` (its listing landed, or
    /// the pane's repository changed). The folder's own repository answers,
    /// so a repository peeked from outside it shows its chips and tints.
    pub(super) fn refresh_peek_git(&mut self, dir: &str, cx: &mut Context<Self>) {
        if !Self::git_enabled(cx) {
            return;
        }
        if let Some(load) = self.git.peek.request(dir) {
            self.run_peek_git(dir.to_string(), load, cx);
        }
    }

    /// Runs one status scan of peek folder `dir`; a close cancels it, and a
    /// request that joined it starts the follow-up once it settles.
    fn run_peek_git(&mut self, dir: String, load: PeekLoad, cx: &mut Context<Self>) {
        let PeekLoad { ticket, cancelled } = load;
        let job = cx.background_executor().spawn({
            let dir = dir.clone();
            async move { load_badges(&dir, &cancelled).ok() }
        });
        cx.spawn(async move |this, cx| {
            let snapshot = job.await;
            this.update(cx, |this, cx| {
                let settled = this.git.peek.settle(&dir, ticket, snapshot);
                if settled.applied {
                    this.watch_peek_repos(cx);
                    cx.notify();
                }
                if let Some(again) = settled.again {
                    this.run_peek_git(dir, again, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Forgets the statuses of peek folders that closed, and the watches
    /// of repositories no open peek belongs to any more.
    pub(super) fn prune_peek_git(&mut self) {
        let state = &self.state;
        self.git.peek.retain(|dir| state.is_open(dir));
        let roots = self.git.peek.roots();
        self.git.peek_watches.retain(|root, _| roots.contains(root));
    }

    /// Keeps a watch on every repository an open peek folder belongs to
    /// (the pane's own repository is watched already): a change there
    /// reloads the open peek folders' statuses, debounced like the pane's.
    fn watch_peek_repos(&mut self, cx: &mut Context<Self>) {
        let own = self.git.repo_watch.as_ref().map(|(root, _)| root.clone());
        let mut roots = self.git.peek.roots();
        roots.retain(|root| Some(root) != own.as_ref());
        let watcher = AppState::get(cx).watcher.clone();
        crate::ui::watch_slot::reconcile(&mut self.git.peek_watches, roots, |root| {
            let registration =
                AppState::spawn_registration(cx, watcher.repo_registration(&native(root)));
            // Each root was found by reading its peeks' badges: they are
            // read again once it is watched.
            let landing = Landing::Changed;
            WatchSlot::listen(
                registration,
                REPO_DEBOUNCE,
                landing,
                cx,
                Self::refresh_peeks_git,
            )
        });
    }

    /// Reloads every open peek folder's statuses.
    fn refresh_peeks_git(&mut self, cx: &mut Context<Self>) {
        for dir in self.git.peek.dirs() {
            self.refresh_peek_git(&dir, cx);
        }
    }

    /// The Git status indicators setting changed.
    pub fn git_setting_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home.is_some() {
            return;
        }
        self.sync_scm(window, cx);
        self.refresh_git(cx);
        cx.notify();
    }

    /// Shows or hides this pane's Source Control panel (`view.toggleScmPanel`
    /// is per pane, #434). Returns whether it is now shown.
    pub fn toggle_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shown = !self.scm_wanted(cx);
        self.git.scm_choice = Some(shown);
        if shown {
            if self.git.scm.is_none() {
                self.open_scm(window, cx);
            }
        } else {
            self.git.scm = None;
        }
        cx.notify();
        shown
    }

    fn open_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.state.path().to_string();
        let relative_dir = self.repo_scope().map(|s| s.relative_dir.clone());
        let ahead = self.git.ahead.as_mut().and_then(|a| a.read.status.take());
        let ahead =
            ahead
                .zip(relative_dir)
                .map(|(summary, relative_dir)| crate::model::git::ScmSnapshot {
                    summary,
                    relative_dir,
                });
        let panel = cx.new(|cx| ScmPanel::new(&dir, ahead, window, cx));
        let sub = cx.subscribe_in(
            &panel,
            window,
            |this: &mut Self, _, ev: &ScmEvent, window, cx| match ev {
                ScmEvent::Toast(kind, msg) => cx.emit(PaneEvent::Toast(*kind, msg.clone())),
                ScmEvent::RepoChanged => this.refresh_badges_only(cx),
                ScmEvent::OpenDiff { root, path, staged } => {
                    cx.emit(PaneEvent::OpenDiff(crate::model::git::DiffTarget {
                        root: root.clone(),
                        path: path.clone(),
                        staged: *staged,
                        commit: None,
                    }))
                }
                ScmEvent::CloseDiff => cx.emit(PaneEvent::CloseDiff),
                ScmEvent::ShowHistory { root, path } => {
                    this.show_file_history(root, path, window, cx)
                }
                ScmEvent::Loaded { root } => cx.emit(PaneEvent::ScmLoaded(root.clone())),
            },
        );
        self.git.scm = Some((panel, sub));
    }

    /// After the panel's own mutation: the panel reloads itself, the badges
    /// follow, and an open commit graph reloads immediately.
    fn refresh_badges_only(&mut self, cx: &mut Context<Self>) {
        let panel = self.git.scm.take();
        self.refresh_git(cx);
        self.git.scm = panel;
        if let Some((graph, _)) = &self.git.graph {
            graph.update(cx, |g, cx| g.reload(cx));
        }
    }

    /// An action from the preview's diff of this pane's panel: the panel
    /// runs it (its mutations are serialized there).
    /// A diff button for `target`; the panel runs it only while it still
    /// shows that diff.
    pub fn scm_diff_action(
        &mut self,
        target: crate::model::git::DiffTarget,
        op: crate::domain::git::DiffOp,
        patch: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.scm_panel(cx) {
            panel.update(cx, |p, cx| p.diff_action(target, op, patch, window, cx));
        }
    }

    /// The preview closed the panel's diff.
    pub fn scm_diff_closed(&mut self, cx: &mut Context<Self>) {
        if let Some((panel, _)) = &self.git.scm {
            panel.update(cx, |p, cx| p.diff_closed(cx));
        }
    }

    /// The SCM panel, when shown (with indicators on, as in the WebView).
    pub fn scm_panel(&self, cx: &App) -> Option<Entity<ScmPanel>> {
        if !(self.scm_wanted(cx) && Self::git_enabled(cx)) {
            return None;
        }
        self.git.scm.as_ref().map(|(p, _)| p.clone())
    }

    /// `git.showGraph` (#272): shows the commit graph of the repository the
    /// pane is browsing in place of its file list, or hides it again.
    /// Outside a repository it toasts instead. Finding the repository reads
    /// the disk, so showing waits for that off the UI thread (A:098).
    pub fn toggle_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.graph.take().is_some() {
            self.focus(window, cx);
            cx.notify();
            return;
        }
        if self.git.graph_lookup.take().is_some() {
            return; // toggled off before the lookup landed
        }
        let path = self.state.path().to_string();
        let lookup = cx.background_executor().spawn({
            let path = path.clone();
            async move { scope(&path) }
        });
        self.git.graph_lookup = Some(cx.spawn_in(window, async move |this, cx| {
            let repo = lookup.await;
            this.update_in(cx, |this, window, cx| {
                this.git.graph_lookup = None;
                if this.state.path() != path || this.git.graph.is_some() {
                    return; // navigated meanwhile
                }
                let Some(repo) = repo else {
                    cx.emit(PaneEvent::Toast(
                        ToastKind::Info,
                        "Not inside a git repository".into(),
                    ));
                    return;
                };
                this.show_graph(&repo.root, cx);
                this.focus(window, cx);
                cx.emit(PaneEvent::GraphTargetsChanged);
                cx.notify();
            })
            .ok();
        }));
    }

    /// `showFileHistoryInPane` (#518): this pane's graph of `root`, opened
    /// if needed, filtered to the repo-relative `path`.
    pub fn show_file_history(
        &mut self,
        root: &str,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if root.is_empty() || path.trim().is_empty() {
            return;
        }
        if self
            .graph()
            .map(|g| g.read(cx).root().to_string())
            .as_deref()
            != Some(root)
        {
            self.git.graph_lookup = None;
            self.show_graph(root, cx);
            cx.emit(PaneEvent::GraphTargetsChanged);
        }
        if let Some(graph) = self.graph() {
            graph.update(cx, |g, cx| g.show_file_history(path, window, cx));
        }
        cx.notify();
    }

    /// Shows `root`'s commit graph in place of the listing, for a pane
    /// rebuilt from a saved tab that showed it (tear-off, transfer, closed
    /// tab, session).
    pub fn restore_graph(&mut self, root: &str, cx: &mut Context<Self>) {
        self.git.graph_lookup = None;
        self.show_graph(root, cx);
        cx.emit(PaneEvent::GraphTargetsChanged);
        cx.notify();
    }

    /// Shows the file list in place of a commit graph.
    pub fn hide_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.graph.is_some() || self.git.graph_lookup.is_some() {
            self.toggle_graph(window, cx);
        }
    }

    fn show_graph(&mut self, root: &str, cx: &mut Context<Self>) {
        let client = self.client;
        let owner = cx.weak_entity().into();
        let ahead = self.git.ahead.as_mut().filter(|a| a.root == root);
        let ahead = ahead.and_then(|a| a.read.graph.take());
        let graph =
            cx.new(|cx| GitGraphView::new(root, ahead, cx).with_toast_client(client, owner));
        let sub = cx.subscribe(&graph, |this: &mut Self, _, ev: &GraphEvent, cx| match ev {
            GraphEvent::Toast(kind, msg) => cx.emit(PaneEvent::Toast(*kind, msg.clone())),
            GraphEvent::RepoChanged => this.refresh_git(cx),
            GraphEvent::TargetsChanged => cx.emit(PaneEvent::GraphTargetsChanged),
            GraphEvent::OpenCommitDiff { root, oid, path } => {
                cx.emit(PaneEvent::OpenDiff(crate::model::git::DiffTarget {
                    root: root.clone(),
                    path: path.clone(),
                    staged: false,
                    commit: Some(oid.clone()),
                }))
            }
        });
        self.git.graph = Some((graph, sub));
    }

    /// The listed folder's repository is `root` (`None`: outside any). An
    /// open graph of another repository follows it there, or closes back to
    /// the listing (`34f6e2730`).
    pub(super) fn follow_graph(&mut self, root: Option<&str>, cx: &mut Context<Self>) {
        let Some(shown) = self.graph().map(|g| g.read(cx).root().to_string()) else {
            return;
        };
        if root == Some(shown.as_str()) {
            return;
        }
        match root {
            Some(root) => self.show_graph(root, cx),
            None => self.git.graph = None,
        }
        self.git.refocus = true;
        cx.emit(PaneEvent::GraphTargetsChanged);
        cx.notify();
    }

    /// After [`Self::follow_graph`]: focus that went with the old graph's
    /// handle comes back to the pane (a focus handle that is not rendered
    /// swallows keys).
    pub(super) fn restore_graph_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.git.refocus) && window.focused(cx).is_none() {
            self.focus(window, cx);
        }
    }

    /// The commit graph, when the pane shows it.
    pub fn graph(&self) -> Option<Entity<GitGraphView>> {
        self.git.graph.as_ref().map(|(g, _)| g.clone())
    }

    /// The repository of the pane's commit graph, shown or hidden by the
    /// flag: what its saved leaf keeps (`persistTab`'s `gitGraph`).
    pub fn saved_graph(&self, cx: &App) -> Option<String> {
        self.graph()
            .map(|g| g.read(cx).root().to_string())
            .or_else(|| self.git.hidden_graph.clone())
    }

    /// Shows the graph of `root` while the flag is on, or keeps it hidden
    /// until the flag comes on.
    pub fn restore_graph_or_hide(&mut self, root: &str, cx: &mut Context<Self>) {
        if AppState::get(cx).settings.enable_git_graph {
            self.restore_graph(root, cx);
        } else {
            self.git.hidden_graph = Some(root.to_string());
        }
    }

    /// The Git Commit Graph flag changed: a shown graph is hidden, keeping
    /// its repository, and a hidden one shown again.
    pub fn graph_flag_changed(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on {
            if let Some(root) = self.git.hidden_graph.take() {
                self.restore_graph(&root, cx);
            }
        } else if let Some(root) = self.saved_graph(cx) {
            self.git.hidden_graph = Some(root);
            if self.git.graph.is_some() {
                self.toggle_graph(window, cx);
            }
        }
    }

    /// `git.fetch`: fetch from every remote of the pane's repository as the
    /// cancellable network operation (#528); the graph runs it when shown,
    /// so it reloads too.
    pub fn git_fetch(&mut self, cx: &mut Context<Self>) {
        if let Some(graph) = self.graph() {
            graph.update(cx, |g, cx| g.refresh_with_fetch(cx));
            return;
        }
        let path = self.state.path().to_string();
        let find = cx
            .background_executor()
            .spawn(async move { scope(&path).map(|repo| repo.root) });
        cx.spawn(async move |this, cx| {
            let Some(root) = find.await else {
                this.update(cx, |_, cx| {
                    cx.emit(PaneEvent::Toast(
                        ToastKind::Info,
                        "Not inside a git repository".into(),
                    ))
                })
                .ok();
                return;
            };
            let result =
                crate::ui::git_network::run_job(root, crate::ui::git_network::NetJob::Fetch, cx)
                    .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(_) => cx.emit(PaneEvent::Toast(
                        ToastKind::Success,
                        "Fetched from remotes".into(),
                    )),
                    Err(e) if crate::domain::git_network::is_cancellation(&e) => cx.emit(
                        PaneEvent::Toast(ToastKind::Info, "Git fetch cancelled".into()),
                    ),
                    Err(e) => cx.emit(PaneEvent::Toast(ToastKind::Error, e)),
                }
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// `git.openIssues`: open the GitHub issues page of the pane's
    /// repository (origin first) through `AppState::url_opener`. Outside a
    /// repository, or without a github.com remote, it toasts and opens
    /// nothing.
    pub fn git_open_issues(&mut self, cx: &mut Context<Self>) {
        let path = self.state.path().to_string();
        let job = cx.background_executor().spawn(async move {
            let repo = scope(&path)?;
            explorer_platform::github_remote::git_issues_url_for_root(&repo.root)
                .map_err(|e| e.to_string())
                .transpose()
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |_, cx| {
                let url = match result {
                    Some(Ok(url)) => url,
                    Some(Err(e)) => {
                        cx.emit(PaneEvent::Toast(ToastKind::Error, e));
                        return;
                    }
                    None => {
                        cx.emit(PaneEvent::Toast(
                            ToastKind::Info,
                            "No GitHub remote found for this folder".into(),
                        ));
                        return;
                    }
                };
                let open = AppState::get(cx).url_opener.clone();
                if let Err(e) = open(&url, cx) {
                    cx.emit(PaneEvent::Toast(ToastKind::Error, e));
                }
            })
            .ok();
        })
        .detach();
    }
}
