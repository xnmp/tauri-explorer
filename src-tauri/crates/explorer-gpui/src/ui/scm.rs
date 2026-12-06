//! Source Control panel (`ScmSidebarView.svelte`, `ScmSection.svelte`,
//! `ScmCommitPanel.svelte`): branch line, commit message with Amend, and the
//! Merge / Staged / Changes / Untracked sections of the pane's folder, each
//! with per-row and section-wide stage and unstage actions. Loads
//! and mutations run off the UI thread; loads are ticketed through
//! [`ScmState`], and mutations run one at a time per panel.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::git::{
    self as git, branch_label, can_commit, commit_request, op_label, row_actions, section_actions,
    section_paths, split_path, RowAction, Section,
};
use crate::domain::wire;
use crate::model::git::{self as model, ScmState};
use crate::ui::pane::ToastKind;
use crate::ui::theme::Tokens;

/// Default panel width (`SCM_PANEL_WIDTH.default`).
pub const SCM_PANEL_WIDTH: f32 = 280.0;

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

pub struct ScmPanel {
    state: ScmState,
    message: Entity<TextareaState>,
    _message_sub: Subscription,
    filter: Entity<InputState>,
    _filter_sub: Subscription,
    load_task: Option<Task<()>>,
    /// Held by the running mutation; the next one waits for it.
    ops: Rc<futures::lock::Mutex<()>>,
    scroll: ScrollHandle,
}

