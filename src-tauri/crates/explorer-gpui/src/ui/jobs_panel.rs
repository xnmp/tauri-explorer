//! The job rows of the progress panel (`ProgressDialog.svelte`'s image
//! rows, "Image generation") and the Background Jobs dialog (Ctrl+J,
//! `JobsPanel.svelte`). Both draw `BackgroundJobs::rows`; their buttons
//! run `ui::background_jobs` on the window's workspace.

use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::model::background_jobs::{JobRef, Row, RowIcon};
use crate::model::image_jobs::Control;
use crate::ui::app_state::AppState;
use crate::ui::settings::{backdrop, card, close_button, text_button, DialogEvent};
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

/// What a row's button asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobAction {
    Cancel(JobRef),
    Retry(JobRef),
    Dismiss(JobRef),
}

pub type OnAction = Rc<dyn Fn(JobAction, &mut Window, &mut App)>;

/// Runs `action` on `ws`'s jobs.
pub fn on_action(ws: WeakEntity<WorkspaceView>) -> OnAction {
    Rc::new(move |action, _, cx| {
        ws.update(cx, |ws, cx| match action {
            JobAction::Cancel(JobRef::Native(key)) => {
                crate::ui::background_jobs::control(ws, key, Control::Cancel, cx)
            }
            JobAction::Cancel(JobRef::BuiltIn(kind, id)) => {
                crate::ui::background_jobs::cancel_built_in(ws, kind, id, cx)
            }
            JobAction::Retry(JobRef::BuiltIn(kind, id)) => {
                crate::ui::background_jobs::retry(ws, kind, id, cx)
            }
            JobAction::Retry(JobRef::Native(_)) => {}
            JobAction::Dismiss(job) => crate::ui::background_jobs::dismiss(ws, &job, cx),
        })
        .ok();
    })
}

fn small(id: impl Into<ElementId>, text: String, color: Hsla, tk: &Tokens) -> impl IntoElement {
    div()
        .id(id)
        .min_w_0()
        .overflow_hidden()
        .text_size(tk.text_px(11.))
        .text_color(color)
        .child(text.clone().test_text(text))
        .test_support()
}

