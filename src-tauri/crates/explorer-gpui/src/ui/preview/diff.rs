//! The SCM diff in the preview pane (`PreviewDiffView.svelte`, #55): a row
//! clicked in the Source Control panel shows its staged or unstaged diff
//! here, with the file name, a badge and the repository-relative path, until
//! the pane's selection changes, with Open File / Stage / Unstage / Discard /
//! Close and per-hunk Stage / Unstage / Discard (`PreviewDiffLines.svelte`),
//! which the workspace hands to the panel that opened it. The text comes
//! from `explorer_platform`'s `git::git_diff`; the request rules are
//! `model::git::WorkingDiff`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{chrome, DiffRequest, PreviewEvent, PreviewView};
use crate::domain::diff::{self, LineKind};
use crate::domain::git::DiffOp;
use crate::domain::preview;
use crate::domain::theme::Rgba;
use crate::model::git::DiffTarget;
use crate::ui::keyed;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

impl PreviewView {
    /// Shows `target`'s diff, loading it.
    pub fn open_diff(&mut self, target: DiffTarget, cx: &mut Context<Self>) {
        if let Some(generation) = self.diff.request(target.clone()) {
            self.load_diff(generation, target, cx);
        }
        cx.notify();
    }

    /// Repository `root` was re-read: the diff shown from it loads again,
    /// so an edit made since appears (coalesced while one is loading).
    pub fn recheck_diff(&mut self, root: &str, cx: &mut Context<Self>) {
        // A commit's diff never changes.
        let Some(target) = self
            .diff
            .target()
            .filter(|t| t.root == root && t.commit.is_none())
            .cloned()
        else {
            return;
        };
        self.open_diff(target, cx);
    }

