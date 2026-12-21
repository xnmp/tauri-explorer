//! Inline commit detail panel (`GitGraphCommitDetail.svelte`, #221, #402, #466, #499, #500, #510):
//! expands directly beneath the selected commit row. Left column holds optional
//! metadata and the commit message (or the editable commit box on the
//! Uncommitted Changes node); right column holds the bounded, scrollable
//! changed-files list in the app font with directory-prefix elision and
//! monospace inline per-file diffs.

use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::diff::{self, LineKind, ParsedDiff};
use crate::domain::git_graph::{format_graph_date_locale, GraphCommit, UNCOMMITTED_OID};
use crate::domain::wire;
use crate::model::git_graph::{self as model, ChangedFile, FileDiffState, WorkingSection};
use crate::model::git_graph_ops as ops;
use crate::ui::app_state::AppState;
use crate::ui::field::{self, Placeholder as _};
use crate::ui::pane::ToastKind;
use crate::ui::theme::{css_monospace, Tokens};

use super::{split_path, GitGraphView, GraphEvent};
use crate::ui::tooltip::TooltipExt as _;

/// `.commit-box-input`'s height: `rows="2"` at the textarea's normal line
/// height (Inter, 14px: 17px a line) plus 6px padding and a 1px border
/// on each side.
pub const COMMIT_BOX_HEIGHT: f32 = 48.;
/// Its row: Inter 14px's normal line.
const BOX_LINE: f32 = 17.;
/// Its `min-height` (Chromium's grip stops there; WebKit's at its height).
pub const COMMIT_BOX_MIN_HEIGHT: f32 = 44.;
/// `.commit-detail-inline` text: `--font-size-body` at the body's 1.5 line
/// height.
const DETAIL_TEXT: f32 = 14.;
const DETAIL_LINE: f32 = 21.;
/// `--font-size-caption`.
const CAPTION: f32 = 11.;
/// `--radius-sm`.
const RADIUS_SM: f32 = 8.;

/// The commit box's resize grip being dragged (`resize: vertical`).
pub(super) struct CommitGrip;

