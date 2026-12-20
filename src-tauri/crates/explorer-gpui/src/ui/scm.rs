//! Source Control panel (`ScmSidebarView.svelte`, `ScmSection.svelte`,
//! `ScmCommitPanel.svelte`): branch line, commit message with Amend, and the
//! Merge / Staged / Changes / Untracked sections of the pane's folder, each
//! with per-row, per-folder and section-wide actions (stage, unstage,
//! discard / remove behind a confirmation, archive, trash, ignore), keyboard
//! row selection, the in-progress banner's Abort / Continue and Initialize
//! Repository. Loads and mutations run off the UI thread; loads are ticketed
//! through [`ScmState`], and mutations run one at a time per panel. Every
//! repository operation is the shared `explorer_platform::git` service's
//! (`model::git`), never a private one.

use std::future::Future;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::button::Unavailable as _;

use crate::domain::dialog::{Span, NORMAL_LINE};
use crate::domain::git::{
    self as git, branch_label, can_commit, commit_request, diff_follow, discard_outcome,
    discard_prompt, folder_actions, item_count, op_abort, op_label, row_actions, section_actions,
    section_paths, split_path, trash_text, DiffFollow, DiffOp, RowAction, Section,
};
use crate::domain::row_window::Rows;
use crate::domain::theme::Rgba;
use crate::domain::wire;
use crate::model::git::{self as model, DiffTarget, ScmState};
use crate::ui::app_state::AppState;
use crate::ui::field::{prompt_placeholder, Prompt};
use crate::ui::frac_rows;
use crate::ui::keyed::{self, Keys};
use crate::ui::pane::{FocusRing, ToastKind};
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;

/// `.commit-message { min-height: 52px; resize: vertical }`.
/// The history button's glyph (`ScmSection.svelte`'s `history`: a clock).
pub const HISTORY_ICON: IconName = IconName::Clock;

pub const MESSAGE_MIN_HEIGHT: f32 = 52.0;
/// `.commit-message { font-size: 13px }`.
const MESSAGE_TEXT: f32 = 13.0;
/// `.commit-message { padding-inline: 10px }` (design px), of which the
/// textarea brings its own `TEXTAREA_PAD_X`, unscaled.
const MESSAGE_PAD_X: f32 = 10.0;
const TEXTAREA_PAD_X: Pixels = px(8.);
/// The box's own vertical padding around the textarea (design px), set so
/// the text's centre falls where the WebView's first line centres (9 + ~8).
const MESSAGE_PAD_Y: f32 = 4.0;

/// One line of the changed-files list: a section's header, a flat row
/// (its section's entries and the row's index) or a tree folder or file.
/// The list is one column of these at WebKit's fractional pitch, built
/// only where the view meets it (`ui::frac_rows`, `PX3-N7`).
enum ScmLine {
    Header {
        section: Section,
        entries: Rc<[git::GitFileEntry]>,
        expanded: bool,
    },
    Flat(Section, Rc<[git::GitFileEntry]>, usize),
    Tree(Section, git::ScmTreeRow),
}

impl ScmLine {
    /// Its Tab stop's id: each line is one (a header's or folder's button,
    /// a `tabindex="0"` row).
    fn stop_id(&self) -> String {
        match self {
            ScmLine::Header { section, .. } => header_id(*section),
            ScmLine::Flat(section, entries, i) => row_id(*section, &entries[*i].path),
            ScmLine::Tree(section, git::ScmTreeRow::Folder { dir, .. }) => folder_id(*section, dir),
            ScmLine::Tree(section, git::ScmTreeRow::File { entry, .. }) => {
                row_id(*section, &entry.path)
            }
        }
    }

