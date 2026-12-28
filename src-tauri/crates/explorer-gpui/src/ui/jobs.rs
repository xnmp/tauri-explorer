//! The jobs behind the progress panel and the Background Jobs dialog
//! (`ui::jobs_panel`): running file operations, the built-in image jobs
//! with their outcomes, Cancel and Retry, and the durable package jobs with
//! Cancel and Dismiss (ADR 0033). State is `model::jobs::Jobs`, one for the
//! app.
//!
//! Each image job has its own outcome channel, read only once the job is
//! registered, so an outcome that beats its start reply waits there. When
//! the window closes its jobs go and their channels close: a job still
//! running keeps going (only Cancel stops a built-in job) and its late
//! outcome is dropped instead of reaching another window.

use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::{unbounded, UnboundedReceiver};
use futures::StreamExt as _;
use gpui_kit::{App, Task, Window};

use crate::model::image_jobs::{Control, ImageKind, ImageRequest, JobEvent};
use crate::model::jobs::{Canceller, Failure, ImageJob, JobKind, JobRef};
use crate::model::mutations;
use crate::ui::app_state::AppState;
use crate::ui::mutations::toast;

/// A transfer session's cancel: what already moved stays undoable. The
/// platform's transfer engine checks it between items and inside long
/// copies.
pub fn session_canceller(
    control: Arc<mutations::Control>,
    owner: explorer_platform::lifetime::Owner,
) -> Canceller {
    Box::new(move || {
        let _ = control.cancel(&owner);
        true
    })
}

/// Starts a job and keeps the panels' clock running while it matters.
pub fn start(kind: JobKind, label: String, cancel: Option<Canceller>, cx: &mut App) -> u64 {
    let now = AppState::clock_ms(cx);
    let id = cx
        .global_mut::<AppState>()
        .jobs
        .start(kind, label, cancel, now);
    keep_ticking(cx);
    cx.refresh_windows();
    id
}

/// Registers a job waiting its turn behind earlier transfers.
pub fn start_waiting(kind: JobKind, label: String, cancel: Option<Canceller>, cx: &mut App) -> u64 {
    let now = AppState::clock_ms(cx);
    let id = cx
        .global_mut::<AppState>()
        .jobs
        .start_waiting(kind, label, cancel, now);
    keep_ticking(cx);
    cx.refresh_windows();
    id
}

/// The panels' clock: four times a second it settles which file operations
/// show, and once a second it redraws the windows with a running background
/// job, so elapsed times and estimates move.
fn keep_ticking(cx: &mut App) {
    let timed = |cx: &App| {
        let jobs = &AppState::get(cx).jobs;
        jobs.files_timed() || !jobs.busy_windows().is_empty()
    };
    if AppState::get(cx).jobs.ticking || !timed(cx) {
        return;
    }
    cx.global_mut::<AppState>().jobs.ticking = true;
    cx.spawn(async move |cx| {
        for beat in 1u64.. {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let more = cx.update(|cx| {
                if AppState::get(cx).jobs.files_timed() {
                    let now = AppState::clock_ms(cx);
                    if cx.global_mut::<AppState>().jobs.tick(now) {
                        cx.refresh_windows();
                    }
                }
                if beat % 4 == 0 {
                    let state = AppState::get(cx);
                    if state.jobs.files_running() {
                        cx.refresh_windows();
                    } else {
                        let busy: Vec<_> = state
                            .jobs
                            .busy_windows()
                            .iter()
                            .filter_map(|window| state.workspace(*window))
                            .collect();
                        for ws in busy {
                            ws.update(cx, |_, cx| cx.notify()).ok();
                        }
                    }
                }
                let more = timed(cx);
                if !more {
                    cx.global_mut::<AppState>().jobs.ticking = false;
                }
                more
            });
            if !more {
                break;
            }
        }
    })
    .detach();
}

/// The file operation ended.
pub fn finish(id: u64, outcome: Result<(), Failure>, cancelled: bool, cx: &mut App) {
    let now = AppState::clock_ms(cx);
    let jobs = &mut cx.global_mut::<AppState>().jobs;
    jobs.finish(id, outcome, cancelled, now);
    jobs.tick(now);
    cx.refresh_windows();
}

/// Cancels a running file operation or image job.
pub fn cancel(id: u64, cx: &mut App) {
    cx.global_mut::<AppState>().jobs.cancel(id);
    cx.refresh_windows();
}

// ── Image jobs ───────────────────────────────────────────────────────────

/// The configured-key message the dialogs and a failed start show.
pub fn missing_key(kind: ImageKind) -> String {
    match kind {
        ImageKind::NanoBanana => "Gemini API key not configured.".into(),
        ImageKind::Upscale => "fal.ai API key not configured.".into(),
    }
}

/// A started job: the platform's id for it, and where its outcome arrives.
type Launched = (u64, UnboundedReceiver<JobEvent>);

/// Reads the plugin's key and starts `request`; registering it is the
/// caller's.
fn launch(window: u64, request: ImageRequest, cx: &mut App) -> Task<Result<Launched, String>> {
    let kind = request.kind();
    let state = AppState::get(cx);
    let keys = state.plugin_keys.clone();
    let jobs = state.image_jobs.clone();
    cx.spawn(async move |cx| {
        let key = keys
            .key(kind.into())
            .await?
            .ok_or_else(|| missing_key(kind))?;
        if !cx.update(|cx| AppState::get(cx).jobs.is_open(window)) {
            return Err("The window closed".to_string());
        }
        let (sink, outcome) = unbounded();
        Ok((jobs.start(request, key, sink).await?, outcome))
    })
}

