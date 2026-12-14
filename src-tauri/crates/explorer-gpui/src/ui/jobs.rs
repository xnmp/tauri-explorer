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
                state.jobs_ticking = state.jobs.timed();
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

/// `.header-btn` (`ProgressDialog.svelte`): borderless, `4px 10px`, 12px
/// secondary text on a `<button>`'s normal line; hover fills it with
/// `--subtle-fill-secondary` and turns the text primary.
fn header_button(id: &'static str, label: &'static str, tk: &Tokens) -> Stateful<Div> {
    let (hover, primary) = (tk.c(|t| t.hover), tk.c(|t| t.text_primary));
    div()
        .id(id)
        .flex_none()
        .px(tk.px(10.))
        .py(tk.px(4.))
        .rounded(tk.px(crate::ui::modal::RADIUS_SM))
        .text_size(tk.text_px(12.))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .line_height(px(
            crate::domain::dialog::webkit_normal_line(12., tk.scale) * tk.scale
        ))
        .text_color(tk.c(|t| t.text_secondary))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(primary))
        .child(label.test_text(label))
}

/// The panel, bottom right over the file area, while it is shown: file
/// operations past their gate (a failure at once), and the window's image
/// jobs (`ProgressDialog.svelte`'s "Background progress" region):
/// `min(360px, 100vw - 32px)` wide, its list scrolling past 340px.
pub fn render(
    tk: &Tokens,
    image_rows: Vec<crate::model::background_jobs::Row>,
    on: crate::ui::jobs_panel::OnAction,
    window: &mut Window,
    cx: &mut App,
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
    let has_images = !image_rows.is_empty();
    let active =
        image_rows.iter().any(|r| r.active) || jobs.iter().any(|j| j.status == JobStatus::Running);
    let settled: Vec<crate::model::background_jobs::JobRef> = image_rows
        .iter()
        .filter(|r| !r.active)
        .map(|r| r.job.clone())
        .collect();
    // `handleClearAll` and `handleClose`: both drop the settled file jobs
    // and dismiss the settled image jobs.
    let clear = {
        let on = on.clone();
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            for job in &settled {
                on(
                    crate::ui::jobs_panel::JobAction::Dismiss(job.clone()),
                    w,
                    cx,
                );
            }
            cx.global_mut::<AppState>().jobs.dismiss();
        }
    };
    let clear = std::rc::Rc::new(clear);
    // `.header-btn.close`: a 14px cross in 4px, while nothing runs.
    let close = (!active).then(|| {
        let clear = clear.clone();
        let group = "jobs-progress-close";
        let (rest, hovered) = (tk.t.text_secondary, tk.t.text_primary);
        let fill = tk.c(|t| t.hover);
        div()
            .id("jobs-progress-close")
            .test_support()
            .group(group)
            .relative()
            .flex_none()
            .p(tk.px(4.))
            .rounded(tk.px(crate::ui::modal::RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(fill))
            .on_click(move |e, w, cx| clear(e, w, cx))
            .children(crate::ui::icons::hover_swap(
                group,
                crate::ui::icons::glyph("operation-cross", rest),
                crate::ui::icons::glyph("operation-cross", hovered),
                f32::from(tk.px(14.)),
            ))
    });
    // `.header-btn.cancel-all` (`ProgressDialog.svelte:86-95`): while a
    // file operation runs, the header stops every running one ("Cancel
    // files" beside image jobs); otherwise it offers Clear.
    let running: Vec<u64> = jobs
        .iter()
        .filter(|j| j.status == JobStatus::Running)
        .map(|j| j.id)
        .collect();
    let action = if running.is_empty() {
        header_button("jobs-clear", "Clear", tk)
            .test_support()
            .on_click(move |e, w, cx| clear(e, w, cx))
    } else {
        let label = if has_images {
            "Cancel files"
        } else {
            "Cancel All"
        };
        header_button("jobs-cancel-all", label, tk)
            .test_support()
            .text_color(tk.c(|t| t.status_text.critical))
            .on_click(move |_, _, cx| running.iter().for_each(|id| cancel(*id, cx)))
    };
    // File operations first, then image jobs: one `.operation-item` each,
    // 12px by 16px, a divider between, a failed one tinted. GPUI does not
    // clip to the card's corners, so the last row rounds to its inside.
    let rows: Vec<crate::model::background_jobs::Row> =
        jobs.iter().map(|job| job.row()).chain(image_rows).collect();
    let (count, inner) = (rows.len(), tk.px(crate::ui::modal::RADIUS_LG - 1.));
    let scroll = window
        .use_keyed_state("jobs-panel-scroll", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let row = |ix: usize, r: &crate::model::background_jobs::Row| {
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
    };
    // `.operations-list { overflow-y: auto }`: its rows end at the bar's
    // gutter once they overflow.
    let list = |guttered: bool| {
        div()
            .id("jobs-panel-list")
            .test_support()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .when(guttered, |d| d.pr(tk.px(tk.t.scrollbar().gutter)))
            .children(rows.iter().enumerate().map(|(ix, r)| row(ix, r)))
    };
    let viewport = window.viewport_size();
    let (bottom, rise) = (tk.px(16.), tk.px(crate::ui::motion::PANEL_RISE_BY));
    let panel = div()
        .id("jobs-panel")
        .test_support()
        .absolute()
        .bottom(bottom)
        .right(tk.px(16.))
        .w(tk.px(360.).min(viewport.width - tk.px(32.)).max(px(0.)))
        .max_h(tk.px(400.).min(viewport.height - tk.px(32.)).max(px(0.)))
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
                .flex_none()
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
                    // `.dialog-title`: 13px, 600.
                    div()
                        .id("jobs-panel-heading")
                        .test_support()
                        .text_size(tk.text_px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_primary))
                        .child(title.test_text(title)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(tk.px(8.))
                        .child(action)
                        .children(close),
                ),
        )
        // `.operations-list { overflow-y: auto; max-height: 340px }`.
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .max_h(tk.px(340.))
                .child(crate::ui::scrollbar::auto_gutter(
                    &scroll,
                    list(false),
                    list(true),
                ))
                .child(crate::ui::scrollbar::vertical(
                    "jobs-panel-vbar",
                    &scroll,
                    tk,
                )),
        );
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
