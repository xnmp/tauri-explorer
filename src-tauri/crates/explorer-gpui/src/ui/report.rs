//! Report Issue (`UserReportDialog.svelte`, `help.reportIssue`, Alt+I): a
//! bug or feature report with optional contact, images and videos, and
//! reporter-approved diagnostics, sent through `explorer_platform`'s
//! `user_report` (the relay) with this shell's version. The draft is
//! `model::user_report` in `AppState`; rules and messages are
//! `domain::user_report`.
//!
//! Submit closes the dialog at once (#596): a "Submitting report…" progress
//! toast stands until the outcome, then the success toast or the failure's,
//! and a definite failure opens GitHub's new-issue form with the draft.
//! Sending and opening a browser go through `AppState::report_sender` and
//! `AppState::url_opener`; tests record both, so nothing leaves the machine.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::button::Unavailable as _;

use crate::domain::toast::ToastKind;
use crate::domain::user_report::{self as rules, DiagnosticKind, Kind, ReportTokenState, Route};
use crate::model::user_report::{Attachment, Submission};
use crate::ui::app_state::AppState;
use crate::ui::field::{AreaResize, Field as FieldClass, TextField};
use crate::ui::modal::{dialog_button, ButtonSize, Kind as ModalKind};
use crate::ui::settings::{backdrop, DialogEvent};
use crate::ui::theme::Tokens;

use crate::ui::tooltip::TooltipExt as _;
use explorer_platform::user_report::{
    ReportAttachment, ReportDiagnostic, ReportSubmission, SubmitReportError, SubmittedUserReport,
};

/// Sends a report (the relay in the app; a recording double in tests). The
/// second argument is the scale factor of the window it was written in.
pub type ReportSender = Rc<
    dyn Fn(
        ReportSubmission,
        Option<f64>,
    ) -> LocalBoxFuture<'static, Result<SubmittedUserReport, SubmitReportError>>,
>;
/// Opens a GitHub URL in the browser (the fallback).
pub type UrlOpener = Rc<dyn Fn(&str, &mut App) -> Result<(), String>>;
/// The redacted recent-errors excerpt (`recent_errors::recent_errors`).
pub type ErrorsSource = Rc<dyn Fn() -> LocalBoxFuture<'static, String>>;

/// Whether a GitHub report token is stored (`user_report_token_state`).
pub type TokenSource = Rc<dyn Fn() -> LocalBoxFuture<'static, ReportTokenState>>;
/// Stores a GitHub report token in the OS credential store (`save_user_report_token`).
pub type TokenSaver = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<(), String>>>;
/// Removes the stored GitHub report token (`clear_user_report_token`).
pub type TokenClearer = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<(), String>>>;

/// The recent-actions trail (`recent_actions::render`).
pub type ActionsSource = Rc<dyn Fn() -> String>;

/// The process trail the shell records into (`ui::trail`); in tests too,
/// since recording is in-process and identifier-only.
pub fn process_actions() -> ActionsSource {
    Rc::new(explorer_platform::recent_actions::render)
}

/// Report attachments on the OS clipboard (`clipboard::report`): whether
/// there is one (a screenshot, or one copied video file), and reading it.
#[derive(Clone)]
pub struct ReportClipboard {
    pub has: Rc<dyn Fn() -> LocalBoxFuture<'static, bool>>,
    pub read: Rc<dyn Fn() -> LocalBoxFuture<'static, Result<ReportAttachment, SubmitReportError>>>,
}

/// Outside the app: nothing on the clipboard.
pub fn no_clipboard() -> ReportClipboard {
    ReportClipboard {
        has: Rc::new(|| Box::pin(async { false })),
        read: Rc::new(|| {
            Box::pin(async {
                Err(SubmitReportError::new(
                    "clipboard_unavailable",
                    "No image data in clipboard",
                ))
            })
        }),
    }
}

/// The app's wiring: the platform's clipboard routing (#2070), as the
/// app's `clipboard_has_report_attachment` / `_read_` commands forward.
pub fn app_clipboard() -> ReportClipboard {
    use explorer_platform::clipboard::report;
    ReportClipboard {
        has: Rc::new(|| {
            Box::pin(async {
                crate::model::platform::spawn(report::clipboard_has_report_attachment())
                    .await
                    .unwrap_or(false)
            })
        }),
        read: Rc::new(|| {
            Box::pin(crate::model::platform::spawn(
                report::clipboard_read_report_attachment(),
            ))
        }),
    }
}

/// The defaults outside the app: nothing is ever sent or opened.
pub fn refusing_sender() -> ReportSender {
    Rc::new(|_, _| {
        Box::pin(async {
            Err(SubmitReportError::new(
                "server_rejected",
                "Reports are not sent from this build",
            ))
        })
    })
}

pub fn refusing_opener() -> UrlOpener {
    Rc::new(|_, _| Err("No browser in this build".into()))
}

pub fn no_errors() -> ErrorsSource {
    Rc::new(|| Box::pin(async { String::new() }))
}

/// Default outside the app and in tests: never touches the OS keyring.
pub fn no_token() -> TokenSource {
    Rc::new(|| Box::pin(async { ReportTokenState::Absent }))
}

pub fn no_token_saver() -> TokenSaver {
    Rc::new(|_| {
        Box::pin(async { Err("OS credential storage is unavailable in this build".into()) })
    })
}

pub fn no_token_clearer() -> TokenClearer {
    Rc::new(|| Box::pin(async { Ok(()) }))
}

/// The app's wiring: checks the OS credential store off the UI thread.
pub fn app_token() -> TokenSource {
    Rc::new(|| {
        Box::pin(async {
            crate::model::platform::spawn(
                explorer_platform::user_report_github::user_report_token_state(),
            )
            .await
            .unwrap_or(ReportTokenState::Unavailable)
        })
    })
}

pub fn app_token_saver() -> TokenSaver {
    Rc::new(|token| {
        Box::pin(async move {
            crate::model::platform::spawn(
                explorer_platform::user_report_github::save_user_report_token(token),
            )
            .await
            .map_err(|e| e.message)
        })
    })
}

pub fn app_token_clearer() -> TokenClearer {
    Rc::new(|| {
        Box::pin(async {
            crate::model::platform::spawn(
                explorer_platform::user_report_github::clear_user_report_token(),
            )
            .await
            .map_err(|e| e.message)
        })
    })
}

