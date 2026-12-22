//! The built-in image jobs and the background jobs surfaces (ADR 0033;
//! `e2e/nano-banana.spec.ts`, `upscale.spec.ts`,
//! `image-generation-progress.spec.ts`, `plugin-job-retry.spec.ts`,
//! `native-ai-presentation.spec.ts`): the AI submenu's image items, the
//! request dialogs, the jobs' progress, outcomes, Retry and window
//! ownership, and durable package jobs with Cancel and Dismiss. Every
//! provider, key store and job bridge here is a fake: nothing reaches a
//! provider, a real key or the user's profile.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::ai::{fixture, Fixture, Scripted};
use common::layout::{self, Axis, Role};
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::ai::Secret;
use explorer_gpui::model::image_jobs::{
    Control, ImageJobs, ImageKind, ImageRequest, JobEvent, JobSink, MemoryKeys, PackageJobs,
    PluginKeys, Reply,
};
use explorer_gpui::model::jobs::JobRef;
use explorer_gpui::ui::image_jobs::KeyState;
use explorer_gpui::ui::workspace::Overlay;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use serde_json::{json, Value};

/// Records every start; answers with the next id or the refusal set.
#[derive(Clone, Default)]
struct Jobs(Arc<Mutex<JobsInner>>);

#[derive(Default)]
struct JobsInner {
    started: Vec<(ImageRequest, String)>,
    sinks: Vec<JobSink>,
    refuse: Option<String>,
    /// Publishes this outcome before the start reply returns.
    early: bool,
    next: u64,
    /// Job ids the platform would still accept a cancel for.
    cancellable: Vec<u64>,
    /// Every cancel asked for, accepted or not.
    cancels: Vec<u64>,
}

impl ImageJobs for Jobs {
    fn start(&self, request: ImageRequest, key: Secret, sink: JobSink) -> Reply<u64> {
        let mut inner = self.0.lock().unwrap();
        if let Some(e) = inner.refuse.clone() {
            return Box::pin(async move { Err(e) });
        }
        inner.next += 1;
        let id = 100 + inner.next;
        if inner.early {
            sink.unbounded_send(JobEvent::Complete {
                kind: request.kind(),
                job_id: id,
                output_path: "/out/early.png".into(),
                warning: None,
            })
            .unwrap();
        }
        inner.started.push((request, key.expose()));
        inner.sinks.push(sink);
        inner.cancellable.push(id);
        Box::pin(async move { Ok(id) })
    }

    /// As the platform: an accepted cancel makes the job report its
    /// "Plugin job cancelled" error, once.
    fn cancel(&self, job_id: u64) -> bool {
        let mut inner = self.0.lock().unwrap();
        inner.cancels.push(job_id);
        let Some(at) = inner.cancellable.iter().position(|id| *id == job_id) else {
            return false;
        };
        inner.cancellable.remove(at);
        let kind = inner.started.last().map(|(r, _)| r.kind()).unwrap();
        let _ = inner.sinks[job_id as usize - 101].unbounded_send(JobEvent::Failed {
            kind,
            job_id,
            error: "Plugin job cancelled".into(),
        });
        true
    }
}

impl Jobs {
    /// Reports `event` on the channel its job was started with.
    fn send(&self, event: JobEvent) {
        let (JobEvent::Complete { job_id, .. } | JobEvent::Failed { job_id, .. }) = &event;
        let inner = self.0.lock().unwrap();
        let _ = inner.sinks[*job_id as usize - 101].unbounded_send(event);
    }
}

/// A scripted job bridge: its snapshot and the controls it was asked for.
#[derive(Clone, Default)]
struct Bridge(Arc<Mutex<BridgeInner>>);

#[derive(Default)]
struct BridgeInner {
    jobs: Vec<Value>,
    watermark: u64,
    calls: Vec<String>,
    refuse: Option<String>,
}

impl PackageJobs for Bridge {
    fn snapshot(&self, label: String) -> Reply<Value> {
        let inner = self.0.lock().unwrap();
        let v = json!({"originWindow": label, "watermark": inner.watermark, "jobs": inner.jobs});
        Box::pin(async move { Ok(v) })
    }

    fn control(&self, control: Control, job_key: String) -> Reply<()> {
        let mut inner = self.0.lock().unwrap();
        inner.calls.push(format!("{control:?}:{}", &job_key[..4]));
        let r = inner.refuse.clone().map_or(Ok(()), Err);
        Box::pin(async move { r })
    }
}

struct Fx {
    fx: Fixture,
    jobs: Jobs,
    keys: MemoryKeys,
    bridge: Bridge,
}

fn setup(cx: &mut TestAppContext, keyed: bool, bridge: Bridge) -> Fx {
    let jobs = Jobs::default();
    let keys = MemoryKeys::default();
    if keyed {
        keys.0
            .lock()
            .unwrap()
            .insert(ImageKind::NanoBanana.into(), "gemini-test-key".into());
        keys.0
            .lock()
            .unwrap()
            .insert(ImageKind::Upscale.into(), "fal-test-key".into());
    }
    let (j, k, b) = (jobs.clone(), keys.clone(), bridge.clone());
    let fx = fixture(
        cx,
        Scripted::available(),
        &["image.png", "image_edit.png", "notes.md", "anim.gif"],
        &[],
        move |state| {
            state.image_jobs = Arc::new(j);
            state.plugin_keys = Arc::new(k);
            state.package_jobs = Arc::new(b);
        },
    );
    Fx {
        fx,
        jobs,
        keys,
        bridge,
    }
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    fx.with_window(cx, |w, cx| w.click(id, cx));
    fx.settle(cx);
}

