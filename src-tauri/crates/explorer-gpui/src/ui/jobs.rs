//! The jobs panel ("File Operations", `ProgressDialog.svelte`): running
//! copies, moves and deletes with their progress and a Cancel, shown once a
//! job outlasts `model::jobs::GATE`. State is `model::jobs`, fed by
//! `ui::mutations`; Cancel retires the session's `Control`, which the
//! platform's transfer engine checks between items and inside long copies.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::model::jobs::{JobKind, JobStatus};
use crate::model::mutations::Control;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

/// How a running job is cancelled: a transfer retires its session's
/// `Control`, an archive job cancels its platform registration.
pub type Canceller = Box<dyn Fn()>;

/// The cancellers of cancellable jobs.
#[derive(Default)]
pub struct Controls(HashMap<u64, Canceller>);

/// A transfer session's cancel: what already moved stays undoable.
pub fn session_canceller(
    control: Arc<Control>,
    owner: explorer_platform::lifetime::Owner,
) -> Canceller {
    Box::new(move || {
        let _ = control.cancel(&owner);
    })
}

/// Starts a job and keeps the panel's clock running while any job exists.
pub fn start(
    kind: JobKind,
    label: String,
    destination: Option<String>,
    control: Option<Canceller>,
    cx: &mut App,
) -> u64 {
    let now = cx.background_executor().now();
    let state = cx.global_mut::<AppState>();
    let id = state.jobs.start(kind, label, destination, now);
    if let Some(control) = control {
        state.job_controls.0.insert(id, control);
    }
    if !state.jobs_ticking {
        state.jobs_ticking = true;
        cx.spawn(async move |cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let more = cx.update(|cx| {
                let now = cx.background_executor().now();
                let state = cx.global_mut::<AppState>();
                if state.jobs.tick(now) {
                    cx.refresh_windows();
                }
                let state = cx.global_mut::<AppState>();
                state.jobs_ticking = !state.jobs.is_empty();
                state.jobs_ticking
            });
            if !more {
                break;
            }
        })
        .detach();
    }
    id
}

/// The job ended.
pub fn finish(id: u64, outcome: Result<(), String>, cancelled: bool, cx: &mut App) {
    let now = cx.background_executor().now();
    let state = cx.global_mut::<AppState>();
    state.job_controls.0.remove(&id);
    state.jobs.finish(id, outcome, cancelled, now);
    state.jobs.tick(now);
    cx.refresh_windows();
}

/// Cancels a running job: a copy or move stops before the next item (or
/// inside the current file), an archive job removes its partial output.
pub fn cancel(id: u64, cx: &mut App) {
    if let Some(cancel) = AppState::get(cx).job_controls.0.get(&id) {
        cancel();
    }
}

/// The panel, bottom right over the file area, while it is shown: file
/// operations past their gate, and the window's image jobs
/// (`ProgressDialog.svelte`'s "Background progress" region).
pub fn render(
    tk: &Tokens,
    image_rows: Vec<crate::model::background_jobs::Row>,
    on: crate::ui::jobs_panel::OnAction,
    cx: &App,
) -> Option<AnyElement> {
    let jobs = AppState::get(cx).jobs.visible();
    if jobs.is_empty() && image_rows.is_empty() {
        return None;
    }
    let title = match (image_rows.is_empty(), jobs.is_empty()) {
        (false, false) => "Background Operations",
        (false, true) => "Image generation",
        _ => "File Operations",
    };
    let active =
        image_rows.iter().any(|r| r.active) || jobs.iter().any(|j| j.status == JobStatus::Running);
    let settled: Vec<crate::model::background_jobs::JobRef> = image_rows
        .iter()
        .filter(|r| !r.active)
        .map(|r| r.job.clone())
        .collect();
    let images = image_rows
        .iter()
        .enumerate()
        .map(|(ix, r)| crate::ui::jobs_panel::row(ix, r, false, tk, &on))
        .collect::<Vec<_>>();
    let close = (!active && !image_rows.is_empty()).then(|| {
        let on = on.clone();
        crate::ui::settings::text_button("jobs-progress-close", "Close", tk)
            .test_support()
            .text_size(tk.px(11.))
            .px(tk.px(8.))
            .py(tk.px(2.))
            .on_click(move |_, w, cx| {
                for job in &settled {
                    on(
                        crate::ui::jobs_panel::JobAction::Dismiss(job.clone()),
                        w,
                        cx,
                    );
                }
                cx.global_mut::<AppState>().jobs.dismiss();
            })
    });
    let rows = jobs.iter().map(|job| {
        let title = match &job.destination {
            Some(dest) => format!("{} {} to {dest}", job.kind.running_label(), job.label),
            None => format!("{} {}", job.kind.running_label(), job.label),
        };
        let (status, color) = match &job.status {
            JobStatus::Running => (
                job.percent
                    .map_or(String::new(), |p| format!("{}%", p.round())),
                tk.c(|t| t.text_secondary),
            ),
            JobStatus::Complete => ("Complete".to_string(), tk.c(|t| t.success)),
            JobStatus::Failed(e) => (e.clone(), tk.c(|t| t.critical)),
        };
        let id = job.id;
        let kind_label = job.kind.running_label();
        div()
            .id(("job", id as usize))
            .test_support()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(tk.px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(tk.c(|t| t.text_primary))
                            .child(kind_label.test_text(kind_label))
                            .child(" ")
                            .child(title.clone().test_text(title)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(color)
                            .child(status.clone().test_text(status)),
                    ),
            )
            .children(job.percent.map(|p| {
                div()
                    .h(tk.px(4.))
                    .w_full()
                    .rounded(tk.px(2.))
                    .bg(tk.c(|t| t.divider.over(t.background)))
                    .child(
                        div()
                            .h_full()
                            .w(relative(p / 100.))
                            .rounded(tk.px(2.))
                            .bg(tk.c(|t| t.accent)),
                    )
            }))
            .children(job.cancellable.then(|| {
                div()
                    .id(("job-cancel", id as usize))
                    .test_support()
                    .self_end()
                    .cursor_pointer()
                    .text_color(tk.c(|t| t.text_secondary))
                    .on_click(move |_, _, cx| cancel(id, cx))
                    .child("Cancel".test_text("Cancel"))
            }))
    });
    Some(
        div()
            .id("jobs-panel")
            .test_support()
            .absolute()
            .bottom(tk.px(16.))
            .right(tk.px(16.))
            .w(tk.px(360.))
            .p(tk.px(12.))
            .flex()
            .flex_col()
            .gap(tk.px(10.))
            .rounded(tk.px(8.))
            .border_1()
            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
            .bg(tk.c(|t| t.background))
            .shadow_lg()
            .text_size(tk.px(12.))
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("jobs-panel-heading")
                            .test_support()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(title.test_text(title)),
                    )
                    .children(close),
            )
            .children(rows)
            .children(images)
            .into_any_element(),
    )
}