fn action_button(
    id: (&'static str, usize),
    label: &'static str,
    enabled: bool,
    tk: &Tokens,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    text_button(id, label, tk)
        .text_size(tk.text_px(11.))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .px(tk.px(8.))
        .py(tk.px(2.))
        .when(!enabled, |b| b.opacity(0.5).cursor_default())
        .when(enabled, |b| b.on_click(move |_, w, cx| on_click(w, cx)))
        .test_support()
}

/// One job row. `ix` keys its element ids; `dialog` adds the dialog's
/// output line and text buttons.
pub fn row(ix: usize, r: &Row, dialog: bool, tk: &Tokens, on: &OnAction) -> AnyElement {
    let secondary = tk.c(|t| t.text_secondary);
    let critical = tk.c(|t| t.critical);
    // A running row turns a spinner: the dialog's `.spinner`
    // (`JobsPanel.svelte:90`), the progress panel's `.spinner-small`
    // (`ProgressDialog.svelte:226`), each centred in its status column.
    let (icon, icon_color) = match r.icon {
        RowIcon::Running => {
            let size = if dialog {
                crate::ui::spinner::Size::Job
            } else {
                crate::ui::spinner::Size::ProgressRow
            };
            let spinner = crate::ui::spinner::spinner(("job-row-spinner", ix), size, tk);
            (spinner.into_any_element(), secondary)
        }
        RowIcon::Complete => ("✓".into_any_element(), tk.c(|t| t.success)),
        RowIcon::Failed => ("!".into_any_element(), critical),
        RowIcon::Waiting => ("○".into_any_element(), secondary),
        RowIcon::Settled => ("−".into_any_element(), secondary),
    };
    let status_color = if r.icon == RowIcon::Failed && r.error.is_none() {
        critical
    } else {
        secondary
    };
    let buttons = {
        let mut b: Vec<AnyElement> = Vec::new();
        if let Some(enabled) = r.cancel {
            let job = r.job.clone();
            let on = on.clone();
            let label = if r.cancel_requested {
                "Cancel requested"
            } else {
                "Cancel"
            };
            b.push(
                action_button(("job-row-cancel", ix), label, enabled, tk, move |w, cx| {
                    on(JobAction::Cancel(job.clone()), w, cx)
                })
                .into_any_element(),
            );
        }
        if let Some(enabled) = r.retry {
            let job = r.job.clone();
            let on = on.clone();
            b.push(
                action_button(("job-row-retry", ix), "Retry", enabled, tk, move |w, cx| {
                    on(JobAction::Retry(job.clone()), w, cx)
                })
                .into_any_element(),
            );
        }
        if let (Some(enabled), false) = (r.dismiss, dialog) {
            let job = r.job.clone();
            let on = on.clone();
            b.push(
                action_button(
                    ("job-row-dismiss", ix),
                    "Dismiss",
                    enabled,
                    tk,
                    move |w, cx| on(JobAction::Dismiss(job.clone()), w, cx),
                )
                .into_any_element(),
            );
        }
        b
    };
    div()
        .id(("job-row", ix))
        .test_support()
        .w_full()
        .flex()
        .gap(tk.px(8.))
        .child(
            div()
                .flex_none()
                // `.job-status` is 20px wide, `.operation-icon` 24px.
                .w(tk.px(if dialog { 20. } else { 24. }))
                .flex()
                .justify_center()
                .text_color(icon_color)
                .child(icon),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(2.))
                .child(
                    div()
                        .id(("job-row-label", ix))
                        .test_support()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(tk.c(|t| t.text_primary))
                        .child(r.label.clone().test_text(r.label.clone())),
                )
                .when(!r.detail.is_empty(), |d| {
                    d.child(
                        div()
                            .id(("job-row-detail", ix))
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(tk.text_px(11.))
                            .text_color(secondary)
                            .child(r.detail.clone().test_text(r.detail.clone()))
                            .test_support(),
                    )
                })
                .children(r.progress.as_ref().map(|(percent, estimate)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(tk.px(2.))
                        .child(
                            div()
                                .id(("job-row-progress", ix))
                                .test_support()
                                .h(tk.px(4.))
                                .w_full()
                                .rounded(tk.px(2.))
                                .bg(tk.c(|t| t.divider.over(t.background)))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(f32::from(*percent) / 100.))
                                        .rounded(tk.px(2.))
                                        .bg(tk.c(|t| t.accent)),
                                ),
                        )
                        .child(small(
                            ("job-row-estimate", ix),
                            estimate.clone(),
                            secondary,
                            tk,
                        ))
                }))
                .when(!r.status.is_empty(), |d| {
                    d.child(small(
                        ("job-row-status", ix),
                        r.status.clone(),
                        status_color,
                        tk,
                    ))
                })
                .children(
                    r.error
                        .clone()
                        .map(|e| small(("job-row-error", ix), e, critical, tk)),
                )
                .children(
                    r.control_error
                        .clone()
                        .map(|e| small(("job-row-alert", ix), e, critical, tk)),
                )
                .children(
                    r.output
                        .clone()
                        .filter(|_| dialog)
                        .map(|o| small(("job-row-output", ix), o, secondary, tk)),
                )
                .children(
                    r.timing
                        .clone()
                        .map(|t| small(("job-row-timing", ix), t, secondary, tk)),
                ),
        )
        .when(!buttons.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(tk.px(4.))
                    .children(buttons),
            )
        })
        .into_any_element()
}

/// The Background Jobs dialog (Ctrl+J).
pub struct JobsView {
    workspace: WeakEntity<WorkspaceView>,
    focus: FocusHandle,
}

impl EventEmitter<DialogEvent> for JobsView {}