/// Scrolls the Plugins dialog's body so element `id` is near its top.
fn scroll_to(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let (body, row) = fx.with_window(cx, |w, _| {
        (
            w.find("plugins-body").bounds(),
            w.find(id.to_string()).bounds(),
        )
    });
    let by = row.origin.y - body.origin.y - gpui_kit::px(20.);
    fx.with_window(cx, |w, cx| {
        w.scroll(
            "plugins-body",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), -by)),
            cx,
        )
    });
    fx.settle(cx);
}

fn open_dialog(cx: &mut TestAppContext, fx: &Fixture, file: &str, item: &str) {
    fx.right_click(cx, file);
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, item);
}

fn dialog_key(cx: &mut TestAppContext, fx: &Fixture) -> Option<KeyState> {
    fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::ImageJob(v)) => Some(v.read(cx).key_state()),
        _ => None,
    })
}

fn rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<explorer_gpui::model::jobs::Row> {
    fx.ws.read_with(cx, |ws, cx| ws.job_rows(cx))
}

/// Opens Nano Banana on image.png, types the prompt and presses Enter.
fn generate(cx: &mut TestAppContext, fx: &Fixture, prompt: &str) {
    open_dialog(cx, fx, "image.png", "Edit with Nano Banana");
    cx.simulate_input(fx.handle, prompt);
    fx.settle(cx);
    fx.keys(cx, "enter");
}

#[gpui_kit::test]
fn the_ai_submenu_offers_the_image_items_only_for_images_they_accept(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    fx.right_click(cx, "image.png");
    fx.menu_click(cx, "AI");
    let items = fx.texts_in(cx, "ai-submenu");
    assert!(
        items.contains(&"Edit with Nano Banana".to_string()),
        "{items:?}"
    );
    assert!(items.contains(&"Upscale Image".to_string()), "{items:?}");
    fx.keys(cx, "escape");
    fx.keys(cx, "escape");
    fx.right_click(cx, "anim.gif");
    fx.menu_click(cx, "AI");
    let items = fx.texts_in(cx, "ai-submenu");
    assert!(items.contains(&"Edit with Nano Banana".to_string()));
    assert!(
        !items.contains(&"Upscale Image".to_string()),
        "fal rejects GIF"
    );
    fx.keys(cx, "escape");
    fx.keys(cx, "escape");
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    let items = fx.texts_in(cx, "ai-submenu");
    assert!(!items
        .iter()
        .any(|i| i.contains("Nano Banana") || i.contains("Upscale")));
    fx.keys(cx, "escape");
    fx.keys(cx, "escape");
    // Disabling the plugin removes its item.
    cx.update(|cx| explorer_gpui::ui::plugins::set_enabled("nano-banana", false, cx));
    fx.settle(cx);
    fx.right_click(cx, "image.png");
    fx.menu_click(cx, "AI");
    let items = fx.texts_in(cx, "ai-submenu");
    assert!(
        !items.contains(&"Edit with Nano Banana".to_string()),
        "{items:?}"
    );
    assert!(items.contains(&"Upscale Image".to_string()));
}

#[gpui_kit::test]
fn without_a_key_the_dialog_points_to_the_key_field_and_starts_nothing(cx: &mut TestAppContext) {
    let f = setup(cx, false, Bridge::default());
    let fx = &f.fx;
    open_dialog(cx, fx, "image.png", "Edit with Nano Banana");
    assert_eq!(dialog_key(cx, fx), Some(KeyState::Missing));
    assert!(fx
        .texts_in(cx, "image-job")
        .contains(&"Gemini API key not configured.".to_string()));
    fx.keys(cx, "enter");
    assert!(f.jobs.0.lock().unwrap().started.is_empty());
    click(cx, fx, "image-job-open-settings");
    assert!(fx.ws.read_with(cx, |ws, _| matches!(
        ws.overlay(),
        Some(Overlay::Plugins(_))
    )));
    // The Plugins dialog's plugin sections hold the key, masked, and never
    // draw it back (`PluginSettings.svelte`).
    scroll_to(cx, fx, "plugin-key-nano-banana");
    let (body, field) = fx.with_window(cx, |w, _| {
        (
            w.find("plugins-body").bounds(),
            w.find("plugin-key-field-nano-banana").bounds(),
        )
    });
    assert!(
        field.origin.x + field.size.width <= body.origin.x + body.size.width,
        "the key row fits the dialog: {field:?} in {body:?}"
    );
    click(cx, fx, "plugin-key-field-nano-banana");
    cx.simulate_input(fx.handle, "typed-secret-key");
    fx.settle(cx);
    click(cx, fx, "plugin-key-save-nano-banana");
    assert_eq!(
        f.keys
            .0
            .lock()
            .unwrap()
            .get(&ImageKind::NanoBanana.into())
            .cloned(),
        Some("typed-secret-key".to_string())
    );
    let drawn = fx.texts_in(cx, "plugin-keys");
    assert!(drawn.contains(&"Stored".to_string()), "{drawn:?}");
    let all = fx.with_window(cx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>()
    });
    assert!(!all.iter().any(|t| t.contains("typed-secret-key")));
    // The field never shows the key: Save with it untouched keeps it.
    click(cx, fx, "plugin-key-save-nano-banana");
    assert_eq!(
        f.keys
            .0
            .lock()
            .unwrap()
            .get(&ImageKind::NanoBanana.into())
            .cloned(),
        Some("typed-secret-key".to_string()),
        "an untouched Save erases nothing"
    );
    // A narrow window keeps the row readable: the controls sit under the
    // help text, inside the dialog.
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(480.), gpui_kit::px(800.)));
    fx.settle(cx);
    let (body, row, field) = fx.with_window(cx, |w, _| {
        (
            w.find("plugins-body").bounds(),
            w.find("plugin-key-nano-banana").bounds(),
            w.find("plugin-key-field-nano-banana").bounds(),
        )
    });
    assert!(row.size.height < gpui_kit::px(200.), "{row:?}");
    assert!(
        field.right() <= body.right() && field.size.width >= gpui_kit::px(60.),
        "{field:?} in {body:?}"
    );
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(1200.), gpui_kit::px(800.)));
    fx.settle(cx);
    scroll_to(cx, fx, "plugin-key-nano-banana");
    click(cx, fx, "plugin-key-clear-nano-banana");
    assert_eq!(
        f.keys
            .0
            .lock()
            .unwrap()
            .get(&ImageKind::NanoBanana.into())
            .cloned(),
        Some(String::new()),
        "Clear removes it"
    );
    assert!(fx
        .texts_in(cx, "plugin-keys")
        .contains(&"Not set".to_string()));
    assert!(!fx
        .toasts(cx)
        .iter()
        .any(|(_, t)| t.contains("typed-secret-key")));
}