impl Render for CommitGrip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// `.commit-detail-inline`, the box of either inline expansion (commit
/// details and the PR dropdown) right of the lanes: the window background
/// in a divider border, `--radius-sm`, 10px 14px padding, 12px right and
/// 6px bottom margins (the next row starts below them), body text and a
/// soft drop shadow.
pub(super) fn inline_card(id: &'static str, tk: &Tokens) -> base::ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .relative()
        .flex_1()
        .min_w_0()
        .px(tk.px(14.))
        .py(tk.px(10.))
        .mr(tk.px(12.))
        .mb(tk.px(6.))
        .rounded(tk.px(RADIUS_SM))
        .border_1()
        .border_color(tk.c(|t| t.divider))
        .bg(tk.c(|t| t.background))
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., 0.15),
            offset: point(px(0.), tk.px(4.)),
            blur_radius: tk.px(16.),
            spread_radius: px(0.),
            inset: false,
        }])
        .text_size(tk.text_px(DETAIL_TEXT))
        .line_height(tk.px(DETAIL_LINE))
}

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
        // `canCommit`: a message, something staged and no conflicts.
        if self.committing
            || self.staged_working_count() == 0
            || self.working_count(WorkingSection::Merge) > 0
        {
            return false;
        }
        self.commit_input
            .as_ref()
            .is_some_and(|(i, _)| !i.read(cx).value().trim().is_empty())
    }

    fn staged_working_count(&self) -> usize {
        self.working_count(WorkingSection::Staged)
    }

    fn working_count(&self, section: WorkingSection) -> usize {
        let Some(detail) = self.graph.detail() else {
            return 0;
        };
        if detail.oid != UNCOMMITTED_OID {
            return 0;
        }
        match &detail.files {
            Some(Ok(files)) => files.iter().filter(|f| f.section == Some(section)).count(),
            _ => 0,
        }
    }

    /// The inline detail's close (x) and Escape (`closeDetails`).
    pub(super) fn close_inline_detail(&mut self, cx: &mut Context<Self>) {
        let old = self.graph.selected_row();
        self.graph.close_detail();
        self.commit_grip = None;
        if let Some(r) = old {
            self.invalidate_row_height(r);
        }
        cx.notify();
    }

    /// The commit box's drawn height in design px (`rows="2"`, then its
    /// grip's).
    pub fn commit_box_height(&self) -> f32 {
        self.commit_box_height.unwrap_or(COMMIT_BOX_HEIGHT)
    }

    /// The commit box's grip moved to window y `y`: it follows the
    /// pointer, never under the engine's floor (its `rows="2"` height in
    /// WebKit, its `min-height` in Chromium).
    pub(super) fn drag_commit_grip(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some((y0, h0)) = self.commit_grip else {
            return;
        };
        let scale = Tokens::get(cx).scale;
        let floor =
            crate::ui::field::Engine::HOST.grip_floor(COMMIT_BOX_HEIGHT, COMMIT_BOX_MIN_HEIGHT);
        let next = (h0 + (y - y0) / scale).max(floor);
        if self.commit_box_height != Some(next) {
            self.commit_box_height = Some(next);
            if let Some(r) = self.graph.selected_row() {
                self.invalidate_row_height(r);
            }
            cx.notify();
        }
    }

    pub(super) fn toggle_file_diff(
        &mut self,
        oid: String,
        path: String,
        staged: bool,
        preview: bool,
        cx: &mut Context<Self>,
    ) {
        let row = self.graph.selected_row();
        // With the preview pane open a committed file's diff shows there
        // (`toggleFileDiff`, #366). Uncommitted files keep the inline diff:
        // the WebView hands those to the SCM store only when it owns this
        // repository, which the shell's per-pane panel does not track here.
        if oid != UNCOMMITTED_OID && preview {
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
        let mono = css_monospace(cx);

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
                    .gap(tk.px(3.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .word_break(WordBreak::BreakAll)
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
            // `.detail-meta-col`: 300px, at most 40%, 3px apart; the
            // message 8px below in primary text (`.detail-message`).
            div()
                .flex_none()
                .w(tk.px(300.))
                .max_w(relative(0.4))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(3.))
                .children(meta_block)
                .child(
                    div()
                        .id("graph-detail-message")
                        .test_support()
                        .mt(tk.px(8.))
                        .text_color(tk.c(|t| t.text_primary))
                        .child(commit.summary.trim_start().to_string()),
                )
                .into_any_element()
        } else {
            let input = self.ensure_commit_input(window, cx);
            input.paint_placeholder(crate::ui::theme::hsla(field::UA_PLACEHOLDER), cx);
            let enabled = self.commit_enabled(cx);
            let btn_label = self.commit_button_label();
            let err = self.commit_error.clone();
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let box_h = self.commit_box_height();
            let accent = tk.c(|t| t.accent);
            // `.commit-box-btn:disabled { opacity: .5 }` fades the button as
            // one group: each colour half itself over the panel, once.
            let panel = tk.c(|t| t.background);
            let fade = move |c: Hsla| {
                if enabled {
                    c
                } else {
                    panel.blend(c.opacity(0.5))
                }
            };
            // `.commit-box`: the meta column's box, 6px apart.
            div()
                .id("graph-commit-box")
                .test_support()
                .flex_none()
                .w(tk.px(300.))
                .max_w(relative(0.4))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(6.))
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        this.close_inline_detail(cx);
                        this.focus(w, cx);
                        cx.stop_propagation();
                    } else if e.keystroke.key == "enter"
                        && (e.keystroke.modifiers.control || e.keystroke.modifiers.platform)
                    {
                        this.commit_from_graph(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    // `.commit-box-input`: the window background, a divider
                    // border (accent while focused), `--radius-sm`, 6px 8px
                    // padding, body text on its 17px normal line from the
                    // top, two rows, `resize: vertical`, the UA placeholder.
                    div()
                        .id("graph-commit-message")
                        // A `<textarea>`'s I-beam over its padding (AUD-6).
                        .cursor_text()
                        .test_support()
                        .relative()
                        .w_full()
                        .h(tk.px(box_h))
                        .rounded(tk.px(RADIUS_SM))
                        .border_1()
                        .border_color(if focused { accent } else { tk.c(|t| t.divider) })
                        .bg(tk.c(|t| t.background))
                        .px(tk.px(8. - field::AREA_INSET))
                        .py(tk.px(6.))
                        .child(
                            Textarea::new(&input)
                                .appearance(false)
                                .xsmall()
                                // The kit's size would type 12px.
                                .text_size(tk.text_px(DETAIL_TEXT))
                                .line_height(tk.px(BOX_LINE))
                                .h(tk.px(box_h - 14.)),
                        )
                        .child(self.render_commit_grip(tk, cx)),
                )
                .children(err.map(|e| {
                    div()
                        .text_size(tk.text_px(CAPTION))
                        .text_color(rgb(0xef4444))
                        .child(e)
                }))
                .child(
                    div().flex().justify_end().child(
                        // `.commit-box-btn`: accent, white body text, 4px
                        // 12px, `--radius-sm`; disabled at half opacity.
                        div()
                            .id("graph-commit-btn")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Commit staged changes (Ctrl+Enter)")
                            .px(tk.px(12.))
                            .py(tk.px(4.))
                            .line_height(tk.px(DETAIL_LINE))
                            .rounded(tk.px(RADIUS_SM))
                            .bg(fade(accent))
                            .text_color(fade(white()))
                            .text_size(tk.text_px(DETAIL_TEXT))
                            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                            .when(enabled, |d| {
                                d.cursor_pointer().on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.commit_from_graph(cx);
                                    },
                                ))
                            })
                            .child(btn_label.clone().test_text(btn_label))
                            .a11y_disabled(!enabled),
                    ),
                )
                .into_any_element()
        };

        let oid = commit.oid.clone();
        let hover = tk.c(|t| t.hover);
        // `.detail-files { overflow-y: auto }` under the global 8px bar: the
        // list leaves the gutter once it overflows and the bar always shows.
        let gutter = tk.px(tk.t.scrollbar().gutter);
        let this = &*self;
        let files_col = |guttered: bool, cx: &mut Context<Self>| -> AnyElement {
            match &detail.files {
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
                                    this.render_file_entry(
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
                            let label = section.label().to_uppercase();
                            let count = all_paths.len().to_string();
                            // `.stage-group`: 8px apart; its head caption-size
                            // tertiary uppercase at regular weight (2px 0, 6px
                            // gaps), then the rows 3px apart (`.detail-files`);
                            // `letter-spacing: 0.04em`, the Stage all button's
                            // `normal`.
                            groups.push(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-stage-group-{section_id}"
                                    )))
                                    .test_support()
                                    .flex()
                                    .flex_col()
                                    .mb(tk.px(8.))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "graph-stage-head-{section_id}"
                                            )))
                                            .test_support()
                                            .flex()
                                            .items_center()
                                            .gap(tk.px(6.))
                                            .py(tk.px(2.))
                                            .text_size(tk.text_px(CAPTION))
                                            .letter_spacing(tk.tracking(0.04, CAPTION))
                                            .line_height(tk.px(CAPTION * 1.5))
                                            .text_color(tk.c(|t| t.text_tertiary))
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "graph-stage-label-{section_id}"
                                                    )))
                                                    .test_support()
                                                    .font_weight(FontWeight::NORMAL)
                                                    .child(label.clone().test_text(label)),
                                            )
                                            .child(div().child(count))
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "graph-stage-all-{section_id}"
                                                    )))
                                                    .test_support()
                                                    .letter_spacing(px(0.))
                                                    .ml_auto()
                                                    .px(tk.px(6.))
                                                    .rounded(tk.px(3.))
                                                    .border_1()
                                                    .border_color(tk.c(|t| t.divider))
                                                    .text_color(tk.c(|t| t.text_secondary))
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(hover))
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
                                    .child(div().flex().flex_col().gap(tk.px(3.)).children(rows)),
                            );
                        }
                        div()
                            .id("graph-detail-files")
                            .test_support()
                            .flex()
                            .flex_col()
                            .max_h(tk.px(320.))
                            .overflow_y_scroll()
                            .track_scroll(&this.detail_files_scroll)
                            .when(guttered, |d| d.pr(gutter))
                            .children(groups)
                            .into_any_element()
                    }
                }
                Some(Ok(files)) => {
                    let rows: Vec<AnyElement> = files
                        .iter()
                        .map(|f| {
                            this.render_file_entry(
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
                        .gap(tk.px(3.))
                        .max_h(tk.px(320.))
                        .overflow_y_scroll()
                        .track_scroll(&this.detail_files_scroll)
                        .when(guttered, |d| d.pr(gutter))
                        .children(rows)
                        .into_any_element()
                }
            }
        };
        let files_col = crate::ui::scrollbar::auto_gutter(
            &self.detail_files_scroll,
            files_col(false, cx),
            files_col(true, cx),
        );

        // The close (x) at 8px from the top and 10px from the right
        // (`.detail-close`); WebKitGTK draws the `<button>` with no inline
        // padding (PIX-4(c)).
        Some(
            inline_card("graph-detail", tk)
                .flex()
                .items_start()
                .gap(tk.px(18.))
                .child(left_col)
                .child(div().flex_1().min_w_0().relative().child(files_col).child(
                    crate::ui::scrollbar::vertical(
                        "graph-detail-files-vbar",
                        &self.detail_files_scroll,
                        tk,
                    ),
                ))
                .child(
                    div()
                        .id("graph-detail-close")
                        .test_support()
                        .absolute()
                        .top(tk.px(8.))
                        .right(tk.px(10.))
                        .py(tk.px(1.))
                        .text_size(tk.text_px(CAPTION))
                        .line_height(tk.px(14.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .cursor_pointer()
                        .gtk_tooltip("Close details")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.close_inline_detail(cx);
                            this.focus(w, cx);
                        }))
                        .child("\u{2715}"),
                )
                .into_any_element(),
        )
    }

    /// The commit box's corner grip: the textarea's resizer, two short
    /// diagonal strokes in tertiary text.
    fn render_commit_grip(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("graph-commit-grip")
            .test_support()
            .absolute()
            .right(tk.px(1.))
            .bottom(tk.px(1.))
            .size(tk.px(10.))
            .cursor(CursorStyle::ResizeUpDown)
            .child(crate::ui::icons::artwork_image(
                crate::ui::icons::glyph("resize-grip", tk.t.text_tertiary),
                f32::from(tk.px(10.)),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.commit_grip = Some((f32::from(e.position.y), this.commit_box_height()));
                    cx.stop_propagation();
                }),
            )
            .on_drag(CommitGrip, |_, _, _, cx| cx.new(|_| CommitGrip))
            .into_any_element()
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
        let drop = if dir.is_empty() { status_drop(cx) } else { 0. };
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
            // No `.s-U` rule: an untracked letter inherits the row text.
            _ => tk.c(|t| t.text_primary),
        };
        // `.stage-btn`: 2px around a 12px plus/minus (`stageActionIcon`'s
        // 1.5/16 strokes), tertiary, `--radius-sm`; invisible until its row
        // is hovered (`.detail-file-row:hover .stage-btn`).
        let text_primary = tk.c(|t| t.text_primary);
        let stage_btn = working_staged.map(|is_staged| {
            let p = file.path.clone();
            let btn_id = if is_staged {
                format!("graph-unstage-{}", file.path)
            } else {
                format!("graph-stage-{}", file.path)
            };
            let ink = tk.c(|t| t.text_tertiary);
            let stroke = tk.px(12. * 1.5 / 16.);
            let arm = tk.px(12. * 9. / 16.);
            let bar =
                |w: Pixels, h: Pixels| div().absolute().w(w).h(h).rounded(stroke / 2.).bg(ink);
            div()
                .id(SharedString::from(btn_id))
                .test_support()
                .group("graph-stage-btn")
                .flex_none()
                .p(tk.px(2.))
                .rounded(tk.px(RADIUS_SM))
                .opacity(0.)
                .group_hover("graph-file-row", |s| s.opacity(1.))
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
                .child(
                    div()
                        .relative()
                        .size(tk.px(12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            bar(arm, stroke)
                                .group_hover("graph-stage-btn", move |s| s.bg(text_primary)),
                        )
                        .when(!is_staged, |d| {
                            d.child(
                                bar(stroke, arm)
                                    .group_hover("graph-stage-btn", move |s| s.bg(text_primary)),
                            )
                        }),
                )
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
        // `.detail-file-row` (4px to the stage button) holding
        // `.detail-file`: 2px 4px padding, 8px gaps, `--radius-sm`, the
        // body line (25px rows). `margin: 0 -4px` pulls a working file's
        // `flex: 1` button out on both sides; a committed file's sits
        // straight in its `<li>` at `width: 100%`, where the right margin
        // does nothing, so it is only shifted 4px left.
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .group("graph-file-row")
                    .flex()
                    .items_center()
                    .gap(tk.px(4.))
                    .min_w_0()
                    .child(
                        div()
                            .id(SharedString::from(file_row_id))
                            // `.detail-file` is a `<button>`.
                            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                            .test_support()
                            .flex()
                            .flex_1()
                            .items_start()
                            .gap(tk.px(8.))
                            .py(tk.px(2.))
                            .px(tk.px(4.))
                            .ml(-tk.px(4.))
                            .mr(tk.px(if working_staged.is_some() { -4. } else { 4. }))
                            .line_height(tk.px(DETAIL_LINE))
                            .rounded(tk.px(RADIUS_SM))
                            .min_w_0()
                            .cursor_pointer()
                            .when(is_open, |d| d.bg(hover))
                            .when(!is_open, |d| d.hover(move |s| s.bg(hover)))
                            .gtk_tooltip(tooltip_path.clone())
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                // This window's pane, not the shared
                                // setting another window may have moved
                                // (#2110).
                                let preview = crate::ui::workspace_of(window.window_handle(), cx)
                                    .map_or(AppState::get(cx).settings.show_preview_pane, |w| {
                                        w.read(cx).effective_settings(cx).show_preview_pane
                                    });
                                this.toggle_file_diff(
                                    oid_click.clone(),
                                    path_click.clone(),
                                    staged,
                                    preview,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-file-status-{}",
                                        file.path
                                    )))
                                    .test_support()
                                    .flex_none()
                                    .w(tk.px(14.))
                                    .mt(tk.px(drop))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(status_color)
                                    .child(file.status.clone().test_text(file.status.clone())),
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

/// How far a root file's status letter drops below its name: `.detail-file`
/// aligns baselines and `.file-path`'s is its first item's, the empty
/// `.file-dir`, whose baseline (no line box) is synthesized at its bottom
/// edge, so the letter's baseline sits a whole line down: the letter moves
/// by the part of its line under the baseline (PIX-3(e)).
fn status_drop(cx: &App) -> f32 {
    let ts = cx.text_system();
    let id = ts.resolve_font(&gpui_kit::font(crate::ui::theme::ui_font_family(cx)));
    let size = px(DETAIL_TEXT);
    let (ascent, descent) = (
        f32::from(ts.ascent(id, size)).abs(),
        f32::from(ts.descent(id, size)).abs(),
    );
    (DETAIL_LINE - ascent - descent) / 2. + descent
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
        .text_size(tk.text_px(11.))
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
