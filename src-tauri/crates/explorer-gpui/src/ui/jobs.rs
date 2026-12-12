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

use crate::domain::theme::Rgba;
use crate::model::jobs::{JobKind, JobStatus};
use crate::model::mutations::Control;
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, glyph as glyph_art};
use crate::ui::theme::{hsla, Tokens};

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
    let images = image_rows
        .iter()
        .enumerate()
        .map(|(ix, r)| crate::ui::jobs_panel::row(ix, r, false, tk, &on))
        .collect::<Vec<_>>();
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
    let rows = jobs.iter().map(|job| operation_row(job, tk));
    let (bottom, rise) = (tk.px(16.), tk.px(crate::ui::motion::PANEL_RISE_BY));
    let panel = div()
        .id("jobs-panel")
        .test_support()
        .absolute()
        .bottom(bottom)
        .right(tk.px(16.))
        .w(tk.px(360.))
        .p(tk.px(12.))
        .flex()
        .flex_col()
        .gap(tk.px(10.))
        .map(|d| crate::ui::modal::paint(d, crate::ui::modal::Card::Progress, tk))
        .text_size(tk.text_px(12.))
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
        .children(images);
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

/// One file operation (`ProgressDialog.svelte`'s `.operation-item`): the
/// 24px status column (the 14px `.spinner-small` while it runs, else the
/// 14px check or error mark), "Copying" and the file name at 13px, the
/// bar and percentage or the outcome at 11px, and a 20px icon button with
/// a 12px cross: Cancel while it runs, Dismiss once it ends. A cancelled
/// job leaves at once (`model::jobs`), so its mark is never drawn.
fn operation_row(job: &crate::model::jobs::Job, tk: &Tokens) -> impl IntoElement {
    let id = job.id as usize;
    let (tertiary, success, critical) = (
        tk.t.text_tertiary,
        tk.t.status_text.success,
        tk.t.status_text.critical,
    );
    let mark = |glyph: &'static str, color, slot: &'static str| {
        div()
            .id((slot, id))
            .test_support()
            .child(artwork_image(
                glyph_art(glyph, color),
                f32::from(tk.px(14.)),
            ))
            .into_any_element()
    };
    let status_mark = match &job.status {
        JobStatus::Running => crate::ui::spinner::spinner(
            ("job-spinner", id),
            crate::ui::spinner::Size::ProgressRow,
            tk,
        )
        .into_any_element(),
        JobStatus::Complete => mark("operation-complete", success, "job-complete"),
        JobStatus::Failed(_) => mark("operation-error", critical, "job-error"),
    };
    let small = |text: String, color: Rgba| {
        div()
            .text_size(tk.text_px(11.))
            .text_color(hsla(color))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(text.clone().test_text(text))
    };
    let outcome = match &job.status {
        JobStatus::Running => job.percent.map(|p| {
            div()
                .flex()
                .flex_col()
                .gap(tk.px(4.))
                .child(
                    div()
                        .h(tk.px(4.))
                        .w_full()
                        .rounded(tk.px(2.))
                        .bg(tk.c(|t| t.control_fill_tertiary.over(t.background)))
                        .child(
                            div()
                                .h_full()
                                .w(relative(p / 100.))
                                .rounded(tk.px(2.))
                                .bg(tk.c(|t| t.accent)),
                        ),
                )
                .child(small(format!("{}%", p.round()), tertiary))
                .into_any_element()
        }),
        JobStatus::Complete => Some(small("Complete".into(), success).into_any_element()),
        JobStatus::Failed(e) => Some(small(e.clone(), critical).into_any_element()),
    };
    let kind_label = job.kind.running_label();
    let job_id = job.id;
    let action = match job.status {
        JobStatus::Running if job.cancellable => Some((
            "job-cancel",
            Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| cancel(job_id, cx))
                as Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
        )),
        JobStatus::Running => None,
        _ => Some((
            "job-dismiss",
            Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                cx.global_mut::<AppState>().jobs.clear(job_id);
                cx.refresh_windows();
            }) as Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
        )),
    };
    div()
        .id(("job", id))
        .test_support()
        .flex()
        .items_start()
        .gap(tk.px(12.))
        .child(
            div()
                .id(("job-status", id))
                .test_support()
                .flex_none()
                .size(tk.px(24.))
                .flex()
                .items_center()
                .justify_center()
                .child(status_mark),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(4.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(tk.px(6.))
                        .text_size(tk.text_px(13.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(kind_label.test_text(kind_label)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tk.c(|t| t.text_primary))
                                .child(job.label.clone().test_text(job.label.clone())),
                        ),
                )
                .children(outcome),
        )
        .children(action.map(|(slot, on_click)| {
            icon_button((slot, id), tk)
                .test_support()
                .on_click(on_click)
        }))
}

/// `.action-btn`: 20px, the small radius, a 12px cross on
/// `--text-tertiary` that turns `--text-primary` over the hover fill.
fn icon_button(id: (&'static str, usize), tk: &Tokens) -> Stateful<Div> {
    let group = SharedString::from(format!("{}-{}", id.0, id.1));
    let side = f32::from(tk.px(12.));
    let cross = |color: Rgba| artwork_image(glyph_art("operation-cross", color), side);
    div()
        .id(id)
        .group(group.clone())
        .relative()
        .flex_none()
        .size(tk.px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(tk.px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(tk.c(|t| t.hover)))
        .child(
            div()
                .group_hover(group.clone(), |s| s.invisible())
                .child(cross(tk.t.text_tertiary)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .invisible()
                .group_hover(group, |s| s.visible())
                .child(cross(tk.t.text_primary)),
        )
}