#[gpui_kit::test]
fn generate_starts_the_job_with_the_stored_key_and_shows_its_progress(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    open_dialog(cx, fx, "image.png", "Edit with Nano Banana");
    assert_eq!(dialog_key(cx, fx), Some(KeyState::Present));
    let output = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::ImageJob(v)) => v.read(cx).output_name(cx),
        _ => String::new(),
    });
    assert_eq!(output, "image_edit_2.png", "image_edit.png is taken");
    cx.simulate_input(fx.handle, "Make it daytime");
    fx.settle(cx);
    fx.keys(cx, "enter");
    let (request, key) = f.jobs.0.lock().unwrap().started[0].clone();
    assert_eq!(key, "gemini-test-key");
    assert_eq!(
        request,
        ImageRequest::NanoBanana {
            source: fx.path("image.png"),
            prompt: "Make it daytime".into(),
            output_dir: explorer_gpui::domain::wire::to_wire(&fx.root),
            output_filename: "image_edit_2.png".into(),
            model: "nanobanana-pro".into(),
        }
    );
    assert!(fx
        .toasts(cx)
        .contains(&(ToastKind::Info, "Nano Banana job started: image.png".into())));
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.overlay().is_none()),
        "closed"
    );
    // The progress panel shows the job with an explicit estimate.
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"Image generation".to_string()));
    let row = &rows(cx, fx)[0];
    assert_eq!(row.label, "image.png");
    assert_eq!(row.detail, "Make it daytime");
    assert_eq!(row.progress.as_ref().map(|p| p.0), Some(0));
    let panel = fx.texts_in(cx, "jobs-panel");
    assert!(
        panel.iter().any(|t| t.starts_with("Estimate \u{b7}")),
        "an explicit estimate: {panel:?}"
    );
    // The panel sits in the window's bottom-right corner.
    let (panel_box, viewport) = fx.with_window(cx, |w, _| {
        (w.find("jobs-panel").bounds(), w.viewport_size())
    });
    assert!(
        viewport.width - panel_box.right() < gpui_kit::px(25.)
            && viewport.height - panel_box.bottom() < gpui_kit::px(25.),
        "{panel_box:?} in {viewport:?}"
    );
    // Ctrl+J lists the same job; closing it leaves the panel.
    fx.keys(cx, "ctrl-j");
    assert!(fx
        .texts_in(cx, "background-jobs-body")
        .contains(&"image.png".to_string()));
    fx.keys(cx, "escape");
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"image.png".to_string()));
    cx.executor().advance_clock(Duration::from_secs(61));
    fx.settle(cx);
    let row = &rows(cx, fx)[0];
    assert_eq!(row.timing.as_deref(), Some("1m 1s elapsed"));
    assert_eq!(row.progress.as_ref().map(|p| p.0), Some(50));
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"1m 1s elapsed".to_string()));
    // The platform publishes the file, then the outcome; no watcher fires
    // here (ManualWatcher), so the listing shows it only if the outcome
    // refreshes its folder.
    std::fs::write(fx.root.join("image_edit_2.png"), b"png").unwrap();
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: fx.path("image_edit_2.png"),
        warning: None,
    });
    fx.settle(cx);
    let entry = format!("entry-{}", fx.path("image_edit_2.png"));
    assert!(
        fx.with_window(cx, |w, _| w
            .try_find(gpui_kit::SharedString::from(entry))
            .is_some()),
        "the published image is listed"
    );
    assert!(fx.toasts(cx).contains(&(
        ToastKind::Success,
        "Nano Banana complete: image_edit_2.png".into()
    )));
    let panel = fx.texts_in(cx, "jobs-panel");
    assert!(panel.contains(&"Complete".to_string()), "{panel:?}");
    assert_eq!(rows(cx, fx)[0].progress, None, "the bar goes at Complete");
    assert!(
        !panel.iter().any(|t| t.starts_with("Estimate")),
        "no estimate once complete: {panel:?}"
    );
    cx.executor().advance_clock(Duration::from_secs(60));
    fx.settle(cx);
    assert_eq!(
        rows(cx, fx)[0].timing.as_deref(),
        Some("1m 1s elapsed"),
        "frozen"
    );
    // Close dismisses the settled job and the panel goes.
    click(cx, fx, "jobs-progress-close");
    assert!(rows(cx, fx).is_empty());
    assert!(fx.texts_in(cx, "jobs-panel").is_empty());
}

#[gpui_kit::test]
fn upscale_sends_the_chosen_factor(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    open_dialog(cx, fx, "image.png", "Upscale Image");
    click(cx, fx, ("image-job-factor", 2usize));
    click(cx, fx, "image-job-generate");
    let (request, key) = f.jobs.0.lock().unwrap().started[0].clone();
    assert_eq!(key, "fal-test-key");
    assert!(matches!(
        request,
        ImageRequest::Upscale { factor: 4, ref output_filename, .. } if output_filename == "image_upscaled.png"
    ));
    assert!(fx
        .toasts(cx)
        .contains(&(ToastKind::Info, "Upscale started: image.png".into())));
    assert_eq!(rows(cx, fx)[0].detail, "Upscale 4×");
}