impl Focusable for JobsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl JobsView {
    pub fn new(
        workspace: WeakEntity<WorkspaceView>,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // The rows are the workspace's; redraw when it does.
        if let Some(ws) = workspace.upgrade() {
            cx.observe(&ws, |_, _, cx| cx.notify()).detach();
        }
        Self { workspace, focus }
    }

    fn close(&mut self, cx: &mut gpui_kit::Context<Self>) {
        cx.emit(DialogEvent::Close);
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut gpui_kit::Context<Self>) {
        if e.keystroke.key == "escape" {
            self.close(cx);
            cx.stop_propagation();
        }
    }
}

impl Render for JobsView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let now = AppState::clock_ms(cx);
        let (rows, monitoring) = self
            .workspace
            .upgrade()
            .map(|ws| {
                let ws = ws.read(cx);
                (
                    ws.jobs.model.rows(now),
                    ws.jobs.model.monitoring_error.clone(),
                )
            })
            .unwrap_or_default();
        let any_settled = rows.iter().any(|r| !r.active);
        let on = on_action(self.workspace.clone());
        let ws = self.workspace.clone();
        let ws2 = self.workspace.clone();
        let header = div()
            .flex()
            .items_center()
            .gap(tk.px(8.))
            .px(tk.px(20.))
            .py(tk.px(14.))
            .border_b_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .child(
                div()
                    .id("background-jobs-title")
                    .test_support()
                    .flex_1()
                    .text_size(tk.text_px(16.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(tk.c(|t| t.text_primary))
                    .child("Background Jobs".test_text("Background Jobs")),
            )
            .child(
                text_button("background-jobs-reload", "Reload job status", &tk)
                    .test_support()
                    .on_click(move |_, _, cx| {
                        crate::ui::background_jobs::refresh_packages(ws.clone(), cx)
                    }),
            )
            .when(any_settled, |d| {
                d.child(
                    text_button("background-jobs-clear", "Clear Completed", &tk)
                        .test_support()
                        .on_click(move |_, _, cx| {
                            ws2.update(cx, |ws, cx| {
                                crate::ui::background_jobs::clear_completed(ws, cx)
                            })
                            .ok();
                        }),
                )
            })
            .child(
                close_button("background-jobs-close", &tk, {
                    let me = cx.entity().downgrade();
                    move |_, _, cx| {
                        me.update(cx, |this, cx| this.close(cx)).ok();
                    }
                })
                .test_support(),
            );
        let body: Vec<AnyElement> = if rows.is_empty() {
            vec![div()
                .id("background-jobs-empty")
                .test_support()
                .py(tk.px(32.))
                .flex()
                .justify_center()
                .text_color(tk.c(|t| t.text_secondary))
                .child("No background jobs".test_text("No background jobs"))
                .into_any_element()]
        } else {
            rows.iter()
                .enumerate()
                .map(|(ix, r)| {
                    div()
                        .id(("background-jobs-item", ix))
                        .test_support()
                        .w_full()
                        .px(tk.px(12.))
                        .py(tk.px(10.))
                        .rounded(tk.px(8.))
                        .bg(tk.c(|t| t.control_fill.over(t.background)))
                        .text_size(tk.text_px(13.))
                        .child(row(ix, r, true, &tk, &on))
                        .into_any_element()
                })
                .collect()
        };
        backdrop("background-jobs-backdrop", cx, |this: &mut Self, cx| {
            this.close(cx)
        })
        .child(
            card("background-jobs", 520., crate::ui::modal::Card::Panel, &tk)
                .test_support()
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key))
                .child(header)
                .child(
                    div()
                        .id("background-jobs-body")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(tk.px(16.))
                        .flex()
                        .flex_col()
                        .gap(tk.px(8.))
                        .children(monitoring.map(|m| {
                            small("background-jobs-monitoring", m, tk.c(|t| t.critical), &tk)
                        }))
                        .children(body),
                ),
        )
    }
}
