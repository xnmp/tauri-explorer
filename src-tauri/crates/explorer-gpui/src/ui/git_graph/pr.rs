//! GitHub PRs in the commit graph (`GitGraphCommitRow.svelte` PR badges,
//! `GitGraphPrDetail.svelte`, the PR dialog of `GitGraphDialogs.svelte`, the
//! status strip of `GitGraphBanners.svelte`, `state/git-pr-session.svelte.ts`;
//! #448, #459, #468, #521, #525, #1082, #1847):
//! - badges beside local and remote branch chips, from the repository's open
//!   PRs (read on every reload), which also feed base-update merge muting;
//! - the inline PR dropdown under a row (body, CI, failed checks and their
//!   logs, review, comments, review threads, Open on GitHub, Merge/Approve);
//! - the create/merge/approve confirmation dialog, whose outcome belongs to
//!   the repository (`ui::git_pr`) and so survives the graph.

use std::collections::{HashMap, HashSet};

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::git_graph::{OpenPrBase, RefChips};
use crate::domain::git_pr::{
    ci_status_label, detail_comments, index_by_branch, pr_badge, pr_badge_label, pr_description,
    pr_repository_slug, review_decision_label, submit_blocked, thread_anchor, Ci, PrActionKind,
};
use crate::model::github::{FailedCiCheck, MergeMethod, PrInfo, PrRequest};
use crate::ui::app_state::AppState;
use crate::ui::field::{AreaResize, Field, TextField};
use crate::ui::git_pr;
use crate::ui::pane::ToastKind;
use crate::ui::theme::Tokens;

use super::{GitGraphView, GraphEvent};

/// The PR purple (`#a371f7`) and the draft grey (`#8b949e`).
const PR_PURPLE: u32 = 0xa371f7;
const DRAFT_GREY: u32 = 0x8b949e;

/// The failed checks of the PR whose dropdown is open.
enum Checks {
    Loading(u64),
    Ready(u64, Vec<FailedCiCheck>),
    Failed(u64, String),
}

/// One failed check's log, for the open dropdown's PR.
struct CheckLog {
    pr: u64,
    check: FailedCiCheck,
    result: Option<Result<String, String>>,
}

/// `<textarea rows="4">` (`GitGraphDialogs.svelte:190`).
const PR_DESCRIPTION_ROWS: usize = 4;

/// The open confirmation.
struct PrDialog {
    kind: PrActionKind,
    repo_slug: String,
    head_branch: String,
    pr_number: u64,
    title: Entity<InputState>,
    base: Entity<InputState>,
    /// `<textarea rows="4">`: Enter adds a line (`KIT-4`).
    body: Entity<TextareaState>,
    /// The description's `resize: vertical` grip (`KIT-A-R1`).
    body_resize: Entity<AreaResize>,
    method: MergeMethod,
    retry_acknowledged: bool,
    /// Submitted; closes once its mutation ends without an error.
    submitted: bool,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
pub(super) struct PrPanel {
    by_branch: HashMap<String, PrInfo>,
    badges_ticket: u64,
    badges_task: Option<Task<()>>,
    /// The last [`git_pr::RepoPrs::published`] applied.
    seen_published: u64,
    /// The open dropdown: the row it hangs under and its PR.
    detail: Option<(String, PrInfo)>,
    checks: Option<Checks>,
    log: Option<CheckLog>,
    ticket: u64,
    side_task: Option<Task<()>>,
    dialog: Option<PrDialog>,
    context_busy: bool,
    context_error: Option<String>,
}

impl PrPanel {
    pub(super) fn new(root: &str, cx: &App) -> PrPanel {
        PrPanel {
            seen_published: git_pr::repo(root, cx).published,
            ..PrPanel::default()
        }
    }

    pub(super) fn detail_oid(&self) -> Option<&str> {
        self.detail.as_ref().map(|(oid, _)| oid.as_str())
    }

    fn close_detail(&mut self) {
        self.detail = None;
        self.checks = None;
        self.log = None;
        self.side_task = None;
    }
}

impl GitGraphView {
    fn pr_busy(&self, cx: &App) -> bool {
        self.pr.context_busy || git_pr::repo(self.graph.root(), cx).mutation.busy
    }

    /// The open PR dialog's Title and Base branch inputs and its
    /// Description textarea (tests type into them).
    pub fn pr_dialog_inputs(&self) -> Option<([Entity<InputState>; 2], Entity<TextareaState>)> {
        self.pr
            .dialog
            .as_ref()
            .map(|d| ([d.title.clone(), d.base.clone()], d.body.clone()))
    }

    /// "Create pull request…" for a branch-scoped menu: disabled while a PR
    /// action runs or when the branch already has an open PR.
    pub(super) fn create_pr_item(
        &self,
        branch: Option<&str>,
        cx: &App,
    ) -> Option<crate::domain::git_pr::CreatePrItem> {
        crate::domain::git_pr::create_pr_item(
            branch,
            self.pr_busy(cx),
            branch
                .and_then(|b| self.pr.by_branch.get(b))
                .map(|pr| pr.number),
        )
    }