#[gpui_kit::test]
fn an_outcome_that_arrives_before_the_start_reply_still_lands(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    f.jobs.0.lock().unwrap().early = true;
    generate(cx, &f.fx, "Make it daytime");
    let row = &rows(cx, &f.fx)[0];
    assert_eq!(row.status, "Complete");
    assert_eq!(row.output.as_deref(), Some("early.png"));
}

/// Two jobs run at once and end in the other order: each outcome settles
/// its own row, and the one still running keeps its estimate and Cancel.
#[gpui_kit::test]
fn an_outcome_settles_only_the_job_it_belongs_to(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    // The panel covers the file rows' menu: open the dialog directly.
    let source = fx.path("image.png");
    fx.with_window(cx, |w, cx| {
        fx.ws.update(cx, |ws, cx| {
            ws.open_image_job(ImageKind::Upscale, source, w, cx)
        })
    });
    fx.settle(cx);
    click(cx, fx, "image-job-generate");
    assert_eq!(rows(cx, fx).len(), 2);
    f.jobs.send(JobEvent::Failed {
        kind: ImageKind::Upscale,
        job_id: 102,
        error: "quota".into(),
    });
    fx.settle(cx);
    let r = rows(cx, fx);
    assert_eq!((r[0].job_id, r[0].cancel), (101, Some(true)));
    assert!(r[0].progress.is_some(), "still running");
    assert_eq!((r[1].job_id, r[1].status.as_str()), (102, "quota"));
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: fx.path("image_edit_2.png"),
        warning: None,
    });
    fx.settle(cx);
    let r = rows(cx, fx);
    assert_eq!(r[0].status, "Complete");
    assert_eq!(r[1].status, "quota");
}

#[gpui_kit::test]
fn a_refused_start_keeps_the_dialog_with_the_reason(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    f.jobs.0.lock().unwrap().refuse = Some("Enter an edit prompt of 1–16,000 bytes".into());
    generate(cx, &f.fx, "x");
    let fx = &f.fx;
    assert!(fx.toasts(cx).contains(&(
        ToastKind::Error,
        "Failed to start job: Enter an edit prompt of 1–16,000 bytes".into()
    )));
    let submitting = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::ImageJob(v)) => Some(v.read(cx).submitting()),
        _ => None,
    });
    assert_eq!(submitting, Some(false), "the dialog stays, ready again");
    assert!(rows(cx, fx).is_empty());
}

#[gpui_kit::test]
fn retry_replaces_a_failed_job_and_a_refused_retry_keeps_it(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    f.jobs.send(JobEvent::Failed {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        error: "nano-banana job timed out".into(),
    });
    fx.settle(cx);
    assert!(fx.toasts(cx).contains(&(
        ToastKind::Error,
        "Nano Banana failed: nano-banana job timed out".into()
    )));
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"nano-banana job timed out".to_string()));
    click(cx, fx, ("job-row-retry", 0usize));
    let started = f.jobs.0.lock().unwrap().started.clone();
    assert_eq!(started.len(), 2);
    assert_eq!(started[1].0, started[0].0, "the same request again");
    let r = rows(cx, fx);
    assert_eq!(r.len(), 1, "the replacement takes the failed entry's place");
    assert_eq!(r[0].job_id, 102);
    assert!(r[0].progress.is_some());
    // A retry that cannot start keeps the entry and shows why.
    f.jobs.send(JobEvent::Failed {
        kind: ImageKind::NanoBanana,
        job_id: 102,
        error: "refused".into(),
    });
    fx.settle(cx);
    f.jobs.0.lock().unwrap().refuse = Some("Rate limited, try later".into());
    click(cx, fx, ("job-row-retry", 0usize));
    let r = rows(cx, fx);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].job_id, 102);
    assert_eq!(r[0].status, "Rate limited, try later");
    assert_eq!(r[0].retry, Some(true), "enabled again");
    // The Jobs Panel lists it as failed.
    fx.keys(cx, "ctrl-j");
    let panel = fx.texts_in(cx, "background-jobs");
    assert!(
        panel.contains(&"Rate limited, try later".to_string()),
        "{panel:?}"
    );
}

#[gpui_kit::test]
fn closing_the_window_stops_its_outcomes_and_keeps_other_windows_clean(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    let sink = f.jobs.0.lock().unwrap().sinks[0].clone();
    assert!(!sink.is_closed());
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(sink.is_closed(), "the window's channel closed with it");
    assert!(sink
        .unbounded_send(JobEvent::Complete {
            kind: ImageKind::NanoBanana,
            job_id: 101,
            output_path: "/late.png".into(),
            warning: None,
        })
        .is_err());
}

#[gpui_kit::test]
fn cancel_stops_a_running_image_job_and_reports_it_cancelled(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    let r = rows(cx, fx);
    assert_eq!(r[0].cancel, Some(true), "a running job offers Cancel");
    // The panel's Cancel is the 20px × (`.action-btn`), not a text button.
    let cancel = fx.with_window(cx, |w, _| {
        w.try_find(("job-row-cancel", 0usize)).map(|e| e.bounds())
    });
    assert_eq!(
        cancel.map(|b| (b.size.width, b.size.height)),
        Some((gpui_kit::px(20.), gpui_kit::px(20.)))
    );
    assert!(!fx
        .texts_in(cx, "jobs-panel")
        .contains(&"Cancel".to_string()));
    click(cx, fx, ("job-row-cancel", 0usize));
    assert_eq!(f.jobs.0.lock().unwrap().cancels, [101]);
    let r = rows(cx, fx);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].status, "Cancelled");
    assert!(r[0].progress.is_none(), "no longer running");
    assert_eq!(r[0].cancel, None);
    assert_eq!(r[0].retry, None);
    assert_eq!(r[0].dismiss, Some(true));
    assert!(
        !fx.toasts(cx).iter().any(|(k, _)| *k == ToastKind::Error),
        "a cancel is not a failure: {:?}",
        fx.toasts(cx)
    );
}