    /// Its tree depth: rows of the flat list and headers sit at 0.
    fn depth(&self) -> usize {
        match self {
            ScmLine::Tree(_, git::ScmTreeRow::Folder { depth, .. })
            | ScmLine::Tree(_, git::ScmTreeRow::File { depth, .. }) => *depth,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ScmEvent {
    Toast(ToastKind, String),
    /// The panel changed the repository (stage, unstage, commit);
    /// the pane refreshes its badges.
    RepoChanged,
    /// A row was clicked: show its diff (`openDiff`) in the preview.
    OpenDiff {
        root: String,
        path: String,
        staged: bool,
    },
    /// The diff shown from this panel is gone (its file was discarded, or a
    /// hunk discard emptied it): the preview closes it (`closeDiff`).
    CloseDiff,
    /// "Show history for <path>" (#518): the pane's graph, filtered to it.
    ShowHistory {
        root: String,
        path: String,
    },
    /// A status load landed for repository `root`: a diff shown from it is
    /// checked again (an edit made outside the app shows).
    Loaded {
        root: String,
    },
}

/// The message box's grip being dragged (`resize: vertical`).
struct MessageGrip;

impl Render for MessageGrip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A diff-follow waiting for the status load issued after its operation
/// (`ticket` or newer): what ran, on which file.
struct Follow {
    ticket: u64,
    op: DiffOp,
    path: String,
}

pub struct ScmPanel {
    state: ScmState,
    message: Entity<TextareaState>,
    _message_sub: Subscription,
    filter: Entity<InputState>,
    _filter_sub: Subscription,
    load_task: Option<Task<()>>,
    /// The commit in flight: another Enter meanwhile does nothing (`97e3383cc`).
    commit_task: Option<Task<()>>,
    /// Held by the running mutation; the next one waits for it.
    ops: Rc<futures::lock::Mutex<()>>,
    scroll: ScrollHandle,
    /// The panel's own focus: arrow keys walk the rows while focus is in
    /// the panel but not in its fields.
    focus: FocusHandle,
    /// Its controls' Tab stops by id (`stop`), and those drawn since the
    /// last frame (the rest are dropped).
    stops: std::cell::RefCell<std::collections::HashMap<String, FocusHandle>>,
    drawn: std::cell::RefCell<std::collections::HashSet<String>>,
    /// The stop holding the keyboard at the last frame.
    revealed: Option<String>,
    /// The message box's height once its grip was dragged (design px).
    message_height: Option<f32>,
    /// A grip drag: the pointer's start y and the height then.
    grip_origin: Option<(f32, f32)>,
    follow: Option<Follow>,
}

impl EventEmitter<ScmEvent> for ScmPanel {}

impl Focusable for ScmPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ScmPanel {
    pub fn new(dir: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("Message (Enter to commit, Ctrl+Enter to amend)")
        });
        let sub = cx.subscribe_in(&message, window, |this, _, ev: &InputEvent, window, cx| {
            match ev {
                // Shift+Enter is a newline; Ctrl+Enter amends.
                InputEvent::PressEnter {
                    secondary,
                    shift: false,
                } => this.commit(*secondary, window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let filter_sub = cx.subscribe_in(&filter, window, |this, input, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                this.state.filter = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let mut panel = Self {
            state: ScmState::default(),
            message,
            _message_sub: sub,
            filter,
            _filter_sub: filter_sub,
            load_task: None,
            commit_task: None,
            ops: Rc::default(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            stops: Default::default(),
            drawn: Default::default(),
            revealed: None,
            message_height: None,
            grip_origin: None,
            follow: None,
        };
        panel.load(dir, cx);
        panel
    }

    pub fn state(&self) -> &ScmState {
        &self.state
    }

    /// The commit message box (tests type into it).
    pub fn message_input(&self) -> &Entity<TextareaState> {
        &self.message
    }

    /// The filter field (tests type into it).
    pub fn filter_input(&self) -> &Entity<InputState> {
        &self.filter
    }

    /// `clearFilter`: empties the filter and focuses its input.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.filter.clear();
        self.filter.update(cx, |f, cx| {
            f.set_value("", window, cx);
            f.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    /// Escape in the filter clears it and keeps the full list.
    fn filter_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" && crate::domain::git::scm_filter_active(&self.state.filter)
        {
            cx.stop_propagation();
            self.clear_filter(window, cx);
        }
    }

    /// Up / Down move the row selection over the visible rows and the
    /// keyboard with it, so Enter opens the row (`onRowKeydown`,
    /// `moveSelection`), from anywhere in the panel but its fields: the
    /// message box and the filter keep their keys.
    fn row_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let in_field = self.message.read(cx).focus_handle(cx).is_focused(window)
            || self.filter.read(cx).focus_handle(cx).is_focused(window);
        let key = e.keystroke.key.as_str();
        if in_field || m.control || m.alt || m.platform || m.shift || !matches!(key, "down" | "up")
        {
            return;
        }
        cx.stop_propagation();
        let tree = AppState::get(cx).settings.scm_tree_view;
        if self.state.step_selection(tree, key == "down") {
            // Its row takes the keyboard, and the frame scrolls it in.
            if let Some((section, path)) = self.state.selected().cloned() {
                self.stop(&row_id(section, &path), cx).focus(window, cx);
            }
            cx.notify();
        }
    }

    /// The panel's Tab stop `id`, made on first use.
    fn stop(&self, id: &str, cx: &mut App) -> FocusHandle {
        self.drawn.borrow_mut().insert(id.to_string());
        let mut stops = self.stops.borrow_mut();
        stops
            .entry(id.to_string())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Whether focus is in control `id` (`:focus-within`).
    fn holds_focus(&self, id: &str, window: &Window, cx: &mut App) -> bool {
        self.stop(id, cx).contains_focused(window, cx)
    }

    /// Makes `el` the panel's control `id` (`ui::keyed`), pressed by
    /// `keys` and a pointer click. A click also gives it the keyboard, as a
    /// click focuses the page's button or `tabindex` row, so the arrows
    /// walk the rows from there.
    #[allow(clippy::too_many_arguments)]
    fn control<E: StatefulInteractiveElement + ParentElement>(
        &self,
        el: E,
        id: String,
        keys: Keys,
        press: keyed::Press,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> E {
        let handle = self.stop(&id, cx);
        let focus = handle.clone();
        let el = el.on_click(move |e, w, cx| {
            if crate::ui::pointer_click(e) {
                focus.focus(w, cx)
            }
        });
        let stop = keyed::Stop {
            id: format!("{}-{id}", cx.entity_id()).into(),
            radius: tk.px(4.),
            keys,
            click: true,
        };
        keyed::control_on(el, Some(&handle), stop, press, tk, window, cx)
    }

    /// Loads (or reloads) the summary for the pane's folder `dir`; the
    /// load's ticket.
    pub fn load(&mut self, dir: &str, cx: &mut Context<Self>) -> u64 {
        self.load_since(dir, std::time::Instant::now(), cx)
    }

    /// [`Self::load`] answering a repository change seen at `floor`: the
    /// status comes from a scan started since, which the git graph shares
    /// (A:203).
    pub fn load_since(
        &mut self,
        dir: &str,
        floor: std::time::Instant,
        cx: &mut Context<Self>,
    ) -> u64 {
        let had_diff = self.state.active_diff().is_some();
        let ticket = self.state.request(dir);
        self.diff_dropped(had_diff, cx);
        let dir = dir.to_string();
        let state = AppState::get(cx);
        let scans = state.status_scans.clone();
        let job = state.blocking.spawn(cx.background_executor(), move || {
            model::load_scm_shared(&scans, &dir, floor)
        });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                let had_diff = this.state.active_diff().is_some();
                if this.state.apply(ticket, result) {
                    this.diff_dropped(had_diff, cx);
                    this.run_follow(ticket, cx);
                    if let Some(root) = this.state.repo_root() {
                        cx.emit(ScmEvent::Loaded {
                            root: root.to_string(),
                        });
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
        ticket
    }

    /// The state let go of the open diff (another folder or repository):
    /// the preview's diff closes with it, so no button outlives the panel
    /// it belongs to (review D1; `activatePath` clears `activeDiff`).
    fn diff_dropped(&mut self, had_diff: bool, cx: &mut Context<Self>) {
        if had_diff && self.state.active_diff().is_none() {
            self.follow = None;
            cx.emit(ScmEvent::CloseDiff);
        }
    }

    /// Whether the panel still shows `target`'s diff: the same repository
    /// and the same file and side (`preview-diff-actions.ts` acts only on
    /// `scm.activeDiff`).
    fn shows(&self, target: &DiffTarget) -> bool {
        target.commit.is_none()
            && self.state.repo_root() == Some(target.root.as_str())
            && self
                .state
                .active_diff()
                .is_some_and(|(path, staged)| *path == target.path && *staged == target.staged)
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) -> u64 {
        let dir = self.state.dir().to_string();
        self.load(&dir, cx)
    }

    /// A row was clicked or Enter pressed on it: it is selected and the
    /// preview shows its diff, staged for a Staged row.
    fn open_row_diff(&mut self, section: Section, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.state.repo_root().map(str::to_string) else {
            return;
        };
        let staged = section == Section::Staged;
        self.state.set_active_diff(section, &path, staged);
        cx.emit(ScmEvent::OpenDiff { root, path, staged });
        cx.notify();
    }

    /// The preview closed this panel's diff (an explorer selection, its
    /// Close button): the row loses its active-diff fill.
    pub fn diff_closed(&mut self, cx: &mut Context<Self>) {
        if self.state.active_diff().is_some() {
            self.state.clear_active_diff();
            cx.notify();
        }
    }

    /// A status load newer than an operation's landed: the open diff
    /// follows its file (`createPreviewDiffActions`), while it still shows
    /// that file.
    fn run_follow(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if !self.follow.as_ref().is_some_and(|f| ticket >= f.ticket) {
            return;
        }
        let Some(Follow { op, path, .. }) = self.follow.take() else {
            return;
        };
        if !self.state.active_diff().is_some_and(|(p, _)| *p == path) {
            return;
        }
        let Some(summary) = self.state.summary().cloned() else {
            return;
        };
        match diff_follow(op, &path, &summary) {
            DiffFollow::Stay => {}
            DiffFollow::Open(staged) => {
                let section = if staged {
                    Section::Staged
                } else if summary.untracked.iter().any(|e| e.path == path) {
                    Section::Untracked
                } else {
                    Section::Changes
                };
                self.open_row_diff(section, path, cx);
            }
            DiffFollow::Close => {
                self.state.clear_active_diff();
                cx.emit(ScmEvent::CloseDiff);
            }
        }
    }

    /// Runs `action` on repo-relative `paths` (a folder's Ignore: its
    /// directory). Discard and Remove ask first.
    pub fn act(
        &mut self,
        action: RowAction,
        section: Section,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.state.repo_root().map(str::to_string) else {
            return;
        };
        if paths.is_empty() {
            return;
        }
        let fail = |label: &'static str| {
            move |this: &mut Self, r: Result<(), String>, _: u64, cx: &mut Context<Self>| {
                if let Err(e) = r {
                    this.toast(ToastKind::Error, format!("{label} failed: {e}"), cx);
                }
            }
        };
        match action {
            RowAction::Stage => self.mutate(
                root,
                move |root| model_blocking(move || model::stage(&root, &paths)),
                fail("Stage"),
                cx,
            ),
            RowAction::Unstage => self.mutate(
                root,
                move |root| model_blocking(move || model::unstage(&root, &paths)),
                fail("Unstage"),
                cx,
            ),
            RowAction::Discard => {
                self.request_discard(root, paths, section == Section::Untracked, window, cx)
            }
            RowAction::Archive => {
                let n = paths.len();
                self.mutate(
                    root,
                    move |root| model::archive(root, paths),
                    move |this, r, _, cx| match r {
                        Ok(()) => this.toast(
                            ToastKind::Success,
                            format!("Archived {} to .archive", item_count(n)),
                            cx,
                        ),
                        Err(e) => this.toast(ToastKind::Error, format!("Archive failed: {e}"), cx),
                    },
                    cx,
                )
            }
            RowAction::Trash => {
                let n = paths.len();
                self.mutate(
                    root,
                    move |root| model::trash(root, paths),
                    move |this, r, _, cx| match r {
                        Ok(()) => this.toast(
                            ToastKind::Success,
                            trash_text(&format!("Moved {} to Trash", item_count(n))),
                            cx,
                        ),
                        Err(e) => this.toast(
                            ToastKind::Error,
                            trash_text(&format!("Move to Trash failed: {e}")),
                            cx,
                        ),
                    },
                    cx,
                )
            }
            RowAction::Ignore => {
                let entry = paths[0].clone();
                self.mutate(
                    root,
                    move |root| model::ignore(root, entry),
                    move |this, r, _, cx| match r {
                        Ok(shown) => this.toast(
                            ToastKind::Success,
                            format!("Added {shown} to .gitignore"),
                            cx,
                        ),
                        Err(e) => this.toast(ToastKind::Error, format!("Ignore failed: {e}"), cx),
                    },
                    cx,
                )
            }
        }
    }

    fn toast(&mut self, kind: ToastKind, message: String, cx: &mut Context<Self>) {
        cx.emit(ScmEvent::Toast(kind, message));
    }

    /// Discard (tracked changes) or Remove (untracked files) asks first, in
    /// the WebView's words (A:041); Cancel is the default, so Enter keeps
    /// the files. The answer is for `root`, the repository asked about.
    fn request_discard(
        &mut self,
        root: String,
        paths: Vec<String>,
        untracked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = discard_prompt(&paths, untracked);
        let this = cx.entity().downgrade();
        crate::ui::dialogs::confirm_cancel_first(
            crate::ui::modal::Card::ScmConfirm,
            prompt.title,
            prompt.body,
            prompt.ok.to_string(),
            window,
            cx,
            move |_, cx| {
                let (root, paths) = (root.clone(), paths.clone());
                this.update(cx, |p, cx| p.discard(root, paths, untracked, cx))
                    .ok();
            },
        );
    }

    /// Discards or removes `paths` in `root` through the shared
    /// `git_discard`, unless the panel has moved to another repository
    /// since the user was asked (review D2): then nothing is touched.
    pub fn discard(
        &mut self,
        root: String,
        paths: Vec<String>,
        untracked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.state.repo_root() != Some(root.as_str()) {
            let verb = if untracked { "Remove" } else { "Discard" };
            self.toast(
                ToastKind::Error,
                format!("{verb} cancelled: the panel now shows another repository"),
                cx,
            );
            return;
        }
        let sent = paths.clone();
        self.mutate(
            root,
            move |root| model::discard(root, sent),
            move |this, r, _, cx| {
                let (ok, message) = discard_outcome(&paths, untracked, &r);
                this.toast(
                    if ok {
                        ToastKind::Success
                    } else {
                        ToastKind::Error
                    },
                    message,
                    cx,
                );
            },
            cx,
        );
    }

    /// An action from the diff the preview shows from this panel
    /// (`preview-diff-actions.ts`): a file or one hunk (`patch`) staged,
    /// unstaged or discarded; the diff then follows the file. It runs only
    /// while the panel still shows `target` (same repository, file and
    /// side), in `target.root`; a request for a diff the panel has let go
    /// of closes that diff instead (review D1).
    pub fn diff_action(
        &mut self,
        target: DiffTarget,
        op: DiffOp,
        patch: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shows(&target) {
            cx.emit(ScmEvent::CloseDiff);
            return;
        }
        // An untracked file's diff is empty, so the WebView still offers
        // Discard, which deletes the file without a word. A:041 holds that
        // deleting an untracked file always gets its own warning: ask as
        // the row's Remove does. A tracked file's Discard runs at once, as
        // in the WebView.
        let untracked = self
            .state
            .summary()
            .is_some_and(|s| s.untracked.iter().any(|e| e.path == target.path));
        let ask = match op {
            DiffOp::DiscardHunk => Some((
                "Discard hunk?".to_string(),
                vec![Span::plain("Discard this hunk? This cannot be undone.")],
                "Discard".to_string(),
            )),
            DiffOp::Discard if untracked => {
                let prompt = discard_prompt(std::slice::from_ref(&target.path), true);
                Some((prompt.title, prompt.body, prompt.ok.to_string()))
            }
            _ => None,
        };
        let Some((title, body, ok)) = ask else {
            self.run_diff_op(target, op, patch, cx);
            return;
        };
        let this = cx.entity().downgrade();
        // The WebView asks with the browser's own `confirm()`
        // (`preview-diff-actions.ts`); the Source Control confirm's look is
        // the nearest in-app one.
        crate::ui::dialogs::confirm_cancel_first(
            crate::ui::modal::Card::ScmConfirm,
            title,
            body,
            ok,
            window,
            cx,
            move |_, cx| {
                let (target, patch) = (target.clone(), patch.clone());
                this.update(cx, |p, cx| {
                    // The answer is for the diff that asked (review D2).
                    if p.shows(&target) {
                        p.run_diff_op(target, op, patch, cx);
                    } else {
                        p.toast(
                            ToastKind::Error,
                            format!("{} cancelled: the diff is no longer shown", op.label()),
                            cx,
                        );
                    }
                })
                .ok();
            },
        );
    }

    fn run_diff_op(
        &mut self,
        target: DiffTarget,
        op: DiffOp,
        patch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let DiffTarget { root, path, .. } = target;
        let done = {
            let path = path.clone();
            move |this: &mut Self, r: Result<(), String>, ticket: u64, cx: &mut Context<Self>| {
                match r {
                    Ok(()) => this.follow = Some(Follow { ticket, op, path }),
                    Err(e) => {
                        this.toast(ToastKind::Error, format!("{} failed: {e}", op.label()), cx)
                    }
                }
            }
        };
        let paths = vec![path];
        match (op, patch) {
            (DiffOp::Stage, _) => self.mutate(
                root,
                move |root| model_blocking(move || model::stage(&root, &paths)),
                done,
                cx,
            ),
            (DiffOp::Unstage, _) => self.mutate(
                root,
                move |root| model_blocking(move || model::unstage(&root, &paths)),
                done,
                cx,
            ),
            (DiffOp::Discard, _) => {
                self.mutate(root, move |root| model::discard(root, paths), done, cx)
            }
            (_, Some(patch)) => self.mutate(
                root,
                move |root| model::apply_patch(root, patch, op),
                done,
                cx,
            ),
            (_, None) => {}
        }
    }

    /// Runs a repository operation in `root` (the repository the user acted
    /// in, captured when they did) on the platform runtime after any
    /// earlier one, then reloads; `done` gets its result and the reload's
    /// ticket.
    fn mutate<T: 'static, F>(
        &mut self,
        root: String,
        op: impl FnOnce(String) -> F + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, u64, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<T, String>> + 'static,
    {
        let ops = self.ops.clone();
        let op_root = root.clone();
        let work = crate::ui::mutations::tracked(
            async move {
                let _turn = ops.lock().await;
                op(op_root).await
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = work.await;
            cx.update(|cx| {
                cx.global_mut::<AppState>()
                    .git_graph_cache
                    .evict_repo(&root);
            });
            this.update(cx, |this, cx| {
                cx.emit(ScmEvent::RepoChanged);
                let ticket = this.refresh(cx);
                done(this, result, ticket, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Initialize Repository (`initRepo`): `git init` in the pane's folder,
    /// then the panel reloads as a repository.
    pub fn init_repo(&mut self, cx: &mut Context<Self>) {
        let dir = self.state.dir().to_string();
        if dir.is_empty() {
            return;
        }
        let work = crate::ui::mutations::tracked(model::init(dir), cx);
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(root) => this.toast(
                        ToastKind::Success,
                        format!("Initialized git repository at {}", wire::display(&root)),
                        cx,
                    ),
                    Err(e) => this.toast(ToastKind::Error, format!("git init failed: {e}"), cx),
                }
                cx.emit(ScmEvent::RepoChanged);
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The banner's Abort: the in-progress merge, rebase, cherry-pick or
    /// revert is undone (`abortOperation`).
    pub fn abort_operation(&mut self, cx: &mut Context<Self>) {
        let Some(summary) = self.state.summary() else {
            return;
        };
        let Some(which) = op_abort(&summary.op_state) else {
            return;
        };
        let label = op_label(&summary.op_state);
        let Some(root) = self.state.repo_root().map(str::to_string) else {
            return;
        };
        self.mutate(
            root,
            move |root| model::abort(root, which),
            move |this, r, _, cx| match r {
                Ok(()) => this.toast(ToastKind::Success, format!("{label} aborted"), cx),
                Err(e) => this.toast(ToastKind::Error, format!("Abort failed: {e}"), cx),
            },
            cx,
        );
    }

    /// The banner's Continue (rebase only, conflicts resolved).
    pub fn continue_rebase(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.state.repo_root().map(str::to_string) else {
            return;
        };
        self.mutate(
            root,
            model::rebase_continue,
            |this, r, _, cx| match r {
                Ok(()) => this.toast(ToastKind::Success, "Rebase continued".into(), cx),
                Err(e) => this.toast(ToastKind::Error, format!("Rebase continue failed: {e}"), cx),
            },
            cx,
        );
    }

    pub fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.state.amend = amend;
        self.message.update(cx, |m, cx| {
            m.set_placeholder(
                if amend {
                    "Amend commit message (optional)"
                } else {
                    "Message (Enter to commit, Ctrl+Enter to amend)"
                },
                window,
                cx,
            )
        });
        cx.notify();
    }

    /// Commits the staged changes (`force_amend`: Ctrl+Enter, which amends
    /// when the message is empty).
    pub fn commit(&mut self, force_amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(summary), Some(root)) = (
            self.state.summary().cloned(),
            self.state.repo_root().map(str::to_string),
        ) else {
            return;
        };
        if self.commit_task.is_some() {
            return;
        }
        let message = self.message.read(cx).value().to_string();
        let request = match commit_request(&summary, &message, self.state.amend, force_amend) {
            Ok(r) => r,
            Err(e) => {
                self.state.commit_error = Some(e);
                cx.notify();
                return;
            }
        };
        self.state.commit_error = None;
        let ops = self.ops.clone();
        let background = cx.background_executor().clone();
        self.commit_task = Some(cx.spawn_in(window, async move |this, cx| {
            let _turn = ops.lock().await;
            let amend = request.amend;
            let op_root = root.clone();
            let result = background
                .spawn(async move { model::commit(&op_root, &request) })
                .await;
            cx.update(|_, cx| {
                cx.global_mut::<AppState>()
                    .git_graph_cache
                    .evict_repo(&root);
            })
            .ok();
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) => {
                        this.state.commit_error = None;
                        this.message.update(cx, |m, cx| m.set_value("", window, cx));
                        this.set_amend(false, window, cx);
                        cx.emit(ScmEvent::Toast(
                            ToastKind::Success,
                            if amend {
                                "Amended last commit".into()
                            } else {
                                "Commit created".into()
                            },
                        ));
                    }
                    Err(e) => this.state.commit_error = Some(e),
                }
                this.commit_task = None;
                cx.emit(ScmEvent::RepoChanged);
                this.refresh(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    /// `.row-btn`: an 18px square with a 12px icon in secondary text; a
    /// hovered button takes a visible pill (#270).
    fn button(
        &self,
        id: String,
        label: impl Into<SharedString>,
        icon: IconName,
        destructive: bool,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let label: SharedString = label.into();
        let pill = tk.c(|t| t.control_fill_secondary);
        let critical = tk.c(|t| t.critical);
        let primary = tk.c(|t| t.text_primary);
        div()
            .id(SharedString::from(id))
            .test_support()
            .flex_none()
            .size(tk.px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.px(4.))
            .text_color(tk.c(|t| t.text_secondary))
            .hover(move |s| {
                if destructive {
                    s.bg(critical.opacity(0.15)).text_color(critical)
                } else {
                    s.bg(pill).text_color(primary)
                }
            })
            .gtk_tooltip(label.clone())
            .child(Icon::new(icon).with_size(tk.px(12.)))
    }

    /// A row's, folder's or header's action button; a Tab stop while its
    /// row shows its buttons (`stop`: `display: none` keeps the hidden
    /// ones out of the order).
    #[allow(clippy::too_many_arguments)]
    fn action_button(
        &self,
        id: String,
        action: RowAction,
        section: Section,
        paths: Vec<String>,
        folder: bool,
        stop: bool,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = match action {
            RowAction::Stage => IconName::Plus,
            RowAction::Unstage => IconName::Minus,
            RowAction::Discard => IconName::Undo2,
            RowAction::Archive => IconName::Archive,
            RowAction::Trash => IconName::Trash,
            RowAction::Ignore => IconName::Ban,
        };
        let title: SharedString = action.title(section, folder).into();
        let el = self.button(id.clone(), title, icon, action.destructive(), tk);
        let press = keyed::press(cx, move |this, window, cx| {
            this.act(action, section, paths.clone(), window, cx)
        });
        self.pressable(el, id, stop, press, tk, window, cx)
    }

    /// `el` pressed by a pointer click, and with `stop` by Enter and Space
    /// as the page's `<button>` (a click there never reaches its row).
    #[allow(clippy::too_many_arguments)]
    fn pressable(
        &self,
        el: gpui_kit::base::ObservedElement<Stateful<Div>>,
        id: String,
        stop: bool,
        press: keyed::Press,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if stop {
            return self
                .control(el, id, Keys::Button, press, tk, window, cx)
                .into_any_element();
        }
        el.on_click(move |_, window, cx| {
            cx.stop_propagation();
            press(window, cx)
        })
        .into_any_element()
    }

    /// `.row-actions`: the row's buttons, shown while the row is hovered
    /// or selected (`.row:hover .row-actions, .row.selected .row-actions`),
    /// over a fade into the hover fill so they never sit on the row's text.
    fn hover_actions(
        id: String,
        group: &'static str,
        right: f32,
        actions: Vec<AnyElement>,
        shown: bool,
        tk: &Tokens,
    ) -> AnyElement {
        let fill = tk.c(|t| t.hover);
        div()
            .id(SharedString::from(id))
            .test_support()
            .absolute()
            .top_0()
            .bottom_0()
            .right(tk.px(right))
            .flex()
            .items_center()
            .gap(tk.px(2.))
            .pl(tk.px(16.))
            .pr(tk.px(4.))
            .bg(linear_gradient(
                90.,
                linear_color_stop(fill.opacity(0.), 0.),
                linear_color_stop(fill, 0.3),
            ))
            .opacity(if shown { 1. } else { 0. })
            .group_hover(group, |s| s.opacity(1.))
            .children(actions)
            .into_any_element()
    }

    /// `.status-letter`: 11px bold monospace, 14px wide, in the status
    /// colour mixed with the text (`scm_letter_color`).
    fn status_letter(id: String, status: git::GitStatusCode, tk: &Tokens, cx: &App) -> AnyElement {
        let letter = git::letter(status);
        div()
            .id(SharedString::from(id))
            .test_support()
            .flex_none()
            .w(tk.px(14.))
            .ml_auto()
            .text_center()
            .font_family(crate::ui::theme::mono_stack(
                crate::ui::theme::MonoStack::System,
                cx,
            ))
            .font_weight(FontWeight::BOLD)
            .text_size(tk.text_px(11.))
            .text_color(crate::ui::theme::hsla(git::scm_letter_color(status, &tk.t)))
            .child(letter.test_text(letter))
            .into_any_element()
    }

    /// Line `k` scrolled into view as `row.focus()` does
    /// (`ScmSidebarView.svelte:151`): the least scroll that shows it in the
    /// whole view, as last laid out. `lead` is the list's top below the
    /// view's (the commit box and filter above it).
    fn reveal(&self, lines: &[(ScmLine, f32)], k: usize, lead: f32, cx: &App) {
        let heights: Vec<f32> = lines.iter().map(|(_, h)| *h).collect();
        let rows = Rows::new(&heights);
        let z = Tokens::get(cx).scale;
        let view = f32::from(self.scroll.bounds().size.height) / z;
        if view <= 0. {
            return;
        }
        let current = frac_rows::scroll_top(&self.scroll, lead + rows.total(), view, z);
        // The row itself, not the list padding under it.
        let top = lead + rows.top(k);
        frac_rows::reveal(&self.scroll, current, view, top, top + git::SCM_LINE, z);
    }

    /// The list's top below the view's top in design px, from the last
    /// layout: the list is child `ix` of the scroller. Zero before one.
    fn lead(&self, ix: usize, z: f32) -> f32 {
        match self.scroll.bounds_for_item(ix) {
            Some(b) => f32::from(b.top() - self.scroll.bounds().top()) / z,
            None => 0.,
        }
    }

    /// The lines of `section` (none for an empty section that hides),
    /// appended to `out` with their heights: its header, then, when it is
    /// expanded, its rows (flat) or its folders and files (tree), each
    /// with the `.row-list` padding of the lists that end under it
    /// ([`git::scm_section_heights`], `PX3-N7`).
    fn section_lines(&self, section: Section, tree: bool, out: &mut Vec<(ScmLine, f32)>) {
        let rows = self.state.rows(section);
        if rows.is_empty() && !section.always_shown() {
            return;
        }
        let expanded = self.state.expanded(section);
        let entries: Rc<[git::GitFileEntry]> = rows.into_iter().cloned().collect();
        let body: Vec<ScmLine> = if !expanded {
            Vec::new()
        } else if tree {
            let collapsed = self.state.collapsed_folders();
            let filtering = git::scm_filter_active(&self.state.filter);
            git::scm_tree_rows(&entries, &collapsed, filtering)
                .into_iter()
                .map(|row| ScmLine::Tree(section, row))
                .collect()
        } else {
            (0..entries.len())
                .map(|i| ScmLine::Flat(section, entries.clone(), i))
                .collect()
        };
        let depths: Vec<usize> = body.iter().map(ScmLine::depth).collect();
        let heights = git::scm_section_heights(expanded, &depths);
        let header = ScmLine::Header {
            section,
            entries,
            expanded,
        };
        out.extend(std::iter::once(header).chain(body).zip(heights));
    }

    /// One line in its `height` slot (a share of the list's column): the
    /// 22px header or row at the slot's top, the slot's rest the padding
    /// of the lists that end under it. Rows sit in `.row-list`'s 4px side
    /// padding, tree rows another 4px in from the right per nested list.
    fn render_line(
        &self,
        line: &ScmLine,
        line_h: f32,
        height: DefiniteLength,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_h = relative(git::SCM_LINE / line_h);
        let slot = div().w_full().flex_none().h(height).flex().flex_col();
        let slot = match line {
            ScmLine::Header {
                section,
                entries,
                expanded,
            } => {
                slot.child(self.render_header(*section, entries, *expanded, row_h, tk, window, cx))
            }
            ScmLine::Flat(section, entries, i) => slot
                .px(tk.px(git::SCM_LIST_END))
                .child(self.render_row(*section, &entries[*i], None, row_h, tk, window, cx)),
            ScmLine::Tree(section, row) => {
                let el = match row {
                    git::ScmTreeRow::Folder {
                        depth,
                        name,
                        dir,
                        paths,
                        expanded,
                    } => self.render_folder(
                        *section,
                        *depth,
                        name,
                        dir,
                        paths.clone(),
                        *expanded,
                        row_h,
                        tk,
                        window,
                        cx,
                    ),
                    git::ScmTreeRow::File { depth, entry } => {
                        self.render_row(*section, entry, Some(*depth), row_h, tk, window, cx)
                    }
                };
                slot.pl(tk.px(git::SCM_LIST_END))
                    .pr(tk.px(git::SCM_LIST_END * (line.depth() + 1) as f32))
                    .child(el)
            }
        };
        slot.into_any_element()
    }

    /// `.section-header`: 22px, 11px bold uppercase secondary text, a 10px
    /// tertiary chevron and the count in a pill; a click folds the section.
    #[allow(clippy::too_many_arguments)]
    fn render_header(
        &self,
        section: Section,
        owned: &[git::GitFileEntry],
        expanded: bool,
        height: DefiniteLength,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = section.key();
        let header_actions: Vec<AnyElement> = section_actions(section)
            .iter()
            .filter_map(|action| {
                let paths = section_paths(section, owned, *action);
                (!paths.is_empty()).then(|| {
                    let id = format!("scm-{}-all-{key}", action.key());
                    // The page's headers have none: pointer only.
                    self.action_button(id, *action, section, paths, false, false, tk, window, cx)
                })
            })
            .collect();
        let hover = tk.c(|t| t.hover);
        let id = header_id(section);
        let header = div()
            .id(SharedString::from(id.clone()))
            .test_support()
            .relative()
            .group("scm-section")
            .flex()
            .items_center()
            .gap(tk.px(4.))
            .px(tk.px(8.))
            .flex_none()
            .h(height)
            .text_size(tk.text_px(11.))
            // `.section-header { letter-spacing: var(--letter-spacing-wide) }`
            // on the `<button>` (`ScmSection.svelte`).
            .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
            .font_weight(FontWeight::BOLD)
            .text_color(tk.c(|t| t.text_secondary))
            .hover(move |s| s.bg(hover))
            .child(crate::ui::motion::chevron(
                "scm-chevron",
                expanded,
                tk.px(10.),
                1.5,
                tk.c(|t| t.text_tertiary),
            ))
            .child(div().flex_1().child(section.label().to_uppercase()))
            .child(
                div()
                    .id(SharedString::from(format!("scm-count-{key}")))
                    .test_support()
                    .px(tk.px(6.))
                    .py(tk.px(1.))
                    .rounded(tk.px(10.))
                    .bg(tk.c(|t| t.hover))
                    // `.count-badge { letter-spacing: 0 }`.
                    .letter_spacing(px(0.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(owned.len().to_string()),
            )
            .when(!header_actions.is_empty(), |d| {
                d.child(Self::hover_actions(
                    format!("scm-actions-section-{key}"),
                    "scm-section",
                    36.,
                    header_actions,
                    false,
                    tk,
                ))
            });
        // `.section-header` is a `<button>`: it folds the section.
        let toggle = keyed::press(cx, move |this, _, cx| {
            this.state.toggle_section(section);
            cx.notify();
        });
        self.control(header, id, Keys::Button, toggle, tk, window, cx)
            .into_any_element()
    }

    /// `.depth-guide`: a 1px divider line per level, at `i * 12 + 10`.
    fn depth_guides(depth: usize, tk: &Tokens) -> Vec<AnyElement> {
        (0..depth)
            .map(|i| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(tk.px(i as f32 * 12. + 10.))
                    .w(px(1.))
                    .bg(tk.c(|t| t.divider))
                    .into_any_element()
            })
            .collect()
    }

    /// A tree view folder (`.row.tree-folder`): 12px secondary text after
    /// its chevron, indented 12px a level; a click collapses or expands
    /// it, and its stage/unstage buttons show on hover.
    #[allow(clippy::too_many_arguments)]
    fn render_folder(
        &self,
        section: Section,
        depth: usize,
        name: &str,
        dir: &str,
        paths: Vec<String>,
        expanded: bool,
        height: DefiniteLength,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = section.key();
        let id = folder_id(section, dir);
        let shown = self.holds_focus(&id, window, cx);
        let entries: Vec<git::GitFileEntry> = paths
            .iter()
            .filter_map(|p| {
                self.state
                    .rows(section)
                    .into_iter()
                    .find(|r| &r.path == p)
                    .cloned()
            })
            .collect();
        let actions: Vec<AnyElement> = folder_actions(section)
            .iter()
            .filter_map(|action| {
                // A folder's Ignore adds the folder itself (`child.fullDir`).
                let paths = if *action == RowAction::Ignore {
                    vec![dir.to_string()]
                } else {
                    section_paths(section, &entries, *action)
                };
                (!paths.is_empty()).then(|| {
                    let id = format!("scm-{}-folder-{key}-{dir}", action.key());
                    self.action_button(id, *action, section, paths, true, shown, tk, window, cx)
                })
            })
            .collect();
        let hover = tk.c(|t| t.hover);
        let owned = dir.to_string();
        let folder = div()
            .id(SharedString::from(id.clone()))
            .test_support()
            .relative()
            .group("scm-row")
            .flex()
            .items_center()
            .gap(tk.px(4.))
            .flex_none()
            .h(height)
            .pl(tk.px(depth as f32 * 12. + 4.))
            .pr(tk.px(8.))
            .rounded(tk.px(crate::ui::modal::RADIUS_SM))
            .text_size(tk.text_px(12.))
            .text_color(tk.c(|t| t.text_secondary))
            .hover(move |s| s.bg(hover))
            .children(Self::depth_guides(depth, tk))
            .child(crate::ui::motion::chevron(
                "scm-chevron",
                expanded,
                tk.px(10.),
                1.5,
                tk.c(|t| t.text_tertiary),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(wire::display(name).test_text(wire::display(name))),
            )
            .when(!actions.is_empty(), |d| {
                d.child(Self::hover_actions(
                    format!("scm-actions-folder-{key}-{dir}"),
                    "scm-row",
                    0.,
                    actions,
                    shown,
                    tk,
                ))
            });
        // `role="treeitem" tabindex="0"`: Enter or Space folds it.
        let toggle = keyed::press(cx, move |this, _, cx| {
            if this.state.toggle_folder(&owned) {
                cx.notify();
            }
        });
        self.control(folder, id, Keys::KeyDown, toggle, tk, window, cx)
            .into_any_element()
    }

    /// `.row`: 22px, the file name in 13px primary text and its folder in
    /// tertiary (flat list), or the name alone indented under its folder
    /// (tree), the hover buttons and the status letter.
    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        section: Section,
        row: &git::GitFileEntry,
        depth: Option<usize>,
        height: DefiniteLength,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (dir, name) = split_path(&row.path);
        let key = section.key();
        let id = row_id(section, &row.path);
        let selected = self.state.is_selected(&row.path);
        // `.row:focus-within .row-actions, .row.selected .row-actions`.
        let shown = selected || self.holds_focus(&id, window, cx);
        let mut actions: Vec<AnyElement> = Vec::new();
        if section != Section::Untracked {
            let root = self.state.repo_root().unwrap_or_default().to_string();
            let path = row.path.clone();
            let history = format!("scm-history-{key}-{}", row.path);
            let el = self.button(
                history.clone(),
                "Show history for this file",
                HISTORY_ICON,
                false,
                tk,
            );
            let press = keyed::press(cx, move |_, _, cx| {
                cx.emit(ScmEvent::ShowHistory {
                    root: root.clone(),
                    path: path.clone(),
                })
            });
            actions.push(self.pressable(el, history, shown, press, tk, window, cx));
        }
        for action in row_actions(section, row.status) {
            let id = format!("scm-{}-{key}-{}", action.key(), row.path);
            let paths = vec![row.path.clone()];
            actions
                .push(self.action_button(id, action, section, paths, false, shown, tk, window, cx));
        }
        let hover = tk.c(|t| t.hover);
        let tip: SharedString = wire::display(&row.path).into();
        let row_path = row.path.clone();
        let shown_name = wire::display(name);
        let active = self
            .state
            .active_diff()
            .is_some_and(|(p, _)| *p == row.path);
        // `.row.selected` (accent 15%) and `.row.active-diff` (accent 25%,
        // medium weight); hover keeps its own fill under neither.
        let fill = if active {
            Some(tk.c(|t| t.accent.mix_transparent(25.0)))
        } else if selected {
            Some(tk.c(|t| t.accent.mix_transparent(15.0)))
        } else {
            None
        };
        let el = div()
            .id(SharedString::from(id.clone()))
            .test_support()
            .relative()
            .group("scm-row")
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .map(|d| match depth {
                Some(depth) => d.pl(tk.px(depth as f32 * 12. + 4.)).pr(tk.px(8.)),
                None => d.px(tk.px(8.)),
            })
            .flex_none()
            .h(height)
            // `.row { border-radius: var(--radius-sm) }`.
            .rounded(tk.px(crate::ui::modal::RADIUS_SM))
            .text_size(tk.text_px(13.))
            .map(|d| match fill {
                Some(fill) => d.bg(fill),
                None => d.hover(move |s| s.bg(hover)),
            })
            .when(active, |d| d.font_weight(FontWeight::MEDIUM))
            .gtk_tooltip(tip.clone())
            .children(depth.map(|d| Self::depth_guides(d, tk)).unwrap_or_default())
            // `.file-name { flex: 1 }` and `.file-dir` are siblings in the
            // row (`ScmSection.svelte`): the name takes the spare width, so
            // the directory hint sits right-aligned before the status letter.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(tk.c(|t| t.text_primary))
                    .child(shown_name.clone().test_text(shown_name)),
            )
            // `.row:hover .file-dir, .row.selected .file-dir
            // { display: none }`: the buttons take its place.
            .when(depth.is_none() && !dir.is_empty() && !shown, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("scm-dir-{key}-{}", row.path)))
                        .test_support()
                        .ml(tk.px(6.))
                        .min_w_0()
                        .flex_shrink(1.)
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .text_size(tk.text_px(13. * 0.9))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .group_hover("scm-row", |s| s.opacity(0.))
                        .child(wire::display(dir)),
                )
            })
            .child(Self::status_letter(
                format!("scm-letter-{key}-{}", row.path),
                row.status,
                tk,
                cx,
            ))
            .when(!actions.is_empty(), |d| {
                d.child(Self::hover_actions(
                    format!("scm-actions-{key}-{}", row.path),
                    "scm-row",
                    16.,
                    actions,
                    shown,
                    tk,
                ))
            });
        // `tabindex="0"`, opened by Enter or a click.
        let open = keyed::press(cx, move |this, _, cx| {
            this.open_row_diff(section, row_path.clone(), cx)
        });
        self.control(el, id, Keys::Enter, open, tk, window, cx)
            .into_any_element()
    }

    /// `.commit-panel` (`ScmCommitPanel.svelte`): the branch line with the
    /// Tree/List toggle, the message box, Amend, then a full-width Commit.
    fn render_commit(
        &self,
        summary: &git::GitStatusSummary,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        prompt_placeholder(&self.message, Prompt::CommitMessage, tk, cx);
        let message = self.message.read(cx).value().to_string();
        let enabled = can_commit(summary, &message, self.state.amend);
        let amend = self.state.amend;
        let tree = AppState::get(cx).settings.scm_tree_view;
        let accent = tk.c(|t| t.accent);
        let toggle_hover = tk.c(|t| t.hover);
        let commit_hover = tk.c(|t| t.accent.mix(Rgba(0, 0, 0, 255), 85.0));
        // `.view-toggle`: "Tree" pressed (accent), "List" plain; a
        // `<button>` flipping `scmTreeView`.
        let toggle = div()
            .id("scm-view-toggle")
            .test_support()
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .ml_auto()
            .px(tk.px(8.))
            .py(tk.px(2.))
            // A `<button>`'s `line-height: normal` (WebKit's 11 + 3 at
            // 11px), not the body's 1.5: the toggle is 20px tall and sets
            // the branch line's height; `--radius-sm` corners.
            .line_height(tk.px(crate::domain::dialog::webkit_normal_line(11., tk.scale)))
            .rounded(tk.px(crate::ui::modal::RADIUS_SM))
            .border_1()
            .font_weight(FontWeight::NORMAL)
            .map(|d| {
                if tree {
                    d.bg(accent.opacity(0.18))
                        .border_color(accent)
                        .text_color(accent)
                } else {
                    d.bg(tk.c(|t| t.card))
                        .border_color(tk.c(|t| t.divider))
                        .text_color(tk.c(|t| t.text_secondary))
                        .hover(move |s| s.bg(toggle_hover))
                }
            })
            .gtk_tooltip(if tree {
                "Switch to flat list"
            } else {
                "Switch to tree view"
            })
            .child({
                let label = if tree { "Tree" } else { "List" };
                label.test_text(label)
            });
        let flip = keyed::press(cx, |_, _, cx| {
            AppState::update_settings(cx, |s| s.scm_tree_view = !s.scm_tree_view);
            cx.notify();
        });
        let toggle = self.control(
            toggle,
            "scm-view-toggle".into(),
            Keys::Button,
            flip,
            tk,
            window,
            cx,
        );
        // Amend's `<input type="checkbox">`: Space ticks it; its label's
        // click does too.
        let tick = keyed::press(cx, move |this, w, cx| this.set_amend(!amend, w, cx));
        let amend_box = div()
            .id("scm-amend-box")
            .test_support()
            // WebKit's 12px checkbox, its UA margin taken by `* { margin:
            // 0 }` (`+page.svelte`).
            .size(tk.px(12.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.px(3.))
            .border_1()
            .map(|d| {
                if amend {
                    d.bg(accent).border_color(accent).child(
                        Icon::new(IconName::Check)
                            .with_size(tk.px(10.))
                            .text_color(tk.c(|t| t.background)),
                    )
                } else {
                    let (fill, stroke) = crate::ui::markdown::native_checkbox_colors(&tk.t, false);
                    d.bg(hsla(fill)).border_color(hsla(stroke))
                }
            });
        let amend_box = self.control(
            amend_box,
            "scm-amend-box".into(),
            Keys::Checkbox,
            tick,
            tk,
            window,
            cx,
        );
        // `.commit-btn`: full width, 26px, accent, 4px radius, 12px medium;
        // disabled at 40% opacity, and then no Tab stop.
        let commit = div()
            .id("scm-commit")
            .test_support()
            .w_full()
            .h(tk.px(26.))
            .flex()
            .items_center()
            .justify_center()
            .gap(tk.px(6.))
            .px(tk.px(14.))
            .rounded(tk.px(4.))
            .text_size(tk.text_px(12.))
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .font_weight(FontWeight::MEDIUM)
            .bg(accent)
            .text_color(tk.c(|t| t.text_on_accent))
            .cursor_pointer()
            .hover(move |s| s.bg(commit_hover))
            .unavailable_over(!enabled, 0.4, tk.t.card.over(tk.t.background))
            .child(Icon::new(IconName::Check).with_size(tk.px(12.)))
            .child(if amend { "Commit (Amend)" } else { "Commit" });
        let commit = if enabled {
            let run = keyed::press(cx, |this, w, cx| this.commit(false, w, cx));
            self.control(
                commit,
                "scm-commit".into(),
                Keys::Button,
                run,
                tk,
                window,
                cx,
            )
        } else {
            commit
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(tk.px(6.))
            .p(tk.px(8.))
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .child(
                // `.branch-line`: 11px semibold tertiary, the name in
                // secondary, the view toggle at the far end.
                div()
                    .id("scm-branch")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .text_size(tk.text_px(11.))
                    // `.branch-line { letter-spacing: var(--letter-spacing-wide) }`,
                    // `.branch-name { letter-spacing: var(--letter-spacing-normal) }`.
                    .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child("\u{2325}")
                    .child(
                        div()
                            .letter_spacing(px(0.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child({
                                let label = branch_label(summary);
                                label.clone().test_text(label)
                            }),
                    )
                    .child(toggle),
            )
            .child({
                // `.commit-message`: control fill, divider border, 4px
                // radius, 8px 10px padding, 13px text, at least 52px, and
                // `resize: vertical`: the corner grip drags its height.
                let height = self.message_height.unwrap_or(MESSAGE_MIN_HEIGHT);
                div()
                    .id("scm-message")
                    // A `<textarea>`'s I-beam over its padding too (AUD-6).
                    .cursor_text()
                    .test_support()
                    .relative()
                    .w_full()
                    .h(tk.px(height))
                    .rounded(tk.px(4.))
                    .border_1()
                    .border_color(tk.c(|t| t.divider))
                    .bg(tk.c(|t| t.control_fill))
                    // The textarea brings its own 8px/2px padding (its size
                    // `Size::Size(s)`: text `s * 0.875`), so the box adds
                    // what is left of the CSS 10px/8px, with the 20px line
                    // centred where the WebView's ~16px line is.
                    .px(tk.px(MESSAGE_PAD_X) - TEXTAREA_PAD_X)
                    .py(tk.px(MESSAGE_PAD_Y))
                    .text_size(tk.text_px(13.))
                    .child(
                        Textarea::new(&self.message)
                            .appearance(false)
                            .with_size(px(MESSAGE_TEXT * tk.scale / 0.875))
                            .h(tk.px(height - 2.0 * MESSAGE_PAD_Y - 2.0)),
                    )
                    .child(self.render_grip(tk, cx))
            })
            .children(self.state.commit_error.clone().map(|e| {
                div()
                    .id("scm-commit-error")
                    .test_support()
                    .px(tk.px(4.))
                    .py(tk.px(2.))
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.critical))
                    .child(e.clone().test_text(e))
            }))
            .child(
                // `.commit-row`: Amend above a full-width Commit, 8px apart.
                div()
                    .flex()
                    .flex_col()
                    .gap(tk.px(8.))
                    .child(
                        div()
                            .id("scm-amend")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(6.))
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                this.set_amend(!amend, w, cx)
                            }))
                            .child(amend_box)
                            .child("Amend"),
                    )
                    .child(commit),
            )
            .into_any_element()
    }

    /// `.loading-state`: four bars with a letter stub, 10px apart, each
    /// row pulsing 0.45 to 1 every 1.2s, 120ms after the one above
    /// (`skeleton-pulse`, `--delay: i * 120ms`).
    fn skeleton(tk: &Tokens) -> AnyElement {
        let fill = tk.c(|t| t.hover);
        div()
            .id("scm-loading")
            .test_support()
            .flex()
            .flex_col()
            .gap(tk.px(10.))
            .py(tk.px(12.))
            .px(tk.px(10.))
            .children(
                [62., 44., 71., 53.]
                    .into_iter()
                    .enumerate()
                    .map(|(i, pct)| {
                        let row = div()
                            .id(("scm-skeleton", i))
                            .test_support()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(tk.px(8.))
                            .child(
                                div()
                                    .h(tk.px(10.))
                                    .w(relative(pct / 100.))
                                    .rounded(tk.px(5.))
                                    .bg(fill),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .h(tk.px(10.))
                                    .w(tk.px(10.))
                                    .rounded(tk.px(5.))
                                    .bg(fill),
                            );
                        crate::ui::motion::pulse(
                            row,
                            ("skeleton-pulse", i),
                            std::time::Duration::from_millis(1200),
                            std::time::Duration::from_millis(120 * i as u64),
                            0.45,
                            1.,
                        )
                    }),
            )
            .into_any_element()
    }

    /// The message box's resize grip: the textarea's corner resizer, two
    /// short diagonal strokes in tertiary text.
    fn render_grip(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let stroke = tk.t.text_tertiary;
        div()
            .id("scm-message-grip")
            .test_support()
            .absolute()
            .right(tk.px(1.))
            .bottom(tk.px(1.))
            .size(tk.px(10.))
            .cursor(CursorStyle::ResizeUpDown)
            .child(crate::ui::icons::artwork_image(
                crate::ui::icons::glyph("resize-grip", stroke),
                f32::from(tk.px(10.)),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    let height = this.message_height.unwrap_or(MESSAGE_MIN_HEIGHT);
                    this.grip_origin = Some((f32::from(e.position.y), height));
                    cx.stop_propagation();
                }),
            )
            .on_drag(MessageGrip, |_, _, _, cx| cx.new(|_| MessageGrip))
            .into_any_element()
    }

    /// The grip moved: the box follows the pointer, never under 52px.
    fn drag_grip(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some((y0, h0)) = self.grip_origin else {
            return;
        };
        let scale = Tokens::get(cx).scale;
        let next = (h0 + (y - y0) / scale).max(MESSAGE_MIN_HEIGHT);
        if self.message_height != Some(next) {
            self.message_height = Some(next);
            cx.notify();
        }
    }

    /// The box's drawn height (tests).
    pub fn message_height(&self) -> f32 {
        self.message_height.unwrap_or(MESSAGE_MIN_HEIGHT)
    }

    fn render_banner(
        &self,
        summary: &git::GitStatusSummary,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let label = op_label(&summary.op_state);
        if label.is_empty() {
            return None;
        }
        let conflicts = summary.merge.len();
        let next = if summary.op_state == "rebase" {
            "continue"
        } else {
            "commit"
        };
        let detail = if conflicts > 0 {
            format!(
                "{conflicts} conflicted file{} \u{2014} resolve, then {next}",
                if conflicts == 1 { "" } else { "s" }
            )
        } else if summary.op_state == "rebase" {
            "conflicts resolved \u{2014} continue the rebase".into()
        } else {
            "conflicts resolved \u{2014} commit to finish".into()
        };
        let rebase = summary.op_state == "rebase";
        let critical = tk.t.critical;
        let caution = tk.t.caution;
        let card = tk.t.card.over(tk.t.background);
        let hover_fill = tk.c(|t| t.text_primary.mix(card, 8.0));
        // `.op-banner-btn`: 24px, 0 10px, 11px medium, a divider outline
        // on the card; Abort in the critical colour, Continue in the
        // accent, disabled at 40% while conflicts remain.
        let button =
            |id: &'static str, label: &'static str, tip: String, border: Rgba, text: Rgba| {
                div()
                    .id(id)
                    .test_support()
                    .flex_none()
                    .h(tk.px(24.))
                    .px(tk.px(10.))
                    .flex()
                    .items_center()
                    .rounded(tk.px(4.))
                    .border_1()
                    .border_color(crate::ui::theme::hsla(border))
                    .bg(crate::ui::theme::hsla(card))
                    .text_color(crate::ui::theme::hsla(text))
                    .text_size(tk.text_px(11.))
                    .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                    .font_weight(FontWeight::MEDIUM)
                    .gtk_tooltip(tip.clone())
                    .child(label.test_text(label))
            };
        let blocked = conflicts > 0;
        let continue_btn = rebase.then(|| {
            button(
                "scm-op-continue",
                "Continue",
                if blocked {
                    "Resolve all conflicts first".into()
                } else {
                    "git rebase --continue".into()
                },
                tk.t.accent,
                tk.t.status_text.accent,
            )
        });
        // A disabled `<button>` is no Tab stop.
        let continue_btn = continue_btn.map(|d| {
            if blocked {
                d.unavailable(true, 0.4).into_any_element()
            } else {
                let d = d.cursor_pointer().hover(move |s| s.bg(hover_fill));
                let press = keyed::press(cx, |this, _, cx| this.continue_rebase(cx));
                self.pressable(d, "scm-op-continue".into(), true, press, tk, window, cx)
            }
        });
        let abort_btn = button(
            "scm-op-abort",
            "Abort",
            format!(
                "Abort the {} and restore the previous state",
                label.to_lowercase()
            ),
            critical.mix(tk.t.divider, 50.0),
            tk.t.status_text.critical,
        )
        .cursor_pointer()
        .hover(move |s| s.bg(hover_fill));
        let press = keyed::press(cx, |this, _, cx| this.abort_operation(cx));
        let abort_btn = self.pressable(
            abort_btn,
            "scm-op-abort".into(),
            true,
            press,
            tk,
            window,
            cx,
        );
        Some(
            div()
                .id("scm-op-banner")
                .test_support()
                .flex_none()
                .flex()
                .items_start()
                .justify_between()
                .gap(tk.px(10.))
                .relative()
                .py(tk.px(8.))
                .pr(tk.px(12.))
                .pl(tk.px(15.))
                .border_b_1()
                .border_color(tk.c(|t| t.divider))
                .bg(crate::ui::theme::hsla(caution.mix(card, 14.0)))
                // `border-left: 3px solid var(--system-caution)`.
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(tk.px(3.))
                        .bg(crate::ui::theme::hsla(caution)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(tk.px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(tk.text_px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.text_primary))
                                .child(format!("{label} in progress")),
                        )
                        .child(
                            div()
                                .id("scm-op-detail")
                                .test_support()
                                .text_size(tk.text_px(11.))
                                // `.op-banner-detail { line-height: 1.4 }`.
                                .line_height(relative(1.4))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(detail),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(tk.px(6.))
                        .children(continue_btn)
                        .child(abort_btn),
                )
                .into_any_element(),
        )
    }
}

/// A blocking `model::git` call on the platform's blocking pool.
fn model_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> impl Future<Output = Result<T, String>> + Send + 'static {
    crate::model::platform::spawn_blocking(work)
}

impl Render for ScmPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        // The stops not drawn last frame are gone (their rows left).
        {
            let drawn = std::mem::take(&mut *self.drawn.borrow_mut());
            self.stops.borrow_mut().retain(|id, _| drawn.contains(id));
        }
        prompt_placeholder(&self.filter, Prompt::ScmFilter, &tk, cx);
        let lt = crate::ui::layout::tokens(window, cx);
        let base = div()
            .id("scm-panel")
            .test_support()
            .relative()
            // The pane's row sizes it (`domain::inline_panels`).
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .text_color(tk.c(|t| t.text_primary))
            .key_context({
                // Its rows open on Enter, which the pane's Open must not take.
                let mut context = KeyContext::default();
                context.add("ScmPanel");
                context.add(crate::ui::actions::CONTROL);
                context
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::row_key))
            .on_drag_move::<MessageGrip>(cx.listener(
                |this, e: &DragMoveEvent<MessageGrip>, _, cx| {
                    this.drag_grip(f32::from(e.event.position.y), cx)
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.grip_origin = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.grip_origin = None),
            );
        let root = if lt.scm.is_island() {
            let [mt, mr, mb, ml] = lt.scm_margin;
            crate::ui::layout::panel(
                base.mt(tk.px(mt))
                    .mr(tk.px(mr))
                    .mb(tk.px(mb))
                    .ml(tk.px(ml))
                    .overflow_hidden(),
                &lt.scm,
                lt.app.color,
                &tk,
            )
        } else {
            // `ScmPanel.svelte:58`: the panel's surface over the pane, as
            // CSS paints it (`DLGPOS-R1`); transparent under a material.
            base.border_r_1()
                .border_color(tk.c(|t| t.divider))
                .bg(hsla(lt.scm.fill))
        };
        // `.empty-state`: 48px 20px padding, 12px apart, a 13px semibold
        // title over a 12px tertiary hint.
        let note = |title: &str, hint: Option<&str>| {
            let title = title.to_string();
            div()
                .id("scm-empty")
                .test_support()
                .flex()
                .flex_col()
                .items_center()
                .gap(tk.px(12.))
                .py(tk.px(48.))
                .px(tk.px(20.))
                .text_center()
                .child(
                    div()
                        .text_size(tk.text_px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_primary))
                        .child(title.clone().test_text(title)),
                )
                .children(hint.map(|h| {
                    div()
                        .text_size(tk.text_px(12.))
                        .line_height(tk.px(18.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(h.to_string())
                }))
        };
        if self.state.pending() {
            // Repo detection or the first summary is in flight (#271):
            // skeleton rows, never a premature "Not a git repository".
            return root.child(Self::skeleton(&tk));
        }
        let Some(summary) = self.state.summary().cloned() else {
            let error = self.state.load_error.clone().unwrap_or_default();
            return root.child(note("Git status failed", Some(&error)));
        };
        if !summary.is_repo {
            let accent = tk.c(|t| t.accent);
            let pressed = tk.c(|t| t.accent.mix(Rgba(0, 0, 0, 255), 85.0));
            // `.init-button`: accent, white 12px medium text, 8px 16px, 8px
            // above.
            let init = div()
                .id("scm-init")
                .test_support()
                .mt(tk.px(8.))
                .px(tk.px(16.))
                .py(tk.px(8.))
                .rounded(tk.px(4.))
                .bg(accent)
                .text_color(gpui_kit::white())
                .text_size(tk.text_px(12.))
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(move |s| s.bg(pressed))
                .child("Initialize Repository".test_text("Initialize Repository"));
            let press = keyed::press(cx, |this, _, cx| this.init_repo(cx));
            let init = self.pressable(init, "scm-init".into(), true, press, &tk, window, cx);
            return root.child(
                note(
                    "Not a git repository",
                    Some(
                        "The current folder isn't tracked by git. Initialize a new \
                         repository to start tracking changes.",
                    ),
                )
                .child(init),
            );
        }
        let tree = AppState::get(cx).settings.scm_tree_view;
        let mut lines = Vec::new();
        for section in Section::ALL {
            self.section_lines(section, tree, &mut lines);
        }
        let heights: Vec<f32> = lines.iter().map(|(_, h)| *h).collect();
        let rows = Rows::new(&heights);
        // The rows the window can show: its height this frame bounds the
        // scroller's. The scroller's own bounds are the previous layout's,
        // so a window that just grew left the list blank below its old
        // height until something redrew it.
        let view = f32::from(window.viewport_size().height) / tk.scale;
        // A line whose stop the keyboard just reached scrolls into view
        // (`focus()`), once: a wheel may scroll it out again.
        let focused = {
            let stops = self.stops.borrow();
            let id = stops.iter().find(|(_, h)| h.is_focused(window));
            id.map(|(id, h)| (id.clone(), FocusRing::focus_visible(h, window, cx)))
        };
        let arrived = focused.as_ref().map(|(id, _)| id) != self.revealed.as_ref();
        self.revealed = focused.as_ref().map(|(id, _)| id.clone());
        let focused = focused.and_then(|(id, keyboard)| {
            let k = lines.iter().position(|(line, _)| line.stop_id() == id)?;
            Some((k, keyboard))
        });
        let pending = self.state.pending_count();
        let filter_on = git::show_scm_filter(pending, &self.state.filter);
        // The list follows the banner, the commit box and the filter in the
        // one scroller (`.sidebar-view`): its top is below the view's.
        let list_ix =
            usize::from(!op_label(&summary.op_state).is_empty()) + 1 + usize::from(filter_on);
        let lead = self.lead(list_ix, tk.scale);
        if let Some((k, true)) = focused.filter(|_| arrived) {
            self.reveal(&lines, k, lead, cx);
        }
        let top = frac_rows::scroll_top(&self.scroll, lead + rows.total(), view, tk.scale);
        let shown = rows.window((top - lead).max(0.), view, frac_rows::OVERSCAN);
        // The lines out of the window keep the stops the keyboard can reach
        // next, in the page's order: the first and last, those either side
        // of the window, and the focused one.
        let last = lines.len().saturating_sub(1);
        let mut kept = vec![0, shown.start.saturating_sub(1), shown.end, last];
        kept.extend(focused.map(|(k, _)| k));
        kept.retain(|k| *k < lines.len() && !shown.contains(k));
        kept.sort_unstable();
        kept.dedup();
        let (above, below): (Vec<usize>, Vec<usize>) =
            kept.into_iter().partition(|k| *k < shown.start);
        let stub = |k: usize, cx: &mut App| {
            let stop = self.stop(&lines[k].0.stop_id(), cx);
            div().absolute().size_0().track_focus(&stop)
        };
        let visible: usize = Section::ALL.iter().map(|s| self.state.rows(*s).len()).sum();
        let empty = git::scm_empty_state(pending, visible, &self.state.filter);
        let clean = empty == git::ScmEmpty::Clean;
        let filter = |window: &mut Window, cx: &mut Context<Self>| {
            filter_on.then(|| {
                // `.scm-filter`: a 26px field on the secondary control fill with
                // a divider outline and `--radius-sm` corners, its search icon
                // and 12px text.
                div()
                    .id("scm-filter")
                    .test_support()
                    .mx(tk.px(8.))
                    .mt(tk.px(8.))
                    .mb(tk.px(4.))
                    // `box-sizing: border-box; height: 26px`, and a flex item of
                    // the scroller: when the view overflows it shrinks to its
                    // min-content, the field's borders, input padding and line.
                    .h(tk.px(26.))
                    .min_h(tk.px(filter_min_height(tk.scale)))
                    .px(tk.px(8.))
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .rounded(tk.px(crate::ui::modal::RADIUS_SM))
                    .border_1()
                    .border_color(tk.c(|t| t.divider))
                    .bg(tk.c(|t| t.control_fill_secondary))
                    .text_size(tk.text_px(12.))
                    .on_key_down(cx.listener(Self::filter_key))
                    .child(
                        Icon::new(IconName::Search)
                            .with_size(tk.px(12.))
                            .text_color(tk.c(|t| t.text_tertiary)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            // `.scm-filter-input`: 12px on a `normal` line,
                            // the type at its exact zoomed size (`PX3-N7`), no
                            // side padding of its own (PX-H15).
                            .child(
                                Input::new(&self.filter)
                                    .appearance(false)
                                    .small()
                                    .px(px(0.))
                                    .text_size(px(12. * tk.scale))
                                    .line_height(relative(NORMAL_LINE)),
                            ),
                    )
                    // `.scm-filter-clear`: a `<button>` while the filter has text.
                    .when(git::scm_filter_active(&self.state.filter), |d| {
                        let (hover, primary) = (tk.c(|t| t.hover), tk.c(|t| t.text_primary));
                        let clear = div()
                            .id("scm-filter-clear")
                            .test_support()
                            .relative()
                            .flex_none()
                            .size(tk.px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(tk.px(4.))
                            .cursor_pointer()
                            .text_size(tk.text_px(14.))
                            .text_color(tk.c(|t| t.text_tertiary))
                            .hover(move |s| s.bg(hover).text_color(primary))
                            .gtk_tooltip("Clear filter (Esc)")
                            .child("\u{d7}");
                        let press = keyed::press(cx, |this, w, cx| this.clear_filter(w, cx));
                        d.child(self.control(
                            clear,
                            "scm-filter-clear".into(),
                            Keys::Button,
                            press,
                            &tk,
                            window,
                            cx,
                        ))
                    })
            })
        };
        let no_match = || {
            (empty == git::ScmEmpty::NoMatch).then(|| {
                div()
                    .id("scm-no-match")
                    .test_support()
                    .p(tk.px(16.))
                    .text_center()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(
                        "No changed files match the filter"
                            .test_text("No changed files match the filter"),
                    )
            })
        };
        let gutter = tk.px(tk.t.scrollbar().gutter);
        let sections = |guttered: bool, window: &mut Window, cx: &mut Context<Self>| {
            let banner = self.render_banner(&summary, &tk, window, cx);
            let commit = self.render_commit(&summary, &tk, window, cx);
            let this = &*self;
            let list = frac_rows::column(&rows, shown.clone(), &tk, |k, height| {
                this.render_line(&lines[k].0, lines[k].1, height, &tk, window, cx)
            });
            let above: Vec<_> = above.iter().map(|k| stub(*k, cx)).collect();
            let below: Vec<_> = below.iter().map(|k| stub(*k, cx)).collect();
            // `.sidebar-view { overflow-y: auto }`: the whole view scrolls,
            // laid out with the bar's gutter once it overflows.
            div()
                .id("scm-view")
                .test_support()
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .when(guttered, |d| d.pr(gutter))
                .children(banner)
                .child(commit)
                .children(filter(window, cx))
                .child(
                    div()
                        .flex_none()
                        .children(above)
                        .child(list)
                        .children(below),
                )
                .children(no_match())
                .when(clean, |d| {
                    d.child(
                        div()
                            .id("scm-clean")
                            .test_support()
                            .p(tk.px(16.))
                            .text_center()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child("Working tree clean".test_text("Working tree clean")),
                    )
                })
        };
        let (plain, guttered) = (sections(false, window, cx), sections(true, window, cx));
        root.child(crate::ui::scrollbar::with_vertical(
            crate::ui::scrollbar::auto_gutter(&self.scroll, plain, guttered),
            "scm-vbar",
            &self.scroll,
            &tk,
        ))
    }
}

/// A `.scm-filter`'s min-content height in design px: two borders, the
/// input's 2px padding and its `normal` 12px line.
fn filter_min_height(zoom: f32) -> f32 {
    2. * crate::domain::dialog::webkit_hairline(zoom)
        + 4.
        + crate::domain::dialog::webkit_normal_line(12., zoom)
}

/// A file row's id: its element's and its Tab stop's.
fn row_id(section: Section, path: &str) -> String {
    format!("scm-row-{}-{path}", section.key())
}

/// A section header's id: its element's and its Tab stop's.
fn header_id(section: Section) -> String {
    format!("scm-section-{}", section.key())
}

/// A tree folder's id: its element's and its Tab stop's.
fn folder_id(section: Section, dir: &str) -> String {
    format!("scm-folder-{}-{dir}", section.key())
}
