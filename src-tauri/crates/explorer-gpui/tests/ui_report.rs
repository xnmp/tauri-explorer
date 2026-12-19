//! Report Issue (#2022 batch G), headless. Mirrors `e2e/bug-report.spec.ts`,
//! `user-report-draft-persistence.spec.ts`, `user-report-video.spec.ts`,
//! `user-report-small-window.spec.ts`, `report-trails.spec.ts` and the crash
//! notice's Report… path (`crash-notice.spec.ts`). Reports go to a recording
//! sender and the GitHub fallback to a recording opener: nothing is sent
//! anywhere or opened in a browser.

mod common;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::pane::ToastKind;
use explorer_gpui::ui::report::ReportView;
use explorer_gpui::ui::workspace::{Overlay, WorkspaceView};
use explorer_platform::user_report::{ReportSubmission, SubmitReportError, SubmittedUserReport};
use futures::channel::oneshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 13, b'I', b'H', b'D', b'R',
];

/// What the recording relay answers.
#[derive(Clone)]
enum Reply {
    Issue(u64),
    Fail(&'static str),
}

#[derive(Default)]
struct Relay {
    sent: RefCell<Vec<ReportSubmission>>,
    reply: RefCell<Option<Reply>>,
    /// While set, submissions wait for this gate.
    gate: RefCell<Option<oneshot::Receiver<()>>>,
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    relay: Rc<Relay>,
    opened: Rc<RefCell<Vec<String>>>,
    open_fails: Rc<RefCell<bool>>,
}

struct Options {
    errors: String,
    clipboard: Option<explorer_gpui::ui::report::ReportClipboard>,
    token_state: explorer_gpui::domain::user_report::ReportTokenState,
    log_dir: Option<PathBuf>,
    crash_dir: Option<PathBuf>,
    draft_file: Option<PathBuf>,
    window: (f32, f32),
    /// Extra files in the opened folder, so rows fill a short window.
    files: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            errors: String::new(),
            clipboard: None,
            token_state: explorer_gpui::domain::user_report::ReportTokenState::Absent,
            log_dir: None,
            crash_dir: None,
            draft_file: None,
            window: (1200., 900.),
            files: 0,
        }
    }
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, Options::default())
}

fn fixture_with(cx: &mut TestAppContext, options: Options) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    for i in 0..options.files {
        fs::write(root.join(format!("file-{i:02}.txt")), "x").unwrap();
    }
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let relay = Rc::new(Relay::default());
    *relay.reply.borrow_mut() = Some(Reply::Issue(5470));
    let opened: Rc<RefCell<Vec<String>>> = Rc::default();
    let open_fails: Rc<RefCell<bool>> = Rc::default();
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.crash_dir = options.crash_dir;
        state.report_draft_file = options.draft_file.clone();
        state.report =
            explorer_gpui::model::user_report::Drafts::load(options.draft_file.as_deref());
        let r = relay.clone();
        state.report_sender = Rc::new(move |submission, _scale| {
            r.sent.borrow_mut().push(submission);
            let reply = r.reply.borrow().clone().unwrap();
            let gate = r.gate.borrow_mut().take();
            Box::pin(async move {
                if let Some(gate) = gate {
                    let _ = gate.await;
                }
                match reply {
                    Reply::Issue(number) => Ok(SubmittedUserReport {
                        url: format!("https://github.com/xnmp/tauri-explorer/issues/{number}"),
                        number,
                    }),
                    Reply::Fail(kind) => Err(SubmitReportError::new(kind, "relay said no")),
                }
            })
        });
        let log = opened.clone();
        let fails = open_fails.clone();
        state.url_opener = Rc::new(move |url, _| {
            if *fails.borrow() {
                return Err("no browser".into());
            }
            log.borrow_mut().push(url.to_string());
            Ok(())
        });
        if let Some(clipboard) = options.clipboard.clone() {
            state.report_clipboard = clipboard;
        }
        let token_state = options.token_state;
        state.report_token = Rc::new(move || Box::pin(async move { token_state }));
        state.log_dir = options.log_dir.clone();
        let errors = options.errors.clone();
        state.recent_errors = Rc::new(move || {
            let errors = errors.clone();
            Box::pin(async move { errors })
        });
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(options.window.0), px(options.window.1)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
        relay,
        opened,
        open_fails,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(id, cx)
    })
    .unwrap();
    settle(cx, fx);
}

fn dialog(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<ReportView>> {
    fx.ws.read_with(cx, |ws, _| match ws.overlay() {
        Some(Overlay::Report(v)) => Some(v.clone()),
        _ => None,
    })
}

fn open(cx: &mut TestAppContext, fx: &Fixture) -> Entity<ReportView> {
    keys(cx, fx, "alt-i");
    dialog(cx, fx).expect("Alt+I opens Report Issue")
}

/// TXT-R6: the description is a `<textarea rows="8">`, so the spaces that
/// end its rows hang (`white-space: pre-wrap`).
#[gpui_kit::test]
fn the_descriptions_spaces_hang_as_a_textareas(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let view = open(cx, &fx);
    let input = view.read_with(cx, |v, _| v.description_input().clone());
    common::textarea::assert_spaces_hang(cx, fx.handle, &input, "the report description");
}

/// Focuses a field of the open dialog and types `text`.
fn fill(cx: &mut TestAppContext, fx: &Fixture, field: Field, text: &str) {
    let view = dialog(cx, fx).unwrap();
    let id = view.read_with(cx, |v, _| match field {
        Field::Title => v.title_input().entity_id(),
        Field::Description => v.description_input().entity_id(),
        Field::Contact => v.contact_input().entity_id(),
    });
    click(cx, fx, ElementId::from(("input", id)));
    type_text(cx, fx, text);
}

#[derive(Clone, Copy)]
enum Field {
    Title,
    Description,
    Contact,
}

fn values(cx: &mut TestAppContext, fx: &Fixture) -> (String, String, String) {
    let view = dialog(cx, fx).unwrap();
    view.read_with(cx, |v, cx| {
        (
            v.title_input().read(cx).value().to_string(),
            v.description_input().read(cx).value().to_string(),
            v.contact_input().read(cx).value().to_string(),
        )
    })
}

fn toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.ws.read_with(cx, |ws, _| ws.toasts())
}

fn has_toast(cx: &mut TestAppContext, fx: &Fixture, kind: ToastKind, part: &str) -> bool {
    toasts(cx, fx)
        .iter()
        .any(|(k, m)| *k == kind && m.contains(part))
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: gpui_kit::Point<gpui_kit::Pixels>) {
    use gpui_kit::InputEvent as _;
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    settle(cx, fx);
}

fn hold(fx: &Fixture) -> oneshot::Sender<()> {
    let (tx, rx) = oneshot::channel();
    *fx.relay.gate.borrow_mut() = Some(rx);
    tx
}

fn fail_with(fx: &Fixture, kind: &'static str) {
    *fx.relay.reply.borrow_mut() = Some(Reply::Fail(kind));
}

fn sent(fx: &Fixture) -> Vec<ReportSubmission> {
    fx.relay.sent.borrow().clone()
}

/// Picks `files` in the "Add images and videos" prompt.
fn pick(cx: &mut TestAppContext, fx: &Fixture, files: Vec<PathBuf>) {
    click(cx, fx, "report-add-files");
    assert!(cx.did_prompt_for_paths(), "the picker opened");
    cx.simulate_path_prompt_response(move |_| Some(files));
    settle(cx, fx);
}

fn write(fx: &Fixture, name: &str, bytes: &[u8]) -> PathBuf {
    let path = fx.root.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// A minimal MP4 header (`ftyp isom`).
fn mp4() -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 16];
    bytes.extend_from_slice(b"ftypisom");
    bytes.extend_from_slice(&[0, 0, 2, 0]);
    bytes.extend_from_slice(&[0; 64]);
    bytes
}

// ── Submitting ───────────────────────────────────────────────────────────

/// "bug reports submit in-app and link the created issue", "report
/// submission closes before the native command completes" and "an
/// in-flight report announces itself before the outcome toast" (#596).
#[gpui_kit::test]
fn a_report_closes_at_once_announces_itself_and_names_the_issue(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    let shown = texts(cx, &fx);
    assert!(shown
        .iter()
        .any(|t| t.contains("Submitting creates a public GitHub issue")));
    assert!(shown
        .iter()
        .any(|t| t.contains("Local logs are not attached automatically")));
    assert!(
        shown.contains(&"Bug (selected)".to_string()),
        "bug by default"
    );
    // Alt+I focused the title: typing goes there.
    type_text(cx, &fx, "bug report title");
    fill(cx, &fx, Field::Description, "Typed description");
    fill(cx, &fx, Field::Contact, "@reporter");
    let release = hold(&fx);
    keys(cx, &fx, "ctrl-enter");
    assert!(
        dialog(cx, &fx).is_none(),
        "closed before the relay answered"
    );
    assert!(has_toast(
        cx,
        &fx,
        ToastKind::Progress,
        "Submitting report\u{2026}"
    ));
    release.send(()).unwrap();
    settle(cx, &fx);
    assert!(
        has_toast(cx, &fx, ToastKind::Success, "Report submitted"),
        "{:?}",
        toasts(cx, &fx)
    );
    assert!(
        !has_toast(cx, &fx, ToastKind::Progress, ""),
        "indicator retired"
    );
    // PS-14b (`UserReportDialog.svelte:204-207`, `ToastOverlay.svelte:47-51`):
    // the toast ends in a link to the issue, which opens it in the browser.
    assert!(texts(cx, &fx).contains(&"Issue #5470".to_string()));
    assert!(fx.opened.borrow().is_empty());
    click(cx, &fx, "toast-link");
    assert_eq!(
        *fx.opened.borrow(),
        ["https://github.com/xnmp/tauri-explorer/issues/5470"]
    );
    let sent = sent(&fx);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, "bug report title");
    assert_eq!(sent[0].body, "Typed description");
    assert_eq!(sent[0].kind, "bug");
    assert_eq!(sent[0].contact.as_deref(), Some("@reporter"));
    assert!(sent[0].diagnostics.is_none());
    // A sent report's text is gone.
    open(cx, &fx);
    assert_eq!(values(cx, &fx), Default::default());
}