/// AUD-8: a running job turns a spinner, the progress panel's 14px
/// `.spinner-small` (`ProgressDialog.svelte:226`) and Ctrl+J's 16px
/// `.spinner` (`JobsPanel.svelte:90`), until it finishes.
#[gpui_kit::test]
fn a_running_job_turns_a_spinner_until_it_finishes(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    let spinner = ("job-row-spinner", 0usize);
    let side = |cx: &mut TestAppContext, scope: &'static str| {
        fx.with_window(cx, |w, _| {
            w.within(scope)
                .try_find(spinner)
                .map(|e| e.bounds().size.width)
        })
    };
    assert_eq!(side(cx, "jobs-panel"), Some(gpui_kit::px(14.)));
    fx.keys(cx, "ctrl-j");
    assert_eq!(side(cx, "background-jobs"), Some(gpui_kit::px(16.)));
    fx.keys(cx, "escape");

    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: fx.path("image_edit_2.png"),
        warning: None,
    });
    fx.settle(cx);
    assert_eq!(rows(cx, fx)[0].status, "Complete");
    assert_eq!(side(cx, "jobs-panel"), None, "finished");
}

/// DLG-8 (`ProgressDialog.svelte` `.job-prompt`; headless WebKit at 100%,
/// `dlgmenu-notes.md`): in the progress panel the prompt is 12px on 18px
/// lines, at most two (36px), with 6px before the bar.
#[gpui_kit::test]
fn the_panel_clamps_a_long_prompt_to_two_12px_lines(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(
        cx,
        fx,
        "Make it daytime and add a very long description so that the prompt wraps over \
         more than two lines in the panel to see the clamp work, then some more words",
    );
    let at = |cx: &mut TestAppContext, id: (&'static str, usize)| {
        fx.with_window(cx, |w, _| w.within("jobs-panel").find(id).bounds())
    };
    let prompt = at(cx, ("job-row-detail", 0));
    let bar = at(cx, ("job-row-progress", 0));
    assert_eq!(prompt.size.height, gpui_kit::px(36.), "{prompt:?}");
    assert_eq!(bar.top() - prompt.bottom(), gpui_kit::px(6.), "{bar:?}");
}

#[gpui_kit::test]
fn cancelling_a_finished_job_does_nothing(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: fx.path("image_edit_2.png"),
        warning: None,
    });
    fx.settle(cx);
    let r = rows(cx, fx);
    assert_eq!(r[0].cancel, None, "no Cancel on a finished job");
    let JobRef::Job(id) = r[0].job else {
        panic!("an image job: {:?}", r[0].job)
    };
    cx.update(|cx| explorer_gpui::ui::jobs::cancel(id, cx));
    fx.settle(cx);
    assert!(f.jobs.0.lock().unwrap().cancels.is_empty(), "never asked");
    let r = rows(cx, fx);
    assert_eq!(r[0].status, "Complete");
}

#[gpui_kit::test]
fn a_cancel_the_platform_refuses_gives_the_button_back(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    // Past the point of cancelling (the output is being published).
    f.jobs.0.lock().unwrap().cancellable.clear();
    click(cx, fx, ("job-row-cancel", 0usize));
    let r = rows(cx, fx);
    assert_eq!(r[0].cancel, Some(true), "still running and cancellable");
    assert!(!r[0].cancel_requested);
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: fx.path("image_edit_2.png"),
        warning: None,
    });
    fx.settle(cx);
    assert_eq!(rows(cx, fx)[0].status, "Complete");
}

#[gpui_kit::test]
fn the_jobs_panel_lists_jobs_and_clears_completed_ones(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    fx.keys(cx, "ctrl-j");
    assert!(fx
        .texts_in(cx, "background-jobs")
        .contains(&"No background jobs".to_string()));
    fx.keys(cx, "escape");
    generate(cx, fx, "Make it daytime");
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: fx.path("image_edit_2.png"),
        warning: None,
    });
    fx.settle(cx);
    fx.keys(cx, "ctrl-j");
    let panel = fx.texts_in(cx, "background-jobs");
    assert!(panel.contains(&"image.png".to_string()), "{panel:?}");
    assert!(
        panel.contains(&"image_edit_2.png".to_string()),
        "the output"
    );
    click(cx, fx, "background-jobs-clear");
    assert!(fx
        .texts_in(cx, "background-jobs")
        .contains(&"No background jobs".to_string()));
}

fn record(revision: u64, state: &str) -> Value {
    json!({
        "jobKey": "a".repeat(48),
        "owner": {"packageId": "xnmp.trace-explorer", "digest": "b".repeat(64), "incarnation": 1},
        "operationId": "retained-operation", "jobId": 99001, "kind": "openai-image",
        "label": "retained.png", "originWindow": "fixture-window", "revision": revision,
        "createdAtMs": 1000, "updatedAtMs": 2000, "state": state,
    })
}