/// Lists a started job in `window` and waits for its outcome.
fn register(window: u64, request: ImageRequest, (job_id, mut outcome): Launched, cx: &mut App) {
    let state = AppState::get(cx);
    if !state.jobs.is_open(window) {
        return;
    }
    let platform = state.image_jobs.clone();
    let label = crate::domain::wire::display(crate::domain::paths::basename(request.source()));
    let id = start(
        JobKind::Image(ImageJob::new(window, job_id, request)),
        label,
        Some(Box::new(move || platform.cancel(job_id))),
        cx,
    );
    let outcome = cx.spawn(async move |cx| {
        if let Some(event) = outcome.next().await {
            cx.update(|cx| settle(window, id, event, cx));
        }
    });
    cx.global_mut::<AppState>().jobs.await_outcome(id, outcome);
}

fn settle(window: u64, id: u64, event: JobEvent, cx: &mut App) {
    // A published image lands in its folder: list it again at once
    // (`plugin-jobs.ts` refreshes too).
    if let JobEvent::Complete { output_path, .. } = &event {
        if let Some(folder) = crate::domain::paths::parent(output_path) {
            AppState::dirs_changed(cx, vec![folder]);
        }
    }
    let now = AppState::clock_ms(cx);
    let jobs = &mut cx.global_mut::<AppState>().jobs;
    if let Some((kind, message)) = jobs.finish_image(id, event, now) {
        toast(window, kind, message, cx);
    }
    cx.refresh_windows();
}

/// Starts `request` in `window`. Resolves once it runs or was refused.
pub fn start_image(window: u64, request: ImageRequest, cx: &mut App) -> Task<Result<(), String>> {
    let launched = launch(window, request.clone(), cx);
    cx.spawn(async move |cx| {
        let launched = launched.await?;
        cx.update(|cx| register(window, request, launched, cx));
        Ok(())
    })
}

/// Retry on a failed job. A transfer runs its failed items again in this
/// window. An image job starts its request again: a started replacement
/// takes the failed entry's place, a refusal stays on it.
pub fn retry(id: u64, window: &mut Window, cx: &mut App) {
    if let Some(retry) = cx.global_mut::<AppState>().jobs.take_retry(id) {
        retry(window, cx);
        cx.refresh_windows();
        return;
    }
    let Some((window, request)) = cx.global_mut::<AppState>().jobs.begin_retry(id) else {
        return;
    };
    keep_ticking(cx);
    cx.refresh_windows();
    let launched = launch(window, request.clone(), cx);
    cx.spawn(async move |cx| {
        let result = launched.await;
        cx.update(|cx| {
            let started = result.as_ref().map(|_| ()).map_err(Clone::clone);
            let refusal = cx.global_mut::<AppState>().jobs.end_retry(id, started);
            if let Some((kind, message)) = refusal {
                toast(window, kind, message, cx);
            }
            if let Ok(launched) = result {
                register(window, request, launched, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Removes a settled entry (its × button). A package job is dismissed
/// through the bridge; its row leaves when the bridge says so.
pub fn dismiss(window: u64, job: JobRef, cx: &mut App) {
    match job {
        JobRef::Job(id) => {
            cx.global_mut::<AppState>().jobs.clear(id);
            cx.refresh_windows();
        }
        JobRef::Package(key) => control(window, key, Control::Dismiss, cx),
    }
}

/// Clear Completed: `window`'s settled image jobs go at once, settled
/// package jobs are dismissed through the bridge.
pub fn clear_completed(window: u64, cx: &mut App) {
    for key in cx.global_mut::<AppState>().jobs.clear_completed(window) {
        control(window, key, Control::Dismiss, cx);
    }
    cx.refresh_windows();
}

// ── Package jobs ─────────────────────────────────────────────────────────

/// A window opened: it lists the package jobs.
pub fn open_window(window: u64, cx: &mut App) {
    cx.global_mut::<AppState>().jobs.open_window(window);
    refresh_packages(window, cx);
}

/// Cancels or dismisses a package job through the bridge, then reads its
/// state again.
pub fn control(window: u64, key: String, action: Control, cx: &mut App) {
    let jobs = &mut cx.global_mut::<AppState>().jobs;
    if !jobs.begin_control(window, &key, action) {
        return;
    }
    keep_ticking(cx);
    cx.refresh_windows();
    let reply = AppState::get(cx).package_jobs.control(action, key.clone());
    cx.spawn(async move |cx| {
        let result = reply.await;
        let ok = result.is_ok();
        cx.update(|cx| {
            let jobs = &mut cx.global_mut::<AppState>().jobs;
            jobs.end_control(window, &key, action, result);
            cx.refresh_windows();
            if ok {
                refresh_packages(window, cx);
            }
        });
    })
    .detach();
}

/// Reads the bridge's snapshot for `window` ("Reload job status").
pub fn refresh_packages(window: u64, cx: &mut App) {
    // The bridge's name for the window.
    let label = format!("gpui-{window}");
    let reply = AppState::get(cx).package_jobs.snapshot(label);
    cx.spawn(async move |cx| {
        let reply = reply.await;
        cx.update(|cx| {
            let jobs = &mut cx.global_mut::<AppState>().jobs;
            jobs.adopt_snapshot(window, reply);
            keep_ticking(cx);
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A `plugin-jobs:changed` payload from the plugin host. Once tombstones
/// overflowed, each window reads a new snapshot.
pub fn package_event(payload: &serde_json::Value, cx: &mut App) {
    let jobs = &mut cx.global_mut::<AppState>().jobs;
    let (changed, needs_snapshot) = jobs.package_event(payload);
    if changed {
        keep_ticking(cx);
        cx.refresh_windows();
    }
    if needs_snapshot {
        for window in AppState::get(cx).jobs.windows() {
            refresh_packages(window, cx);
        }
    }
}
