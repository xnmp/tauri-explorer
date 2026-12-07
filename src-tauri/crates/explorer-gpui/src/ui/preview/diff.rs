//! The SCM diff in the preview pane (`PreviewDiffView.svelte`, #55): a row
//! clicked in the Source Control panel shows its staged or unstaged diff
//! here, with the file name, a badge and the repository-relative path, until
//! the pane's selection changes. The text comes from `explorer_platform`'s
//! `git::git_diff`; the request rules are `model::git::WorkingDiff`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::PreviewView;
use crate::domain::diff::{self, LineKind};
use crate::model::git::DiffTarget;
use crate::ui::theme::Tokens;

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
        let Some(target) = self.diff.target().filter(|t| t.root == root).cloned() else {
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
    pub fn diff_lines(&self) -> Vec<String> {
        self.diff
            .parsed
            .as_ref()
            .map(|p| diff::visible_lines(p).into_iter().map(line_text).collect())
            .unwrap_or_default()
    }

    fn load_diff(&mut self, generation: u64, target: DiffTarget, cx: &mut Context<Self>) {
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

    pub(super) fn render_diff(&self, tk: &Tokens, mono: SharedString) -> Option<AnyElement> {
        let target = self.diff.target()?;
        let name = target
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&target.path)
            .to_string();
        let badge = self
            .diff
            .parsed
            .as_ref()
            .map(|p| diff::subtitle(p, target.staged))
            .unwrap_or_else(|| {
                if target.staged {
                    "staged".into()
                } else {
                    "unstaged".into()
                }
            });
        let badge_id = if target.staged {
            "diff-staged"
        } else {
            "diff-unstaged"
        };
        let lines: Vec<AnyElement> = self
            .diff
            .parsed
            .as_ref()
            .map(|p| diff::visible_lines(p))
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                let (bg, fg) = match line.kind {
                    LineKind::Add => (Some(tk.c(|t| t.success.mix_transparent(14.0))), None),
                    LineKind::Remove => (Some(tk.c(|t| t.critical.mix_transparent(14.0))), None),
                    LineKind::Hunk => (None, Some(tk.c(|t| t.text_tertiary))),
                    _ => (None, None),
                };
                let text = line_text(line);
                div()
                    .id(("diff-line", i))
                    .test_support()
                    .px(tk.px(8.))
                    .whitespace_nowrap()
                    .when_some(bg, |d, bg| d.bg(bg))
                    .when_some(fg, |d, fg| d.text_color(fg))
                    .child(text.clone().test_text(text))
                    .into_any_element()
            })
            .collect();
        let status = if self.diff.loading {
            Some("Loading diff\u{2026}".to_string())
        } else if let Some(e) = &self.diff.error {
            Some(e.clone())
        } else if self.diff.parsed.as_ref().is_some_and(|p| p.binary) {
            Some("Binary file".to_string())
        } else if lines.is_empty() {
            Some("No changes to display".to_string())
        } else {
            None
        };
        let path = target.path.clone();
        Some(
            div()
                .id("preview-pane")
                .test_support()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(tk.c(|t| t.card.over(t.background)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(tk.px(8.))
                        .px(tk.px(16.))
                        .py(tk.px(10.))
                        .border_b_1()
                        .border_color(tk.c(|t| t.divider.over(t.background)))
                        .child(
                            div()
                                .id("preview-filename")
                                .test_support()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(tk.px(14.))
                                .child(name.clone().test_text(name)),
                        )
                        .child(
                            div()
                                .id(badge_id)
                                .test_support()
                                .px(tk.px(6.))
                                .rounded(tk.px(4.))
                                .text_size(tk.px(11.))
                                .bg(tk.c(|t| t.hover))
                                .child(badge.clone().test_text(badge)),
                        ),
                )
                .child(
                    div()
                        .id("preview-diff-lines")
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .py(tk.px(6.))
                        .font_family(mono)
                        .text_size(tk.px(12.))
                        .children(status.map(|s| {
                            div()
                                .px(tk.px(16.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(s.clone().test_text(s))
                        }))
                        .children(lines),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(tk.px(8.))
                        .px(tk.px(16.))
                        .py(tk.px(8.))
                        .text_size(tk.px(12.))
                        .border_t_1()
                        .border_color(tk.c(|t| t.divider.over(t.background)))
                        .child(div().text_color(tk.c(|t| t.text_secondary)).child("Path"))
                        .child(
                            div()
                                .id("preview-diff-path")
                                .test_support()
                                .child(path.clone().test_text(path)),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn line_text(line: &diff::DiffLine) -> String {
    match line.kind {
        LineKind::Add => format!("+{}", line.text),
        LineKind::Remove => format!("-{}", line.text),
        LineKind::Context => format!(" {}", line.text),
        _ => line.text.clone(),
    }
}