#[gpui_kit::test]
fn package_jobs_recover_without_fabricated_progress_and_dismiss_through_the_bridge(
    cx: &mut TestAppContext,
) {
    let bridge = Bridge::default();
    {
        let mut b = bridge.0.lock().unwrap();
        b.jobs = vec![record(1, "recovering")];
        b.watermark = 1;
    }
    let f = setup(cx, true, bridge);
    let fx = &f.fx;
    let panel = fx.texts_in(cx, "jobs-panel");
    assert!(
        panel.contains(&"Recovering original operation".to_string()),
        "{panel:?}"
    );
    assert!(rows(cx, fx)[0].progress.is_none(), "no fabricated progress");
    assert_eq!(
        rows(cx, fx)[0].dismiss,
        None,
        "an active job is not dismissed"
    );
    click(cx, fx, ("job-row-cancel", 0usize));
    assert_eq!(f.bridge.0.lock().unwrap().calls, ["Cancel:aaaa"]);
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"Recovering original operation · cancellation requested".to_string()));
    // A forged owner changes nothing; the real completion does.
    let mut forged = record(2, "completed");
    forged["owner"]["packageId"] = json!("xnmp.image-generation");
    cx.update(|cx| {
        explorer_gpui::ui::jobs::package_event(&json!({"type": "updated", "job": forged}), cx)
    });
    fx.settle(cx);
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"Recovering original operation · cancellation requested".to_string()));
    cx.update(|cx| {
        explorer_gpui::ui::jobs::package_event(
            &json!({"type": "updated", "job": record(3, "completed")}),
            cx,
        )
    });
    fx.settle(cx);
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"Complete".to_string()));
    // A dismissal the bridge refuses keeps the row with the reason.
    f.bridge.0.lock().unwrap().refuse = Some("Presentation ledger unavailable".into());
    click(cx, fx, ("job-row-dismiss", 0usize));
    assert!(fx
        .texts_in(cx, "jobs-panel")
        .contains(&"Presentation ledger unavailable".to_string()));
    assert_eq!(rows(cx, fx).len(), 1);
    f.bridge.0.lock().unwrap().refuse = None;
    f.bridge.0.lock().unwrap().jobs.clear();
    f.bridge.0.lock().unwrap().watermark = 4;
    click(cx, fx, ("job-row-dismiss", 0usize));
    assert!(
        rows(cx, fx).is_empty(),
        "the bridge's next snapshot drops it"
    );
    assert_eq!(
        f.bridge.0.lock().unwrap().calls,
        ["Cancel:aaaa", "Dismiss:aaaa", "Dismiss:aaaa"]
    );
}

#[gpui_kit::test]
fn the_job_surfaces_keep_their_rows_inside_them_at_any_width(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(
        cx,
        fx,
        "Make the sky dramatic with a very long prompt that must wrap or cut inside the row",
    );
    f.jobs.send(JobEvent::Failed {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        error: "nano-banana job timed out".into(),
    });
    fx.settle(cx);
    let classify = |id: &str| {
        if id.starts_with("job-row") || id.starts_with("background-jobs-item") {
            Some(Role::Item)
        } else {
            None
        }
    };
    for width in [480.0f32, 900., 1600.] {
        let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(800.)));
        fx.settle(cx);
        let s = fx.with_window(cx, |w, _| {
            let content = layout::Rect::of(w.find("jobs-panel").bounds());
            layout::collect(
                w,
                "progress panel",
                &["jobs-panel"],
                content,
                Axis::Y,
                classify,
            )
        });
        assert!(
            s.nodes.len() >= 2 && !s.texts.is_empty(),
            "progress panel: nothing collected"
        );
        layout::assert_clean(&s, &format!("progress panel at {width}px"));
        fx.keys(cx, "ctrl-j");
        let s = fx.with_window(cx, |w, _| {
            let content = layout::Rect::of(w.find("background-jobs-body").bounds());
            layout::collect(
                w,
                "jobs dialog",
                &["background-jobs-body"],
                content,
                Axis::Y,
                classify,
            )
        });
        assert!(
            s.nodes.len() >= 2 && !s.texts.is_empty(),
            "jobs dialog: nothing collected"
        );
        layout::assert_clean(&s, &format!("jobs dialog at {width}px"));
        fx.keys(cx, "escape");
        // The progress panel covers the file rows of a narrow window.
        let source = fx.path("image.png");
        fx.with_window(cx, |w, cx| {
            fx.ws.update(cx, |ws, cx| {
                ws.open_image_job(ImageKind::NanoBanana, source, w, cx)
            })
        });
        fx.settle(cx);
        let s = fx.with_window(cx, |w, _| {
            let content = layout::Rect::of(w.find("image-job-body").bounds());
            layout::collect(
                w,
                "image dialog",
                &["image-job-body"],
                content,
                Axis::Y,
                |id| id.starts_with("image-job-").then_some(Role::Item),
            )
        });
        assert!(
            s.nodes.len() >= 2 && !s.texts.is_empty(),
            "image dialog: nothing collected"
        );
        layout::assert_clean(&s, &format!("image dialog at {width}px"));
        fx.keys(cx, "escape");
    }
}

/// Keys never leave the key store as text the shell keeps or draws.
#[gpui_kit::test]
fn a_stored_key_is_never_drawn(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    generate(cx, fx, "Make it daytime");
    fx.keys(cx, "ctrl-j");
    let all = fx.with_window(cx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>()
    });
    assert!(!all.iter().any(|t| t.contains("gemini-test-key")));
    let key = futures::executor::block_on(f.keys.key(ImageKind::NanoBanana.into())).unwrap();
    assert_eq!(format!("{key:?}"), "Some(Secret(..))");
}