/// The app's wiring: the platform relay with this shell's version, a
/// GitHub-only browser opener and this session's logged warnings.
pub fn app_sender() -> ReportSender {
    Rc::new(|submission, scale| {
        Box::pin(crate::model::platform::spawn(
            explorer_platform::user_report::submit_user_report(
                submission,
                move || scale,
                crate::ui::about::VERSION,
            ),
        ))
    })
}

pub fn app_opener() -> UrlOpener {
    Rc::new(|url, cx| {
        // Host-pinned, as the app's `open_external_url`: this opens the
        // repository's issue form and nothing else.
        if !explorer_platform::update_check::is_github_url(url) {
            return Err("Only https://github.com/ URLs may be opened".into());
        }
        cx.open_url(url);
        Ok(())
    })
}

pub fn app_errors() -> ErrorsSource {
    Rc::new(|| {
        Box::pin(crate::model::platform::spawn(
            explorer_platform::recent_errors::recent_errors(),
        ))
    })
}

/// The crash the notice handed over (`crashReportStore.attached`): offered
/// as a diagnostics section until a report is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedCrash {
    pub file_name: String,
    pub contents: String,
    pub unclean: bool,
}

/// `.user-report-dialog { width: min(560px, 100vw/zoom - 32px) }`, which the
/// shared `.modal-card { max-width: 480px }` (`modal.css:21`) caps: 480px is
/// the card the WebView draws (parity run `2026-12-10-234414`: 672px at 140%).
const WIDTH: f32 = 480.;
/// `.modal-card { padding: var(--spacing-xl) }` and the dialog's `gap`.
const PAD: f32 = 24.;
const GAP: f32 = 16.;
/// `label { font-size: 13px }` at the page's `line-height: 1.5`.
const LABEL: f32 = 13.;
const LINE: f32 = 1.5;

/// Maximum edge (device px) of a decoded report attachment thumbnail (`RM-33`).
const THUMB_MAX_EDGE: u32 = 128;