    pub fn close_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff.target().is_some() {
            self.diff.clear();
            self.diff_task = None;
            cx.notify();
        }
    }

    /// The diff shown, if any (tests).
    pub fn diff_target(&self) -> Option<&DiffTarget> {
        self.diff.target()
    }

    /// The drawn diff lines as `+text`, `-text`, ` text` or the hunk header
    /// (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn diff_lines(&self) -> Vec<String> {
        self.diff
            .parsed
            .as_ref()
            .map(|p| diff::visible_lines(p).into_iter().map(line_text).collect())
            .unwrap_or_default()
    }

    /// Each visible code line's text with the colours of its drawn runs
    /// (empty when it is unhighlighted) (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn diff_content_colors(&self, dark: bool) -> Vec<(String, Vec<gpui_kit::Hsla>)> {
        self.diff
            .parsed
            .as_ref()
            .map(|p| {
                diff::visible_indexed(p)
                    .into_iter()
                    .map(|(i, l)| {
                        let colors = self
                            .line_highlights(i, dark)
                            .into_iter()
                            .filter_map(|(_, s)| s.color)
                            .collect();
                        (l.text.clone(), colors)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `highlightDiffLine`'s runs for line `index`.
    fn line_highlights(
        &self,
        index: usize,
        dark: bool,
    ) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
        self.diff
            .tokens
            .get(index)
            .map(|t| crate::ui::markdown::line_highlights(t, dark))
            .unwrap_or_default()
    }

    fn load_diff(&mut self, generation: u64, target: DiffTarget, cx: &mut Context<Self>) {
        if let Some(oid) = target.commit.clone() {
            let (root, path) = (target.root.clone(), target.path.clone());
            let job = cx.background_executor().spawn(async move {
                explorer_platform::git_history::commit_file_diff_at(&root, &oid, &path)
                    .map_err(|e| e.to_string())
            });
            self.diff_task = Some(cx.spawn(async move |this, cx| {
                let result = job.await;
                this.update(cx, |this, cx| {
                    this.diff.land(generation, result);
                    cx.notify();
                })
                .ok();
            }));
            return;
        }
        let request = explorer_platform::git::git_diff(
            target.root.clone(),
            target.path.clone(),
            Some(explorer_platform::git::GitDiffOptions {
                staged: target.staged,
            }),
        );
        let work = crate::ui::mutations::tracked(crate::model::platform::spawn(request), cx);
        self.diff_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await.map_err(|e| e.to_string());
            this.update(cx, |this, cx| {
                if let Some(again) = this.diff.land(generation, result) {
                    this.open_diff(again, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The diff's buttons (`.diff-actions`) and hunk buttons emit the
    /// request; the workspace hands it to the panel that opened the diff.
    fn request(&self, request: DiffRequest, cx: &mut Context<Self>) {
        if let Some(target) = self.diff.target().cloned() {
            cx.emit(PreviewEvent::Diff(target, request));
        }
    }

    /// `vertical` is the docked frame of a top or bottom dock (None for
    /// the right dock and fullscreen).
    pub(super) fn render_diff(
        &self,
        vertical: Option<Bounds<Pixels>>,
        tk: &Tokens,
        mono: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = self.diff.target()?;
        let name = target
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&target.path)
            .to_string();
        let staged = target.staged;
        let badge = self
            .diff
            .parsed
            .as_ref()
            .map(|p| diff::subtitle(p, staged))
            .unwrap_or_else(|| {
                if staged {
                    "staged".into()
                } else {
                    "unstaged".into()
                }
            });
        let commit = target.commit.clone();
        let badge = match &commit {
            Some(oid) => format!("commit {}", oid.chars().take(7).collect::<String>()),
            None => badge,
        };
        let badge_id = match (&commit, staged) {
            (Some(_), _) => "diff-commit",
            (None, true) => "diff-staged",
            (None, false) => "diff-unstaged",
        };
        // `.diff-staged`: green 20% under #16a34a; `.diff-unstaged`: the
        // accent at 15% under the accent text; a commit's badge keeps
        // `.preview-type-badge`'s accent at 12%.
        let (badge_fg, badge_bg) = match (&commit, staged) {
            (Some(_), _) => (tk.t.status_text.accent, tk.t.accent.mix_transparent(12.0)),
            (None, true) => (
                Rgba::hex(0x16a34a),
                Rgba::hex(0x22c55e).mix_transparent(20.0),
            ),
            (None, false) => (tk.t.status_text.accent, tk.t.accent.mix_transparent(15.0)),
        };
        let added = self.diff.parsed.as_ref().is_some_and(|p| p.added);
        let lines: Vec<AnyElement> = self
            .diff
            .parsed
            .as_ref()
            .map(|p| {
                diff::visible_indexed(p)
                    .into_iter()
                    .map(|(index, line)| {
                        // A commit's diff is read-only: no hunk actions.
                        let hunk = p
                            .hunk_at(index)
                            .filter(|_| commit.is_none())
                            .map(|h| h.patch.clone());
                        self.render_line(index, line, hunk, staged, added, tk, window, cx)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let status = if self.diff.loading {
            Some("Loading diff\u{2026}".to_string())
        } else if let Some(e) = &self.diff.error {
            Some(e.clone())
        } else if self.diff.parsed.as_ref().is_some_and(|p| p.binary) {
            Some("Binary file changed".to_string())
        } else if lines.is_empty() {
            Some("No changes to display".to_string())
        } else {
            None
        };
        let divider = tk.c(|t| t.divider.over(t.background));
        let path = target.path.clone();
        let mut actions = Vec::new();
        // A historical diff offers Close alone (#366).
        if commit.is_none() {
            actions.push(self.action_button(
                "diff-open-file",
                "Open File",
                false,
                DiffRequest::OpenFile,
                tk,
                window,
                cx,
            ));
            if staged {
                actions.push(self.action_button(
                    "diff-unstage",
                    "Unstage",
                    false,
                    DiffRequest::Op(DiffOp::Unstage, None),
                    tk,
                    window,
                    cx,
                ));
            } else {
                actions.push(self.action_button(
                    "diff-stage",
                    "Stage",
                    false,
                    DiffRequest::Op(DiffOp::Stage, None),
                    tk,
                    window,
                    cx,
                ));
                if !added {
                    actions.push(self.action_button(
                        "diff-discard",
                        "Discard",
                        true,
                        DiffRequest::Op(DiffOp::Discard, None),
                        tk,
                        window,
                        cx,
                    ));
                }
            }
        }
        actions.push(self.action_button(
            "diff-close",
            "Close",
            false,
            DiffRequest::Close,
            tk,
            window,
            cx,
        ));
        let name_el = chrome::file_name(tk)
            .gtk_tooltip(path.clone())
            .child(name.clone().test_text(name));
        let badge_el = chrome::type_badge(badge_id, badge_fg, badge_bg, tk)
            .when_some(commit, |d, oid| d.gtk_tooltip(oid))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(chrome::badge_text(&badge, tk).test_text(badge));
        // `.diff-actions`: 6px apart in 6px 12px, wrapping.
        let actions_el = div()
            .id("diff-actions")
            .test_support()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(tk.px(6.))
            .px(tk.px(12.))
            .py(tk.px(6.))
            .border_b_1()
            .border_color(divider)
            .map(|d| crate::ui::bevel::strip(d, tk))
            .children(actions);
        let lines_el = div()
            .id("preview-diff-lines")
            .test_support()
            .size_full()
            .overflow_scroll()
            .track_scroll(&self.diff_scroll)
            .font_family(mono)
            .text_size(tk.text_px(11.))
            .line_height(tk.px(18.))
            .children(status.map(|s| {
                div()
                    .p(tk.px(32.))
                    .text_center()
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(s.clone().test_text(s))
            }))
            .children(lines);
        // `.preview-content`: the lines' scroller is the region's Tab stop.
        let region = div()
            .id("preview-diff-region")
            .test_support()
            .aria_label(format!("Diff of {}", target.path))
            .flex_1()
            .min_h_0()
            .flex();
        let lines_el = self
            .region(region, &self.diff_scroll, tk, window, cx)
            .child(lines_el);
        let path_el = div()
            .id("preview-diff-path")
            .gtk_tooltip(path.clone())
            .test_support()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(tk.c(|t| t.text_secondary))
            .child(path.clone().test_text(path));
        let label_el = div()
            .flex_none()
            .text_color(tk.c(|t| t.text_tertiary))
            .child("Path");
        let pane = div()
            .id("preview-pane")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(tk.c(|t| t.card.over(t.background)));
        if let Some(frame) = vertical {
            // `.preview-pane.vertical`: the name and badge beside the Path
            // in one row (the header column at most `max(65%, 100% -
            // 16rem)`), the actions under them, and the lines keeping a
            // floor of `min(96px, 40%)` of the dock (#792).
            let scale = tk.scale.max(0.01);
            let width = f32::from(frame.size.width) / scale;
            let height = f32::from(frame.size.height) / scale;
            return Some(
                pane.child(
                    div()
                        .flex()
                        .flex_none()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .min_w_0()
                                .max_w(tk.px(preview::vertical_header_limit(width)))
                                .items_center()
                                .gap(tk.px(8.))
                                .px(tk.px(12.))
                                .py(tk.px(8.))
                                .child(name_el)
                                .child(div().min_w(tk.px(56.)).flex_shrink_0().child(badge_el)),
                        )
                        .child(
                            div()
                                .id("preview-diff-info")
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(tk.px(8.))
                                .px(tk.px(12.))
                                .py(tk.px(8.))
                                .text_size(tk.text_px(11.))
                                .border_b_1()
                                .border_color(divider)
                                .child(label_el)
                                .child(path_el),
                        ),
                )
                .child(actions_el)
                .child(lines_el.min_h(tk.px(preview::vertical_content_floor(height))))
                .into_any_element(),
            );
        }
        Some(
            pane.child(
                // `.preview-header`: the name over the side's pill.
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_start()
                    .gap(tk.px(6.))
                    .pt(tk.px(16.))
                    .px(tk.px(16.))
                    .pb(tk.px(14.))
                    .border_b_1()
                    .border_color(divider)
                    .child(name_el)
                    .child(badge_el),
            )
            .child(actions_el)
            .child(lines_el)
            .child(
                div()
                    .id("preview-diff-info")
                    .test_support()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .gap(tk.px(8.))
                    .px(tk.px(16.))
                    .py(tk.px(8.))
                    .text_size(tk.text_px(11.))
                    .border_t_1()
                    .border_color(divider)
                    .child(label_el)
                    .child(path_el),
            )
            .into_any_element(),
        )
    }

    /// `.diff-action-btn`: 3px 10px, a divider outline, 12px secondary
    /// text; hover fills it, and a danger button turns critical.
    #[allow(clippy::too_many_arguments)]
    fn action_button(
        &self,
        id: &'static str,
        label: &'static str,
        danger: bool,
        request: DiffRequest,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = tk.c(|t| t.hover);
        let primary = tk.c(|t| t.text_primary);
        let critical = tk.c(|t| t.status_text.critical);
        let critical_line = tk.c(|t| t.critical);
        let button = div()
            .id(id)
            .when(id == "diff-close", |d| d.gtk_tooltip("Close diff (Esc)"))
            .test_support()
            .relative()
            .px(tk.px(10.))
            .py(tk.px(3.))
            .rounded(tk.radius(crate::ui::modal::RADIUS_SM))
            .border_1()
            .border_color(tk.c(|t| t.divider))
            .text_size(tk.text_px(12.))
            .line_height(tk.px(crate::domain::dialog::webkit_normal_line(12., tk.scale)))
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.text_secondary))
            .cursor_pointer()
            .hover(move |s| {
                if danger {
                    s.bg(hover).text_color(critical).border_color(critical_line)
                } else {
                    s.bg(hover).text_color(primary)
                }
            })
            .map(|d| crate::ui::bevel::push(d, true, false, tk))
            .when(danger && tk.bevel.is_some(), |d| {
                d.text_color(tk.c(|t| t.status_text.critical))
            })
            .child(label.test_text(label));
        let press = keyed::press(cx, move |this, _, cx| this.request(request.clone(), cx));
        keyed::control(button, button_stop(id.into(), tk), press, tk, window, cx).into_any_element()
    }

    /// One `.diff-line`: old and new line numbers in 36px gutters, the
    /// sigil, then the text; a hunk line carries its stage / unstage /
    /// discard buttons (`PreviewDiffLines.svelte`).
    #[allow(clippy::too_many_arguments)]
    fn render_line(
        &self,
        index: usize,
        line: &diff::DiffLine,
        hunk: Option<String>,
        staged: bool,
        added: bool,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (bg, sigil, sigil_color) = match line.kind {
            LineKind::Add => (
                Some(Rgba::hex(0x22c55e).mix_transparent(12.0)),
                "+",
                Some(Rgba::hex(0x16a34a)),
            ),
            LineKind::Remove => (
                Some(Rgba::hex(0xef4444).mix_transparent(14.0)),
                "\u{2212}",
                Some(Rgba::hex(0xdc2626)),
            ),
            LineKind::Hunk => (Some(tk.t.accent.mix_transparent(10.0)), "@", None),
            _ => (None, " ", None),
        };
        let gutter_line = tk.c(|t| t.divider.mix_transparent(50.0));
        let gutter = |n: Option<u32>| {
            div()
                .flex_none()
                .w(tk.px(36.))
                .pr(tk.px(4.))
                .text_right()
                .border_r_1()
                .border_color(gutter_line)
                .text_color(tk.c(|t| t.text_tertiary))
                .child(n.map(|n| n.to_string()).unwrap_or_default())
        };
        // The sign is the sigil's: the content is the code alone.
        let text = line.text.clone();
        let highlights = self.line_highlights(index, tk.t.dark);
        let content = match (line.kind, hunk) {
            (LineKind::Hunk, Some(patch)) => {
                let mut buttons = Vec::new();
                let mut push = |id: &'static str, label: &'static str, op: DiffOp, danger: bool| {
                    let patch = patch.clone();
                    buttons.push(self.hunk_button(
                        (id, index),
                        label,
                        op,
                        patch,
                        danger,
                        tk,
                        window,
                        cx,
                    ));
                };
                if staged {
                    push("hunk-unstage", "Unstage hunk", DiffOp::UnstageHunk, false);
                } else {
                    push("hunk-stage", "Stage hunk", DiffOp::StageHunk, false);
                    if !added {
                        push("hunk-discard", "Discard hunk", DiffOp::DiscardHunk, true);
                    }
                }
                // `.hunk-content`: the range, then the buttons wrapping
                // under it in a narrow pane (#792).
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(tk.px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(tk.px(6.))
                    .gap_y(tk.px(2.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(text.clone().test_text(text)),
                    )
                    // `.hunk-actions { flex: 1 0 100% }`: always its own line.
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(tk.px(6.))
                            .w_full()
                            .flex_none()
                            .children(buttons),
                    )
            }
            _ => div()
                .flex_1()
                .min_w_0()
                .pl(tk.px(4.))
                .whitespace_nowrap()
                .child(
                    StyledText::new(SharedString::from(text.clone()))
                        .with_highlights(highlights)
                        .test_text(text),
                ),
        };
        div()
            .id(("diff-line", index))
            .test_support()
            .flex()
            .min_h(tk.px(18.))
            .pr(tk.px(8.))
            .when_some(bg, |d, bg| d.bg(crate::ui::theme::hsla(bg)))
            .when(line.kind == LineKind::Hunk, |d| {
                d.text_color(tk.c(|t| t.text_tertiary))
            })
            .child(gutter(line.old_line))
            .child(gutter(line.new_line))
            .child(
                div()
                    .flex_none()
                    .w(tk.px(14.))
                    .text_center()
                    .text_color(match sigil_color {
                        Some(c) => crate::ui::theme::hsla(c),
                        None => tk.c(|t| t.text_tertiary),
                    })
                    .child(sigil),
            )
            .child(content)
            .into_any_element()
    }

    /// `.hunk-action`: 1px 3px, a divider outline on the card, 10px.
    #[allow(clippy::too_many_arguments)]
    fn hunk_button(
        &self,
        id: (&'static str, usize),
        label: &'static str,
        op: DiffOp,
        patch: String,
        danger: bool,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = div()
            .id(id)
            .test_support()
            .relative()
            .px(tk.px(3.))
            .py(tk.px(1.))
            .rounded(tk.radius(crate::ui::modal::RADIUS_SM))
            .border_1()
            .border_color(tk.c(|t| t.divider))
            .bg(tk.c(|t| t.card.over(t.background)))
            .text_size(tk.text_px(10.))
            .text_color(if danger {
                tk.c(|t| t.status_text.critical)
            } else {
                tk.c(|t| t.text_secondary)
            })
            .cursor_pointer()
            .map(|d| crate::ui::bevel::push(d, true, false, tk))
            .when(danger && tk.bevel.is_some(), |d| {
                d.text_color(tk.c(|t| t.status_text.critical))
            })
            .child(label.test_text(label));
        let press = keyed::press(cx, move |this, _, cx| {
            this.request(DiffRequest::Op(op, Some(patch.clone())), cx)
        });
        let stop = button_stop(format!("{}-{}", id.0, id.1).into(), tk);
        keyed::control(button, stop, press, tk, window, cx).into_any_element()
    }
}

/// `.diff-action-btn` and `.hunk-action` are `<button>`s with
/// `--radius-sm` corners.
fn button_stop(id: SharedString, tk: &Tokens) -> keyed::Stop {
    keyed::Stop {
        id,
        radius: tk.radius(crate::ui::modal::RADIUS_SM),
        keys: keyed::Keys::Button,
        click: true,
    }
}

#[cfg(any(test, feature = "test-support"))]
fn line_text(line: &diff::DiffLine) -> String {
    match line.kind {
        LineKind::Add => format!("+{}", line.text),
        LineKind::Remove => format!("-{}", line.text),
        LineKind::Context => format!(" {}", line.text),
        _ => line.text.clone(),
    }
}
