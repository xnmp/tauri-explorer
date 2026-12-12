//! A window's background jobs (ADR 0033; `ProgressDialog.svelte`'s image
//! rows, `JobsPanel.svelte`, `state/plugin-jobs.ts`): starting the
//! built-in image jobs, their outcomes and Retry, and the durable package
//! jobs with Cancel, Resume and Dismiss. State is
//! `model::background_jobs::BackgroundJobs`, one per window.
//!
//! Outcomes reach the window through its own channel. When the window
//! closes the channel closes: a job still running keeps going (only Cancel
//! stops a built-in job) and its late outcome is dropped instead of reaching another window.

use futures::StreamExt as _;
use gpui_kit::{App, Context, Subscription, WeakEntity, Window};

use crate::domain::toast::ToastKind;
use crate::model::background_jobs::{Announcement, BackgroundJobs, JobRef};
use crate::model::image_jobs::{Control, ImageKind, ImageRequest, JobEvent, JobSink};
use crate::ui::app_state::AppState;
use crate::ui::workspace::WorkspaceView;

/// One window's jobs and the channel their outcomes arrive on.
pub struct WindowJobs {
    pub model: BackgroundJobs,
    sink: Option<JobSink>,
    /// The package bridge's name for this window.
    label: String,
    ticking: bool,
    _closed: Subscription,
}

