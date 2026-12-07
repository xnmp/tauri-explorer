//! Inline commit detail panel (`GitGraphCommitDetail.svelte`, #221, #402, #466, #499, #500, #510):
//! expands directly beneath the selected commit row. Left column holds optional
//! metadata and the commit message (or the editable commit box on the
//! Uncommitted Changes node); right column holds the bounded, scrollable
//! changed-files list in the app font with directory-prefix elision and
//! monospace inline per-file diffs.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::diff::{self, LineKind, ParsedDiff};
use crate::domain::git_graph::{format_graph_date_locale, GraphCommit, UNCOMMITTED_OID};
use crate::domain::wire;
use crate::model::git_graph::{self as model, ChangedFile, FileDiffState, WorkingSection};
use crate::model::git_graph_ops as ops;
use crate::ui::app_state::AppState;
use crate::ui::pane::ToastKind;
use crate::ui::theme::{mono_font, Tokens};

use super::{split_path, GitGraphView, GraphEvent};

impl GitGraphView {
    /// Ensures the uncommitted-changes inline commit textarea exists.
    pub(super) fn ensure_commit_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some((input, _)) = &self.commit_input {
            return input.clone();
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(false)
                .placeholder("Message (Ctrl+Enter to commit)")
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => {
                this.commit_error = None;
                cx.notify();
            }
            InputEvent::PressEnter {
                secondary: true, ..
            } => {
                this.commit_from_graph(cx);
            }
            _ => {}
        });
        self.commit_input = Some((input.clone(), sub));
        input
    }

    /// The inline commit box textarea, when open (tests).
    pub fn commit_message_input(&self) -> Option<Entity<TextareaState>> {
        self.commit_input.as_ref().map(|(i, _)| i.clone())
    }

    /// Label of the inline Commit button (`Commit (N)` or `Commit`).
    pub fn commit_button_label(&self) -> String {
        let count = self.staged_working_count();
        if count > 0 {
            format!("Commit ({count})")
        } else {
            "Commit".into()
        }
    }

    /// Whether the inline Commit button is currently enabled.
    pub fn commit_enabled(&self, cx: &App) -> bool {
        if self.committing || self.staged_working_count() == 0 {
            return false;
        }
        self.commit_input
            .as_ref()
            .is_some_and(|(i, _)| !i.read(cx).value().trim().is_empty())
    }

    fn staged_working_count(&self) -> usize {
        let Some(detail) = self.graph.detail() else {
            return 0;
        };
        if detail.oid != UNCOMMITTED_OID {
            return 0;
        }
        match &detail.files {
            Some(Ok(files)) => files
                .iter()
                .filter(|f| f.section == Some(WorkingSection::Staged))
                .count(),
            _ => 0,
        }
    }

    pub(super) fn toggle_file_diff(
        &mut self,
        oid: String,
        path: String,
        staged: bool,
        cx: &mut Context<Self>,
    ) {
        let row = self.graph.selected_row();
        // With the preview pane open a committed file's diff shows there
        // (`toggleFileDiff`, #366). Uncommitted files keep the inline diff:
        // the WebView hands those to the SCM store only when it owns this
        // repository, which the shell's per-pane panel does not track here.
        if oid != UNCOMMITTED_OID && AppState::get(cx).settings.show_preview_pane {
            self.graph.close_file_diff();
            self.diff_task = None;
            if let Some(r) = row {
                self.invalidate_row_height(r);
            }
            cx.emit(GraphEvent::OpenCommitDiff {
                root: self.graph.root().to_string(),
                oid,
                path,
            });
            cx.notify();
            return;
        }
        let Some(ticket) = self.graph.toggle_file_diff(&path, staged) else {
            self.diff_task = None;
            if let Some(r) = row {
                self.invalidate_row_height(r);
            }
            cx.notify();
            return;
        };
        if let Some(r) = row {
            self.invalidate_row_height(r);
        }
        let root = self.graph.root().to_string();
        let job_oid = oid.clone();
        let job_path = path.clone();
        let job = cx.background_executor().spawn(async move {
            if job_oid == UNCOMMITTED_OID {
                model::load_working_file_diff(&root, &job_path, staged)
            } else {
                model::load_commit_file_diff(&root, &job_oid, &job_path)
            }
        });
        self.diff_task = Some(cx.spawn(async move |this, cx| {
            let content = job.await;
            this.update(cx, |this, cx| {
                if this
                    .graph
                    .apply_file_diff(ticket, &oid, &path, staged, content)
                {
                    if let Some(r) = this.graph.selected_row() {
                        this.invalidate_row_height(r);
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn stage_working_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let root = self.graph.root().to_string();
        let ops_lock = self.ops.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _turn = ops_lock.lock().await;
            let job_root = root.clone();
            let result = background
                .spawn(async move { ops::stage_paths(&job_root, &paths) })
                .await;
            this.update(cx, |this, cx| {
                if let Err(e) = result {
                    cx.emit(GraphEvent::Toast(ToastKind::Error, e));
                }
                this.evict_repo_cache(cx);
                cx.emit(GraphEvent::RepoChanged);
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn unstage_working_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let root = self.graph.root().to_string();
        let ops_lock = self.ops.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _turn = ops_lock.lock().await;
            let job_root = root.clone();
            let result = background
                .spawn(async move { ops::unstage_paths(&job_root, &paths) })
                .await;
            this.update(cx, |this, cx| {
                if let Err(e) = result {
                    cx.emit(GraphEvent::Toast(ToastKind::Error, e));
                }
                this.evict_repo_cache(cx);
                cx.emit(GraphEvent::RepoChanged);
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn commit_from_graph(&mut self, cx: &mut Context<Self>) {
        if !self.commit_enabled(cx) {
            return;
        }
        let Some((input, _)) = &self.commit_input else {
            return;
        };
        let message = input.read(cx).value().trim().to_string();
        if message.is_empty() {
            return;
        }
        self.committing = true;
        self.commit_error = None;
        let root = self.graph.root().to_string();
        let ops_lock = self.ops.clone();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _turn = ops_lock.lock().await;
            let job_root = root.clone();
            let result = background
                .spawn(async move { ops::commit_staged(&job_root, &message) })
                .await;
            this.update(cx, |this, cx| {
                this.committing = false;
                match result {
                    Ok(_) => {
                        this.commit_error = None;
                        // Reset the commit box after a successful commit; the
                        // next open creates a fresh empty textarea.
                        this.commit_input = None;
                        cx.emit(GraphEvent::Toast(
                            ToastKind::Success,
                            "Committed changes".into(),
                        ));
                    }
                    Err(e) => {
                        this.commit_error = Some(e.clone());
                        cx.emit(GraphEvent::Toast(ToastKind::Error, e));
                    }
                }
                this.evict_repo_cache(cx);
                cx.emit(GraphEvent::RepoChanged);
                this.reload(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Renders the inline detail block directly below the expanded commit row.
    pub(super) fn render_inline_detail(
        &mut self,
        commit: &GraphCommit,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let detail = self.graph.detail()?.clone();
        if detail.oid != commit.oid {
            return None;
        }
        let synthetic = commit.oid == UNCOMMITTED_OID;
        let show_meta = AppState::get(cx).store.git_graph.show_detail_meta;
        let mono = mono_font(cx);

        let left_col: AnyElement = if !synthetic {
            let parents = if commit.parents.is_empty() {
                "\u{2014}".to_string()
            } else {
                commit
                    .parents
                    .iter()
                    .map(|p| p.chars().take(8).collect::<String>())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let merge_note = (commit.parents.len() > 1)
                .then(|| format!(" (merge of {} parents)", commit.parents.len()));
            let date_str = format_graph_date_locale(
                commit.author_time,
                AppState::now_ms(),
                model::system_date_locale(),
            );
            let meta_block = show_meta.then(|| {
                let commit_line = format!("Commit: {}", commit.oid);
                let parents_line =
                    format!("Parents: {parents}{}", merge_note.as_deref().unwrap_or(""));
                let author_line =
                    format!("Author: {} <{}>", commit.author_name, commit.author_email);
                let date_line = format!("Date: {date_str}");
                div()
                    .id("graph-detail-meta")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap(tk.px(2.))
                    .text_size(tk.px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(
                        div()
                            .font_family(mono.clone())
                            .child(commit_line.clone().test_text(commit_line)),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .child(parents_line.clone().test_text(parents_line)),
                    )
                    .child(div().child(author_line.clone().test_text(author_line)))
                    .child(div().child(date_line.clone().test_text(date_line)))
            });
            div()
                .flex_none()
                .w(tk.px(260.))
                .max_w(relative(0.4))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(4.))
                .children(meta_block)
                .child(
                    div()
                        .text_size(tk.px(12.))
                        .text_color(tk.c(|t| t.text_primary))
                        .font_weight(FontWeight::MEDIUM)
                        .child(commit.summary.trim_start().to_string()),
                )
                .into_any_element()
        } else {
            let input = self.ensure_commit_input(window, cx);
            let enabled = self.commit_enabled(cx);
            let btn_label = self.commit_button_label();
            let err = self.commit_error.clone();
            div()
                .id("graph-commit-box")
                .test_support()
                .flex_none()
                .w(tk.px(260.))
                .max_w(relative(0.4))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(6.))
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        this.graph.close_detail();
                        this.focus(w, cx);
                        cx.notify();
                        cx.stop_propagation();
                    } else if e.keystroke.key == "enter"
                        && (e.keystroke.modifiers.control || e.keystroke.modifiers.platform)
                    {
                        this.commit_from_graph(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .id("graph-commit-message")
                        .test_support()
                        .min_h(tk.px(48.))
                        .child(Textarea::new(&input).h(tk.px(52.))),
                )
                .children(err.map(|e| {
                    div()
                        .text_size(tk.px(11.))
                        .text_color(tk.c(|t| t.critical))
                        .child(e)
                }))
                .child(
                    div().flex().justify_end().child(
                        div()
                            .id("graph-commit-btn")
                            .test_support()
                            .px(tk.px(12.))
                            .py(tk.px(4.))
                            .rounded(tk.px(4.))
                            .bg(tk.c(|t| t.accent))
                            .text_color(white())
                            .text_size(tk.px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .when(!enabled, |d| d.opacity(0.5))
                            .when(enabled, |d| {
                                d.cursor_pointer().on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.commit_from_graph(cx);
                                    },
                                ))
                            })
                            .child(btn_label),
                    ),
                )
                .into_any_element()
        };

        let oid = commit.oid.clone();
        let files_col: AnyElement = match &detail.files {
            None => div()
                .text_color(tk.c(|t| t.text_secondary))
                .child("Loading changed files\u{2026}")
                .into_any_element(),
            Some(Err(e)) => div()
                .text_color(tk.c(|t| t.critical))
                .child(e.clone())
                .into_any_element(),
            Some(Ok(files)) if synthetic => {
                if files.is_empty() {
                    div()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child("Working tree clean")
                        .into_any_element()
                } else {
                    let mut groups = Vec::new();
                    for section in [
                        WorkingSection::Staged,
                        WorkingSection::Changes,
                        WorkingSection::Untracked,
                        WorkingSection::Merge,
                    ] {
                        let section_files: Vec<&ChangedFile> = files
                            .iter()
                            .filter(|f| f.section == Some(section))
                            .collect();
                        if section_files.is_empty() {
                            continue;
                        }
                        let all_paths: Vec<String> =
                            section_files.iter().map(|f| f.path.clone()).collect();
                        let is_staged = section.is_staged();
                        let section_id = match section {
                            WorkingSection::Staged => "staged",
                            WorkingSection::Changes => "changes",
                            WorkingSection::Untracked => "untracked",
                            WorkingSection::Merge => "merge",
                        };
                        let rows: Vec<AnyElement> = section_files
                            .into_iter()
                            .map(|f| {
                                self.render_file_entry(
                                    &oid,
                                    f,
                                    detail.open_diff.as_ref(),
                                    Some(is_staged),
                                    tk,
                                    &mono,
                                    cx,
                                )
                            })
                            .collect();
                        groups.push(
                            div()
                                .id(SharedString::from(format!(
                                    "graph-stage-group-{section_id}"
                                )))
                                .test_support()
                                .flex()
                                .flex_col()
                                .gap(tk.px(2.))
                                .mb(tk.px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(tk.px(6.))
                                        .text_size(tk.px(11.))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(section.label()),
                                        )
                                        .child(div().child(all_paths.len().to_string()))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "graph-stage-all-{section_id}"
                                                )))
                                                .test_support()
                                                .ml_auto()
                                                .px(tk.px(6.))
                                                .rounded(tk.px(3.))
                                                .border_1()
                                                .border_color(tk.c(|t| t.divider))
                                                .text_color(tk.c(|t| t.text_secondary))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        if is_staged {
                                                            this.unstage_working_paths(
                                                                all_paths.clone(),
                                                                cx,
                                                            );
                                                        } else {
                                                            this.stage_working_paths(
                                                                all_paths.clone(),
                                                                cx,
                                                            );
                                                        }
                                                    },
                                                ))
                                                .child(if is_staged {
                                                    "Unstage all"
                                                } else {
                                                    "Stage all"
                                                }),
                                        ),
                                )
                                .children(rows),
                        );
                    }
                    div()
                        .id("graph-detail-files")
                        .test_support()
                        .flex()
                        .flex_col()
                        .max_h(tk.px(320.))
                        .overflow_y_scroll()
                        .track_scroll(&self.detail_files_scroll)
                        .children(groups)
                        .into_any_element()
                }
            }
            Some(Ok(files)) => {
                let rows: Vec<AnyElement> = files
                    .iter()
                    .map(|f| {
                        self.render_file_entry(
                            &oid,
                            f,
                            detail.open_diff.as_ref(),
                            None,
                            tk,
                            &mono,
                            cx,
                        )
                    })
                    .collect();
                div()
                    .id("graph-detail-files")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap(tk.px(2.))
                    .max_h(tk.px(320.))
                    .overflow_y_scroll()
                    .track_scroll(&self.detail_files_scroll)
                    .children(rows)
                    .into_any_element()
            }
        };

        Some(
            div()
                .id("graph-detail")
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .items_start()
                .gap(tk.px(18.))
                .px(tk.px(12.))
                .py(tk.px(10.))
                .mr(tk.px(14.))
                .mb(tk.px(6.))
                .rounded(tk.px(6.))
                .border_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card_secondary))
                .text_size(tk.px(12.))
                .child(left_col)
                .child(div().flex_1().min_w_0().child(files_col))
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_file_entry(
        &self,
        oid: &str,
        file: &ChangedFile,
        open_diff: Option<&FileDiffState>,
        working_staged: Option<bool>,
        tk: &Tokens,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = format!("{} {}", file.status, wire::display(&file.path));
        // One line (#500): directory prefix truncates first, basename keeps
        // its full width until it alone overflows (`flex-none` + `max-w-full`).
        // Uses the regular app font (#499), NOT monospace!
        let (dir, name) = split_path(&file.path);
        let staged = working_staged.unwrap_or(false);
        let is_open = open_diff.is_some_and(|d| d.path == file.path && d.staged == staged);
        let hover = tk.c(|t| t.hover);
        let oid_click = oid.to_string();
        let path_click = file.path.clone();
        let full_path = wire::display(&file.path);
        let tooltip_path: SharedString = full_path.clone().into();
        let status_color = match file.status.as_str() {
            "A" => rgb(0x22c55e).into(),
            "M" => rgb(0xd4a017).into(),
            "D" => rgb(0xef4444).into(),
            "R" | "C" => rgb(0x60a5fa).into(),
            "T" => rgb(0xa78bfa).into(),
            _ => tk.c(|t| t.accent),
        };
        let stage_btn = working_staged.map(|is_staged| {
            let p = file.path.clone();
            let btn_id = if is_staged {
                format!("graph-unstage-{}", file.path)
            } else {
                format!("graph-stage-{}", file.path)
            };
            div()
                .id(SharedString::from(btn_id))
                .test_support()
                .flex_none()
                .px(tk.px(4.))
                .rounded(tk.px(3.))
                .text_color(tk.c(|t| t.text_tertiary))
                .hover(move |s| s.bg(hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if is_staged {
                        this.unstage_working_paths(vec![p.clone()], cx);
                    } else {
                        this.stage_working_paths(vec![p.clone()], cx);
                    }
                }))
                .child(if is_staged { "\u{2212}" } else { "+" })
        });
        let diff_block = open_diff
            .filter(|d| d.path == file.path && d.staged == staged)
            .map(|diff_state| render_file_diff(diff_state, tk, mono));
        let file_row_id = if working_staged == Some(true) {
            format!("graph-file-staged-{}", file.path)
        } else {
            format!("graph-file-{}", file.path)
        };
        let file_name_id = if working_staged == Some(true) {
            format!("graph-file-name-staged-{}", file.path)
        } else {
            format!("graph-file-name-{}", file.path)
        };
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(4.))
                    .min_w_0()
                    .child(
                        div()
                            .id(SharedString::from(file_row_id))
                            .test_support()
                            .flex()
                            .flex_1()
                            .items_center()
                            .gap(tk.px(8.))
                            .h(tk.px(20.))
                            .px(tk.px(4.))
                            .rounded(tk.px(4.))
                            .min_w_0()
                            .cursor_pointer()
                            .when(is_open, |d| d.bg(hover))
                            .when(!is_open, |d| d.hover(move |s| s.bg(hover)))
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tooltip_path.clone())
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle_file_diff(
                                    oid_click.clone(),
                                    path_click.clone(),
                                    staged,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .flex_none()
                                    .w(tk.px(14.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(status_color)
                                    .child(file.status.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child(
                                        div()
                                            .flex_shrink(1.)
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .text_color(tk.c(|t| t.text_tertiary))
                                            .child(wire::display(dir)),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(file_name_id))
                                            .test_support()
                                            .flex_none()
                                            .max_w_full()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(wire::display(name).test_text(text)),
                                    ),
                            ),
                    )
                    .children(stage_btn),
            )
            .children(diff_block)
            .into_any_element()
    }
}

/// Inline monospace unified diff block (`GitGraphCommitDetail.svelte` `.file-diff`, #221, #499).
fn render_file_diff(state: &FileDiffState, tk: &Tokens, mono: &SharedString) -> AnyElement {
    let body: AnyElement = match &state.content {
        None => div()
            .px(tk.px(10.))
            .py(tk.px(6.))
            .text_color(tk.c(|t| t.text_tertiary))
            .child("Loading diff\u{2026}")
            .into_any_element(),
        Some(Err(e)) => div()
            .px(tk.px(10.))
            .py(tk.px(6.))
            .text_color(tk.c(|t| t.critical))
            .child(e.clone())
            .into_any_element(),
        Some(Ok(parsed)) => render_parsed_diff(parsed, tk, mono),
    };
    div()
        .id("graph-file-diff")
        .test_support()
        .ml(tk.px(22.))
        .my(tk.px(4.))
        .max_h(tk.px(240.))
        .overflow_y_scroll()
        .rounded(tk.px(4.))
        .border_1()
        .border_color(tk.c(|t| t.divider))
        .bg(tk.c(|t| t.background))
        .child(body)
        .into_any_element()
}

fn render_parsed_diff(parsed: &ParsedDiff, tk: &Tokens, mono: &SharedString) -> AnyElement {
    if parsed.binary {
        return div()
            .px(tk.px(10.))
            .py(tk.px(6.))
            .text_color(tk.c(|t| t.text_tertiary))
            .child("Binary file changed")
            .into_any_element();
    }
    let lines = diff::visible_lines(parsed);
    if lines.is_empty() {
        return div()
            .px(tk.px(10.))
            .py(tk.px(6.))
            .text_color(tk.c(|t| t.text_tertiary))
            .child("No changes to display")
            .into_any_element();
    }
    let mut add_bg: Hsla = rgb(0x22c55e).into();
    add_bg.a = 0.12;
    let mut rem_bg: Hsla = rgb(0xef4444).into();
    rem_bg.a = 0.12;
    let hunk_bg = tk.c(|t| t.hover);
    div()
        .id("graph-file-diff-lines")
        .test_support()
        .flex()
        .flex_col()
        .font_family(mono.clone())
        .text_size(tk.px(11.))
        .children(lines.into_iter().map(|line| {
            let (bg, sigil) = match line.kind {
                LineKind::Add => (Some(add_bg), "+"),
                LineKind::Remove => (Some(rem_bg), "\u{2212}"),
                LineKind::Hunk => (Some(hunk_bg), "@"),
                _ => (None, " "),
            };
            let old_no = line.old_line.map(|n| n.to_string()).unwrap_or_default();
            let new_no = line.new_line.map(|n| n.to_string()).unwrap_or_default();
            let tagged = format!("{sigil}{}", line.text);
            div()
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when_some(bg, |d, c| d.bg(c))
                .when(line.kind == LineKind::Hunk, |d| {
                    d.text_color(tk.c(|t| t.text_tertiary))
                })
                .child(
                    div()
                        .flex_none()
                        .w(tk.px(30.))
                        .pr(tk.px(4.))
                        .text_right()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(old_no),
                )
                .child(
                    div()
                        .flex_none()
                        .w(tk.px(30.))
                        .pr(tk.px(4.))
                        .text_right()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(new_no),
                )
                .child(
                    div()
                        .flex_none()
                        .w(tk.px(14.))
                        .text_center()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(sigil),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(line.text.clone().test_text(tagged)),
                )
        }))
        .into_any_element()
}