/// "the single Report Issue command defaults to bug and accepts a blank
/// description"; the Feature toggle files a feature.
#[gpui_kit::test]
fn a_title_alone_is_enough_and_feature_files_a_feature(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    assert!(
        texts(cx, &fx).contains(&"Submit (disabled)".to_string()),
        "no title yet"
    );
    type_text(cx, &fx, "Title-only");
    click(cx, &fx, "report-kind-feature");
    click(cx, &fx, "report-submit");
    let sent = sent(&fx);
    assert_eq!(
        (sent[0].title.as_str(), sent[0].body.as_str()),
        ("Title-only", "")
    );
    assert_eq!(sent[0].kind, "feature");
}

/// "an unrelated info toast does not delete the in-flight indicator".
#[gpui_kit::test]
fn other_toasts_never_replace_the_in_flight_indicator(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    type_text(cx, &fx, "Interrupted");
    let release = hold(&fx);
    keys(cx, &fx, "enter");
    fx.ws.update(cx, |ws, cx| {
        ws.show_toast(ToastKind::Info, "Refreshed".into(), cx)
    });
    settle(cx, &fx);
    assert!(has_toast(cx, &fx, ToastKind::Info, "Refreshed"));
    assert!(has_toast(cx, &fx, ToastKind::Progress, "Submitting report"));
    release.send(()).unwrap();
    settle(cx, &fx);
    assert!(
        has_toast(cx, &fx, ToastKind::Success, "Report submitted")
            && texts(cx, &fx).contains(&"Issue #5470".to_string())
    );
}

/// "failed submission preserves the draft in the GitHub fallback" and "a
/// failed report retires the in-flight toast before the error toast".
#[gpui_kit::test]
fn a_definite_failure_opens_github_with_the_draft(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fail_with(&fx, "daily_cap");
    open(cx, &fx);
    click(cx, &fx, "report-kind-feature");
    fill(cx, &fx, Field::Title, "Keep my feature title");
    fill(
        cx,
        &fx,
        Field::Description,
        "Keep my typed description \u{1F41B}",
    );
    click(cx, &fx, "report-submit");
    assert!(has_toast(
        cx,
        &fx,
        ToastKind::Error,
        "Reports are temporarily unavailable"
    ));
    assert!(!has_toast(cx, &fx, ToastKind::Progress, ""));
    let opened = fx.opened.borrow().clone();
    assert_eq!(opened.len(), 1);
    assert!(opened[0].starts_with("https://github.com/xnmp/tauri-explorer/issues/new?title=Keep+my+feature+title&body=Keep+my+typed+description+%F0%9F%90%9B"));
    assert!(opened[0].ends_with("labels=enhancement"));
    // The draft stays for a retry.
    open(cx, &fx);
    assert_eq!(values(cx, &fx).0, "Keep my feature title");
}

/// "uncertain submission keeps the draft without opening a duplicate issue
/// form".
#[gpui_kit::test]
fn an_uncertain_submission_keeps_the_draft_and_opens_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fail_with(&fx, "submission_uncertain");
    open(cx, &fx);
    type_text(cx, &fx, "Check before retrying");
    keys(cx, &fx, "enter");
    assert!(has_toast(
        cx,
        &fx,
        ToastKind::Error,
        "Check recent issues before retrying"
    ));
    assert!(fx.opened.borrow().is_empty());
    open(cx, &fx);
    assert_eq!(values(cx, &fx).0, "Check before retrying");
}

/// "draft is restored when both relay and browser fallback fail" and
/// "unicode draft is restored when it cannot fit in a fallback URL".
#[gpui_kit::test]
fn a_draft_github_cannot_take_is_kept_for_a_retry(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fail_with(&fx, "network_unreachable");
    *fx.open_fails.borrow_mut() = true;
    open(cx, &fx);
    type_text(cx, &fx, "Do not lose this title");
    keys(cx, &fx, "enter");
    assert!(has_toast(
        cx,
        &fx,
        ToastKind::Error,
        "Could not open GitHub. Your draft is saved"
    ));
    open(cx, &fx);
    assert_eq!(values(cx, &fx).0, "Do not lose this title");
    assert!(
        texts(cx, &fx).contains(&"Submit".to_string()),
        "ready to retry"
    );

    *fx.open_fails.borrow_mut() = false;
    let description = "\u{1F41B}".repeat(4000);
    fill(cx, &fx, Field::Description, &description);
    keys(cx, &fx, "ctrl-enter");
    assert!(
        has_toast(cx, &fx, ToastKind::Error, "draft is saved"),
        "{:?}",
        toasts(cx, &fx)
    );
    assert!(fx.opened.borrow().is_empty(), "never a truncated form");
    open(cx, &fx);
    assert_eq!(values(cx, &fx).1, description);
}

// ── The draft ────────────────────────────────────────────────────────────

/// "reopening a pending report cannot submit it twice and clears only its
/// submitted text" and "a newer unsent draft survives the older report
/// completing and application reload".
#[gpui_kit::test]
fn a_pending_report_is_sent_once_and_a_newer_draft_survives_it(cx: &mut TestAppContext) {
    let drafts = tempfile::tempdir().unwrap();
    let file = drafts.path().join("draft.json");
    let fx = fixture_with(
        cx,
        Options {
            draft_file: Some(file.clone()),
            ..Default::default()
        },
    );
    open(cx, &fx);
    type_text(cx, &fx, "First sent report");
    let release = hold(&fx);
    keys(cx, &fx, "enter");
    open(cx, &fx);
    assert!(texts(cx, &fx).contains(&"Submitting\u{2026} (disabled)".to_string()));
    keys(cx, &fx, "ctrl-enter");
    assert_eq!(sent(&fx).len(), 1, "a pending report cannot be sent twice");
    fill(cx, &fx, Field::Title, " and more");
    fill(cx, &fx, Field::Description, "This newer text must survive.");
    click(cx, &fx, "report-cancel");
    release.send(()).unwrap();
    settle(cx, &fx);
    assert!(has_toast(cx, &fx, ToastKind::Success, "Report submitted"));
    // The newer text outlives the app.
    let reloaded = explorer_gpui::model::user_report::Drafts::load(Some(&file));
    assert_eq!(reloaded.text().title, "First sent report and more");
    assert_eq!(reloaded.text().body, "This newer text must survive.");
}

/// "an unsent report survives closing the dialog and restarting the app";
/// "a successful report clears its saved text".
#[gpui_kit::test]
fn the_text_survives_a_restart_until_it_is_sent(cx: &mut TestAppContext) {
    let drafts = tempfile::tempdir().unwrap();
    let file = drafts.path().join("draft.json");
    let fx = fixture_with(
        cx,
        Options {
            draft_file: Some(file.clone()),
            ..Default::default()
        },
    );
    open(cx, &fx);
    type_text(cx, &fx, "Unsent title");
    click(cx, &fx, "report-kind-feature");
    keys(cx, &fx, "escape");
    assert!(dialog(cx, &fx).is_none());
    let reloaded = explorer_gpui::model::user_report::Drafts::load(Some(&file));
    assert_eq!(reloaded.text().title, "Unsent title");
    assert_eq!(
        reloaded.text().kind,
        explorer_gpui::domain::user_report::Kind::Feature
    );
    open(cx, &fx);
    keys(cx, &fx, "ctrl-enter");
    assert!(
        has_toast(cx, &fx, ToastKind::Success, "Report submitted")
            && texts(cx, &fx).contains(&"Issue #5470".to_string())
    );
    let reloaded = explorer_gpui::model::user_report::Drafts::load(Some(&file));
    assert_eq!(reloaded.text().title, "", "sent text is cleared on disk");
}

// ── Attachments ──────────────────────────────────────────────────────────

/// "image picker shows named previews and lets the user remove an
/// attachment", "invalid image keeps the report draft and existing
/// attachments", the limits, and "successful submission forwards selected
/// images to the native report command".
#[gpui_kit::test]
fn picked_images_are_listed_checked_and_sent(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first = write(&fx, "first-screenshot.png", PNG);
    let second = write(&fx, "second-screenshot.jpg", &[0xff, 0xd8, 0xff, 1]);
    open(cx, &fx);
    type_text(cx, &fx, "Keep this title");
    pick(cx, &fx, vec![first.clone(), second]);
    let shown = texts(cx, &fx);
    assert!(shown.contains(&"first-screenshot.png".to_string()));
    assert!(shown.contains(&"second-screenshot.jpg".to_string()));
    click(cx, &fx, ("report-remove", 1usize));
    let shown = texts(cx, &fx);
    assert!(!shown.contains(&"second-screenshot.jpg".to_string()));
    assert!(shown.contains(&"first-screenshot.png".to_string()));

    let text = write(&fx, "not-an-image.txt", b"text");
    pick(cx, &fx, vec![text]);
    let error = |cx: &mut TestAppContext| {
        dialog(cx, &fx)
            .unwrap()
            .read_with(cx, |v, _| v.error().map(str::to_string))
    };
    assert!(error(cx)
        .unwrap()
        .contains("PNG, JPEG, GIF, MP4, WebM, or MOV"));
    let empty = write(&fx, "empty.png", b"");
    pick(cx, &fx, vec![empty]);
    assert!(error(cx).unwrap().contains("empty"));
    let mut big = PNG.to_vec();
    big.resize(2 * 1024 * 1024 + 1, 0);
    let big = write(&fx, "too-large.png", &big);
    pick(cx, &fx, vec![big]);
    assert!(error(cx).unwrap().contains("2 MiB"));
    let lying = write(&fx, "lying.png", b"not really a png");
    pick(cx, &fx, vec![lying]);
    assert!(error(cx).unwrap().contains("do not match its media type"));
    assert_eq!(
        values(cx, &fx).0,
        "Keep this title",
        "no limit loses the draft"
    );
    assert!(texts(cx, &fx).contains(&"first-screenshot.png".to_string()));

    click(cx, &fx, "report-submit");
    let sent = sent(&fx);
    let attachments = sent[0].attachments.clone().unwrap();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].name, "first-screenshot.png");
    assert_eq!(attachments[0].media_type, "image/png");
}