/// `LB:jobs-panel` & `LB:native-ai-presentation` (`JobsPanel.svelte:115`):
/// a completed image job exposes "Show image", which closes the Jobs dialog
/// and navigates/selects the generated output in the active pane.
#[gpui_kit::test]
fn show_image_button_closes_jobs_panel_and_reveals_output(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    let out_dir = fx.root.join("generated");
    std::fs::create_dir(&out_dir).unwrap();
    let out_file = out_dir.join("image_edit_2.png");
    std::fs::write(&out_file, b"\x89PNG\r\n\x1a\n").unwrap();
    let out_wire = explorer_gpui::domain::wire::to_wire(&out_file);

    generate(cx, fx, "Make it daytime");
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: out_wire.clone(),
        warning: None,
    });
    fx.settle(cx);

    fx.keys(cx, "ctrl-j");
    assert!(
        fx.texts_in(cx, "background-jobs")
            .contains(&"Show image".to_string()),
        "completed image job must offer Show image"
    );
    click(cx, fx, ("job-row-reveal", 0usize));
    for _ in 0..20 {
        fx.settle(cx);
        let selected: Vec<String> = fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane()
                .read(cx)
                .state
                .selected_entries()
                .into_iter()
                .map(|(p, _)| p)
                .collect()
        });
        if selected == [out_wire.clone()] {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let (current_dir, selected) = fx.ws.read_with(cx, |ws, cx| {
        let p = ws.active_pane();
        let p = p.read(cx);
        (
            p.state.path().to_string(),
            p.state
                .selected_entries()
                .into_iter()
                .map(|(p, _)| p)
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(
        current_dir,
        explorer_gpui::domain::wire::to_wire(&out_dir),
        "pane navigated to generated image folder"
    );
    assert_eq!(selected, [out_wire], "generated image selected");
}

/// Waits for the active pane to select exactly `want` (the reveal's
/// navigation finishes on a background load).
fn wait_selected(cx: &mut TestAppContext, fx: &Fixture, want: &str) {
    for _ in 0..40 {
        fx.settle(cx);
        let selected: Vec<String> = fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane()
                .read(cx)
                .state
                .selected_entries()
                .into_iter()
                .map(|(p, _)| p)
                .collect()
        });
        if selected == [want.to_string()] {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// `jobs-panel.spec.ts` "Show image recovers a folder listing hidden by a
/// failed navigation": the pane shows "Path not found" for a deleted folder,
/// and Show image replaces that with the output's folder and selects it.
#[gpui_kit::test]
fn show_image_recovers_a_folder_listing_hidden_by_a_failed_navigation(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    let out_dir = fx.root.join("generated");
    std::fs::create_dir(&out_dir).unwrap();
    let out_file = out_dir.join("image_edit_2.png");
    std::fs::write(&out_file, b"\x89PNG\r\n\x1a\n").unwrap();
    let out_wire = explorer_gpui::domain::wire::to_wire(&out_file);
    generate(cx, fx, "Make it daytime");
    f.jobs.send(JobEvent::Complete {
        kind: ImageKind::NanoBanana,
        job_id: 101,
        output_path: out_wire.clone(),
        warning: None,
    });
    fx.settle(cx);

    let gone = fx.path("deleted");
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&gone, cx));
    fx.settle(cx);
    let failed = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.error().is_some()
    });
    assert!(failed, "the navigation to a deleted folder failed");

    fx.keys(cx, "ctrl-j");
    click(cx, fx, ("job-row-reveal", 0usize));
    wait_selected(cx, fx, &out_wire);
    let (path, failed) = fx.ws.read_with(cx, |ws, cx| {
        let p = ws.active_pane();
        let p = p.read(cx);
        (p.state.path().to_string(), p.state.error().is_some())
    });
    assert_eq!(path, explorer_gpui::domain::wire::to_wire(&out_dir));
    assert!(!failed, "the listing is back, not the failure");
}

/// `native-ai-presentation.spec.ts` "Show image refreshes a native job whose
/// output has since been saved": a completed package job with no output
/// offers no Show image; once a newer record carries the saved file, Show
/// image reveals it. (The spec's unsaved plugin *view* target is a web view
/// the shell never opens, ADR 0033: only the file reveal exists here.)
#[gpui_kit::test]
fn show_image_follows_a_native_job_whose_output_has_since_been_saved(cx: &mut TestAppContext) {
    let out_dir_name = "Pictures";
    let bridge = Bridge::default();
    {
        let mut b = bridge.0.lock().unwrap();
        b.jobs = vec![record(1, "completed")];
        b.watermark = 1;
    }
    let f = setup(cx, true, bridge);
    let fx = &f.fx;
    let out_dir = fx.root.join(out_dir_name);
    std::fs::create_dir(&out_dir).unwrap();
    let out_file = out_dir.join("screenshot.png");
    std::fs::write(&out_file, b"\x89PNG\r\n\x1a\n").unwrap();
    let out_wire = explorer_gpui::domain::wire::to_wire(&out_file);
    assert_eq!(rows(cx, fx)[0].reveal, None, "no saved output yet");
    fx.keys(cx, "ctrl-j");
    assert!(!fx
        .texts_in(cx, "background-jobs")
        .contains(&"Show image".to_string()));

    let mut saved = record(2, "completed");
    saved["outputPath"] = json!(out_wire);
    cx.update(|cx| {
        explorer_gpui::ui::jobs::package_event(&json!({"type": "updated", "job": saved}), cx)
    });
    fx.settle(cx);
    assert!(fx
        .texts_in(cx, "background-jobs")
        .contains(&"Show image".to_string()));
    click(cx, fx, ("job-row-reveal", 0usize));
    wait_selected(cx, fx, &out_wire);
    let path = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    assert_eq!(path, explorer_gpui::domain::wire::to_wire(&out_dir));
}