    /// Reads the repository's open PRs again (`reloadBadges`, every reload).
    pub(super) fn reload_pr_badges(&mut self, cx: &mut Context<Self>) {
        self.pr.badges_ticket += 1;
        let ticket = self.pr.badges_ticket;
        let github = AppState::get(cx).github.clone();
        let work = crate::ui::mutations::tracked(github.open_prs(self.graph.root().into()), cx);
        self.pr.badges_task = Some(cx.spawn(async move |this, cx| {
            let prs = work.await;
            this.update(cx, |this, cx| {
                if this.pr.badges_ticket == ticket {
                    this.apply_prs(prs, cx);
                }
            })
            .ok();
        }));
    }

    fn apply_prs(&mut self, prs: Vec<PrInfo>, cx: &mut Context<Self>) {
        // Base-update merge muting (#527) follows the real open PRs.
        let bases = prs
            .iter()
            .map(|pr| OpenPrBase {
                number: pr.number,
                head_ref: pr.head_ref.clone(),
                base_ref: pr.base_ref.clone(),
                base_remote: pr.base_remote.clone(),
            })
            .collect();
        self.pr.by_branch = index_by_branch(prs, |pr| pr.head_ref.as_str(), |pr| pr.number);
        self.set_open_prs(bases, cx);
    }

    /// A repository PR state change (`ui::git_pr`): fresh badges after a
    /// mutation, the dropdown following its PR, the dialog closing once its
    /// mutation succeeded.
    pub(super) fn sync_pr_repo(&mut self, cx: &mut Context<Self>) {
        let repo = git_pr::repo(self.graph.root(), cx);
        if repo.published > self.pr.seen_published {
            self.pr.seen_published = repo.published;
            // A badge read already in flight predates the mutation.
            self.pr.badges_ticket += 1;
            self.pr.badges_task = None;
            self.apply_prs(repo.prs, cx);
            if let Some((oid, open)) = self.pr.detail.take() {
                let number = open.number;
                match self.pr.by_branch.values().find(|pr| pr.number == number) {
                    Some(updated) => self.pr.detail = Some((oid, updated.clone())),
                    None => self.pr.close_detail(),
                }
            }
        }
        if let Some(dialog) = self.pr.dialog.as_mut() {
            if dialog.submitted && !repo.mutation.busy {
                if repo.mutation.error.is_none() {
                    self.pr.dialog = None;
                } else {
                    dialog.submitted = false;
                }
            }
        }
        cx.notify();
    }

    /// The badge toggles its dropdown under row `oid`; another badge or a
    /// commit's details take its place (`togglePrDetail`).
    pub(super) fn toggle_pr_detail(&mut self, oid: &str, pr: PrInfo, cx: &mut Context<Self>) {
        self.graph.cancel_merge_base();
        let same = self
            .pr
            .detail
            .as_ref()
            .is_some_and(|(o, open)| o == oid && open.number == pr.number);
        self.pr.close_detail();
        if !same {
            let prev = self.graph.selected_row();
            self.graph.close_detail();
            if let Some(row) = prev {
                self.invalidate_row_height(row);
            }
            self.open_pr_detail(oid.to_string(), pr, cx);
        }
        self.sync_list_reset();
        cx.notify();
    }