enum ThumbState {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

fn attachment_key(a: &Attachment) -> u64 {
    let mut h = DefaultHasher::new();
    a.name.hash(&mut h);
    a.media_type.hash(&mut h);
    a.bytes.hash(&mut h);
    h.finish()
}

/// Decodes an image attachment through the shell's budgeted picture loader
/// and downscales it for the attachment list thumbnail (`RM-33`).
fn decode_attachment_thumb(bytes: Vec<u8>) -> Option<image::RgbaImage> {
    let crate::model::picture::Loaded::Frames(frames) =
        crate::model::picture::load_bytes(bytes).ok()?
    else {
        return None;
    };
    let buf = frames.into_iter().next()?.into_buffer();
    let (w, h) = buf.dimensions();
    let long = w.max(h);
    if long <= THUMB_MAX_EDGE {
        return Some(buf);
    }
    let scale = THUMB_MAX_EDGE as f32 / long as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    Some(image::imageops::resize(
        &buf,
        nw,
        nh,
        image::imageops::FilterType::Triangle,
    ))
}

pub struct ReportView {
    focus: FocusHandle,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    /// The description's `resize: vertical` grip (`KIT-A-R1`).
    body_resize: Entity<AreaResize>,
    contact: Entity<InputState>,
    _subs: Vec<Subscription>,
    /// The attachment error under the buttons (`role="alert"`).
    error: Option<String>,
    include_crash: bool,
    include_slow_loads: bool,
    /// Opt-in sections ticked this open (all off on every open).
    ticked: Vec<DiagnosticKind>,
    /// "Show what will be sent" expanded, per section.
    shown: Vec<DiagnosticKind>,
    slow_loads: Vec<explorer_platform::load_diagnostics::StoredRecord>,
    recent_errors: String,
    recent_actions: String,
    /// The clipboard holds a report attachment (probed on open).
    clipboard_available: bool,
    /// Whether a GitHub report token is stored (probed on open, `RM-32`).
    token_state: ReportTokenState,
    /// Decoded thumbnails for image attachments (`RM-33`), keyed by content.
    thumbs: HashMap<u64, ThumbState>,
    thumb_tasks: HashMap<u64, Task<()>>,
    scroll: ScrollHandle,
    _errors: Task<()>,
    _slow_loads: Option<Task<()>>,
    _probe: Task<()>,
    _token: Task<()>,
}

impl EventEmitter<DialogEvent> for ReportView {}

impl Focusable for ReportView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ReportView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = AppState::get(cx).report.text().clone();
        let title = cx.new(|cx| InputState::new(window, cx).default_value(text.title.clone()));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(8)
                .default_value(text.body.clone())
        });
        let contact = cx.new(|cx| InputState::new(window, cx).default_value(text.contact.clone()));
        let subs = vec![
            cx.subscribe_in(&title, window, |this, input, ev: &InputEvent, w, cx| {
                this.input_event(ev, Field::Title, input.read(cx).value().to_string(), w, cx)
            }),
            cx.subscribe_in(&body, window, |this, input, ev: &InputEvent, w, cx| {
                this.input_event(ev, Field::Body, input.read(cx).value().to_string(), w, cx)
            }),
            cx.subscribe_in(&contact, window, |this, input, ev: &InputEvent, w, cx| {
                this.input_event(
                    ev,
                    Field::Contact,
                    input.read(cx).value().to_string(),
                    w,
                    cx,
                )
            }),
        ];
        // The title is the first step (`autofocus`). WebKit reveals a
        // focused input's text line, scrolling the body no further than it
        // must (PIX-3(m)): the Title, the body's second child, less its
        // padding and edge.
        title.update(cx, |t, cx| t.focus(window, cx));
        let scroll = ScrollHandle::new();
        let reveal = scroll.clone();
        window.on_next_frame(move |window, cx| {
            let Some(title) = reveal.bounds_for_item(1) else {
                return;
            };
            let inset = Tokens::get(cx).px(FieldClass::Report.look().pad.0) + px(1.);
            let below = title.bottom() - inset - reveal.bounds().bottom();
            if below > px(0.) {
                reveal.set_offset(point(px(0.), -below));
                window.refresh();
            }
        });
        let source = AppState::get(cx).recent_errors.clone();
        let errors = cx.spawn(async move |this, cx| {
            let text = source().await;
            this.update(cx, |this, cx| {
                this.recent_errors = text;
                cx.notify();
            })
            .ok();
        });
        let has = AppState::get(cx).report_clipboard.has.clone();
        let probe = cx.spawn(async move |this, cx| {
            let available = has().await;
            this.update(cx, |this, cx| {
                this.clipboard_available = available;
                cx.notify();
            })
            .ok();
        });
        let token_src = AppState::get(cx).report_token.clone();
        let token = cx.spawn(async move |this, cx| {
            let state = token_src().await;
            this.update(cx, |this, cx| {
                this.token_state = state;
                cx.notify();
            })
            .ok();
        });
        let recent_actions = (AppState::get(cx).recent_actions)();
        let slow_loads = AppState::get(cx).slow_loads.clone();
        let slow_loads_task = AppState::get(cx).log_dir.clone().map(|dir| {
            cx.spawn(async move |this, cx| {
                let disk = crate::model::platform::spawn(
                    explorer_platform::load_diagnostics::recent_slow_loads(
                        dir.join("slow-loads"),
                        None,
                    ),
                )
                .await;
                this.update(cx, |this, cx| {
                    for entry in disk {
                        if let Some(existing) = this
                            .slow_loads
                            .iter_mut()
                            .find(|cur| cur.record.id == entry.record.id)
                        {
                            if existing.record.outcome == "pending"
                                || entry.record.outcome != "pending"
                            {
                                *existing = entry;
                            }
                        } else {
                            this.slow_loads.push(entry);
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        cx.on_release(|this: &mut Self, cx| {
            let ready: Vec<Arc<RenderImage>> = this
                .thumbs
                .drain()
                .filter_map(|(_, s)| match s {
                    ThumbState::Ready(img) => Some(img),
                    _ => None,
                })
                .collect();
            this.thumb_tasks.clear();
            if !ready.is_empty() {
                cx.defer(move |cx| {
                    for window in cx.windows() {
                        for img in &ready {
                            let img = img.clone();
                            let _ = window.update(cx, |_, w, _| {
                                let _ = w.drop_image(img);
                            });
                        }
                    }
                });
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            title,
            body,
            body_resize: cx.new(|_| AreaResize::default()),
            contact,
            _subs: subs,
            error: None,
            include_crash: true,
            include_slow_loads: true,
            ticked: Vec::new(),
            shown: Vec::new(),
            slow_loads,
            recent_errors: String::new(),
            recent_actions,
            clipboard_available: false,
            token_state: ReportTokenState::Absent,
            thumbs: HashMap::new(),
            thumb_tasks: HashMap::new(),
            scroll,
            _errors: errors,
            _slow_loads: slow_loads_task,
            _probe: probe,
            _token: token,
        }
    }

    /// The decoded thumbnail for attachment `index`, once ready (tests).
    pub fn attachment_thumb(&self, index: usize, cx: &App) -> Option<Arc<RenderImage>> {
        let a = AppState::get(cx).report.attachments().get(index)?;
        if a.is_video() {
            return None;
        }
        match self.thumbs.get(&attachment_key(a)) {
            Some(ThumbState::Ready(img)) => Some(img.clone()),
            _ => None,
        }
    }

    fn sync_thumbs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let needed: Vec<(u64, Vec<u8>)> = AppState::get(cx)
            .report
            .attachments()
            .iter()
            .filter(|a| !a.is_video())
            .map(|a| (attachment_key(a), a.bytes.clone()))
            .collect();
        let keep: Vec<u64> = needed.iter().map(|(k, _)| *k).collect();
        self.thumbs.retain(|k, state| {
            if keep.contains(k) {
                return true;
            }
            if let ThumbState::Ready(img) = state {
                let _ = window.drop_image(img.clone());
            }
            false
        });
        self.thumb_tasks.retain(|k, _| keep.contains(k));
        for (key, bytes) in needed {
            if self.thumbs.contains_key(&key) {
                continue;
            }
            self.thumbs.insert(key, ThumbState::Loading);
            let work = AppState::spawn_blocking(cx, move || decode_attachment_thumb(bytes));
            let task = cx.spawn(async move |this, cx| {
                let decoded = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.thumb_tasks.remove(&key);
                    if !this.thumbs.contains_key(&key) {
                        return;
                    }
                    let state = match decoded {
                        Some(buf) => {
                            ThumbState::Ready(Arc::new(RenderImage::new([image::Frame::new(buf)])))
                        }
                        None => ThumbState::Failed,
                    };
                    this.thumbs.insert(key, state);
                    cx.notify();
                });
            });
            self.thumb_tasks.insert(key, task);
        }
    }

    pub fn title_input(&self) -> &Entity<InputState> {
        &self.title
    }

    pub fn description_input(&self) -> &Entity<TextareaState> {
        &self.body
    }

    pub fn contact_input(&self) -> &Entity<InputState> {
        &self.contact
    }

    /// The attachment error shown, if any (tests).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn input_event(
        &mut self,
        ev: &InputEvent,
        field: Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Change => {
                AppState::update_report(cx, |d| {
                    d.update(|t| match field {
                        Field::Title => t.title = value,
                        Field::Body => t.body = value,
                        Field::Contact => t.contact = value,
                    });
                });
                cx.notify();
            }
            // A form field's Enter submits (Shift+Enter in the description
            // is a newline); Ctrl+Enter submits from any field.
            InputEvent::PressEnter { secondary, .. }
                if *secondary || !matches!(field, Field::Body) =>
            {
                self.submit(window, cx)
            }
            _ => {}
        }
    }

    pub fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        AppState::update_report(cx, |d| {
            d.update(|t| t.kind = kind);
        });
        cx.notify();
    }

    fn can_submit(&self, cx: &App) -> bool {
        let d = &AppState::get(cx).report;
        !d.text().title.trim().is_empty() && !d.submitting() && !d.reading()
    }

    /// The sections as they would be sent now: the attached crash first,
    /// then the ticked opt-in ones, each fitted to the room left.
    fn diagnostics(&self, cx: &App) -> Diagnostics {
        let state = AppState::get(cx);
        let text = state.report.text();
        let budget = rules::diagnostics_budget(&text.body, &text.contact);
        let crash = state
            .attached_crash
            .as_ref()
            .map(|c| rules::fit_text(&c.contents, rules::section_budget(budget)))
            .unwrap_or_default();
        let after_crash = if !crash.is_empty() && self.include_crash {
            rules::budget_after(budget, &crash)
        } else {
            budget
        };
        let slow_budget = rules::section_budget(after_crash);
        let slow_loads = if text.kind == Kind::Bug && slow_budget >= rules::MIN_DIAGNOSTIC_UNITS {
            use explorer_platform::load_diagnostics::report::{
                fit_slow_loads_for_report, select_reportable_slow_loads, MAX_REPORTED_SLOW_LOADS,
                REPORTABLE_SLOW_LOAD_MAX_AGE_MS,
            };
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as f64)
                .unwrap_or(0.0);
            let reportable = select_reportable_slow_loads(
                &self.slow_loads,
                now_ms,
                REPORTABLE_SLOW_LOAD_MAX_AGE_MS,
                MAX_REPORTED_SLOW_LOADS,
            );
            fit_slow_loads_for_report(&reportable, slow_budget)
        } else {
            explorer_platform::load_diagnostics::report::FittedSlowLoadReport {
                text: String::new(),
                included: 0,
            }
        };
        let after_slow = if !slow_loads.text.is_empty() && self.include_slow_loads {
            rules::budget_after(after_crash, &slow_loads.text)
        } else {
            after_crash
        };
        let candidates = if text.kind == Kind::Bug {
            vec![
                (DiagnosticKind::RecentErrors, self.recent_errors.clone()),
                (DiagnosticKind::RecentActions, self.recent_actions.clone()),
            ]
        } else {
            Vec::new()
        };
        let plan = rules::plan_opt_in(&candidates, &self.ticked, after_slow);
        Diagnostics {
            crash,
            slow_loads,
            plan,
        }
    }

    /// Submit: takes the draft, closes the dialog and sends it in the
    /// background (`submit()`).
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit(cx) {
            return;
        }
        let diagnostics = self.diagnostics(cx);
        let mut sections: Vec<(DiagnosticKind, String)> = Vec::new();
        let crash_offered = !diagnostics.crash.is_empty();
        if crash_offered && self.include_crash {
            sections.push((DiagnosticKind::CrashReport, diagnostics.crash.clone()));
        }
        if !diagnostics.slow_loads.text.is_empty() && self.include_slow_loads {
            sections.push((
                DiagnosticKind::SlowLoads,
                diagnostics.slow_loads.text.clone(),
            ));
        }
        sections.extend(
            diagnostics
                .plan
                .iter()
                .filter(|p| p.included)
                .map(|p| (p.section.kind, p.text.clone())),
        );
        let Some(submission) = cx.global_mut::<AppState>().report.begin_submission() else {
            return;
        };
        persist_draft(cx);
        let use_github_token =
            rules::route(self.token_state, submission.attachments.len()) == Route::GitHubToken;
        let client = crate::ui::mutations::session(window, cx).client;
        let scale = Some(f64::from(window.scale_factor()));
        cx.emit(DialogEvent::Close);
        send(
            submission,
            sections,
            crash_offered,
            use_github_token,
            client,
            scale,
            cx,
        );
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        if AppState::get(cx).report.submitting() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add images and videos".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            this.update(cx, |this, cx| this.add_files(paths, cx)).ok();
        })
        .detach();
    }

    /// Admits picked `paths`: their names, types and sizes first, then
    /// their bytes, read off the UI thread and checked again against the
    /// attachments as they are by then.
    pub fn add_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let picked: Vec<rules::PickedFile> = paths
            .iter()
            .map(|p| {
                let name = p
                    .file_name()
                    .map(crate::domain::wire::name_to_wire)
                    .map(|n| crate::domain::wire::display(&n))
                    .unwrap_or_default();
                rules::PickedFile {
                    media_type: rules::media_type_for(&name),
                    size: std::fs::metadata(p).map_or(0, |m| m.len() as usize),
                    name,
                }
            })
            .collect();
        let usage = AppState::get(cx).report.usage();
        if let Some(error) = rules::validate_files(&picked, usage) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        let Some(token) = cx.global_mut::<AppState>().report.begin_read() else {
            return;
        };
        self.error = None;
        let read = AppState::spawn_blocking(cx, move || {
            picked
                .into_iter()
                .zip(paths)
                .map(|(file, path)| {
                    // Bounded (L:1059): a file that grew since it was sized
                    // is read only to one byte past the cap, then refused.
                    use std::io::Read as _;
                    let failed = || {
                        "Could not read the selected attachments. Try selecting them again."
                            .to_string()
                    };
                    let mut bytes = Vec::new();
                    std::fs::File::open(&path)
                        .and_then(|f| {
                            f.take(rules::MAX_ATTACHMENT_BYTES as u64 + 1)
                                .read_to_end(&mut bytes)
                        })
                        .map_err(|_| failed())?;
                    Ok((file.name, file.media_type.unwrap_or_default(), bytes))
                })
                .collect::<Result<Vec<_>, String>>()
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = read.await;
            // The read belongs to the draft, which outlives this dialog: it
            // settles even if the dialog closed meanwhile (review of batch G).
            let error = cx.update(|cx| cx.global_mut::<AppState>().report.finish_read(token, read));
            this.update(cx, |this, cx| {
                this.error = error;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Attach from clipboard (`attachClipboardAttachment`): one screenshot
    /// or one copied video, read off the UI thread and admitted against the
    /// attachments as they are by then.
    pub fn attach_clipboard(&mut self, cx: &mut Context<Self>) {
        if AppState::get(cx).report.reading_clipboard() {
            return;
        }
        let Some(token) = cx.global_mut::<AppState>().report.begin_clipboard_read() else {
            return;
        };
        self.error = None;
        let read = (AppState::get(cx).report_clipboard.read)();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = read.await.map_err(|e| e.message).and_then(from_platform);
            // The read belongs to the draft: it settles even if the dialog
            // closed meanwhile.
            let error = cx.update(|cx| {
                cx.global_mut::<AppState>()
                    .report
                    .finish_clipboard_read(token, read)
            });
            this.update(cx, |this, cx| {
                this.error = error;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        AppState::update_report(cx, |d| d.remove_attachment(index));
        self.error = None;
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.key == "escape" {
            cx.stop_propagation();
            cx.emit(DialogEvent::Close);
        } else if k.key == "enter" && (k.modifiers.control || k.modifiers.platform) {
            cx.stop_propagation();
            self.submit(window, cx);
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Title,
    Body,
    Contact,
}

struct Diagnostics {
    crash: String,
    slow_loads: explorer_platform::load_diagnostics::report::FittedSlowLoadReport,
    plan: Vec<rules::Planned>,
}

/// One draft write at a time, and the newest text last: a write started
/// while another runs waits in `next`, replacing any older waiting one.
/// Writes in parallel landed in any order, and an older keystroke could
/// overwrite the clear a successful send wrote (review of batch G).
#[derive(Debug, Default)]
pub struct DraftWriter {
    busy: bool,
    next: Option<String>,
}

impl DraftWriter {
    pub fn idle(&self) -> bool {
        !self.busy && self.next.is_none()
    }
}

/// Writes the draft's text if it changed, off the UI thread.
pub fn persist_draft(cx: &mut App) {
    let Some(file) = AppState::get(cx).report_draft_file.clone() else {
        cx.global_mut::<AppState>().report.take_unsaved();
        return;
    };
    let Some(json) = cx.global_mut::<AppState>().report.take_unsaved() else {
        return;
    };
    let writer = &mut cx.global_mut::<AppState>().report_writer;
    if writer.busy {
        writer.next = Some(json);
        return;
    }
    writer.busy = true;
    write_draft(file, json, cx);
}

fn write_draft(file: std::path::PathBuf, json: String, cx: &mut App) {
    let target = file.clone();
    // A write that panicked must still free the writer, or every later
    // draft would wait behind it.
    let write = AppState::spawn_blocking(cx, move || {
        let _ = std::panic::catch_unwind(|| crate::model::user_report::write(&target, &json));
    });
    cx.spawn(async move |cx| {
        write.await;
        cx.update(|cx| {
            let writer = &mut cx.global_mut::<AppState>().report_writer;
            match writer.next.take() {
                Some(json) => write_draft(file, json, cx),
                None => writer.busy = false,
            }
        });
    })
    .detach();
}

/// The platform's attachment (base64) as the draft holds it.
fn from_platform(a: ReportAttachment) -> Result<(String, &'static str, Vec<u8>), String> {
    use base64::Engine as _;
    const UNREADABLE: &str =
        "Could not read the clipboard attachment. Try saving it and selecting the file.";
    let media_type = rules::known_media_type(&a.media_type).ok_or(UNREADABLE)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(a.data.as_bytes())
        .map_err(|_| UNREADABLE.to_string())?;
    Ok((a.name, media_type, bytes))
}

fn to_platform(a: &Attachment) -> ReportAttachment {
    use base64::Engine as _;
    ReportAttachment {
        name: a.name.clone(),
        media_type: a.media_type.to_string(),
        data: base64::engine::general_purpose::STANDARD.encode(&a.bytes),
    }
}

/// Sends `submission` and reports the outcome in window `client`. Runs at
/// app level: it settles even if the window closes first.
fn send(
    submission: Submission,
    sections: Vec<(DiagnosticKind, String)>,
    crash_settled: bool,
    use_github_token: bool,
    client: u64,
    scale: Option<f64>,
    cx: &mut App,
) {
    let pending = show_progress(client, "Submitting report\u{2026}", cx);
    let draft = &submission.draft;
    let request = ReportSubmission {
        title: draft.title.clone(),
        body: draft.body.clone(),
        kind: draft.kind.as_str().into(),
        contact: (!draft.contact.is_empty()).then(|| draft.contact.clone()),
        attachments: Some(submission.attachments.iter().map(to_platform).collect()),
        diagnostics: (!sections.is_empty()).then(|| {
            sections
                .iter()
                .map(|(kind, text)| ReportDiagnostic {
                    kind: kind.platform(),
                    text: text.clone(),
                })
                .collect()
        }),
        use_github_token: Some(use_github_token),
    };
    // Not counted as a file mutation: a report held by the relay is the
    // user's to wait for, not work the app must settle.
    let work = (AppState::get(cx).report_sender)(request, scale);
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| {
            // Retire the indicator before each outcome toast (#596).
            dismiss(client, pending, cx);
            match result {
                Ok(issue) => {
                    cx.global_mut::<AppState>()
                        .report
                        .finish_submission(&submission, true);
                    if crash_settled {
                        cx.global_mut::<AppState>().attached_crash = None;
                    }
                    let link = crate::domain::toast::ToastLink {
                        label: format!("Issue #{}", issue.number),
                        url: issue.url,
                    };
                    let message = "Report submitted".to_string();
                    let success = (ToastKind::Success, message, Some(link));
                    linked_toast(client, success, 6000, cx);
                }
                Err(error) => {
                    cx.global_mut::<AppState>()
                        .report
                        .finish_submission(&submission, false);
                    fail(&submission, &sections, error, client, cx);
                }
            }
            persist_draft(cx);
        });
    })
    .detach();
}

/// A failed submission: say why, and for a definite failure open GitHub's
/// form with the draft (`submit()`'s catch).
fn fail(
    submission: &Submission,
    sections: &[(DiagnosticKind, String)],
    error: SubmitReportError,
    client: u64,
    cx: &mut App,
) {
    let toast =
        |message: String, cx: &mut App| toast_for(client, ToastKind::Error, message, 8000, cx);
    if error.kind == "submission_uncertain" {
        toast_for(client, ToastKind::Error, rules::UNCERTAIN.into(), 10000, cx);
        return;
    }
    let draft = &submission.draft;
    let url = rules::fallback_url(&rules::FallbackDraft {
        title: &draft.title,
        body: &draft.body,
        contact: &draft.contact,
        kind: draft.kind,
        diagnostics: sections,
    });
    if !submission.attachments.is_empty() {
        let mut message = rules::attachment_failure_message(error.kind, &error.message);
        if url.is_some() {
            message.push_str(" Opening GitHub; add the attachments there manually.");
        }
        toast(message, cx);
    } else {
        toast_for(
            client,
            ToastKind::Error,
            rules::fallback_notice(error.kind),
            6000,
            cx,
        );
        if url.is_none() {
            toast(rules::TOO_LONG.into(), cx);
            return;
        }
    }
    if let Some(url) = url {
        let opener = AppState::get(cx).url_opener.clone();
        if opener(&url, cx).is_err() {
            toast(rules::BROWSER_FAILED.into(), cx);
        }
    }
}

/// A toast in window `client` for `ms` milliseconds.
fn toast_for(client: u64, kind: ToastKind, message: String, ms: u64, cx: &mut App) {
    linked_toast(client, (kind, message, None), ms, cx);
}

/// [`toast_for`] with a trailing link.
fn linked_toast(
    client: u64,
    (kind, message, link): (ToastKind, String, Option<crate::domain::toast::ToastLink>),
    ms: u64,
    cx: &mut App,
) {
    if let Some(ws) = AppState::get(cx).workspaces.get(&client).cloned() {
        ws.update(cx, |ws, cx| {
            let wait = std::time::Duration::from_millis(ms);
            ws.show_linked_toast(kind, message, link, wait, cx);
        })
        .ok();
    }
}

fn show_progress(client: u64, message: &str, cx: &mut App) -> Option<u64> {
    let ws = AppState::get(cx).workspaces.get(&client).cloned()?;
    ws.update(cx, |ws, cx| ws.show_progress(message.into(), cx))
        .ok()
}

fn dismiss(client: u64, id: Option<u64>, cx: &mut App) {
    let (Some(id), Some(ws)) = (id, AppState::get(cx).workspaces.get(&client).cloned()) else {
        return;
    };
    ws.update(cx, |ws, cx| ws.dismiss_toast(id, cx)).ok();
}

/// `label { font-size: 13px }`: primary text on the page's 1.5 line.
fn label(
    text: impl Into<SharedString>,
    tk: &Tokens,
) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    let text: SharedString = text.into();
    // Its own box: the body scrolls it under its edges (layout checks).
    div()
        .id(SharedString::from(format!("report-label:{text}")))
        .test_support()
        .text_size(tk.text_px(LABEL))
        .line_height(tk.px(LABEL * LINE))
        .text_color(tk.c(|t| t.text_primary))
        .child(text.clone().test_text(text))
}

/// `.attachment-hint` / `.hint`: 12px secondary on the 1.5 line.
fn hint(text: impl Into<SharedString>, tk: &Tokens) -> Div {
    let text: SharedString = text.into();
    div()
        .text_size(tk.text_px(12.))
        .line_height(tk.px(12. * LINE))
        .text_color(tk.c(|t| t.text_secondary))
        .child(text.clone().test_text(text))
}

fn checkbox(id: impl Into<ElementId>, on: bool, text: &str, tk: &Tokens) -> Stateful<Div> {
    let text = SharedString::from(text.to_string());
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(tk.px(8.))
        .cursor_pointer()
        .child(
            div()
                .size(tk.px(14.))
                .rounded(tk.px(3.))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                .when(on, |d| d.bg(tk.c(|t| t.accent))),
        )
        .child(
            div()
                .text_size(tk.text_px(13.))
                .child(text.clone().test_text(text)),
        )
}

impl ReportView {
    #[allow(clippy::too_many_arguments)]
    fn section(
        &self,
        kind: DiagnosticKind,
        id: &'static str,
        toggle: AnyElement,
        hint_text: String,
        preview: String,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.shown.contains(&kind);
        div()
            .id(id)
            .test_support()
            .flex()
            .flex_col()
            .gap(tk.px(6.))
            .child(toggle)
            .child(hint(hint_text, tk))
            .child(
                div()
                    .id(SharedString::from(format!("{id}-show")))
                    .test_support()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.accent))
                    .cursor_pointer()
                    .child("Show what will be sent".test_text("Show what will be sent"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.shown.iter().position(|k| *k == kind) {
                            this.shown.remove(i);
                        } else {
                            this.shown.push(kind);
                        }
                        cx.notify();
                    })),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .p(tk.px(8.))
                        .rounded(tk.px(6.))
                        .bg(tk.c(|t| t.control_fill.over(t.background)))
                        .font_family(crate::ui::theme::mono_font(cx))
                        .text_size(tk.text_px(11.))
                        .child(preview.clone().test_text(preview)),
                )
            })
            .into_any_element()
    }
}