impl EventEmitter<ScmEvent> for ScmPanel {}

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
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changes\u{2026}"));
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
            ops: Rc::default(),
            scroll: ScrollHandle::new(),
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

    /// Escape in the filter clears it and keeps the full list.
    fn filter_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" && crate::domain::git::scm_filter_active(&self.state.filter)
        {
            cx.stop_propagation();
            self.state.filter.clear();
            self.filter.update(cx, |f, cx| f.set_value("", window, cx));
            cx.notify();
        }
    }

    /// Loads (or reloads) the summary for the pane's folder `dir`.
    pub fn load(&mut self, dir: &str, cx: &mut Context<Self>) {
        let ticket = self.state.request(dir);
        let dir = dir.to_string();
        let job = cx
            .background_executor()
            .spawn(async move { model::load_scm(&dir) });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if this.state.apply(ticket, result) {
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
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let dir = self.state.dir().to_string();
        self.load(&dir, cx);
    }

    /// Runs `action` on repo-relative `paths`.
    pub fn act(&mut self, action: RowAction, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        match action {
            RowAction::Stage => self.mutate("Stage", move |root| model::stage(root, &paths), cx),
            RowAction::Unstage => {
                self.mutate("Unstage", move |root| model::unstage(root, &paths), cx)
            }
            // Not offered (see `offered`).
            RowAction::Discard => {}
        }
    }

    /// Runs a repository mutation after any earlier one, then reloads.
    /// Failures toast as "<label> failed: <error>".
    fn mutate(
        &mut self,
        label: &'static str,
        op: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.state.repo_root().map(str::to_string) else {
            return;
        };
        let ops = self.ops.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _turn = ops.lock().await;
            let result = background.spawn(async move { op(&root) }).await;
            this.update(cx, |this, cx| {
                if let Err(e) = result {
                    cx.emit(ScmEvent::Toast(
                        ToastKind::Error,
                        format!("{label} failed: {e}"),
                    ));
                }
                cx.emit(ScmEvent::RepoChanged);
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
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
        cx.spawn_in(window, async move |this, cx| {
            let _turn = ops.lock().await;
            let amend = request.amend;
            let result = background
                .spawn(async move { model::commit(&root, &request) })
                .await;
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
                cx.emit(ScmEvent::RepoChanged);
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    fn button(
        &self,
        id: String,
        label: &'static str,
        icon: IconName,
        destructive: bool,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let hover = tk.c(|t| t.hover);
        div()
            .id(SharedString::from(id))
            .test_support()
            .flex_none()
            .p(tk.px(3.))
            .rounded(px(4.))
            .hover(move |s| s.bg(hover))
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx))
            .child(
                Icon::new(icon)
                    .with_size(tk.px(13.))
                    .text_color(if destructive {
                        tk.c(|t| t.critical)
                    } else {
                        tk.c(|t| t.text_secondary)
                    }),
            )
    }

    fn action_button(
        &self,
        id: String,
        action: RowAction,
        section: Section,
        paths: Vec<String>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let untracked = section == Section::Untracked;
        let (label, icon, destructive) = match action {
            RowAction::Stage => ("Stage", IconName::Plus, false),
            RowAction::Unstage => ("Unstage", IconName::Minus, false),
            RowAction::Discard if untracked => ("Remove file", IconName::Trash, true),
            RowAction::Discard => ("Discard changes", IconName::Undo2, true),
        };
        self.button(id, label, icon, destructive, tk)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.act(action, paths.clone(), cx);
            }))
            .into_any_element()
    }

    fn render_section(
        &self,
        section: Section,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = self.state.rows(section);
        if rows.is_empty() && !section.always_shown() {
            return None;
        }
        let expanded = self.state.expanded(section);
        let key = section.key();
        let owned: Vec<git::GitFileEntry> = rows.into_iter().cloned().collect();
        let header_actions: Vec<AnyElement> = section_actions(section)
            .iter()
            .filter(|a| offered(**a))
            .filter_map(|action| {
                let paths = section_paths(section, &owned, *action);
                (!paths.is_empty()).then(|| {
                    let id = format!("scm-{}-all-{key}", action_key(*action));
                    self.action_button(id, *action, section, paths, tk, cx)
                })
            })
            .collect();
        let header = div()
            .id(SharedString::from(format!("scm-section-{key}")))
            .test_support()
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .px(tk.px(8.))
            .h(tk.px(26.))
            .text_size(tk.px(11.))
            .text_color(tk.c(|t| t.text_secondary))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.state.toggle_section(section);
                cx.notify();
            }))
            .child(
                Icon::new(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .with_size(tk.px(10.)),
            )
            .child(div().flex_1().child(section.label().to_uppercase()))
            .children(header_actions)
            .child(
                div()
                    .px(tk.px(6.))
                    .rounded(px(8.))
                    .bg(tk.c(|t| t.hover))
                    .child(owned.len().to_string()),
            );
        let rows_el = expanded.then(|| {
            div().flex().flex_col().children(
                owned
                    .iter()
                    .map(|row| self.render_row(section, row, tk, cx)),
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .child(header)
                .children(rows_el)
                .into_any_element(),
        )
    }

    fn render_row(
        &self,
        section: Section,
        row: &git::GitFileEntry,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (dir, name) = split_path(&row.path);
        let colour = tk.c(|t| t.git_color(git::tone(row.status)));
        let key = section.key();
        let actions: Vec<AnyElement> = row_actions(section, row.status)
            .into_iter()
            .filter(|a| offered(*a))
            .map(|action| {
                let id = format!("scm-{}-{key}-{}", action_key(action), row.path);
                self.action_button(id, action, section, vec![row.path.clone()], tk, cx)
            })
            .collect();
        let hover = tk.c(|t| t.hover);
        let tip: SharedString = wire::display(&row.path).into();
        let root = self.state.repo_root().unwrap_or_default().to_string();
        let history = (section != Section::Untracked).then(|| {
            let (root, path) = (root.clone(), row.path.clone());
            self.button(
                format!("scm-history-{key}-{}", row.path),
                "Show history for this file",
                IconName::Calendar,
                false,
                tk,
            )
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                cx.emit(ScmEvent::ShowHistory {
                    root: root.clone(),
                    path: path.clone(),
                });
            }))
            .into_any_element()
        });
        let (diff_root, diff_path) = (root, row.path.clone());
        let staged = section == Section::Staged;
        div()
            .id(SharedString::from(format!("scm-row-{key}-{}", row.path)))
            .test_support()
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                cx.emit(ScmEvent::OpenDiff {
                    root: diff_root.clone(),
                    path: diff_path.clone(),
                    staged,
                });
            }))
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .pl(tk.px(22.))
            .pr(tk.px(6.))
            .h(tk.px(24.))
            .text_size(tk.px(12.))
            .hover(move |s| s.bg(hover))
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(tk.px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().flex_none().child(wire::display(name)))
                    .child(
                        div()
                            .min_w_0()
                            .text_ellipsis()
                            .overflow_hidden()
                            .text_color(tk.c(|t| t.text_tertiary))
                            .child(wire::display(dir)),
                    ),
            )
            .children(history)
            .children(actions)
            .child(
                div()
                    .flex_none()
                    .w(tk.px(14.))
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .text_color(colour)
                    .child(git::letter(row.status).test_text(git::letter(row.status))),
            )
            .into_any_element()
    }

    fn render_commit(
        &self,
        summary: &git::GitStatusSummary,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let message = self.message.read(cx).value().to_string();
        let enabled = can_commit(summary, &message, self.state.amend);
        let amend = self.state.amend;
        let accent = tk.c(|t| t.accent);
        div()
            .flex()
            .flex_col()
            .gap(tk.px(6.))
            .p(tk.px(8.))
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .child(
                div()
                    .id("scm-branch")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .text_size(tk.px(11.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(Icon::new(IconName::GitBranch).with_size(tk.px(12.)))
                    .child({
                        let label = branch_label(summary);
                        label.clone().test_text(label)
                    }),
            )
            .child(Textarea::new(&self.message).h(tk.px(52.)))
            .children(self.state.commit_error.clone().map(|e| {
                div()
                    .id("scm-commit-error")
                    .test_support()
                    .text_size(tk.px(11.))
                    .text_color(tk.c(|t| t.critical))
                    .child(e.clone().test_text(e))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("scm-amend")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(4.))
                            .text_size(tk.px(12.))
                            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                this.set_amend(!amend, w, cx)
                            }))
                            .child(
                                div()
                                    .size(tk.px(12.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(tk.c(|t| t.text_secondary))
                                    .when(amend, |d| d.bg(accent)),
                            )
                            .child("Amend"),
                    )
                    .child(
                        div()
                            .id("scm-commit")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(4.))
                            .px(tk.px(10.))
                            .py(tk.px(4.))
                            .rounded(px(6.))
                            .text_size(tk.px(12.))
                            .map(|d| {
                                if enabled {
                                    d.bg(accent)
                                        .text_color(tk.c(|t| t.text_on_accent))
                                        .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                            this.commit(false, w, cx)
                                        }))
                                } else {
                                    d.bg(tk.c(|t| t.hover))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                }
                            })
                            .child(Icon::new(IconName::Check).with_size(tk.px(12.)))
                            .child(if amend { "Commit (Amend)" } else { "Commit" }),
                    ),
            )
            .into_any_element()
    }

    fn render_banner(&self, summary: &git::GitStatusSummary, tk: &Tokens) -> Option<AnyElement> {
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
        Some(
            div()
                .id("scm-op-banner")
                .test_support()
                .flex()
                .flex_col()
                .p(tk.px(8.))
                .bg(tk.c(|t| t.caution.mix_transparent(12.0)))
                .text_size(tk.px(12.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{label} in progress")),
                )
                .child(div().text_color(tk.c(|t| t.text_secondary)).child(detail))
                .into_any_element(),
        )
    }
}