    fn open_pr_detail(&mut self, oid: String, pr: PrInfo, cx: &mut Context<Self>) {
        let number = pr.number;
        let failing = pr.ci_status.as_deref() == Some("failure");
        self.pr.detail = Some((oid, pr));
        if !failing {
            return;
        }
        self.pr.ticket += 1;
        let ticket = self.pr.ticket;
        self.pr.checks = Some(Checks::Loading(number));
        let github = AppState::get(cx).github.clone();
        let work = crate::ui::mutations::tracked(
            github.failed_checks(self.graph.root().into(), number),
            cx,
        );
        self.pr.side_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this.pr.ticket != ticket {
                    return;
                }
                this.pr.checks = Some(match result {
                    Ok(checks) => Checks::Ready(number, checks),
                    Err(e) => Checks::Failed(number, e),
                });
                this.sync_list_reset();
                cx.notify();
            })
            .ok();
        }));
    }

    fn open_check_log(&mut self, check: FailedCiCheck, cx: &mut Context<Self>) {
        let Some((_, pr)) = &self.pr.detail else {
            return;
        };
        let number = pr.number;
        self.pr.ticket += 1;
        let ticket = self.pr.ticket;
        self.pr.log = Some(CheckLog {
            pr: number,
            check: check.clone(),
            result: None,
        });
        let github = AppState::get(cx).github.clone();
        let work =
            crate::ui::mutations::tracked(github.check_log(self.graph.root().into(), check), cx);
        self.pr.side_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this.pr.ticket != ticket {
                    return;
                }
                if let Some(log) = this.pr.log.as_mut() {
                    log.result = Some(result);
                }
                this.sync_list_reset();
                cx.notify();
            })
            .ok();
        }));
        self.sync_list_reset();
        cx.notify();
    }

    /// Closes the PR dropdown (opening commit details does).
    pub(super) fn close_pr_detail(&mut self) {
        self.pr.close_detail();
    }

    // ── Dialog ────────────────────────────────────────────────────────────

    /// "Create pull request…" (#1847): reads the repository identity, then
    /// opens the confirmation for `branch`.
    pub(super) fn open_create_pr(
        &mut self,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pr_busy(cx) {
            return;
        }
        self.pr.context_busy = true;
        self.pr.context_error = None;
        git_pr::clear(self.graph.root(), cx);
        let github = AppState::get(cx).github.clone();
        let work = crate::ui::mutations::tracked(github.repo_slug(self.graph.root().into()), cx);
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let slug = work.await;
            cx.update_window(window_handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.pr.context_busy = false;
                    match slug {
                        Ok(slug) => {
                            this.show_pr_dialog(PrActionKind::Create, slug, branch, 0, window, cx)
                        }
                        Err(e) => this.pr.context_error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Merge PR / Approve PR in the dropdown (`openAction`).
    fn open_pr_action(
        &mut self,
        kind: PrActionKind,
        pr: &PrInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pr_busy(cx) {
            return;
        }
        let Some(slug) = pr_repository_slug(&pr.html_url, pr.number) else {
            cx.emit(GraphEvent::Toast(
                ToastKind::Error,
                "Cannot determine this PR's GitHub repository".into(),
            ));
            return;
        };
        git_pr::clear(self.graph.root(), cx);
        self.show_pr_dialog(kind, slug, String::new(), pr.number, window, cx);
    }

    fn show_pr_dialog(
        &mut self,
        kind: PrActionKind,
        repo_slug: String,
        head_branch: String,
        pr_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = cx.new(|cx| InputState::new(window, cx));
        let base = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. main"));
        let body = cx.new(|cx| TextareaState::new(window, cx));
        // The dialog is a `<form>`: Enter in Title or Base branch submits it
        // (implicit submission, refused while the submit button is
        // disabled), Enter in the description textarea adds a line
        // (`GitGraphDialogs.svelte:181-191`).
        let mut subs: Vec<Subscription> = [&title, &base]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this, _, ev: &InputEvent, cx| {
                    if let InputEvent::PressEnter { .. } = ev {
                        this.submit_pr_dialog(cx);
                    }
                    cx.notify()
                })
            })
            .collect();
        subs.push(cx.subscribe(&body, |_, _, _: &InputEvent, cx| cx.notify()));
        // Only in the tab the window shows: it was read asynchronously,
        // and its tab may have been left meanwhile (RN-9).
        let shown = self
            .owner
            .as_ref()
            .is_none_or(|o| crate::ui::modal::owner_shown(o, window, cx));
        if kind == PrActionKind::Create && shown {
            title.update(cx, |s, cx| s.focus(window, cx));
        }
        self.overlay_menu = None;
        self.pr.dialog = Some(PrDialog {
            kind,
            repo_slug,
            head_branch,
            pr_number,
            title,
            base,
            body,
            body_resize: cx.new(|_| AreaResize::default()),
            method: MergeMethod::Squash,
            retry_acknowledged: false,
            submitted: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Where the keyboard goes when the graph gets it: an open create
    /// dialog's Title (`Modal`'s initial focus, again when its tab is back),
    /// else the graph.
    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        match &self.pr.dialog {
            Some(d) if d.kind == PrActionKind::Create => d.title.read(cx).focus_handle(cx),
            _ => self.focus.clone(),
        }
    }

    fn submit_pr_dialog(&mut self, cx: &mut Context<Self>) {
        let root = self.graph.root().to_string();
        let repo = git_pr::repo(&root, cx);
        let Some(dialog) = self.pr.dialog.as_mut() else {
            return;
        };
        let title = dialog.title.read(cx).value().to_string();
        let base = dialog.base.read(cx).value().to_string();
        if self.pr.context_busy
            || submit_blocked(
                &repo.mutation,
                dialog.retry_acknowledged,
                dialog.kind,
                &title,
                &base,
            )
        {
            return;
        }
        let request = match dialog.kind {
            PrActionKind::Create => PrRequest::Create {
                repo_slug: dialog.repo_slug.clone(),
                head_branch: dialog.head_branch.clone(),
                title: title.trim().to_string(),
                body: dialog.body.read(cx).value().to_string(),
                base: base.trim().to_string(),
            },
            PrActionKind::Merge => PrRequest::Merge {
                repo_slug: dialog.repo_slug.clone(),
                pr_number: dialog.pr_number,
                method: dialog.method,
            },
            PrActionKind::Approve => PrRequest::Approve {
                repo_slug: dialog.repo_slug.clone(),
                pr_number: dialog.pr_number,
            },
        };
        let checked = dialog.retry_acknowledged;
        dialog.retry_acknowledged = false;
        let kind = dialog.kind;
        if git_pr::run(&root, kind, request, checked, cx) {
            if let Some(dialog) = self.pr.dialog.as_mut() {
                dialog.submitted = true;
            }
        }
        cx.notify();
    }

    fn close_pr_dialog(&mut self, cx: &mut Context<Self>) {
        if git_pr::repo(self.graph.root(), cx).mutation.busy {
            return;
        }
        self.pr.dialog = None;
        cx.notify();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    /// The PR badges of a row: one per local branch with an open PR, then one
    /// per remote-only branch whose PR no local chip of the row already
    /// shows (#448).
    pub(super) fn render_pr_badges_for_head(
        &self,
        commit_oid: &str,
        head: &str,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pr = self.pr.by_branch.get(head)?;
        Some(self.render_pr_badge(commit_oid, pr, tk, cx))
    }

    pub(super) fn render_pr_badge_for_remote(
        &self,
        commit_oid: &str,
        branch: &str,
        chips: &RefChips,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pr = self.pr.by_branch.get(branch)?;
        let row_numbers: HashSet<u64> = chips
            .heads
            .iter()
            .filter_map(|h| self.pr.by_branch.get(&h.name).map(|p| p.number))
            .collect();
        (!row_numbers.contains(&pr.number)).then(|| self.render_pr_badge(commit_oid, pr, tk, cx))
    }

    fn render_pr_badge(
        &self,
        oid: &str,
        pr: &PrInfo,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let badge = pr_badge(
            pr.draft,
            pr.ci_status.as_deref(),
            pr.review_decision.as_deref(),
            pr.comment_count,
        );
        let hue: Hsla = match (pr.draft, badge.ci) {
            (true, _) => rgb(DRAFT_GREY).into(),
            (false, Some(Ci::Success)) => tk.c(|t| t.success),
            (false, Some(Ci::Failure)) => tk.c(|t| t.critical),
            (false, Some(Ci::Pending)) => tk.c(|t| t.caution),
            (false, None) => rgb(PR_PURPLE).into(),
        };
        let text: Hsla = match (pr.draft, badge.ci) {
            (false, Some(Ci::Success)) => tk.c(|t| t.status_text.success),
            (false, Some(Ci::Failure)) => tk.c(|t| t.status_text.critical),
            (false, Some(Ci::Pending)) => tk.c(|t| t.status_text.caution),
            _ => hue,
        };
        let tinted = badge.ci.is_some() && !pr.draft;
        let fill = hue.opacity(if tinted { 0.14 } else { 0.15 });
        let hover = hue.opacity(if tinted { 0.24 } else { 0.25 });
        let border = hue.opacity(if tinted { 0.32 } else { 0.30 });
        let open = self
            .pr
            .detail
            .as_ref()
            .is_some_and(|(o, p)| o == oid && p.number == pr.number);
        let label = pr_badge_label(pr.number);
        let row_oid = oid.to_string();
        let snapshot = pr.clone();
        div()
            .id(SharedString::from(format!("graph-pr-{oid}-{}", pr.number)))
            .test_support()
            .flex_none()
            .flex()
            .items_center()
            .gap(tk.px(3.))
            .px(tk.px(6.))
            .py(tk.px(1.))
            .rounded(tk.px(8.))
            .border_1()
            .border_color(if open { text } else { border })
            .bg(fill)
            .text_color(text)
            .text_size(tk.text_px(11.))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.dismiss_overlay_menu(cx);
                    this.toggle_pr_detail(&row_oid, snapshot.clone(), cx);
                }),
            )
            .child(label.clone().test_text(label))
            .children(badge.review_glyph.map(|g| div().child(g.test_text(g))))
            .children(badge.comment_count.map(|n| {
                let text = format!("\u{1f5e8} {n}");
                div()
                    .ml(tk.px(3.))
                    .font_weight(FontWeight::BOLD)
                    .child(text.clone().test_text(text))
            }))
            .into_any_element()
    }

    /// The status strip (`.pr-actions-toolbar`): progress, the last result,
    /// or (while no dialog shows it) the last error.
    pub(super) fn render_pr_status(
        &self,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let repo = git_pr::repo(self.graph.root(), cx);
        let busy = self.pr.context_busy || repo.mutation.busy;
        let status = if busy {
            Some("GitHub PR action in progress\u{2026}".to_string())
        } else {
            repo.mutation.status()
        };
        let error = self
            .pr
            .context_error
            .clone()
            .or(repo.mutation.error)
            .filter(|_| self.pr.dialog.is_none());
        if status.is_none() && error.is_none() {
            return None;
        }
        Some(
            div()
                .id("graph-pr-status")
                .test_support()
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .px(tk.px(8.))
                .py(tk.px(4.))
                .border_b_1()
                .border_color(tk.c(|t| t.surface_stroke))
                .text_size(tk.text_px(12.))
                .children(status.map(|s| div().child(s.clone().test_text(s))))
                .children(error.map(|e| {
                    div()
                        .text_color(tk.c(|t| t.status_text.critical))
                        .child(e.clone().test_text(e))
                }))
                .into_any_element(),
        )
    }

    /// The PR dropdown under row `oid`, when it is open there.
    pub(super) fn render_pr_detail(
        &self,
        oid: &str,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (open_oid, pr) = self.pr.detail.as_ref()?;
        if open_oid != oid {
            return None;
        }
        let pr = pr.clone();
        let busy = self.pr_busy(cx);
        let primary = tk.c(|t| t.text_primary);
        let secondary = tk.c(|t| t.text_secondary);
        let tertiary = tk.c(|t| t.text_tertiary);
        let critical = tk.c(|t| t.status_text.critical);
        let purple: Hsla = rgb(PR_PURPLE).into();
        let caption = tk.text_px(11.);
        let line = |text: String| {
            div()
                .text_color(secondary)
                .child(text.clone().test_text(text))
        };
        let label = |text: &'static str| {
            div()
                .text_color(tertiary)
                .mr(tk.px(2.))
                .child(text.test_text(text))
        };

        let button = |id: &'static str, text: &'static str, disabled: bool| {
            div()
                .id(id)
                .test_support()
                // `.pr-detail-open`, `.prompt-btn`: `<button>`s.
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .px(tk.px(12.))
                .py(tk.px(5.))
                .rounded(tk.px(6.))
                .border_1()
                .border_color(tk.c(|t| t.divider))
                .text_color(primary)
                .when(disabled, |d| d.opacity(0.5))
                .when(!disabled, |d| d.cursor_pointer())
                .child(text.test_text(text))
        };
        let merge_pr = pr.clone();
        let approve_pr = pr.clone();
        let disabled = busy || pr.draft;
        let url = pr.html_url.clone();
        let mut head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(tk.px(6.))
            .child({
                let n = format!("#{}", pr.number);
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(purple)
                    .child(n.clone().test_text(n))
            })
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(primary)
                    .child(pr.title.clone().test_text(pr.title.clone())),
            );
        if pr.draft {
            let grey: Hsla = rgb(DRAFT_GREY).into();
            head = head.child(
                div()
                    .px(tk.px(5.))
                    .rounded(tk.px(6.))
                    .border_1()
                    .border_color(grey.opacity(0.3))
                    .bg(grey.opacity(0.15))
                    .text_color(grey)
                    .text_size(caption)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Draft".test_text("Draft")),
            );
        }
        head = head
            .child(
                div()
                    .id("graph-pr-open")
                    .test_support()
                    .ml_auto()
                    .flex_none()
                    .px(tk.px(10.))
                    .py(tk.px(3.))
                    .rounded(tk.px(6.))
                    .border_1()
                    .border_color(purple.opacity(0.3))
                    .bg(purple.opacity(0.12))
                    .hover(move |s| s.bg(purple.opacity(0.22)))
                    .text_color(purple)
                    .text_size(caption)
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        // Host-pinned to github.com, as the WebView's opener is.
                        if url.starts_with("https://github.com/") {
                            let open = AppState::get(cx).url_opener.clone();
                            if let Err(e) = open(&url, cx) {
                                cx.emit(GraphEvent::Toast(ToastKind::Error, e));
                            }
                        }
                    }))
                    .child("Open on GitHub \u{2197}".test_text("Open on GitHub \u{2197}")),
            )
            .child(
                button("graph-pr-merge", "Merge PR", disabled).when(!disabled, |d| {
                    d.on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                        this.open_pr_action(PrActionKind::Merge, &merge_pr, w, cx)
                    }))
                }),
            )
            .child(
                button("graph-pr-approve", "Approve PR", disabled).when(!disabled, |d| {
                    d.on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                        this.open_pr_action(PrActionKind::Approve, &approve_pr, w, cx)
                    }))
                }),
            );

        let mut body: Vec<AnyElement> = vec![head.into_any_element()];
        if let Some(text) = pr_description(pr.body.as_deref()) {
            body.push(
                div()
                    .id("graph-pr-body")
                    .test_support()
                    .max_h(tk.px(140.))
                    .overflow_y_scroll()
                    .text_color(secondary)
                    .line_height(relative(1.4))
                    .child(text.clone().test_text(text))
                    .into_any_element(),
            );
        }
        if let Some(ci) = ci_status_label(pr.ci_status.as_deref()) {
            let color = match Ci::parse(pr.ci_status.as_deref()) {
                Some(Ci::Success) => tk.c(|t| t.status_text.success),
                Some(Ci::Failure) => critical,
                _ => tk.c(|t| t.status_text.caution),
            };
            body.push(
                div()
                    .flex()
                    .child(label("CI:"))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(ci.test_text(ci)),
                    )
                    .into_any_element(),
            );
        }
        if pr.ci_status.as_deref() == Some("failure") {
            match &self.pr.checks {
                Some(Checks::Loading(n)) if *n == pr.number => {
                    body.push(line("Loading failed checks\u{2026}".into()).into_any_element())
                }
                Some(Checks::Failed(n, e)) if *n == pr.number => {
                    let text = format!("Could not load failed checks: {e}");
                    body.push(
                        div()
                            .text_color(critical)
                            .child(text.clone().test_text(text))
                            .into_any_element(),
                    )
                }
                Some(Checks::Ready(n, checks)) if *n == pr.number && !checks.is_empty() => {
                    let crit = tk.c(|t| t.critical);
                    body.push(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(tk.px(6.))
                            .children(checks.iter().map(|check| {
                                let c = check.clone();
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-pr-check-{}",
                                        check.job_id
                                    )))
                                    .test_support()
                                    .px(tk.px(7.))
                                    .py(tk.px(2.))
                                    .rounded(tk.px(5.))
                                    .border_1()
                                    .border_color(crit.opacity(0.35))
                                    .bg(crit.opacity(0.12))
                                    .hover(move |s| s.bg(crit.opacity(0.22)))
                                    .text_color(critical)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.open_check_log(c.clone(), cx)
                                    }))
                                    .child(check.name.clone().test_text(check.name.clone()))
                            }))
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }
        if let Some(log) = self.pr.log.as_ref().filter(|l| l.pr == pr.number) {
            let content: AnyElement = match &log.result {
                None => line("Loading failed check log\u{2026}".into()).into_any_element(),
                Some(Err(e)) => {
                    let text = format!("Could not load CI check log: {e}");
                    div()
                        .text_color(critical)
                        .child(text.clone().test_text(text))
                        .into_any_element()
                }
                Some(Ok(text)) => div()
                    .id("graph-pr-log-text")
                    .test_support()
                    .max_h(tk.px(300.))
                    .overflow_y_scroll()
                    .p(tk.px(8.))
                    .text_color(secondary)
                    .bg(tk.c(|t| t.card_secondary.over(t.background)))
                    .child(text.clone().test_text(text.clone()))
                    .into_any_element(),
            };
            body.push(
                div()
                    .id("graph-pr-log")
                    .test_support()
                    .rounded(tk.px(6.))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke).opacity(0.7))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(tk.px(8.))
                            .py(tk.px(4.))
                            .text_color(primary)
                            .bg(tk.c(|t| t.card.over(t.background)))
                            .child(
                                div().font_weight(FontWeight::BOLD).child(
                                    log.check.name.clone().test_text(log.check.name.clone()),
                                ),
                            )
                            .child(
                                div()
                                    .id("graph-pr-log-close")
                                    .test_support()
                                    .text_color(tertiary)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pr.log = None;
                                        this.sync_list_reset();
                                        cx.notify();
                                    }))
                                    .child("\u{2715}"),
                            ),
                    )
                    .child(content)
                    .into_any_element(),
            );
        }
        if let Some(review) = review_decision_label(pr.review_decision.as_deref()) {
            body.push(
                div()
                    .flex()
                    .text_color(secondary)
                    .child(label("Review:"))
                    .child(div().child(review.test_text(review)))
                    .into_any_element(),
            );
        }
        let now = AppState::now_ms();
        let comments = detail_comments(
            pr.comments.iter().map(|c| {
                (
                    c.author.as_deref(),
                    Some(c.created_at.as_str()),
                    c.body.as_str(),
                )
            }),
            now,
        );
        // `.pr-detail-thread-anchor { font-family: var(--font-mono, monospace) }`.
        let anchor_font = crate::ui::theme::css_monospace(cx);
        let comment_el =
            |author: String, time: Option<String>, anchor: Option<String>, text: String| {
                div()
                    .border_l_2()
                    .border_color(purple.opacity(0.4))
                    .pl(tk.px(8.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(tk.px(6.))
                            .mb(tk.px(2.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(primary)
                                    .child(author.clone().test_text(author)),
                            )
                            .children(time.map(|t| {
                                div()
                                    .text_color(tertiary)
                                    .text_size(caption)
                                    .child(t.clone().test_text(t))
                            }))
                            .children(anchor.map(|a| {
                                div()
                                    .font_family(anchor_font.clone())
                                    .text_color(tertiary)
                                    .text_size(caption)
                                    .child(a.clone().test_text(a))
                            })),
                    )
                    .child(
                        div()
                            .text_color(secondary)
                            .line_height(relative(1.4))
                            .child(text.clone().test_text(text)),
                    )
            };
        if !comments.is_empty() {
            body.push(
                div()
                    .id("graph-pr-comments")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap(tk.px(8.))
                    .max_h(tk.px(220.))
                    .overflow_y_scroll()
                    .children(
                        comments
                            .into_iter()
                            .map(|c| comment_el(c.author, c.time, None, c.body)),
                    )
                    .into_any_element(),
            );
        } else if let Some(n) = pr.comment_count.filter(|n| *n > 0) {
            body.push(
                div()
                    .flex()
                    .text_color(secondary)
                    .child(label("Comments:"))
                    .child(div().child(n.to_string().test_text(n.to_string())))
                    .into_any_element(),
            );
        }
        let threads: AnyElement = match &pr.review_threads {
            None => line("Sign in to GitHub to view review threads.".into()).into_any_element(),
            Some(threads) if threads.is_empty() => {
                line("No review threads.".into()).into_any_element()
            }
            Some(threads) => div()
                .id("graph-pr-thread-list")
                .flex()
                .flex_col()
                .gap(tk.px(8.))
                .max_h(tk.px(280.))
                .overflow_y_scroll()
                .children(threads.iter().enumerate().map(|(i, thread)| {
                    let (state, color): (&'static str, Hsla) = if thread.resolved {
                        ("Resolved", rgb(0x22c55e).into())
                    } else {
                        ("Open", rgb(0xf59e0b).into())
                    };
                    div()
                        .id(SharedString::from(format!("graph-pr-thread-{i}")))
                        .test_support()
                        .border_l_2()
                        .border_color(tk.c(|t| t.accent).opacity(0.6))
                        .pl(tk.px(8.))
                        .child(
                            div().flex().child(
                                div()
                                    .mb(tk.px(5.))
                                    .px(tk.px(6.))
                                    .py(tk.px(1.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(color.opacity(0.55))
                                    .text_color(color)
                                    .text_size(caption)
                                    .font_weight(FontWeight::BOLD)
                                    .child(state.test_text(state)),
                            ),
                        )
                        .children(thread.comments.iter().map(|c| {
                            comment_el(
                                c.author.clone().unwrap_or_else(|| "(unknown)".into()),
                                None,
                                thread_anchor(c.path.as_deref(), c.line),
                                c.body.clone(),
                            )
                            .mt(tk.px(7.))
                        }))
                }))
                .into_any_element(),
        };
        body.push(
            div()
                .id("graph-pr-threads")
                .test_support()
                .mt(tk.px(10.))
                .flex()
                .flex_col()
                .gap(tk.px(4.))
                .child(label("Review threads"))
                .child(threads)
                .into_any_element(),
        );

        Some(
            div()
                .id("graph-pr-detail")
                .test_support()
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(4.))
                .ml(tk.px(12.))
                .my(tk.px(4.))
                .p(tk.px(10.))
                .pr(tk.px(30.))
                .rounded(tk.px(8.))
                .border_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card.over(t.background)))
                .text_size(tk.text_px(12.))
                .child(
                    div()
                        .id("graph-pr-detail-close")
                        .test_support()
                        .absolute()
                        .top(tk.px(8.))
                        .right(tk.px(10.))
                        .text_color(tertiary)
                        .text_size(caption)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.pr.close_detail();
                                this.sync_list_reset();
                                cx.notify();
                            }),
                        )
                        .child("\u{2715}"),
                )
                .children(body)
                .into_any_element(),
        )
    }

    /// The PR confirmation dialog (`GitGraphDialogs.svelte` PR `Modal`).
    pub(super) fn render_pr_dialog(
        &self,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.pr.dialog.as_ref()?;
        let repo = git_pr::repo(self.graph.root(), cx);
        let busy = repo.mutation.busy || self.pr.context_busy;
        let title_value = dialog.title.read(cx).value().to_string();
        let base_value = dialog.base.read(cx).value().to_string();
        let blocked = submit_blocked(
            &repo.mutation,
            dialog.retry_acknowledged,
            dialog.kind,
            &title_value,
            &base_value,
        );
        let secondary = tk.c(|t| t.text_secondary);
        let subtitle = |text: String| {
            div()
                .text_size(tk.text_px(12.))
                .text_color(secondary)
                .child(text.clone().test_text(text))
        };
        let field_label = |text: &'static str| {
            div()
                .mt(tk.px(8.))
                .mb(tk.px(4.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text.test_text(text))
        };
        let mut fields: Vec<AnyElement> = Vec::new();
        match dialog.kind {
            PrActionKind::Create => {
                // `.modal-card .form-field input` for the one-line fields,
                // `.pr-action-card textarea` (four rows) for the description.
                for (id, text, input) in [
                    ("graph-pr-title", "Title", &dialog.title),
                    ("graph-pr-base", "Base branch", &dialog.base),
                ] {
                    fields.push(field_label(text).into_any_element());
                    fields.push(
                        TextField::new(id, Field::Modal, input)
                            .disabled(busy)
                            .w_full()
                            .into_any_element(),
                    );
                }
                fields.push(field_label("Description").into_any_element());
                fields.push(
                    TextField::area(
                        "graph-pr-description",
                        Field::PrDescription,
                        &dialog.body,
                        PR_DESCRIPTION_ROWS,
                    )
                    .resizable(&dialog.body_resize)
                    .disabled(busy)
                    .w_full()
                    .into_any_element(),
                );
                fields.push(
                    subtitle(
                        "Push the branch before creating a PR. This creates it on the \
                         repository's selected GitHub remote."
                            .into(),
                    )
                    .mt(tk.px(8.))
                    .into_any_element(),
                );
            }
            PrActionKind::Merge => {
                fields.push(field_label("Merge method").into_any_element());
                let accent = tk.c(|t| t.accent);
                fields.push(
                    div()
                        .flex()
                        .gap(tk.px(6.))
                        .children(MergeMethod::ALL.into_iter().map(|method| {
                            let chosen = dialog.method == method;
                            let text = method.label();
                            div()
                                .id(SharedString::from(format!(
                                    "graph-pr-method-{}",
                                    text.to_lowercase().replace(' ', "-")
                                )))
                                .test_support()
                                .px(tk.px(10.))
                                .py(tk.px(4.))
                                .rounded(tk.px(6.))
                                .border_1()
                                .border_color(if chosen { accent } else { tk.c(|t| t.divider) })
                                .when(chosen, |d| d.bg(accent.opacity(0.15)))
                                .when(!busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            if let Some(dialog) = this.pr.dialog.as_mut() {
                                                dialog.method = method;
                                            }
                                            cx.notify();
                                        },
                                    ))
                                })
                                .child(text.test_text(text))
                        }))
                        .into_any_element(),
                );
                fields.push(
                    subtitle(
                        "This merges the PR on GitHub. Local branches are kept. GitHub \
                         permissions and branch protection still apply."
                            .into(),
                    )
                    .mt(tk.px(8.))
                    .into_any_element(),
                );
            }
            PrActionKind::Approve => fields.push(
                div()
                    .mt(tk.px(8.))
                    .child(
                        "Submit an approving review for this PR on GitHub?"
                            .test_text("Submit an approving review for this PR on GitHub?"),
                    )
                    .into_any_element(),
            ),
        }
        if let Some(error) = repo
            .mutation
            .error
            .clone()
            .or(self.pr.context_error.clone())
        {
            // `.modal-card .error-message`'s `modal-shake` (AUD-7).
            fields.push(
                crate::ui::motion::shake(
                    div()
                        .id("graph-pr-error")
                        .test_support()
                        .mt(tk.px(8.))
                        .text_color(tk.c(|t| t.status_text.critical))
                        .child(error.clone().test_text(error)),
                    "graph-pr-error-shake",
                    tk.px(1.),
                )
                .into_any_element(),
            );
        }
        if repo.mutation.uncertain {
            let checked = dialog.retry_acknowledged;
            let accent = tk.c(|t| t.accent);
            fields.push(
                div()
                    .id("graph-pr-retry-ack")
                    .test_support()
                    .mt(tk.px(8.))
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .when(!busy, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(dialog) = this.pr.dialog.as_mut() {
                                    dialog.retry_acknowledged = !dialog.retry_acknowledged;
                                }
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .size(tk.px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(tk.px(3.))
                            .border_1()
                            .border_color(if checked {
                                accent
                            } else {
                                tk.c(|t| t.control_stroke)
                            })
                            .when(checked, |d| {
                                d.bg(accent).text_color(white()).child("\u{2713}")
                            }),
                    )
                    .child(
                        "I checked GitHub and want to retry this action"
                            .test_text("I checked GitHub and want to retry this action"),
                    )
                    .into_any_element(),
            );
        }
        let action_label = if busy {
            "Working\u{2026}"
        } else {
            dialog.kind.button()
        };
        let accent = tk.c(|t| t.accent);
        let actions = div()
            .mt(tk.px(12.))
            .flex()
            .justify_end()
            .gap(tk.px(8.))
            .child(
                div()
                    .id("graph-pr-cancel")
                    .test_support()
                    .px(tk.px(12.))
                    .py(tk.px(5.))
                    .rounded(tk.px(6.))
                    .border_1()
                    .border_color(tk.c(|t| t.divider))
                    .when(busy, |d| d.opacity(0.5))
                    .when(!busy, |d| {
                        d.cursor_pointer().on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.close_pr_dialog(cx)),
                        )
                    })
                    .child("Cancel".test_text("Cancel")),
            )
            .child(
                div()
                    .id("graph-pr-submit")
                    .test_support()
                    .px(tk.px(12.))
                    .py(tk.px(5.))
                    .rounded(tk.px(6.))
                    .bg(accent)
                    .text_color(white())
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(blocked, |d| d.opacity(0.5))
                    .when(!blocked, |d| {
                        d.cursor_pointer().on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.submit_pr_dialog(cx)),
                        )
                    })
                    .child(action_label.test_text(action_label)),
            );
        let title = dialog.kind.title();
        let target = match dialog.kind {
            PrActionKind::Create => format!("Branch: {}", dialog.head_branch),
            _ => format!("PR #{} \u{b7} {}", dialog.pr_number, self.graph.root()),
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
                        .id("graph-pr-dialog")
                        .test_support()
                        .w(tk.px(440.))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .p(tk.px(16.))
                        .rounded(px(8.))
                        .bg(tk.c(|t| t.acrylic.over(t.background)))
                        .border_1()
                        .border_color(tk.c(|t| t.divider))
                        .shadow_xl()
                        .text_size(tk.text_px(13.))
                        .child(
                            div()
                                .text_size(tk.text_px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.test_text(title)),
                        )
                        .child(subtitle(format!("Repository: {}", dialog.repo_slug)))
                        .child(subtitle(target))
                        .children(fields)
                        .child(actions),
                )
                .into_any_element(),
        )
    }
}