/// "picker video survives close and failed submission, retries and
/// submits", and the attachment-failure toast that sends the reporter to
/// GitHub to attach by hand.
#[gpui_kit::test]
fn a_video_survives_a_failed_report_and_is_sent_on_retry(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let clip = write(&fx, "clip.mp4", &mp4());
    open(cx, &fx);
    type_text(cx, &fx, "Video report");
    pick(cx, &fx, vec![clip]);
    assert!(texts(cx, &fx).contains(&"clip.mp4".to_string()));
    keys(cx, &fx, "escape");
    fail_with(&fx, "rate_limited");
    open(cx, &fx);
    assert!(
        texts(cx, &fx).contains(&"clip.mp4".to_string()),
        "kept on close"
    );
    keys(cx, &fx, "ctrl-enter");
    assert!(has_toast(cx, &fx, ToastKind::Error, "Too many reports"));
    assert!(has_toast(
        cx,
        &fx,
        ToastKind::Error,
        "add the attachments there manually"
    ));
    assert_eq!(fx.opened.borrow().len(), 1);
    *fx.relay.reply.borrow_mut() = Some(Reply::Issue(7));
    open(cx, &fx);
    assert!(
        texts(cx, &fx).contains(&"clip.mp4".to_string()),
        "kept on failure"
    );
    keys(cx, &fx, "ctrl-enter");
    let sent = sent(&fx);
    let retried = sent.last().unwrap().attachments.clone().unwrap();
    assert_eq!(retried[0].media_type, "video/mp4");
    assert!(
        has_toast(cx, &fx, ToastKind::Success, "Report submitted")
            && texts(cx, &fx).contains(&"Issue #7".to_string())
    );
}

// ── Diagnostics ──────────────────────────────────────────────────────────

const ERRORS: &str = "This session:\n[ERROR][explorer] cannot read ~/Documents/plans: permission denied\n[WARN][explorer] status probe slow";

/// `report-trails.spec.ts`: recent errors are previewed, off by default,
/// sent only when ticked (exactly the previewed text), unticked again on
/// every open, and not offered for a feature.
#[gpui_kit::test]
fn recent_errors_are_opt_in_and_sent_as_previewed(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            // Tall enough for the whole body: the card is 480px wide now, so
            // the "Show what will be sent" link sits below a 900px fold.
            window: (1200., 1500.),
            errors: ERRORS.into(),
            ..Default::default()
        },
    );
    open(cx, &fx);
    assert!(texts(cx, &fx).contains(&"Include recent errors".to_string()));
    // #2207: no reminder paragraph under the toggle; the checkbox and the
    // verbatim preview say it.
    assert!(
        !texts(cx, &fx)
            .iter()
            .any(|t| t.starts_with("Warning and error lines")),
        "no hint paragraph under Recent errors"
    );
    click(cx, &fx, "report-section-recent-errors-show");
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t.contains("cannot read ~/Documents/plans")));
    fill(cx, &fx, Field::Title, "Unticked");
    keys(cx, &fx, "ctrl-enter");
    assert!(sent(&fx)[0].diagnostics.is_none(), "off by default");

    open(cx, &fx);
    click(cx, &fx, "report-include-recent-errors");
    keys(cx, &fx, "escape");
    open(cx, &fx);
    keys(cx, &fx, "escape");
    open(cx, &fx);
    fill(cx, &fx, Field::Title, "Ticked");
    click(cx, &fx, "report-include-recent-errors");
    keys(cx, &fx, "ctrl-enter");
    let diagnostics = sent(&fx)[1].diagnostics.clone().unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].text, ERRORS);

    open(cx, &fx);
    click(cx, &fx, "report-kind-feature");
    assert!(!texts(cx, &fx).contains(&"Include recent errors".to_string()));
}

/// `report-trails.spec.ts` (#1688): the shell records every command it runs
/// and every navigation by kind into the process trail, never a path; the
/// dialog offers it as "Recent actions", off on every open, sent only when
/// ticked, and only for a bug.
#[gpui_kit::test]
fn recent_actions_record_commands_and_navigations_by_kind(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Nothing to go forward to: `executeCommand` refuses it unrecorded.
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(
            explorer_gpui::domain::commands::CommandId::GoForward,
        ),
    );
    settle(cx, &fx);
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(explorer_gpui::domain::commands::CommandId::ViewList),
    );
    settle(cx, &fx);
    let sub = explorer_gpui::domain::wire::to_wire(&fx.root.join("sub"));
    fs::create_dir(fx.root.join("sub")).unwrap();
    cx.dispatch_action(fx.handle, explorer_gpui::ui::workspace::NavigateTo(sub));
    settle(cx, &fx);
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(explorer_gpui::domain::commands::CommandId::GoBack),
    );
    settle(cx, &fx);
    open(cx, &fx);
    click(cx, &fx, "report-section-recent-actions-show");
    let shown = texts(cx, &fx).join("\n");
    for recorded in ["view.list", "nav:navigate", "nav:history"] {
        assert!(shown.contains(recorded), "{recorded} in {shown}");
    }
    // The status bar names the folder (as drawn, so it is not this report's).
    let root = explorer_gpui::domain::wire::to_wire(&fx.root);
    let report = texts(cx, &fx)
        .into_iter()
        .filter(|t| !t.contains(&root))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        report.contains("nav:history") && !report.contains(&root),
        "never a path"
    );
    assert!(
        !shown.contains("navigation.goForward"),
        "an unavailable command is not recorded: {shown}"
    );
    fill(cx, &fx, Field::Title, "Ticked");
    click(cx, &fx, "report-include-recent-actions");
    keys(cx, &fx, "ctrl-enter");
    let diagnostics = sent(&fx)[0].diagnostics.clone().unwrap();
    assert!(
        diagnostics.iter().any(|d| d.text.contains("view.list")),
        "{diagnostics:?}"
    );

    open(cx, &fx);
    fill(cx, &fx, Field::Title, "Unticked");
    keys(cx, &fx, "ctrl-enter");
    assert!(sent(&fx)[1].diagnostics.is_none(), "off on every open");
    open(cx, &fx);
    click(cx, &fx, "report-kind-feature");
    assert!(!texts(cx, &fx).contains(&"Include my recent actions".to_string()));
}

fn clipboard_with(
    has: bool,
    read: Result<(&'static str, &'static str, Vec<u8>), &'static str>,
) -> explorer_gpui::ui::report::ReportClipboard {
    use base64::Engine as _;
    let read = Rc::new(read);
    explorer_gpui::ui::report::ReportClipboard {
        has: Rc::new(move || Box::pin(async move { has })),
        read: Rc::new(move || {
            let read = read.clone();
            Box::pin(async move {
                match &*read {
                    Ok((name, media_type, bytes)) => {
                        Ok(explorer_platform::user_report::ReportAttachment {
                            name: name.to_string(),
                            media_type: media_type.to_string(),
                            data: base64::engine::general_purpose::STANDARD.encode(bytes),
                        })
                    }
                    Err(message) => Err(SubmitReportError::new("clipboard_unavailable", *message)),
                }
            })
        }),
    }
}

/// `user-report-video.spec.ts` / `bug-report.spec.ts` clipboard paths
/// (#2070): Attach from clipboard adds the copied video (or screenshot)
/// through the platform's routing, hides itself while that attachment
/// stays, and the report sends it.
#[gpui_kit::test]
fn a_copied_video_attaches_from_the_clipboard_and_is_sent(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            clipboard: Some(clipboard_with(true, Ok(("screen.mp4", "video/mp4", mp4())))),
            ..Default::default()
        },
    );
    open(cx, &fx);
    assert!(texts(cx, &fx).contains(&"Attach from clipboard".to_string()));
    click(cx, &fx, "report-attach-clipboard");
    let attached = cx.read(|cx| {
        AppState::get(cx)
            .report
            .attachments()
            .iter()
            .map(|a| (a.name.clone(), a.media_type))
            .collect::<Vec<_>>()
    });
    assert_eq!(attached, [("screen.mp4".to_string(), "video/mp4")]);
    assert!(
        !texts(cx, &fx).contains(&"Attach from clipboard".to_string()),
        "offered once while it stays attached"
    );
    fill(cx, &fx, Field::Title, "With a recording");
    keys(cx, &fx, "ctrl-enter");
    let sent = sent(&fx);
    let attachments = sent[0].attachments.clone().unwrap();
    assert_eq!(attachments[0].name, "screen.mp4");
    assert_eq!(attachments[0].media_type, "video/mp4");
}