/// Discard and Remove need the WebView's `git_discard` safety (contained,
/// link-refusing removal), which is not yet shared with this shell, so their
/// buttons are not offered.
fn offered(action: RowAction) -> bool {
    action != RowAction::Discard
}

fn action_key(action: RowAction) -> &'static str {
    match action {
        RowAction::Stage => "stage",
        RowAction::Unstage => "unstage",
        RowAction::Discard => "discard",
    }
}

impl Render for ScmPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let root = div()
            .id("scm-panel")
            .test_support()
            .w(tk.px(SCM_PANEL_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(tk.c(|t| t.divider))
            .bg(tk.c(|t| t.card_secondary))
            .text_color(tk.c(|t| t.text_primary));
        let note = |title: &str, hint: Option<&str>| {
            let title = title.to_string();
            div()
                .id("scm-empty")
                .test_support()
                .flex()
                .flex_col()
                .items_center()
                .gap(tk.px(8.))
                .p(tk.px(20.))
                .text_size(tk.px(13.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.clone().test_text(title)),
                )
                .children(hint.map(|h| {
                    div()
                        .text_size(tk.px(12.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(h.to_string())
                }))
                .into_any_element()
        };
        if self.state.pending() {
            return root.child(note("Loading git status\u{2026}", None));
        }
        let Some(summary) = self.state.summary().cloned() else {
            let error = self.state.load_error.clone().unwrap_or_default();
            return root.child(note("Git status failed", Some(&error)));
        };
        if !summary.is_repo {
            return root.child(note(
                "Not a git repository",
                Some("The current folder isn't tracked by git."),
            ));
        }
        let sections: Vec<AnyElement> = Section::ALL
            .iter()
            .filter_map(|s| self.render_section(*s, &tk, cx))
            .collect();
        let pending = self.state.pending_count();
        let visible: usize = Section::ALL.iter().map(|s| self.state.rows(*s).len()).sum();
        let empty = git::scm_empty_state(pending, visible, &self.state.filter);
        let clean = empty == git::ScmEmpty::Clean;
        let filter = git::show_scm_filter(pending, &self.state.filter).then(|| {
            div()
                .id("scm-filter")
                .test_support()
                .px(tk.px(8.))
                .pt(tk.px(6.))
                .on_key_down(cx.listener(Self::filter_key))
                .child(Input::new(&self.filter).small())
        });
        let no_match = (empty == git::ScmEmpty::NoMatch).then(|| {
            div()
                .id("scm-no-match")
                .test_support()
                .p(tk.px(16.))
                .text_center()
                .text_size(tk.px(12.))
                .text_color(tk.c(|t| t.text_secondary))
                .child(
                    "No changed files match the filter"
                        .test_text("No changed files match the filter"),
                )
        });
        root.children(self.render_banner(&summary, &tk))
            .child(self.render_commit(&summary, &tk, cx))
            .children(filter)
            .child(
                div()
                    .id("scm-sections")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(sections)
                    .children(no_match)
                    .when(clean, |d| {
                        d.child(
                            div()
                                .id("scm-clean")
                                .test_support()
                                .p(tk.px(16.))
                                .text_center()
                                .text_size(tk.px(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child("Working tree clean".test_text("Working tree clean")),
                        )
                    }),
            )
    }
}