impl Render for ReportView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_thumbs(window, cx);
        let tk = Tokens::get(cx);
        let state = AppState::get(cx);
        let draft = state.report.text().clone();
        let attachments: Vec<(String, bool, Option<Arc<RenderImage>>)> = state
            .report
            .attachments()
            .iter()
            .map(|a| {
                let thumb = (!a.is_video())
                    .then(|| match self.thumbs.get(&attachment_key(a)) {
                        Some(ThumbState::Ready(img)) => Some(img.clone()),
                        _ => None,
                    })
                    .flatten();
                (a.name.clone(), a.is_video(), thumb)
            })
            .collect();
        let submitting = state.report.submitting();
        let reading = state.report.reading();
        let reading_clipboard = state.report.reading_clipboard();
        let clipboard_attached = state.report.clipboard_attached();
        let crash = state.attached_crash.clone();
        let can_submit = self.can_submit(cx);
        let diagnostics = self.diagnostics(cx);
        let viewport = window.viewport_size();
        // The card fits small and zoomed windows: 16px margins, and only
        // the body scrolls, so the header and actions stay in view (#1892).
        // `100vw / --app-zoom - 32px` is `100vw - 32px * zoom` in window px.
        let margin = f32::from(tk.px(32.));
        let width = (f32::from(viewport.width) - margin).min(f32::from(tk.px(WIDTH)));
        let max_h = f32::from(viewport.height) - margin;

        let kind_button = |kind: Kind, text: &'static str, cx: &mut Context<Self>| {
            let on = draft.kind == kind;
            // `.kind-toggle button`: `padding: 6px 16px`, the button's own
            // 13.33px type, `calc(var(--radius-md) - 2px)`.
            div()
                .id(SharedString::from(format!("report-kind-{}", kind.as_str())))
                .test_support()
                .px(tk.px(16.))
                .py(tk.px(6.))
                .rounded(tk.px(10.))
                .cursor_pointer()
                .text_size(tk.text_px(13.333))
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .line_height(tk.px(13.333 * 1.21))
                .text_color(tk.c(|t| t.text_primary))
                .when(on, |d| {
                    d.bg(tk.c(|t| t.accent))
                        .text_color(tk.c(|t| t.text_on_accent))
                })
                .child(text.test_text(if on {
                    format!("{text} (selected)")
                } else {
                    text.to_string()
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.set_kind(kind, cx)))
        };

        // Built with and without the gutter: the scroller lays out the
        // one its overflow calls for (`overflow-y: auto`).
        let build_body = |gutter: bool, cx: &mut Context<Self>| {
            let mut body = div()
                .id("report-body")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .gap(tk.px(GAP))
                .when(gutter, |d| d.pr(tk.px(tk.t.scrollbar().gutter)))
                .child(
                    // `.kind-toggle`: `--background-card-secondary`, `--radius-md`,
                    // 2px padding, no gap.
                    div()
                        .flex()
                        .self_start()
                        .p(tk.px(2.))
                        .rounded(tk.px(12.))
                        .bg(tk.c(|t| t.card_secondary.over(t.background)))
                        .child(kind_button(Kind::Bug, "Bug", cx))
                        .child(kind_button(Kind::Feature, "Feature", cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(tk.px(6.))
                        .child(label("Title", &tk))
                        .child(
                            TextField::new("report-title", FieldClass::Report, &self.title)
                                .w_full(),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(tk.px(6.))
                        .child(label("Description (optional)", &tk))
                        // `<textarea rows="8">`, at least 130px: 8 lines of the 1.5 line.
                        .child(
                            TextField::area(
                                "report-description",
                                FieldClass::Report,
                                &self.body,
                                8,
                            )
                            .resizable(&self.body_resize)
                            .w_full(),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(tk.px(6.))
                        .child(label(
                            "How can we reach you? (GitHub handle, email \u{2014} optional)",
                            &tk,
                        ))
                        .child(
                            TextField::new("report-contact", FieldClass::Report, &self.contact)
                                .w_full(),
                        ),
                );

            // Images and videos.
            let mut media = div()
                .id("report-attachments")
                .test_support()
                .flex()
                .flex_col()
                .gap(tk.px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        // Its label gives way to the actions (`flex-shrink`) and
                        // wraps: about 155px of the 430px card.
                        .child(label("Images and videos (optional)", &tk).w(relative(0.36)))
                        .child(
                            // `.attachment-actions { flex-wrap: wrap;
                            // justify-content: flex-end }`: too narrow for both
                            // buttons side by side, so they stack at the right.
                            div()
                                .flex()
                                .flex_col()
                                .items_end()
                                .gap(tk.px(8.))
                                .when(!clipboard_attached, |d| {
                                    let enabled =
                                        !submitting && !reading_clipboard && self.clipboard_available;
                                    let text = if reading_clipboard {
                                        "Reading clipboard\u{2026}"
                                    } else {
                                        "Attach from clipboard"
                                    };
                                    d.child(
                                        dialog_button(
                                            "report-attach-clipboard",
                                            ModalKind::Secondary,
                                            ButtonSize::Compact,
                                            &tk,
                                        )
                                        .test_support()
                                        .child(text.test_text(text))
                                        .unavailable(!enabled, 0.5)
                                        .when(!self.clipboard_available, |b| {
                                            b.gtk_tooltip("No image or copied file in clipboard",)
                                        })
                                        .when(enabled, |b| {
                                            b.on_click(
                                                cx.listener(|this, _, _, cx| this.attach_clipboard(cx)),
                                            )
                                        }),
                                    )
                                })
                                .child(
                                    dialog_button(
                                        "report-add-files",
                                        ModalKind::Secondary,
                                        ButtonSize::Compact,
                                        &tk,
                                    )
                                    .test_support()
                                    // A `<label class="btn compact">`: the
                                    // page's 1.5 line, not a button's, in its
                                    // 1px borders and 6px padding, zoomed
                                    // unrounded as WebKit's (PIX-2(h)), and
                                    // the body's tracking (PIX-4(j)).
                                    .h(px(2. + (12. + 12. * LINE) * tk.scale))
                                    .letter_spacing(tk.body_tracking())
                                    .child("Add images and videos".test_text("Add images and videos"))
                                    .when(!submitting, |b| {
                                        b.on_click(cx.listener(|this, _, _, cx| this.pick_files(cx)))
                                    }),
                                ),
                        ),
                )
                .child(hint("PNG, JPEG, GIF, MP4, WebM, or MOV. Up to 3 attachments, 2 MiB each and 3 MiB total. Use short clips or lower-quality recordings. Failed attachments can be retried until this window closes.", &tk));
            if let Some(error) = &self.error {
                media = media.child(
                    div()
                        .id("report-attachment-error")
                        .test_support()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.critical))
                        .child(error.clone().test_text(error.clone())),
                );
            }
            for (i, (name, video, thumb)) in attachments.iter().enumerate() {
                media = media.child(
                    div()
                        .id(("report-attachment", i))
                        .flex()
                        .items_center()
                        .gap(tk.px(8.))
                        .child(
                            div()
                                .size(tk.px(32.))
                                .flex_none()
                                .overflow_hidden()
                                .rounded(tk.px(4.))
                                .bg(tk.c(|t| t.control_fill.over(t.background)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(tk.text_px(10.))
                                .when(*video, |d| d.child("\u{25B6} Video"))
                                .when_some(thumb.clone(), |d, image| {
                                    d.child(
                                        img(ImageSource::Render(image))
                                            .size_full()
                                            .aspect_ratio(1.0)
                                            .rounded(tk.px(4.))
                                            .object_fit(ObjectFit::Cover)
                                            .id(("report-attachment-thumb", i))
                                            .test_support(),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(tk.text_px(12.))
                                .child(name.clone().test_text(name.clone())),
                        )
                        .child(
                            div()
                                .id(("report-remove", i))
                                .test_support()
                                .px(tk.px(6.))
                                .cursor_pointer()
                                .child("\u{00D7}".test_text(format!("Remove {name}")))
                                .when(!submitting, |d| {
                                    d.on_click(
                                        cx.listener(move |this, _, _, cx| this.remove(i, cx)),
                                    )
                                }),
                        ),
                );
            }
            body = body.child(media);

            // The crash the notice handed over.
            if let Some(crash) = &crash {
                if diagnostics.crash.is_empty() {
                    body = body.child(hint("The crash report does not fit alongside this description. Shorten the description to include it; it stays saved for your next report otherwise.", &tk));
                } else {
                    let toggle = checkbox(
                        "report-include-crash",
                        self.include_crash,
                        "Include the crash report",
                        &tk,
                    )
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.include_crash = !this.include_crash;
                        cx.notify();
                    }))
                    .into_any_element();
                    let about = if crash.unclean {
                        format!("Saved on this computer when Tauri Explorer did not exit cleanly ({}): when it happened, the app version and your system details.", crash.file_name)
                    } else {
                        format!("Saved on this computer when Tauri Explorer crashed ({}): the error, where in the code it happened, the app version and your system details. It can contain folder paths, which will be public in the issue.", crash.file_name)
                    };
                    let preview = diagnostics.crash.clone();
                    body = body.child(self.section(
                        DiagnosticKind::CrashReport,
                        "report-section-crash",
                        toggle,
                        about,
                        preview,
                        &tk,
                        cx,
                    ));
                }
            }
            if !diagnostics.slow_loads.text.is_empty() {
                let count = diagnostics.slow_loads.included;
                let toggle_label = if count == 1 {
                    "Include 1 recent slow folder load".to_string()
                } else {
                    format!("Include {count} recent slow folder loads")
                };
                let toggle = checkbox(
                    "report-include-slow-loads",
                    self.include_slow_loads,
                    &toggle_label,
                    &tk,
                )
                .test_support()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.include_slow_loads = !this.include_slow_loads;
                    cx.notify();
                }))
                .into_any_element();
                let about = "Recorded on this computer in the last 24 hours when a folder took more than 5 seconds to load: which step was slow, timings, entry counts and filesystem type. They include full folder paths (the slow folder, folders loading alongside or ahead of it, and mount points), which will be public in the issue. File names are not included.".to_string();
                body = body.child(self.section(
                    DiagnosticKind::SlowLoads,
                    "report-section-slow-loads",
                    toggle,
                    about,
                    diagnostics.slow_loads.text.clone(),
                    &tk,
                    cx,
                ));
            }
            for planned in diagnostics.plan.iter().filter(|p| p.offered) {
                let kind = planned.section.kind;
                let on = self.ticked.contains(&kind);
                let toggle = checkbox(
                    SharedString::from(format!("report-include-{}", slug(kind))),
                    on,
                    planned.section.toggle,
                    &tk,
                )
                .test_support()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(i) = this.ticked.iter().position(|k| *k == kind) {
                        this.ticked.remove(i);
                    } else {
                        this.ticked.push(kind);
                    }
                    cx.notify();
                }))
                .into_any_element();
                let id: &'static str = match kind {
                    DiagnosticKind::RecentErrors => "report-section-recent-errors",
                    _ => "report-section-recent-actions",
                };
                body = body.child(self.section(
                    kind,
                    id,
                    toggle,
                    planned.section.hint.to_string(),
                    planned.text.clone(),
                    &tk,
                    cx,
                ));
            }
            let includes = (!diagnostics.crash.is_empty() && self.include_crash)
                || (!diagnostics.slow_loads.text.is_empty() && self.include_slow_loads)
                || diagnostics.plan.iter().any(|p| p.included);
            let route_notice = rules::route_notice(self.token_state, attachments.len());
            let disclosure = format!(
                "Submitting creates a public GitHub issue. {route_notice} Your description, optional contact details, app and OS version, and any images and videos will be public. Attachments are uploaded to public hosting. Local logs are not attached automatically{}.",
                if includes { "; the diagnostics you included above are" } else { "" }
            );
            body = body.child(
                div()
                    .pb(tk.px(4.))
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(disclosure.clone().test_text(disclosure)),
            );
            body
        };
        let body = crate::ui::scrollbar::auto_gutter(
            &self.scroll,
            build_body(false, cx),
            build_body(true, cx),
        );

        let submit_label = if submitting {
            "Submitting\u{2026}"
        } else if reading {
            "Reading attachments\u{2026}"
        } else {
            "Submit"
        };
        let cancel_label = if submitting { "Close" } else { "Cancel" };
        let footer = div()
            .id("report-footer")
            .test_support()
            .flex_none()
            .flex()
            // `footer { flex-wrap: wrap; justify-content: flex-end }`,
            // `.hint { margin-right: auto }`: in a narrow card Submit wraps
            // under Cancel (PIX-3(m)).
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(tk.px(8.))
            .child(
                hint("Ctrl+Enter to submit", &tk)
                    .id("report-hint")
                    .test_support()
                    .mr_auto(),
            )
            .child(
                dialog_button(
                    "report-cancel",
                    ModalKind::Secondary,
                    ButtonSize::Regular,
                    &tk,
                )
                .test_support()
                .child(cancel_label.test_text(cancel_label))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close))),
            )
            .child(
                dialog_button(
                    "report-submit",
                    ModalKind::Primary,
                    ButtonSize::Regular,
                    &tk,
                )
                .test_support()
                .unavailable_over(!can_submit, 0.5, crate::ui::modal::dialog_pane(&tk.t))
                .child(submit_label.test_text(if can_submit {
                    submit_label.to_string()
                } else {
                    format!("{submit_label} (disabled)")
                }))
                .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
            );

        backdrop("report-backdrop", cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            crate::ui::motion::reveal(
                div()
                    .id("report-dialog")
                    .test_support()
                    .track_focus(&self.focus)
                    .key_context("ReportDialog")
                    .capture_key_down(cx.listener(Self::key))
                    .w(px(width))
                    .max_h(px(max_h))
                    .flex()
                    .flex_col()
                    .gap(tk.px(GAP))
                    .p(tk.px(PAD))
                    .overflow_hidden()
                    // `.modal-card.user-report-dialog`.
                    .map(|d| crate::ui::modal::paint(d, crate::ui::modal::Card::Modal, &tk))
                    // A release on the card is not a click on the backdrop.
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("report-header")
                            .test_support()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(tk.text_px(18.))
                                    .line_height(tk.px(18. * LINE))
                                    // The UA's `h2` weight (TEXT-O4).
                                    .font_weight(FontWeight::BOLD)
                                    .child("Report Issue".test_text("Report Issue")),
                            )
                            .child(
                                div()
                                    .id("report-close")
                                    .test_support()
                                    .cursor_pointer()
                                    // `.close`: 22px type on a button's `normal`
                                    // line. No padding: the page's `* { padding:
                                    // 0 }` (`+page.svelte:346-350`) beats the
                                    // UA's `1px 6px`, so the glyph ends at the
                                    // card's padding edge (PX6-N4).
                                    .text_size(tk.text_px(22.))
                                    .line_height(tk.px(22. * 1.21))
                                    .text_color(tk.c(|t| t.text_primary))
                                    .child("\u{00D7}".test_text("\u{00D7}"))
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)),
                                    ),
                            ),
                    )
                    .child(
                        // Only the body scrolls, under its own scrollbar.
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(body)
                            .child(crate::ui::scrollbar::vertical(
                                "report-vbar",
                                &self.scroll,
                                &tk,
                            )),
                    )
                    .child(footer),
                "report-reveal",
                tk.px(1.),
                crate::ui::motion::MODAL_CARD_IN,
            ),
        )
    }
}

fn slug(kind: DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::CrashReport => "crash",
        DiagnosticKind::SlowLoads => "slow-loads",
        DiagnosticKind::RecentErrors => "recent-errors",
        DiagnosticKind::RecentActions => "recent-actions",
    }
}