/// With nothing usable on the clipboard the button is inert; a read the
/// platform refuses shows its message under the buttons (next test).
#[gpui_kit::test]
fn the_clipboard_button_is_inert_when_empty_and_shows_a_refusal(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            clipboard: Some(clipboard_with(false, Err("No image data in clipboard"))),
            ..Default::default()
        },
    );
    open(cx, &fx);
    click(cx, &fx, "report-attach-clipboard");
    assert!(cx.read(|cx| AppState::get(cx).report.attachments().is_empty()));
    assert!(!texts(cx, &fx)
        .iter()
        .any(|t| t == "No image data in clipboard"));
}

#[gpui_kit::test]
fn a_refused_clipboard_read_shows_its_message(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            clipboard: Some(clipboard_with(true, Err("Copy one video file at a time"))),
            ..Default::default()
        },
    );
    open(cx, &fx);
    click(cx, &fx, "report-attach-clipboard");
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t == "Copy one video file at a time"));
}

/// `crash-notice.spec.ts` Report… path (#1684): the banner hands the crash
/// to Report Issue, titled after the panic, included by default, and a sent
/// report settles it.
#[gpui_kit::test]
fn the_crash_banner_reports_through_report_issue(cx: &mut TestAppContext) {
    let crashes = tempfile::tempdir().unwrap();
    let dir = crashes.path().to_path_buf();
    let report = explorer_gpui::model::crash::panic_report("0", "os: test", 1, "boom", "a:1:1", "");
    explorer_platform::crash_report::publish_report(&dir, 1, report.as_bytes()).unwrap();
    let fx = fixture_with(
        cx,
        Options {
            crash_dir: Some(dir),
            ..Default::default()
        },
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while cx
        .update_window(fx.handle, |_, w, _| w.try_find("crash-notice").is_none())
        .unwrap()
    {
        assert!(std::time::Instant::now() < deadline, "no banner");
        std::thread::sleep(Duration::from_millis(10));
        settle(cx, &fx);
    }
    click(cx, &fx, "crash-report");
    assert!(dialog(cx, &fx).is_some(), "Report… opens Report Issue");
    assert_eq!(values(cx, &fx).0, "Crash: boom");
    assert!(texts(cx, &fx).contains(&"Include the crash report".to_string()));
    assert!(cx
        .update_window(fx.handle, |_, w, _| w.try_find("crash-notice").is_none())
        .unwrap());
    keys(cx, &fx, "ctrl-enter");
    let diagnostics = sent(&fx)[0].diagnostics.clone().unwrap();
    assert!(diagnostics[0].text.contains("panic: boom"));
    open(cx, &fx);
    assert!(
        !texts(cx, &fx).contains(&"Include the crash report".to_string()),
        "a sent report settles the crash"
    );
}

/// Waits for the crash banner the launch offers.
fn await_banner(cx: &mut TestAppContext, fx: &Fixture) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while cx
        .update_window(fx.handle, |_, w, _| w.try_find("crash-notice").is_none())
        .unwrap()
    {
        assert!(std::time::Instant::now() < deadline, "no banner");
        std::thread::sleep(Duration::from_millis(10));
        settle(cx, fx);
    }
}

fn banner_shown(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, _| w.try_find("crash-notice").is_some())
        .unwrap()
}

/// `crash-notice.spec.ts` (#1686): an unclean exit is offered once, worded
/// as "did not exit cleanly" (not a crash), and Report… attaches it with the
/// previous session's errors as an opt-in section that is sent verbatim
/// only once ticked.
#[gpui_kit::test]
fn an_unclean_exit_is_offered_once_with_the_previous_sessions_errors_opt_in(
    cx: &mut TestAppContext,
) {
    let crashes = tempfile::tempdir().unwrap();
    let dir = crashes.path().to_path_buf();
    let report =
        explorer_platform::crash_report::unclean_exit_report("0", "os: test", 1_700_000_500, 1);
    explorer_platform::crash_report::publish_report(&dir, 1_700_000_500, report.as_bytes())
        .unwrap();
    let previous = "Previous session:\n[ERROR] web process terminated: crashed";
    let options = |dir: PathBuf| Options {
        crash_dir: Some(dir),
        errors: previous.into(),
        window: (1200., 1500.),
        ..Default::default()
    };
    let fx = fixture_with(cx, options(dir.clone()));
    await_banner(cx, &fx);
    let shown = texts(cx, &fx);
    assert!(shown
        .iter()
        .any(|t| t.contains("did not exit cleanly last time")));
    assert!(shown.iter().any(|t| t.contains("crash-1700000500.txt")));
    assert!(shown
        .iter()
        .any(|t| t.contains("nothing was sent anywhere")));
    assert!(!shown.iter().any(|t| t.contains("crashed")), "{shown:?}");

    click(cx, &fx, "crash-report");
    assert_eq!(
        values(cx, &fx).0,
        "Crash: Tauri Explorer did not exit cleanly"
    );
    let shown = texts(cx, &fx);
    assert!(shown.contains(&"Include the crash report".to_string()));
    assert!(shown.contains(&"Include recent errors".to_string()));
    click(cx, &fx, "report-section-recent-errors-show");
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t.contains("web process terminated: crashed")));
    click(cx, &fx, "report-include-recent-errors");
    keys(cx, &fx, "ctrl-enter");
    let diagnostics = sent(&fx)[0].diagnostics.clone().unwrap();
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(diagnostics[0].text.contains("source: unclean exit"));
    assert_eq!(diagnostics[1].text, previous);

    // Offered once: the next launch is quiet.
    let again = fixture_with(cx, options(dir));
    std::thread::sleep(Duration::from_millis(200));
    settle(cx, &again);
    assert!(!banner_shown(cx, &again));
}

/// `crash-notice.spec.ts` (#1684): a crash that does not fit beside a long
/// description is left out of the report, and stays saved: the next report
/// offers it again.
#[gpui_kit::test]
fn a_crash_too_large_for_the_description_is_kept_for_the_next_report(cx: &mut TestAppContext) {
    let crashes = tempfile::tempdir().unwrap();
    let dir = crashes.path().to_path_buf();
    let report = explorer_gpui::model::crash::panic_report(
        "0",
        "os: test",
        1,
        "boom",
        "a:1:1",
        &"frame\n".repeat(400),
    );
    explorer_platform::crash_report::publish_report(&dir, 1, report.as_bytes()).unwrap();
    let fx = fixture_with(
        cx,
        Options {
            crash_dir: Some(dir),
            window: (1200., 1500.),
            ..Default::default()
        },
    );
    await_banner(cx, &fx);
    click(cx, &fx, "crash-report");
    assert!(texts(cx, &fx).contains(&"Include the crash report".to_string()));

    fill(cx, &fx, Field::Description, &"x".repeat(7700));
    let shown = texts(cx, &fx);
    assert!(shown
        .iter()
        .any(|t| t.contains("does not fit alongside this description")));
    assert!(!shown.contains(&"Include the crash report".to_string()));
    keys(cx, &fx, "ctrl-enter");
    assert!(sent(&fx)[0].diagnostics.is_none(), "the crash was not sent");

    open(cx, &fx);
    assert!(
        texts(cx, &fx).contains(&"Include the crash report".to_string()),
        "never shown, so not consumed"
    );
}

/// `report-fallback-opacity.spec.ts` (#555): the fallback toast stays solid
/// over a selected row in a short window: whatever is painted at the toast
/// is its own opaque fill, never the selection or metadata behind it.
#[gpui_kit::test]
fn the_report_fallback_toast_is_opaque_over_selected_rows(cx: &mut TestAppContext) {
    use common::paint::{f32_bounds, paint_at, painted_quads, pixels, same, Paint};
    let fx = fixture_with(
        cx,
        Options {
            window: (1200., 420.),
            files: 30,
            ..Default::default()
        },
    );
    keys(cx, &fx, "ctrl-a");
    fail_with(&fx, "network_unreachable");
    open(cx, &fx);
    fill(cx, &fx, Field::Title, "Opaque fallback toast");
    keys(cx, &fx, "ctrl-enter");
    assert!(has_toast(
        cx,
        &fx,
        ToastKind::Error,
        "nothing was sent. Opening GitHub instead"
    ));
    let toast = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            w.find("toasts").bounds()
        })
        .unwrap();
    let toast = f32_bounds(toast);
    let (quads, scale) = painted_quads(cx, fx.handle);
    // The inner third keeps clear of the pill's rounded ends and border.
    let core = gpui_kit::Bounds::new(
        gpui_kit::point(
            toast.left() + toast.size.width / 3.,
            toast.top() + toast.size.height / 3.,
        ),
        gpui_kit::size(toast.size.width / 3., toast.size.height / 3.),
    );
    let (mut covered, mut contrast) = (0, 0);
    for p in pixels(core) {
        let mut stack = quads.iter().rev().filter_map(|q| paint_at(q, scale, p));
        let Some(Paint::Solid(top)) = stack.next() else {
            panic!("nothing solid painted at the toast {p:?}");
        };
        assert!(top.a > 0.999, "the toast is translucent at {p:?}: {top:?}");
        covered += 1;
        contrast += stack
            .find_map(|under| match under {
                Paint::Solid(c) if c.a > 0.5 => Some(c),
                _ => None,
            })
            .is_some_and(|c| !same(c, top)) as usize;
    }
    assert!(covered > 0);
    assert!(
        contrast > 0,
        "the rows behind the toast differ from it, or the check is vacuous"
    );
}

