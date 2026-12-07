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
use crate::domain::theme::Rgba;
use crate::domain::wire;
use crate::model::git::{self as model, ScmState};
use crate::ui::app_state::AppState;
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
            let op_root = root.clone();
            let result = background.spawn(async move { op(&op_root) }).await;
            cx.update(|cx| {
                cx.global_mut::<AppState>()
                    .git_graph_cache
                    .evict_repo(&root);
            });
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
                cx.emit(ScmEvent::RepoChanged);
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    /// `.row-btn`: an 18px square with a 12px icon in secondary text; a
    /// hovered button takes a visible pill (#270).
    fn button(
        &self,
        id: String,
        label: &'static str,
        icon: IconName,
        destructive: bool,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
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
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx))
            .child(Icon::new(icon).with_size(tk.px(12.)))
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

    /// `.row-actions`: the row's buttons, shown while the row is hovered
    /// (`.row:hover .row-actions { display: flex }`), over a fade into the
    /// hover fill so they never sit on the row's text.
    fn hover_actions(
        id: String,
        group: &'static str,
        right: f32,
        actions: Vec<AnyElement>,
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
            .opacity(0.)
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
            .font_family(crate::ui::theme::mono_font(cx))
            .font_weight(FontWeight::BOLD)
            .text_size(tk.px(11.))
            .text_color(crate::ui::theme::hsla(git::scm_letter_color(status, &tk.t)))
            .child(letter.test_text(letter))
            .into_any_element()
    }

    fn render_section(
        &self,
        section: Section,
        tree: bool,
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
        let hover = tk.c(|t| t.hover);
        // `.section-header`: 22px, 11px bold uppercase secondary text, a
        // 10px tertiary chevron and the count in a pill.
        let header = div()
            .id(SharedString::from(format!("scm-section-{key}")))
            .test_support()
            .relative()
            .group("scm-section")
            .flex()
            .items_center()
            .gap(tk.px(4.))
            .px(tk.px(8.))
            .h(tk.px(22.))
            .text_size(tk.px(11.))
            .font_weight(FontWeight::BOLD)
            .text_color(tk.c(|t| t.text_secondary))
            .hover(move |s| s.bg(hover))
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
                .with_size(tk.px(10.))
                .text_color(tk.c(|t| t.text_tertiary)),
            )
            .child(div().flex_1().child(section.label().to_uppercase()))
            .child(
                div()
                    .id(SharedString::from(format!("scm-count-{key}")))
                    .test_support()
                    .px(tk.px(6.))
                    .py(tk.px(1.))
                    .rounded(tk.px(10.))
                    .bg(tk.c(|t| t.hover))
                    .font_weight(FontWeight::MEDIUM)
                    .child(owned.len().to_string()),
            )
            .when(!header_actions.is_empty(), |d| {
                d.child(Self::hover_actions(
                    format!("scm-actions-section-{key}"),
                    "scm-section",
                    36.,
                    header_actions,
                    tk,
                ))
            });
        let rows_el = expanded.then(|| {
            let lines: Vec<AnyElement> = if tree {
                let collapsed = self.state.collapsed_folders();
                let filtering = git::scm_filter_active(&self.state.filter);
                git::scm_tree_rows(&owned, &collapsed, filtering)
                    .into_iter()
                    .map(|line| match line {
                        git::ScmTreeRow::Folder {
                            depth,
                            name,
                            dir,
                            paths,
                            expanded,
                        } => {
                            self.render_folder(section, depth, &name, &dir, paths, expanded, tk, cx)
                        }
                        git::ScmTreeRow::File { depth, entry } => {
                            self.render_row(section, &entry, Some(depth), tk, cx)
                        }
                    })
                    .collect()
            } else {
                owned
                    .iter()
                    .map(|row| self.render_row(section, row, None, tk, cx))
                    .collect()
            };
            // `.row-list { padding: 0 4px 4px }`.
            div()
                .flex()
                .flex_col()
                .px(tk.px(4.))
                .pb(tk.px(4.))
                .children(lines)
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
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = section.key();
        let actions: Vec<AnyElement> = section_actions(section)
            .iter()
            .filter(|a| offered(**a))
            .filter_map(|action| {
                let paths = section_paths(
                    section,
                    &paths
                        .iter()
                        .filter_map(|p| {
                            self.state
                                .rows(section)
                                .into_iter()
                                .find(|r| &r.path == p)
                                .cloned()
                        })
                        .collect::<Vec<_>>(),
                    *action,
                );
                (!paths.is_empty()).then(|| {
                    let id = format!("scm-{}-folder-{key}-{dir}", action_key(*action));
                    self.action_button(id, *action, section, paths, tk, cx)
                })
            })
            .collect();
        let hover = tk.c(|t| t.hover);
        let owned = dir.to_string();
        div()
            .id(SharedString::from(format!("scm-folder-{key}-{dir}")))
            .test_support()
            .relative()
            .group("scm-row")
            .flex()
            .items_center()
            .gap(tk.px(4.))
            .h(tk.px(22.))
            .pl(tk.px(depth as f32 * 12. + 4.))
            .pr(tk.px(8.))
            .rounded(tk.px(4.))
            .text_size(tk.px(12.))
            .text_color(tk.c(|t| t.text_secondary))
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.state.toggle_folder(&owned) {
                    cx.notify();
                }
            }))
            .children(Self::depth_guides(depth, tk))
            .child(
                Icon::new(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .with_size(tk.px(10.))
                .text_color(tk.c(|t| t.text_tertiary)),
            )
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
                    tk,
                ))
            })
            .into_any_element()
    }

    /// `.row`: 22px, the file name in 13px primary text and its folder in
    /// tertiary (flat list), or the name alone indented under its folder
    /// (tree), the hover buttons and the status letter.
    fn render_row(
        &self,
        section: Section,
        row: &git::GitFileEntry,
        depth: Option<usize>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (dir, name) = split_path(&row.path);
        let key = section.key();
        let mut actions: Vec<AnyElement> = Vec::new();
        let root = self.state.repo_root().unwrap_or_default().to_string();
        if section != Section::Untracked {
            let (root, path) = (root.clone(), row.path.clone());
            actions.push(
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
                .into_any_element(),
            );
        }
        actions.extend(
            row_actions(section, row.status)
                .into_iter()
                .filter(|a| offered(*a))
                .map(|action| {
                    let id = format!("scm-{}-{key}-{}", action_key(action), row.path);
                    self.action_button(id, action, section, vec![row.path.clone()], tk, cx)
                }),
        );
        let hover = tk.c(|t| t.hover);
        let tip: SharedString = wire::display(&row.path).into();
        let (diff_root, diff_path) = (root, row.path.clone());
        let staged = section == Section::Staged;
        let shown_name = wire::display(name);
        div()
            .id(SharedString::from(format!("scm-row-{key}-{}", row.path)))
            .test_support()
            .relative()
            .group("scm-row")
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
            .map(|d| match depth {
                Some(depth) => d.pl(tk.px(depth as f32 * 12. + 4.)).pr(tk.px(8.)),
                None => d.px(tk.px(8.)),
            })
            .h(tk.px(22.))
            .rounded(tk.px(4.))
            .text_size(tk.px(13.))
            .hover(move |s| s.bg(hover))
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
            })
            .children(depth.map(|d| Self::depth_guides(d, tk)).unwrap_or_default())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(tk.c(|t| t.text_primary))
                            .child(shown_name.clone().test_text(shown_name)),
                    )
                    .when(depth.is_none() && !dir.is_empty(), |d| {
                        d.child(
                            div()
                                .ml(tk.px(6.))
                                .min_w_0()
                                .flex_shrink(1.)
                                .text_ellipsis()
                                .overflow_hidden()
                                .text_size(tk.px(13. * 0.9))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(wire::display(dir)),
                        )
                    }),
            )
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
                    tk,
                ))
            })
            .into_any_element()
    }

    /// `.commit-panel` (`ScmCommitPanel.svelte`): the branch line with the
    /// Tree/List toggle, the message box, Amend, then a full-width Commit.
    fn render_commit(
        &self,
        summary: &git::GitStatusSummary,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let message = self.message.read(cx).value().to_string();
        let enabled = can_commit(summary, &message, self.state.amend);
        let amend = self.state.amend;
        let tree = AppState::get(cx).settings.scm_tree_view;
        let accent = tk.c(|t| t.accent);
        let toggle_hover = tk.c(|t| t.hover);
        let commit_hover = tk.c(|t| t.accent.mix(Rgba(0, 0, 0, 255), 85.0));
        div()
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
                    .text_size(tk.px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child("\u{2325}")
                    .child(div().text_color(tk.c(|t| t.text_secondary)).child({
                        let label = branch_label(summary);
                        label.clone().test_text(label)
                    }))
                    .child(
                        // `.view-toggle`: "Tree" pressed (accent), "List"
                        // plain; flips `scmTreeView`.
                        div()
                            .id("scm-view-toggle")
                            .test_support()
                            .ml_auto()
                            .px(tk.px(8.))
                            .py(tk.px(2.))
                            .rounded(tk.px(4.))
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
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(if tree {
                                    "Switch to flat list"
                                } else {
                                    "Switch to tree view"
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                AppState::update_settings(cx, |s| {
                                    s.scm_tree_view = !s.scm_tree_view
                                });
                                cx.notify();
                            }))
                            .child({
                                let label = if tree { "Tree" } else { "List" };
                                label.test_text(label)
                            }),
                    ),
            )
            .child(
                // `.commit-message`: control fill, divider border, 4px
                // radius, 8px 10px padding, 13px text, at least 52px.
                div()
                    .id("scm-message")
                    .test_support()
                    .w_full()
                    .min_h(tk.px(52.))
                    .rounded(tk.px(4.))
                    .border_1()
                    .border_color(tk.c(|t| t.divider))
                    .bg(tk.c(|t| t.control_fill))
                    .px(tk.px(10.))
                    .py(tk.px(8.))
                    .text_size(tk.px(13.))
                    .child(Textarea::new(&self.message).appearance(false).h(tk.px(34.))),
            )
            .children(self.state.commit_error.clone().map(|e| {
                div()
                    .id("scm-commit-error")
                    .test_support()
                    .px(tk.px(4.))
                    .py(tk.px(2.))
                    .text_size(tk.px(11.))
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
                            .text_size(tk.px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                this.set_amend(!amend, w, cx)
                            }))
                            .child(
                                div()
                                    .size(tk.px(13.))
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
                                            d.bg(tk.c(|t| t.control_fill))
                                                .border_color(tk.c(|t| t.control_stroke))
                                        }
                                    }),
                            )
                            .child("Amend"),
                    )
                    .child(
                        // `.commit-btn`: full width, 26px, accent, 4px
                        // radius, 12px medium; disabled at 40% opacity.
                        div()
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
                            .bg(accent)
                            .text_color(tk.c(|t| t.text_on_accent))
                            .text_size(tk.px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .map(|d| {
                                if enabled {
                                    d.cursor_pointer()
                                        .hover(move |s| s.bg(commit_hover))
                                        .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                            this.commit(false, w, cx)
                                        }))
                                } else {
                                    d.opacity(0.4)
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let lt = crate::ui::layout::tokens(window, cx);
        let base = div()
            .id("scm-panel")
            .test_support()
            .relative()
            .w(tk.px(SCM_PANEL_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .text_color(tk.c(|t| t.text_primary));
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
            base.border_r_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card_secondary))
        };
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
        let tree = AppState::get(cx).settings.scm_tree_view;
        let sections: Vec<AnyElement> = Section::ALL
            .iter()
            .filter_map(|s| self.render_section(*s, tree, &tk, cx))
            .collect();
        let pending = self.state.pending_count();
        let visible: usize = Section::ALL.iter().map(|s| self.state.rows(*s).len()).sum();
        let empty = git::scm_empty_state(pending, visible, &self.state.filter);
        let clean = empty == git::ScmEmpty::Clean;
        let filter = git::show_scm_filter(pending, &self.state.filter).then(|| {
            // `.scm-filter`: a 26px field on the secondary control fill with
            // a divider outline, its search icon and 12px text.
            div()
                .id("scm-filter")
                .test_support()
                .mx(tk.px(8.))
                .mt(tk.px(8.))
                .mb(tk.px(4.))
                .h(tk.px(26.))
                .px(tk.px(8.))
                .flex()
                .items_center()
                .gap(tk.px(6.))
                .rounded(tk.px(4.))
                .border_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.control_fill_secondary))
                .text_size(tk.px(12.))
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
                        .child(Input::new(&self.filter).appearance(false).small()),
                )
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