/// `jobs-panel.spec.ts` "large valid costs remain inside both job panels on
/// a narrow viewport": the largest cost the host accepts (12 whole digits)
/// stays inside the progress panel and the Jobs dialog at 320px.
#[gpui_kit::test]
fn a_large_cost_stays_inside_both_job_surfaces_on_a_narrow_window(cx: &mut TestAppContext) {
    let mut done = record(1, "completed");
    done["outputPath"] = json!("/home/user/Pictures/screenshot.png");
    done["cost"] = json!({"amount": "999999999999.995", "currency": "USD",
        "estimated": false, "source": "fixture"});
    let bridge = Bridge::default();
    {
        let mut b = bridge.0.lock().unwrap();
        b.jobs = vec![done];
        b.watermark = 1;
    }
    let f = setup(cx, true, bridge);
    let fx = &f.fx;
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(320.), gpui_kit::px(800.)));
    fx.settle(cx);
    let cost = "US$1000000000000.00";
    let panel = fx.texts_in(cx, "jobs-panel");
    assert!(
        panel.iter().any(|t| t.contains(cost)),
        "the cost is shown, rounded: {panel:?}"
    );
    let classify = |id: &str| {
        (id.starts_with("job-row") || id.starts_with("background-jobs-item")).then_some(Role::Item)
    };
    let s = fx.with_window(cx, |w, _| {
        let content = layout::Rect::of(w.find("jobs-panel").bounds());
        layout::collect(
            w,
            "progress panel",
            &["jobs-panel"],
            content,
            Axis::Y,
            classify,
        )
    });
    assert!(!s.texts.is_empty(), "progress panel: nothing collected");
    layout::assert_clean(&s, "progress panel at 320px");
    fx.keys(cx, "ctrl-j");
    assert!(fx
        .texts_in(cx, "background-jobs-body")
        .iter()
        .any(|t| t.contains(cost)));
    let s = fx.with_window(cx, |w, _| {
        let content = layout::Rect::of(w.find("background-jobs-body").bounds());
        layout::collect(
            w,
            "jobs dialog",
            &["background-jobs-body"],
            content,
            Axis::Y,
            classify,
        )
    });
    assert!(!s.texts.is_empty(), "jobs dialog: nothing collected");
    layout::assert_clean(&s, "jobs dialog at 320px");
}

/// `native-ai-presentation.spec.ts` "Plugins has no unresolved operations
/// entry": the Plugins dialog lists plugins and their settings, with no
/// entry for unresolved AI operations (those live in the jobs panel).
#[gpui_kit::test]
fn the_plugins_dialog_has_no_unresolved_operations_entry(cx: &mut TestAppContext) {
    let f = setup(cx, true, Bridge::default());
    let fx = &f.fx;
    fx.palette(cx, "Plugins");
    fx.keys(cx, "enter");
    assert!(fx.ws.read_with(cx, |ws, _| matches!(
        ws.overlay(),
        Some(Overlay::Plugins(_))
    )));
    let shown: Vec<String> = fx.with_window(cx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    });
    assert!(
        shown.iter().any(|t| t == "Plugins"),
        "the dialog is open: {shown:?}"
    );
    assert!(
        !shown
            .iter()
            .any(|t| t.to_lowercase().contains("unresolved")),
        "no unresolved operations entry: {shown:?}"
    );
}

/// `native-ai-presentation.spec.ts` "automatically settled jobs show their
/// reason once without resolution controls": a job the host discarded reads
/// "Discarded" with its recorded reason once in the progress panel and once
/// in the Jobs dialog, offers no resume or inspect control at 320px and
/// 1024px, and its Dismiss goes through the bridge and nothing else. (The
/// reason is the host record's `error`: the shell holds no operations
/// ledger of its own.)
#[gpui_kit::test]
fn a_discarded_job_shows_its_reason_once_without_resolution_controls(cx: &mut TestAppContext) {
    let reason = "Provider connection closed before its outcome was known";
    let mut stopped = record(1, "discarded");
    stopped["error"] = json!(reason);
    stopped["settledAtMs"] = json!(2000);
    let bridge = Bridge::default();
    {
        let mut b = bridge.0.lock().unwrap();
        b.jobs = vec![stopped];
        b.watermark = 1;
    }
    let f = setup(cx, true, bridge);
    let fx = &f.fx;
    let classify = |id: &str| {
        (id.starts_with("job-row") || id.starts_with("background-jobs-item")).then_some(Role::Item)
    };
    for width in [320.0f32, 1024.] {
        let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(800.)));
        fx.settle(cx);
        let count = |texts: &[String]| texts.iter().filter(|t| t.contains(reason)).count();
        let panel = fx.texts_in(cx, "jobs-panel");
        assert!(panel.contains(&"Discarded".to_string()), "{panel:?}");
        assert_eq!(count(&panel), 1, "the reason once in the panel: {panel:?}");
        let s = fx.with_window(cx, |w, _| {
            let content = layout::Rect::of(w.find("jobs-panel").bounds());
            layout::collect(
                w,
                "progress panel",
                &["jobs-panel"],
                content,
                Axis::Y,
                classify,
            )
        });
        layout::assert_clean(&s, &format!("progress panel at {width}px"));
        fx.keys(cx, "ctrl-j");
        let dialog = fx.texts_in(cx, "background-jobs");
        assert_eq!(
            count(&dialog),
            1,
            "the reason once in the dialog: {dialog:?}"
        );
        for texts in [&panel, &dialog] {
            assert!(
                !texts.iter().any(|t| {
                    let t = t.to_lowercase();
                    t.contains("unresolved") || t.contains("inspect") || t.contains("resume")
                }),
                "no resolution controls: {texts:?}"
            );
        }
        fx.keys(cx, "escape");
    }
    click(cx, fx, ("job-row-dismiss", 0usize));
    assert_eq!(f.bridge.0.lock().unwrap().calls, ["Dismiss:aaaa"]);
}