/// `crash-notice-rejection.spec.ts`: a failure the app recovers from (here
/// an error toast from a missing folder) records no crash, so the next
/// launch shows no banner.
#[gpui_kit::test]
fn a_recovered_error_is_not_a_crash(cx: &mut TestAppContext) {
    let crashes = tempfile::tempdir().unwrap();
    let dir = crashes.path().to_path_buf();
    let fx = fixture_with(
        cx,
        Options {
            crash_dir: Some(dir.clone()),
            ..Default::default()
        },
    );
    let missing = explorer_gpui::domain::wire::to_wire(&fx.root.join("gone"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&missing, cx));
    settle(cx, &fx);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "nothing recorded");
    let again = fixture_with(
        cx,
        Options {
            crash_dir: Some(dir),
            ..Default::default()
        },
    );
    std::thread::sleep(Duration::from_millis(200));
    settle(cx, &again);
    assert!(cx
        .update_window(again.handle, |_, w, _| w.try_find("crash-notice").is_none())
        .unwrap());
}

/// `user-report-small-window.spec.ts`: in a small window the header and the
/// actions stay inside it and only the body scrolls.
#[gpui_kit::test]
fn the_dialog_fits_a_small_window(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            window: (480., 360.),
            errors: ERRORS.into(),
            ..Default::default()
        },
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 125.));
    settle(cx, &fx);
    open(cx, &fx);
    let (header, footer, body, card) = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            (
                w.find("report-header").bounds(),
                w.find("report-footer").bounds(),
                w.find("report-body").bounds(),
                w.find("report-dialog").bounds(),
            )
        })
        .unwrap();
    let window = Bounds {
        origin: Point::default(),
        size: size(px(480.), px(360.)),
    };
    for (name, b) in [("header", header), ("footer", footer), ("card", card)] {
        assert!(
            b.top() >= window.top() && b.bottom() <= window.bottom(),
            "{name} inside the window: {b:?}"
        );
        assert!(b.left() >= px(0.) && b.right() <= px(480.), "{name}: {b:?}");
    }
    assert!(body.top() >= header.bottom() && body.bottom() <= footer.top());
    assert!(body.size.height > px(0.), "the body keeps room to scroll");
}

/// PIX-3(m), parity report-small-zoom125: at 480x360 and 125% the card's
/// content box is 302 CSS px, too narrow for the hint and two 100px
/// buttons, so `footer { flex-wrap: wrap; justify-content: flex-end }`
/// puts Submit on a second line under Cancel, both at the content's right
/// edge, the hint (`margin-right: auto`) left of Cancel (headless WebKit:
/// Cancel x305-430 y212, Submit y263). And the autofocused Title reveals
/// its text line: WebKit scrolls the body just far enough to show the
/// input's caret line (31 CSS px), so the Bug/Feature toggle is above the
/// fold.
#[gpui_kit::test]
fn a_small_window_wraps_the_actions_and_scrolls_to_the_title(cx: &mut TestAppContext) {
    use common::layout::Rect;
    let fx = fixture_with(
        cx,
        Options {
            window: (480., 360.),
            ..Default::default()
        },
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 125.));
    settle(cx, &fx);
    open(cx, &fx);
    settle(cx, &fx);
    let z = 1.25;
    let [card, footer, cancel, submit, hint, body, title, toggle] = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            [
                "report-dialog",
                "report-footer",
                "report-cancel",
                "report-submit",
                "report-hint",
                "report-body",
                "report-title",
                "report-kind-bug",
            ]
            .map(|id| Rect::of(w.find(id).bounds()))
        })
        .unwrap();
    let ctx = format!(
        "card {card:?}, footer {footer:?}, cancel {cancel:?}, submit {submit:?}, hint {hint:?}"
    );
    let right = card.x1 - 1. - 24. * z;
    let left = card.x0 + 1. + 24. * z;
    assert!(
        submit.y0 >= cancel.y1 + 8. * z - 0.5,
        "{ctx}: Submit wraps under Cancel"
    );
    for (name, b) in [("Cancel", cancel), ("Submit", submit)] {
        assert!(
            (b.x1 - right).abs() <= 1.,
            "{ctx}: {name} at the right edge"
        );
    }
    assert!(
        (hint.x0 - left).abs() <= 1.,
        "{ctx}: the hint at the left edge"
    );
    assert!(
        hint.y0 >= cancel.y0 && hint.y1 <= cancel.y1,
        "{ctx}: the hint on Cancel's line"
    );
    assert!(
        footer.y1 <= card.y1 - 24. * z + 0.5,
        "{ctx}: inside the card"
    );
    // The Title's text line: the field less its 9px padding and 1px edge.
    let caret_bottom = title.y1 - 10. * z;
    assert!(
        caret_bottom <= body.y1 + 0.5 && caret_bottom >= body.y1 - 2.,
        "the Title's line ends at the body's bottom: {caret_bottom} in {body:?}"
    );
    assert!(
        toggle.y0 < body.y0,
        "the toggle is above the fold: {toggle:?}"
    );
}

/// Review finding: draft writes ran as independent blocking tasks, so an
/// older keystroke's write could land after the clear a successful send
/// wrote, bringing the sent report back on the next launch. Writes are
/// serial and the newest text wins.
#[gpui_kit::test]
fn the_draft_on_disk_is_always_the_newest_text(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("gpui-report-draft.json");
    cx.update(|cx| {
        let mut st = AppState::new(None);
        // Real threads: the order writes land in is the OS's.
        st.blocking = BlockingPool::Platform;
        st.report_draft_file = Some(file.clone());
        ui::init(st, cx);
    });
    for trial in 0..60 {
        cx.update(|cx| {
            for i in 0..12 {
                AppState::update_report(cx, |d| {
                    d.update(|t| t.title = format!("typed {trial}-{i}"));
                });
            }
            AppState::update_report(cx, |d| d.clear());
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !cx.update(|cx| AppState::get(cx).report_draft_idle()) {
            assert!(std::time::Instant::now() < deadline, "writes never settled");
            std::thread::sleep(Duration::from_millis(2));
            cx.run_until_parked();
        }
        let on_disk = explorer_gpui::model::user_report::Drafts::load(Some(&file));
        assert_eq!(on_disk.text().title, "", "trial {trial}: a stale write won");
    }
}

/// Review finding: a read of picked files that finished after the dialog
/// closed never settled, so Submit stayed refused for the session. The
/// read belongs to the draft, which outlives the dialog.
#[gpui_kit::test]
fn closing_during_an_attachment_read_keeps_submit_working(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let view = open(cx, &fx);
    type_text(cx, &fx, "Read then close");
    let png = write(&fx, "shot.png", PNG);
    cx.update_window(fx.handle, |_, w, cx| {
        view.update(cx, |v, cx| v.add_files(vec![png.clone()], cx));
        w.press("escape", cx);
    })
    .unwrap();
    drop(view);
    settle(cx, &fx);
    assert!(dialog(cx, &fx).is_none());
    assert!(
        !cx.update(|cx| AppState::get(cx).report.reading()),
        "the read settled"
    );
    open(cx, &fx);
    assert!(
        texts(cx, &fx).contains(&"shot.png".to_string()),
        "and landed in the draft"
    );
    keys(cx, &fx, "ctrl-enter");
    assert_eq!(sent(&fx).len(), 1);
    assert_eq!(sent(&fx)[0].attachments.clone().unwrap().len(), 1);
}

/// `user-report-draft-persistence.spec.ts`: selected image reads keep Submit
/// disabled across closing and reopening. A refused Ctrl+Enter sends
/// nothing; once the read lands, the image is listed and Submit sends it.
#[gpui_kit::test]
fn attachment_reads_keep_submit_disabled_across_close_and_reopen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let view = open(cx, &fx);
    fill(cx, &fx, Field::Title, "Report the selected image");
    let png = write(&fx, "delayed-proof.png", PNG);
    // Updates flush effects but never run the executor, so the read is
    // still in flight when the dialog closes and reopens.
    cx.update_window(fx.handle, |_, w, cx| {
        view.update(cx, |v, cx| v.add_files(vec![png.clone()], cx));
        w.press("escape", cx);
    })
    .unwrap();
    let ws = fx.ws.clone();
    let snapshot = cx
        .update_window(fx.handle, |_, w, cx| {
            w.press("alt-i", cx);
            w.render_frame(cx);
            let shown: Vec<String> = gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect();
            // Submit (Ctrl+Enter) while the read is still running.
            let Some(Overlay::Report(reopened)) = ws.read(cx).overlay().cloned() else {
                panic!("Alt+I reopens Report Issue");
            };
            reopened.update(cx, |v, cx| v.submit(w, cx));
            (shown, AppState::get(cx).report.reading())
        })
        .unwrap();
    drop(view);
    assert!(snapshot.1, "the read outlived the dialog");
    assert!(
        snapshot
            .0
            .iter()
            .any(|t| t.starts_with("Reading attachments")),
        "Submit is disabled while it runs: {:?}",
        snapshot.0
    );
    settle(cx, &fx);
    assert!(sent(&fx).is_empty(), "Ctrl+Enter was refused mid-read");
    assert!(dialog(cx, &fx).is_some(), "and the dialog stayed open");
    assert!(texts(cx, &fx).contains(&"delayed-proof.png".to_string()));
    keys(cx, &fx, "ctrl-enter");
    let report = sent(&fx);
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].attachments.clone().unwrap().len(), 1);
}

/// A command refused by an open dialog is not run, so it is not recorded
/// in the trail either (`executeCommand` never sees it); once the dialog
/// closes, the same command is recorded.
#[gpui_kit::test]
fn a_command_refused_by_an_open_dialog_is_not_recorded(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::CommandId;
    let fx = fixture(cx);
    let key = "view.toggleStatusBar";
    keys(cx, &fx, "ctrl-,");
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(CommandId::ToggleStatusBar),
    );
    settle(cx, &fx);
    assert!(
        !explorer_platform::recent_actions::render().contains(key),
        "refused under Settings, so not in the trail"
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(CommandId::ToggleStatusBar),
    );
    settle(cx, &fx);
    assert!(explorer_platform::recent_actions::render().contains(key));
}