impl WindowJobs {
    pub fn new(client: u64, window: &Window, cx: &mut Context<WorkspaceView>) -> Self {
        let (sink, mut events) = futures::channel::mpsc::unbounded::<JobEvent>();
        cx.spawn(async move |this: WeakEntity<WorkspaceView>, cx| {
            while let Some(event) = events.next().await {
                let alive = this.update(cx, |ws, cx| {
                    if ws.jobs.sink.is_some() {
                        // A published image lands in its folder: list it
                        // again at once (`plugin-jobs.ts` refreshes too).
                        if let JobEvent::Complete { output_path, .. } = &event {
                            if let Some(folder) = crate::domain::paths::parent(output_path) {
                                AppState::dirs_changed(cx, vec![folder]);
                            }
                        }
                        let now = AppState::clock_ms(cx);
                        let toast = ws.jobs.model.outcome(event, now);
                        announce(ws, toast, cx);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let window_id = window.window_handle().window_id();
        let me = cx.entity().downgrade();
        let closed = cx.on_window_closed(move |cx, closed| {
            if closed == window_id {
                me.update(cx, |ws, _| ws.jobs.close()).ok();
            }
        });
        let jobs = Self {
            model: BackgroundJobs::default(),
            sink: Some(sink),
            label: format!("gpui-{client}"),
            ticking: false,
            _closed: closed,
        };
        let me = cx.entity().downgrade();
        cx.defer(move |cx| refresh_packages(me, cx));
        jobs
    }

    /// The window closed: no outcome reaches it any more.
    fn close(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.close_channel();
        }
    }

    pub fn is_open(&self) -> bool {
        self.sink.is_some()
    }
}

fn announce(ws: &mut WorkspaceView, toast: Option<Announcement>, cx: &mut Context<WorkspaceView>) {
    match toast {
        Some(Announcement::Success(m)) => ws.show_toast(ToastKind::Success, m, cx),
        Some(Announcement::Error(m)) => ws.show_toast(ToastKind::Error, m, cx),
        None => {}
    }
}

/// Keeps the window redrawing once a second while a job runs, so elapsed
/// times and estimates move.
fn tick(ws: &mut WorkspaceView, cx: &mut Context<WorkspaceView>) {
    if ws.jobs.ticking || !ws.jobs.model.has_active() {
        return;
    }
    ws.jobs.ticking = true;
    cx.spawn(async move |this: WeakEntity<WorkspaceView>, cx| loop {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(1))
            .await;
        let more = this
            .update(cx, |ws, cx| {
                cx.notify();
                let more = ws.jobs.is_open() && ws.jobs.model.has_active();
                ws.jobs.ticking = more;
                more
            })
            .unwrap_or(false);
        if !more {
            break;
        }
    })
    .detach();
}

/// The configured-key message the dialogs and a failed start show.
pub fn missing_key(kind: ImageKind) -> String {
    match kind {
        ImageKind::NanoBanana => "Gemini API key not configured.".into(),
        ImageKind::Upscale => "fal.ai API key not configured.".into(),
    }
}

/// Reads the plugin's key and starts `request` with the window's sink.
/// Resolves to the job id; registering it is the caller's.
fn launch(
    ws: WeakEntity<WorkspaceView>,
    request: ImageRequest,
    cx: &mut App,
) -> gpui_kit::Task<Result<u64, String>> {
    let kind = request.kind();
    let state = AppState::get(cx);
    let keys = state.plugin_keys.clone();
    let jobs = state.image_jobs.clone();
    cx.spawn(async move |cx| {
        let key = keys
            .key(kind.into())
            .await?
            .ok_or_else(|| missing_key(kind))?;
        let sink = ws
            .read_with(cx, |ws, _| ws.jobs.sink.clone())
            .ok()
            .flatten()
            .ok_or_else(|| "The window closed".to_string())?;
        jobs.start(request, key, sink).await
    })
}

/// Registers a started job in `ws` (its outcome may already be waiting).
fn register(
    ws: &mut WorkspaceView,
    id: u64,
    request: ImageRequest,
    cx: &mut Context<WorkspaceView>,
) {
    let label = crate::domain::wire::display(crate::domain::paths::basename(request.source()));
    let now = AppState::clock_ms(cx);
    let toast = ws.jobs.model.accept(id, label, request, now);
    announce(ws, toast, cx);
    tick(ws, cx);
    cx.notify();
}

/// Starts `request` in `ws`'s window and registers it. Resolves to the
/// job id.
pub fn start(
    ws: WeakEntity<WorkspaceView>,
    request: ImageRequest,
    cx: &mut App,
) -> gpui_kit::Task<Result<u64, String>> {
    let launched = launch(ws.clone(), request.clone(), cx);
    cx.spawn(async move |cx| {
        let id = launched.await?;
        ws.update(cx, |ws, cx| register(ws, id, request, cx)).ok();
        Ok(id)
    })
}

/// Retry on a failed built-in job: starts its request again. A started
/// replacement takes the failed entry's place; a refusal stays on it.
pub fn retry(
    ws: &mut WorkspaceView,
    kind: ImageKind,
    job_id: u64,
    cx: &mut Context<WorkspaceView>,
) {
    let Some(request) = ws.jobs.model.begin_retry(kind, job_id) else {
        return;
    };
    cx.notify();
    let launched = launch(cx.entity().downgrade(), request.clone(), cx);
    cx.spawn(async move |this: WeakEntity<WorkspaceView>, cx| {
        let result = launched.await;
        this.update(cx, |ws, cx| {
            let toast = ws.jobs.model.end_retry(
                kind,
                job_id,
                result.as_ref().map(|_| ()).map_err(Clone::clone),
            );
            announce(ws, toast, cx);
            if let Ok(id) = result {
                register(ws, id, request, cx);
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Cancel on a running built-in job (K-3): asks the platform to stop it;
/// the outcome event that follows settles the row as Cancelled. A finished
/// job does nothing; a platform that no longer accepts the cancel (the
/// output is already being published) gives the button back.
pub fn cancel_built_in(
    ws: &mut WorkspaceView,
    kind: ImageKind,
    job_id: u64,
    cx: &mut Context<WorkspaceView>,
) {
    if !ws.jobs.model.begin_cancel(kind, job_id) {
        return;
    }
    if !AppState::get(cx).image_jobs.cancel(job_id) {
        ws.jobs.model.end_cancel_refused(kind, job_id);
    }
    cx.notify();
}

/// Removes a settled entry (its × button). A package job is dismissed
/// through the bridge; its row leaves when the bridge says so.
pub fn dismiss(ws: &mut WorkspaceView, job: &JobRef, cx: &mut Context<WorkspaceView>) {
    match job {
        JobRef::BuiltIn(kind, id) => {
            ws.jobs.model.dismiss_built_in(*kind, *id);
            cx.notify();
        }
        JobRef::Native(key) => control(ws, key.clone(), Control::Dismiss, cx),
        JobRef::File(id) => {
            cx.global_mut::<crate::ui::app_state::AppState>()
                .jobs
                .clear(*id);
            cx.refresh_windows();
        }
    }
}

/// Clear Completed: settled built-in entries go at once, settled package
/// jobs are dismissed through the bridge.
pub fn clear_completed(ws: &mut WorkspaceView, cx: &mut Context<WorkspaceView>) {
    for key in ws.jobs.model.clear_completed() {
        control(ws, key, Control::Dismiss, cx);
    }
    cx.notify();
}

/// Cancel, Resume or Dismiss a package job through the bridge, then read
/// its state again.
pub fn control(
    ws: &mut WorkspaceView,
    key: String,
    action: Control,
    cx: &mut Context<WorkspaceView>,
) {
    if !ws.jobs.model.begin_control(&key, action) {
        return;
    }
    cx.notify();
    let bridge = AppState::get(cx).package_jobs.clone();
    let reply = bridge.control(action, key.clone());
    cx.spawn(async move |this: WeakEntity<WorkspaceView>, cx| {
        let result = reply.await;
        let ok = result.is_ok();
        this.update(cx, |ws, cx| {
            ws.jobs.model.end_control(&key, action, result);
            cx.notify();
        })
        .ok();
        if ok {
            cx.update(|cx| refresh_packages(this, cx));
        }
    })
    .detach();
}

/// Reads the bridge's snapshot into `ws` ("Reload job status").
pub fn refresh_packages(ws: WeakEntity<WorkspaceView>, cx: &mut App) {
    let Some(label) = ws.read_with(cx, |ws, _| ws.jobs.label.clone()).ok() else {
        return;
    };
    let reply = AppState::get(cx).package_jobs.snapshot(label);
    cx.spawn(async move |cx| {
        let result = reply.await;
        ws.update(cx, |ws, cx| {
            match result {
                Ok(value) => {
                    ws.jobs.model.adopt_snapshot(&value);
                }
                Err(e) => ws.jobs.model.monitoring_error = Some(e),
            }
            tick(ws, cx);
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// A `plugin-jobs:changed` payload from the plugin host: every window
/// applies it; one whose tombstones overflowed reads a new snapshot.
pub fn package_event(payload: &serde_json::Value, cx: &mut App) {
    let windows: Vec<WeakEntity<WorkspaceView>> =
        AppState::get(cx).workspaces.values().cloned().collect();
    for ws in windows {
        let needs_snapshot = ws
            .update(cx, |ws, cx| {
                let (changed, needs) = ws.jobs.model.package_event(payload);
                if changed {
                    tick(ws, cx);
                    cx.notify();
                }
                needs
            })
            .unwrap_or(false);
        if needs_snapshot {
            refresh_packages(ws, cx);
        }
    }
}
