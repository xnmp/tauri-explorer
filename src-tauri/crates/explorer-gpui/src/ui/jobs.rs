//! The jobs panel ("File Operations", `ProgressDialog.svelte`): running
//! copies, moves and deletes with their progress and a Cancel, shown once a
//! job outlasts `model::jobs::GATE`. State is `model::jobs`, fed by
//! `ui::mutations`; Cancel retires the session's `Control`, which the
//! platform's transfer engine checks between items and inside long copies.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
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
pub fn start(kind: JobKind, label: String, control: Option<Canceller>, cx: &mut App) -> u64 {
    let now = cx.background_executor().now();
    let state = cx.global_mut::<AppState>();
    let id = state.jobs.start(kind, label, now);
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
    let close = (!active && !image_rows.is_empty()).then(|| {
        let on = on.clone();
        crate::ui::settings::text_button("jobs-progress-close", "Close", tk)
            .test_support()
            .text_size(tk.text_px(11.))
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
    // `.header-btn.cancel-all` (`ProgressDialog.svelte:86-95`): while a
    // file operation runs, the header stops every running one.
    let running: Vec<u64> = jobs
        .iter()
        .filter(|j| j.status == JobStatus::Running)
        .map(|j| j.id)
        .collect();
    let cancel_all = (!running.is_empty()).then(|| {
        crate::ui::settings::text_button("jobs-cancel-all", "Cancel All", tk)
            .test_support()
            .px(tk.px(10.))
            .py(tk.px(4.))
            .text_color(tk.c(|t| t.status_text.critical))
            .on_click(move |_, _, cx| running.iter().for_each(|id| cancel(*id, cx)))
    });
    // File operations first, then image jobs: one `.operation-item` each,
    // 12px by 16px, a divider between, a failed one tinted. GPUI does not
    // clip to the card's corners, so the last row rounds to its inside.
    let rows: Vec<crate::model::background_jobs::Row> =
        jobs.iter().map(|job| job.row()).chain(image_rows).collect();
    let (count, inner) = (rows.len(), tk.px(crate::ui::modal::RADIUS_LG - 1.));
    let rows = rows.iter().enumerate().map(|(ix, r)| {
        div()
            .px(tk.px(16.))
            .py(tk.px(12.))
            .when(ix + 1 < count, |d| {
                d.border_b_1().border_color(tk.c(|t| t.divider))
            })
            .when(ix + 1 == count, |d| d.rounded_b(inner))
            .when(
                r.icon == crate::model::background_jobs::RowIcon::Failed,
                |d| {
                    d.bg(crate::ui::theme::hsla(
                        crate::domain::theme::Rgba::with_alpha(0xdc3545, 0.05),
                    ))
                },
            )
            .child(crate::ui::jobs_panel::row(ix, r, false, tk, &on))
    });
    let (bottom, rise) = (tk.px(16.), tk.px(crate::ui::motion::PANEL_RISE_BY));
    let panel = div()
        .id("jobs-panel")
        .test_support()
        .absolute()
        .bottom(bottom)
        .right(tk.px(16.))
        .w(tk.px(360.))
        .flex()
        .flex_col()
        .map(|d| crate::ui::modal::paint(d, crate::ui::modal::Card::Progress, tk))
        .text_size(tk.text_px(12.))
        .occlude()
        // `.dialog-header`.
        .child(
            div()
                .id("jobs-panel-header")
                .test_support()
                .flex()
                .items_center()
                .justify_between()
                .px(tk.px(16.))
                .py(tk.px(12.))
                .border_b_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card_secondary))
                .rounded_t(inner)
                .child(
                    div()
                        .id("jobs-panel-heading")
                        .test_support()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_primary))
                        .child(title.test_text(title)),
                )
                .children(cancel_all)
                .children(close),
        )
        .children(rows);
    // `slideUp` (AUD-7): it rises 20px into place as it fades in.
    Some(
        crate::ui::motion::enter(
            panel,
            "jobs-panel-in",
            crate::ui::motion::PANEL_RISE,
            move |d, t| d.opacity(t).bottom(bottom - rise * (1. - t)),
        )
        .into_any_element(),
    )
}