/// PICK2-R3: the WebView records an action only in `executeCommand`, which
/// the palette and keyboard routing call and menus do not, so a command a
/// menu runs is done but absent from the trail; the same command from the
/// palette is recorded.
#[gpui_kit::test]
fn a_command_a_menu_runs_is_not_recorded(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::CommandId;
    use explorer_gpui::ui::actions::Run;
    let fx = fixture(cx);
    let key = "view.toggleSidebar";
    let shown = |cx: &mut TestAppContext| cx.read(|cx| AppState::get(cx).settings.show_sidebar);
    let before = shown(cx);
    cx.dispatch_action(fx.handle, Run::menu(CommandId::ToggleSidebar));
    settle(cx, &fx);
    assert_ne!(shown(cx), before, "the menu ran it");
    assert!(
        !explorer_platform::recent_actions::render().contains(key),
        "a menu run is not in the trail"
    );
    cx.dispatch_action(fx.handle, Run::palette(CommandId::ToggleSidebar));
    settle(cx, &fx);
    assert_eq!(shown(cx), before, "the palette ran it");
    assert!(explorer_platform::recent_actions::render().contains(key));
}

/// Bounds of the observed elements named `ids`, in the open dialog's last
/// frame, in design pixels (`scale` undoes the zoom).
fn boxes(
    cx: &mut TestAppContext,
    fx: &Fixture,
    ids: &[&'static str],
    scale: f32,
) -> Vec<(f32, f32, f32, f32)> {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        ids.iter()
            .map(|id| {
                let b = w.find(*id).bounds();
                (
                    f32::from(b.left()) / scale,
                    f32::from(b.top()) / scale,
                    f32::from(b.right()) / scale,
                    f32::from(b.bottom()) / scale,
                )
            })
            .collect()
    })
    .unwrap()
}

/// DLG-12, parity run `2026-12-10-234414` (report-field-focused, 140%):
/// `.modal-card { max-width: 480px }` caps `.user-report-dialog`'s 560px
/// (a 672px card at 140%), the fields inherit the 13px type on the page's
/// 1.5 line (a 39.5px input, a 176px 8-row textarea), the `.btn`s are the
/// modal's (about 35px tall, 100px wide at least), `.compact` is 12px in a
/// 6px 10px box, and the two attachment buttons stack at the right of
/// their label.
#[gpui_kit::test]
fn the_card_is_capped_at_480_and_its_controls_take_the_webviews_sizes(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            window: (1600., 1400.),
            ..Default::default()
        },
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 140.));
    settle(cx, &fx);
    open(cx, &fx);
    let s = 1.4;
    let near = |got: f32, want: f32, what: &str| {
        assert!((got - want).abs() <= 1.5, "{what}: {got} not {want}");
    };
    let b = boxes(
        cx,
        &fx,
        &[
            "report-dialog",
            "report-title",
            "report-description",
            "report-cancel",
            "report-submit",
            "report-attach-clipboard",
            "report-add-files",
            "report-kind-bug",
        ],
        s,
    );
    let (card, title, desc, cancel, submit, attach, add, bug) =
        (b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]);
    near(card.2 - card.0, 480., "the card is capped at 480px");
    near(
        title.3 - title.1,
        39.5,
        "an input: 18px padding, a 19.5px line, 2px borders",
    );
    near(desc.3 - desc.1, 176., "the 8-row textarea");
    near(cancel.3 - cancel.1, 35., "Cancel is a `.btn`");
    near(submit.3 - submit.1, 35., "Submit is a `.btn`");
    assert!(
        cancel.2 - cancel.0 >= 99.,
        "`.btn` has a 100px minimum width"
    );
    near(
        attach.3 - attach.1,
        28.5,
        "`.compact`: 6px padding, 12px type",
    );
    near(
        bug.3 - bug.1,
        28.1,
        "`.kind-toggle button`: 6px padding, 13.33px type",
    );
    // Stacked, right-aligned: the clipboard button over the file picker.
    assert!(attach.3 <= add.1 + 0.5, "stacked: {attach:?} over {add:?}");
    near(attach.2, add.2, "right edges align");
    // Right of their label, which wraps in its own part of the row.
    let label_right = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == "Images and videos (optional)")
                .map(|t| f32::from(t.bounds().right()) / 1.4)
        })
        .unwrap()
        .expect("the label");
    assert!(
        label_right <= add.0 + 0.5,
        "the label {label_right} ends before {add:?}"
    );
}

/// PX6-N4: `.close` (`UserReportDialog.svelte:523`) sets only its border,
/// fill and 22px type; the page's `* { padding: 0 }` (`+page.svelte:346-350`)
/// beats the UA's `1px 6px`, so the glyph ends at the card's padding
/// edge, and the header is the title's 27px line (`h2 { font-size: 18px }`
/// on the page's 1.5; the button's `normal` line is 26.6px). GPUI kept the
/// UA padding: the glyph 6px in (9px at 140%) and the header 39px at 140%.
/// PIX-2(h) (`UserReportDialog.svelte`): "Add images and videos" is a
/// `<label class="btn secondary compact file-picker">`, so it takes the
/// page's 1.5 line (`label { font-size: 13px }` loses to `.compact`'s 12px:
/// an 18px line), not a `<button>`'s normal one: 6px padding round 18px
/// and its 1px borders, 44px at 140% where "Attach from clipboard" is 38
/// (parity report-field-focused: 764-807 and 715-752). As a button-tall
/// box it made the heading row 7px shorter and the footnote 10px higher.
/// PIX-4(j): a label also keeps the body's -0.01em tracking (a button's UA
/// `letter-spacing: normal` drops it): 152.9px wide in headless WebKit with
/// the app's Inter (213.2 at 140%; as a button 155.8 and 217.3),
/// report-field-focused: WebView 213, GPUI 218.
#[gpui_kit::test]
fn add_images_is_a_label_as_tall_as_the_webviews(cx: &mut TestAppContext) {
    for zoom in [100f32, 140.] {
        let fx = fixture_with(
            cx,
            Options {
                window: (1600., 1000.),
                ..Default::default()
            },
        );
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        open(cx, &fx);
        let z = zoom / 100.;
        let (add, attach) = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                (
                    w.find("report-add-files").bounds(),
                    w.find("report-attach-clipboard").bounds(),
                )
            })
            .unwrap();
        let add_h = f32::from(add.size.height);
        assert!(
            (add_h - (2. + 30. * z)).abs() <= 0.75,
            "{zoom}%: Add images {add_h}px, WebView {}",
            2. + 30. * z
        );
        // The test text system's face is not Inter, so the label's width is
        // judged against its own unspaced run: 21 glyphs at -0.14px.
        let (painted, unspaced) =
            common::form_control_text_widths(cx, fx.handle, |t| t == "Add images and videos");
        assert!(
            (unspaced - painted - 21. * 0.14 * z).abs() < 0.2,
            "{zoom}%: Add images keeps the body's tracking: {painted} vs {unspaced} unspaced"
        );
        assert!(
            add.top() - attach.bottom() >= px(8. * z - 0.75),
            "{zoom}%: the 8px gap between the stacked buttons"
        );
    }
}

#[gpui_kit::test]
fn the_close_glyph_ends_at_the_cards_padding_edge(cx: &mut TestAppContext) {
    use common::layout::Rect;
    for zoom in [100f32, 140., 175.] {
        let fx = fixture_with(
            cx,
            Options {
                window: (1600., 1000.),
                ..Default::default()
            },
        );
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        open(cx, &fx);
        let z = zoom / 100.;
        let (card, header, glyph) = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                let want = ElementId::from(gpui_kit::SharedString::from("report-close"));
                let glyph = gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .find(|t| t.path().contains(&want))
                    .map(|t| Rect::of(t.bounds()))
                    .expect("the close glyph");
                (
                    Rect::of(w.find("report-dialog").bounds()),
                    Rect::of(w.find("report-header").bounds()),
                    glyph,
                )
            })
            .unwrap();
        let ctx = format!("{zoom}%: card {card:?}, header {header:?}, glyph {glyph:?}");
        // The card's 1px edge and 24px padding.
        let inner = card.x1 - 1. - (24. * z).round();
        assert!(
            (glyph.x1 - inner).abs() <= 0.5,
            "{ctx}: ends at the padding edge"
        );
        assert!(
            (header.height() - 27. * z).abs() <= 0.75,
            "{ctx}: the title's line"
        );
    }
}

/// DLG-12: the dialog's parts stay inside the card and the window, texts
/// inside their parts, and nothing overlaps, at 100% and 140% zoom, in a
/// roomy and a small window.
#[gpui_kit::test]
fn the_dialog_lays_out_cleanly_at_every_zoom_and_window_size(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    for zoom in [100., 125., 140.] {
        // 480x360: the footer wraps (PIX-3(m)).
        for window in [(1600., 1400.), (700., 500.), (480., 360.)] {
            let fx = fixture_with(
                cx,
                Options {
                    window,
                    ..Default::default()
                },
            );
            cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
            settle(cx, &fx);
            open(cx, &fx);
            let tag = format!("zoom {zoom}, window {window:?}");
            let surface = cx
                .update_window(fx.handle, |_, w, cx| {
                    w.render_frame(cx);
                    let vp = w.viewport_size();
                    let content = Rect::new(0., 0., f32::from(vp.width), f32::from(vp.height));
                    layout::collect(
                        w,
                        "report",
                        &["report-dialog"],
                        content,
                        Axis::Y,
                        |id| match id {
                            // The card clips its body, whose scrollbar sits inside it.
                            "report-dialog" | "report-body" => Some(Role::Clip),
                            id if id.starts_with("report-label:") => Some(Role::Part),
                            "report-footer" => Some(Role::Container),
                            "report-hint"
                            | "report-cancel"
                            | "report-submit"
                            | "report-title"
                            | "report-description"
                            | "report-contact"
                            | "report-attach-clipboard"
                            | "report-add-files"
                            | "report-kind-bug"
                            | "report-kind-feature"
                            | "report-close" => Some(Role::Item),
                            _ => None,
                        },
                    )
                })
                .unwrap();
            assert!(surface.nodes.len() >= 8, "{tag}: the dialog was observed");
            layout::assert_clean(&surface, &tag);
        }
    }
}

fn drag(
    cx: &mut TestAppContext,
    fx: &Fixture,
    from: Point<gpui_kit::Pixels>,
    to: Point<gpui_kit::Pixels>,
) {
    common::drag(cx, fx.handle, from, to);
    settle(cx, fx);
}

/// KIT-A-R1: the description is `resize: vertical`
/// (`UserReportDialog.svelte:550`): its corner grip drags its bottom edge
/// with the pointer, never under the height it opened at (WebKit's
/// `minimumSizeForResizing`: the 8 rows, 176px, above `min-height: 130px`;
/// Chromium, on Windows, stops at that `min-height`)
/// and never past `field::AREA_MAX_HEIGHT`, at 100% and 150%.
#[gpui_kit::test]
fn the_description_grip_drags_its_height_within_its_bounds(cx: &mut TestAppContext) {
    let max = explorer_gpui::ui::field::AREA_MAX_HEIGHT;
    for zoom in [100f32, 150.] {
        let fx = fixture_with(
            cx,
            Options {
                window: (1600., 1400.),
                ..Default::default()
            },
        );
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        open(cx, &fx);
        let s = zoom / 100.;
        let height = |cx: &mut TestAppContext| {
            let b = boxes(cx, &fx, &["report-description"], s)[0];
            b.3 - b.1
        };
        let grip = |cx: &mut TestAppContext| {
            cx.update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                (
                    w.find("area-grip").bounds(),
                    w.find("report-description").bounds(),
                )
            })
            .unwrap()
        };
        let near = |got: f32, want: f32, what: &str| {
            // Each padding, line and edge rounds to whole pixels when zoomed.
            let slack = if zoom == 100. { 1.0 } else { 2.0 };
            assert!(
                (got - want).abs() <= slack,
                "{zoom}%: {what}: {got} not {want}"
            );
        };
        near(height(cx), 176., "opens at its 8 rows");
        let (g, field) = grip(cx);
        assert!(
            g.right() <= field.right()
                && g.bottom() <= field.bottom()
                && g.left() > field.center().x,
            "{zoom}%: the grip is in the bottom-right corner: {g:?} in {field:?}"
        );
        let from = g.center();
        drag(cx, &fx, from, gpui_kit::point(from.x, from.y + px(40. * s)));
        near(height(cx), 216., "the edge follows the pointer down");
        let from = grip(cx).0.center();
        drag(cx, &fx, from, gpui_kit::point(from.x, from.y - px(20. * s)));
        near(height(cx), 196., "and back up");
        let from = grip(cx).0.center();
        drag(
            cx,
            &fx,
            from,
            gpui_kit::point(from.x, from.y - px(300. * s)),
        );
        // WebKit keeps the height it opened at; Chromium (Windows) lets the
        // grip shrink to the CSS `min-height: 130px`.
        let floor = match explorer_gpui::ui::field::Engine::HOST {
            explorer_gpui::ui::field::Engine::WebKit => 176.,
            explorer_gpui::ui::field::Engine::Chromium => 130.,
        };
        near(height(cx), floor, "never under the engine's floor");
        let from = grip(cx).0.center();
        drag(cx, &fx, from, gpui_kit::point(from.x, from.y + px(40. * s)));
        near(
            height(cx),
            floor + 40.,
            "and grows again at once from there",
        );
        let from = grip(cx).0.center();
        drag(
            cx,
            &fx,
            from,
            gpui_kit::point(from.x, from.y + px(5000. * s)),
        );
        near(height(cx), max, "never past the cap");
        keys(cx, &fx, "escape");
    }
}

/// USER-5b: in a small window the body overflows, and the frame that opens
/// the dialog already reserves its scrollbar's gutter (`overflow: auto`
/// decided as the body lays out). It was read from the scroller's last
/// paint, so the first frame drew the fields into the gutter until an
/// unrelated redraw (GPUI ignores the refresh asked for in prepaint).
#[gpui_kit::test]
fn a_small_windows_report_body_reserves_its_gutter_in_its_first_frame(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            window: (480., 360.),
            errors: ERRORS.into(),
            ..Default::default()
        },
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 125.));
    settle(cx, &fx);
    let inset = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| {
            f32::from(
                w.find("report-body").bounds().right() - w.find("report-title").bounds().right(),
            )
        })
        .unwrap()
    };
    // The dialog opens and draws one frame inside the same update, before
    // anything after it (a focus change, a hover) redraws.
    let first = cx
        .update_window(fx.handle, |_, w, cx| {
            let key = gpui_kit::Keystroke::parse_with_os("alt-i", cx.platform_info().os).unwrap();
            w.dispatch_keystroke(key, cx);
            w.render_frame(cx);
            f32::from(
                w.find("report-body").bounds().right() - w.find("report-title").bounds().right(),
            )
        })
        .unwrap();
    settle(cx, &fx);
    let settled = inset(cx);
    assert!(
        settled > 5.0,
        "the overflowing body keeps its gutter: {settled}"
    );
    assert_eq!(
        first, settled,
        "the first frame's fields end where they settle"
    );
}

/// `.btn:disabled { opacity: .5 }` fades Submit as one group, and
/// `.btn.primary:hover:not(:disabled)` leaves a disabled button alone: the
/// WebView paints, in selenized-light, the fill (124,177,215) and the label
/// (251,243,219) (run 2026-12-13-093229, PIX-1213), hovered or not. GPUI's per-paint opacity
/// faded the label a second time over the fill, (188,211,217).
#[gpui_kit::test]
fn the_disabled_submit_is_faded_once_and_ignores_the_pointer(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx);
    // CSS fades the group once: each colour is half itself, half the card
    // behind. (The capture ran in a user theme, selenized-light, whose
    // numbers are in the doc comment; the same rule in this theme.)
    let (accent, on_accent, pane) = cx.update(|cx| {
        let t = ui::theme::Tokens::get(cx).t;
        (t.accent, t.text_on_accent, t.acrylic.over(t.background))
    });
    let half = |c: explorer_gpui::domain::theme::Rgba| {
        [(c.0, pane.0), (c.1, pane.1), (c.2, pane.2)].map(|(a, b)| (a as i32 + b as i32) / 2)
    };
    let rgb = |c: gpui_kit::Hsla| {
        let c = gpui_kit::Rgba::from(c);
        [c.r, c.g, c.b].map(|v| (v * 255.0).round() as i32)
    };
    let near = |got: [i32; 3], want: [i32; 3], what: &str| {
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2),
            "{what}: {got:?} vs {want:?}"
        );
    };
    for hovered in [false, true] {
        let bounds = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                w.find("report-submit").bounds()
            })
            .unwrap();
        if hovered {
            hover(cx, &fx, bounds.center());
        }
        let label = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .find(|s| s.text().contains("(disabled)"))
                    .map(|s| s.color())
            })
            .unwrap()
            .expect("disabled Submit label");
        near(rgb(label), half(on_accent), "label");
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let at = gpui_kit::point(
            f32::from(bounds.left()) + 12.0,
            f32::from(bounds.center().y),
        );
        let Some(common::paint::Paint::Solid(fill)) = common::paint::top_paint(&quads, scale, at)
        else {
            panic!("a solid Submit fill");
        };
        near(rgb(fill), half(accent), "fill");
    }
}

/// `ade07b3ca`: the app's browser fallback is host-pinned, as the app's
/// `open_external_url`: it opens github.com's issue form and nothing else.
#[gpui_kit::test]
fn the_apps_url_opener_opens_github_and_nothing_else(cx: &mut TestAppContext) {
    let open = ui::report::app_opener();
    cx.update(|cx| {
        for refused in [
            "https://evil.example/issues/new",
            "http://github.com/xnmp/tauri-explorer/issues/new",
            "https://github.com.evil.example/x",
            "file:///etc/passwd",
        ] {
            assert!(open(refused, cx).is_err(), "{refused}");
        }
        assert_eq!(
            open("https://github.com/xnmp/tauri-explorer/issues/new", cx),
            Ok(())
        );
    });
}

/// RM-32: a configured GitHub report token files text-only reports directly
/// (`use_github_token: Some(true)`) with the GitHub-account disclosure, while
/// adding an attachment switches back to the anonymous relay
/// (`use_github_token: Some(false)`).
#[gpui_kit::test]
fn a_configured_github_token_routes_text_reports_and_falls_back_with_attachments(
    cx: &mut TestAppContext,
) {
    use explorer_gpui::domain::user_report::ReportTokenState;

    // Configured token, no attachments -> GitHub-token route.
    let fx = fixture_with(
        cx,
        Options {
            token_state: ReportTokenState::Configured,
            ..Default::default()
        },
    );
    open(cx, &fx);
    let shown = texts(cx, &fx).join("\n");
    assert!(
        shown.contains(
            "It will be created by your GitHub account, using the token saved in Settings."
        ),
        "token disclosure: {shown}"
    );
    fill(cx, &fx, Field::Title, "Direct issue");
    click(cx, &fx, "report-submit");
    let submissions = sent(&fx);
    assert_eq!(submissions.len(), 1);
    assert_eq!(submissions[0].use_github_token, Some(true));

    // Configured token + image attachment -> anonymous relay.
    let fx = fixture_with(
        cx,
        Options {
            token_state: ReportTokenState::Configured,
            ..Default::default()
        },
    );
    let img_path = fx.root.join("shot.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([30, 210, 40, 255]))
        .save(&img_path)
        .unwrap();
    open(cx, &fx);
    pick(cx, &fx, vec![img_path]);
    let shown = texts(cx, &fx).join("\n");
    assert!(
        shown.contains("Reports with images or videos are sent anonymously through the Tauri Explorer report service, not your GitHub token."),
        "attachment fallback disclosure: {shown}"
    );
    fill(cx, &fx, Field::Title, "With screenshot");
    click(cx, &fx, "report-submit");
    let submissions = sent(&fx);
    assert_eq!(submissions.len(), 1);
    assert_eq!(submissions[0].use_github_token, Some(false));
}

/// RM-32: `help.openLogs` ("Open Logs Folder") navigates the active pane to
/// the shell's log directory, as the WebView's `general-commands.ts` does.
#[gpui_kit::test]
fn open_logs_folder_navigates_the_active_pane_to_the_log_dir(cx: &mut TestAppContext) {
    let logs_tmp = tempfile::tempdir().unwrap();
    let logs = explorer_gpui::domain::wire::canonicalize(logs_tmp.path())
        .unwrap()
        .join("logs");
    let fx = fixture_with(
        cx,
        Options {
            log_dir: Some(logs.clone()),
            ..Default::default()
        },
    );
    let id = explorer_gpui::domain::commands::CommandId::OpenLogs;
    assert_eq!(
        explorer_gpui::domain::commands::COMMANDS
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .key,
        "help.openLogs"
    );
    cx.update_window(fx.handle, |_, w, cx| {
        fx.ws.update(cx, |ws, cx| ws.run(id, w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(logs.is_dir(), "created if missing");
    let current = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    assert_eq!(current, explorer_gpui::domain::wire::to_wire(&logs));
}

/// RM-33: image attachments decode and render their thumbnail in the
/// attachment list; videos keep their placeholder and removing drops the
/// thumbnail.
#[gpui_kit::test]
fn image_attachments_render_thumbnails_and_videos_keep_their_placeholder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let green = fx.root.join("green.png");
    image::RgbaImage::from_pixel(24, 24, image::Rgba([30, 210, 40, 255]))
        .save(&green)
        .unwrap();
    let clip = fx.root.join("clip.mp4");
    fs::write(&clip, mp4()).unwrap();
    let view = open(cx, &fx);
    pick(cx, &fx, vec![green, clip]);
    settle(cx, &fx);
    let thumb = view
        .read_with(cx, |v, cx| v.attachment_thumb(0, cx))
        .expect("image attachment thumbnail decoded");
    let bytes = thumb.as_bytes(0).unwrap();
    // BGRA for RGB [30, 210, 40]: [40, 210, 30, 255].
    let mid = &bytes[(bytes.len() / 2) & !3..((bytes.len() / 2) & !3) + 4];
    assert!(
        (mid[2] as i32 - 30).abs() <= 4
            && (mid[1] as i32 - 210).abs() <= 4
            && (mid[0] as i32 - 40).abs() <= 4,
        "decoded pixel matches green PNG: {mid:?}"
    );
    assert!(
        view.read_with(cx, |v, cx| v.attachment_thumb(1, cx))
            .is_none(),
        "video has no image thumbnail"
    );
    let rendered = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find(("report-attachment-thumb", 0usize)).is_some()
                && w.try_find(("report-attachment-thumb", 1usize)).is_none()
        })
        .unwrap();
    assert!(rendered, "image thumbnail element drawn for index 0 only");

    click(cx, &fx, ("report-remove", 0usize));
    assert!(
        view.read_with(cx, |v, cx| v.attachment_thumb(0, cx))
            .is_none(),
        "removed image leaves only the video"
    );
}

/// #1022 (`LB:slow-load-diagnostics`, mirrors `e2e/slow-load-diagnostics.spec.ts`):
/// a folder load stuck past 5 s is recorded while still pending, offered in
/// Report Issue checked by default with a verbatim preview naming the slow
/// phase, and attached to the submission.
#[gpui_kit::test]
fn slow_load_stuck_past_5s_produces_diagnostic_naming_the_slow_phase(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            window: (1200., 1600.),
            ..Default::default()
        },
    );
    let docs = fx.root.join("Documents");
    fs::create_dir(&docs).unwrap();
    let docs_wire = explorer_gpui::domain::wire::to_wire(&docs);

    cx.update(|cx| {
        cx.global_mut::<AppState>().listing_latency = Duration::from_secs(30);
    });
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate(&docs_wire, cx));
    cx.executor().advance_clock(Duration::from_millis(5100));
    settle(cx, &fx);

    let recorded = cx.read(|cx| AppState::get(cx).slow_loads.clone());
    assert_eq!(recorded.len(), 1, "pending slow load recorded at 5 s");
    assert_eq!(recorded[0].record.outcome, "pending");
    assert_eq!(recorded[0].record.path, docs_wire);

    open(cx, &fx);
    let visible = texts(cx, &fx);
    assert!(
        visible
            .iter()
            .any(|t| t.contains("Include 1 recent slow folder load")),
        "expected slow-load toggle in dialog, got: {visible:?}"
    );
    assert!(
        visible
            .iter()
            .any(|t| t.contains("which will be public in the issue")),
        "expected public-path disclosure"
    );
    assert!(
        visible
            .iter()
            .any(|t| t.contains("File names are not included")),
        "expected file-names privacy note"
    );

    click(cx, &fx, "report-section-slow-loads-show");
    let visible = texts(cx, &fx);
    assert!(
        visible
            .iter()
            .any(|t| t.contains(&format!("1. {docs_wire}"))
                && t.contains("still pending when captured")
                && t.contains("stuck in: native \u{2014} native listing command")),
        "expected slow-load preview naming stuck native phase, got: {visible:?}"
    );

    fill(cx, &fx, Field::Title, "Folder never loads");
    click(cx, &fx, "report-submit");
    let submissions = sent(&fx);
    assert_eq!(submissions.len(), 1);
    let diags = submissions[0]
        .diagnostics
        .as_ref()
        .expect("slow-load diagnostics attached");
    assert_eq!(diags.len(), 1);
    assert_eq!(
        diags[0].kind,
        explorer_platform::user_report::DiagnosticKind::SlowLoads
    );
    assert!(diags[0].text.contains(&docs_wire));
    assert!(diags[0].text.contains("stuck in: native"));
}

/// #1022 (mirrors `e2e/slow-load-diagnostics.spec.ts` test 2): a slow load that
/// settles after 5 s replaces its pending record with `ok`, and unchecking the
/// section keeps diagnostics out of the submitted report.
#[gpui_kit::test]
fn unchecking_slow_load_diagnostics_keeps_them_out_of_report(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Options {
            window: (1200., 1600.),
            ..Default::default()
        },
    );
    let pics = fx.root.join("Pictures");
    fs::create_dir(&pics).unwrap();
    let pics_wire = explorer_gpui::domain::wire::to_wire(&pics);

    cx.update(|cx| {
        cx.global_mut::<AppState>().listing_latency = Duration::from_millis(5600);
    });
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate(&pics_wire, cx));

    cx.executor().advance_clock(Duration::from_millis(5100));
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).slow_loads[0].record.outcome.clone()),
        "pending"
    );

    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    let recorded = cx.read(|cx| AppState::get(cx).slow_loads.clone());
    assert_eq!(
        recorded.len(),
        1,
        "settled load replaces pending record in place"
    );
    assert_eq!(recorded[0].record.outcome, "ok");

    open(cx, &fx);
    click(cx, &fx, "report-section-slow-loads-show");
    let visible = texts(cx, &fx);
    assert!(
        visible
            .iter()
            .any(|t| t.contains(&pics_wire) && t.contains("\u{00B7} ok \u{00B7}")),
        "expected settled ok preview, got: {visible:?}"
    );

    click(cx, &fx, "report-include-slow-loads");
    fill(cx, &fx, Field::Title, "Unrelated bug");
    click(cx, &fx, "report-submit");
    let submissions = sent(&fx);
    assert_eq!(submissions.len(), 1);
    assert!(
        submissions[0].diagnostics.is_none(),
        "unchecking slow-load diagnostics keeps them out of the report"
    );
}

/// #1022: navigating away from a load already captured as pending replaces it
/// with a `superseded` outcome instead of leaving a stale pending record.
#[gpui_kit::test]
fn superseded_slow_load_replaces_pending_record(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let docs = fx.root.join("Documents");
    let pics = fx.root.join("Pictures");
    fs::create_dir(&docs).unwrap();
    fs::create_dir(&pics).unwrap();
    let docs_wire = explorer_gpui::domain::wire::to_wire(&docs);
    let pics_wire = explorer_gpui::domain::wire::to_wire(&pics);

    cx.update(|cx| {
        cx.global_mut::<AppState>().listing_latency = Duration::from_secs(30);
    });
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate(&docs_wire, cx));
    cx.executor().advance_clock(Duration::from_millis(5100));
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).slow_loads[0].record.outcome.clone()),
        "pending"
    );

    cx.update(|cx| {
        cx.global_mut::<AppState>().listing_latency = Duration::ZERO;
    });
    pane.update(cx, |p, cx| p.navigate(&pics_wire, cx));
    settle(cx, &fx);
    let recorded = cx.read(|cx| AppState::get(cx).slow_loads.clone());
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].record.path, docs_wire);
    assert_eq!(recorded[0].record.outcome, "superseded");
}
