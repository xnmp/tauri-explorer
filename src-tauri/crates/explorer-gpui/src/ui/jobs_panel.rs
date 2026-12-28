//! The two job surfaces: the progress panel (`ProgressDialog.svelte`) with
//! the file operations and the window's background jobs, and the Background
//! Jobs dialog (Ctrl+J, `JobsPanel.svelte`). Both draw `model::jobs` rows;
//! their buttons run `ui::jobs`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::model::image_jobs::Control;
use crate::model::jobs::{JobRef, Row, RowIcon};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::button;
use crate::ui::icons;
use crate::ui::jobs;
use crate::ui::modal::{Card, DialogFrame};
use crate::ui::settings::DialogEvent;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;
use crate::ui::workspace::WorkspaceView;

/// What a row's button asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum JobAction {
    Cancel(JobRef),
    Retry(u64),
    Dismiss(JobRef),
    Reveal(String),
}

/// Runs `action` in `window`.
fn run(action: JobAction, client: u64, window: &mut Window, cx: &mut App) {
    match action {
        JobAction::Cancel(JobRef::Job(id)) => jobs::cancel(id, cx),
        JobAction::Cancel(JobRef::Package(key)) => jobs::control(client, key, Control::Cancel, cx),
        JobAction::Retry(id) => jobs::retry(id, window, cx),
        JobAction::Dismiss(job) => jobs::dismiss(client, job, cx),
        JobAction::Reveal(path) => {
            let workspace = AppState::get(cx).workspace(client);
            if let Some(ws) = workspace {
                ws.update(cx, |ws, cx| ws.reveal_job_output(path, window, cx))
                    .ok();
            }
        }
    }
}

/// An 11px line; `one_line` keeps it to one line, ellipsized.
fn small(
    id: impl Into<ElementId>,
    text: String,
    color: Hsla,
    one_line: bool,
    tk: &Tokens,
) -> impl IntoElement {
    div()
        .id(id)
        .min_w_0()
        .overflow_hidden()
        .when(one_line, |d| d.whitespace_nowrap().text_ellipsis())
        .text_size(tk.text_px(11.))
        .text_color(color)
        .child(text.clone().test_text(text))
        .test_support()
}

/// A transfer's failed items: each name over its reason.
fn failed_items(ix: usize, failed: &[(String, String)], tk: &Tokens) -> impl IntoElement {
    let (name, reason) = (tk.c(|t| t.text_primary), tk.c(|t| t.text_tertiary));
    div()
        .id(("job-row-failed", ix))
        .test_support()
        .mt(tk.px(6.))
        .flex()
        .flex_col()
        .gap(tk.px(6.))
        .children(failed.iter().enumerate().map(|(n, (item, error))| {
            let id = |part: &str| SharedString::from(format!("job-row-failed-{part}-{ix}-{n}"));
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(small(id("name"), item.clone(), name, true, tk))
                .when(!error.is_empty(), |d| {
                    d.child(small(id("reason"), error.clone(), reason, false, tk))
                })
        }))
}

fn action_button(
    id: impl Into<ElementId>,
    label: &'static str,
    enabled: bool,
    tk: &Tokens,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    button::sized_frame_enabled(
        id,
        button::Family::Modal,
        button::Kind::Secondary,
        button::Size::Compact,
        enabled,
        tk.t.background,
        tk,
    )
    .test_support()
    .when(enabled, |b| b.on_click(move |_, w, cx| on_click(w, cx)))
    .child(label.test_text(label))
}

/// A progress-panel row's `.action-btn` (`ProgressDialog.svelte`): 20px,
/// the small radius, a 12px `glyph` in `rest` that turns `hovered` over
/// `fill`; at half opacity while disabled.
fn icon_button(
    id: (&'static str, usize),
    title: &'static str,
    glyph: &'static str,
    (rest, hovered, fill): (Rgba, Rgba, Rgba),
    enabled: bool,
    tk: &Tokens,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let group = SharedString::from(format!("{}-{}", id.0, id.1));
    let hovered = if enabled { hovered } else { rest };
    div()
        .id(id)
        .gtk_tooltip(title)
        .test_support()
        .group(group.clone())
        .relative()
        .flex_none()
        .size(tk.px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(tk.radius(8.))
        .when(!enabled, |b| b.opacity(0.5))
        .when(enabled, |b| {
            b.cursor_pointer()
                .hover(move |s| s.bg(hsla(fill)))
                .on_click(move |_, w, cx| on_click(w, cx))
        })
        .children(icons::hover_swap(
            group,
            icons::glyph(glyph, rest),
            icons::glyph(glyph, hovered),
            f32::from(tk.px(12.)),
        ))
        .into_any_element()
}

/// One job row. `ix` keys its element ids. The dialog's rows add the
/// output line and text buttons; the progress panel's
/// (`ProgressDialog.svelte`'s `.operation-item`) take icon buttons, a file
/// job's SVG status marks and a failed row's red tint.
fn row(ix: usize, r: &Row, dialog: bool, tk: &Tokens, client: u64) -> AnyElement {
    let secondary = tk.c(|t| t.text_secondary);
    let critical = tk.c(|t| t.status_text.critical);
    let file = r.verb.is_some();
    // The panel's `.progress-text` and `.status-text` are tertiary.
    let quiet = if dialog {
        secondary
    } else {
        tk.c(|t| t.text_tertiary)
    };
    let mark = |name, color| {
        icons::artwork_image(icons::glyph(name, color), f32::from(tk.px(14.))).into_any_element()
    };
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
        RowIcon::Complete if file => (
            mark("operation-complete", tk.t.status_text.success),
            secondary,
        ),
        RowIcon::Failed if file => (
            mark("operation-error", tk.t.status_text.critical),
            secondary,
        ),
        // The panel's image rows keep `.operation-icon`'s tertiary: no
        // status class there.
        _ if !dialog => (
            match r.icon {
                RowIcon::Complete => "✓",
                RowIcon::Failed => "!",
                _ => "○",
            }
            .into_any_element(),
            quiet,
        ),
        RowIcon::Complete => ("✓".into_any_element(), tk.c(|t| t.success)),
        RowIcon::Failed => ("!".into_any_element(), critical),
        RowIcon::Waiting => ("○".into_any_element(), secondary),
        RowIcon::Settled => ("−".into_any_element(), secondary),
    };
    let status_color = match r.icon {
        RowIcon::Failed if r.error.is_none() => critical,
        // `.status-text.success`.
        RowIcon::Complete if file => tk.c(|t| t.status_text.success),
        _ => quiet,
    };
    let (tertiary, primary) = (tk.t.text_tertiary, tk.t.text_primary);
    let cross = (tertiary, primary, tk.t.hover);
    let buttons = {
        let mut b: Vec<AnyElement> = Vec::new();
        let button = |slot: &'static str,
                      label: &'static str,
                      glyph: &'static str,
                      colors: (Rgba, Rgba, Rgba),
                      enabled: bool,
                      action: JobAction| {
            let click = move |w: &mut Window, cx: &mut App| run(action.clone(), client, w, cx);
            if dialog {
                action_button((slot, ix), label, enabled, tk, click).into_any_element()
            } else {
                icon_button((slot, ix), label, glyph, colors, enabled, tk, click)
            }
        };
        if let (Some(path), true) = (&r.reveal, dialog) {
            b.push(button(
                "job-row-reveal",
                "Show image",
                "operation-complete",
                cross,
                true,
                JobAction::Reveal(path.clone()),
            ));
        }
        if let Some(enabled) = r.cancel {
            let label = if r.cancel_requested {
                "Cancel requested"
            } else {
                "Cancel"
            };
            // `.action-btn.cancel:hover`: a file job's red Cancel.
            let colors = if file {
                (
                    tertiary,
                    tk.t.status_text.critical,
                    Rgba::with_alpha(0xdc3545, 0.1),
                )
            } else {
                cross
            };
            b.push(button(
                "job-row-cancel",
                label,
                "operation-cross",
                colors,
                enabled,
                JobAction::Cancel(r.job.clone()),
            ));
        }
        if let (Some(enabled), JobRef::Job(id)) = (r.retry, &r.job) {
            let accent = tk.t.status_text.accent;
            b.push(button(
                "job-row-retry",
                "Retry",
                "operation-retry",
                (accent, accent, Rgba::with_alpha(0x0078d4, 0.1)),
                enabled,
                JobAction::Retry(*id),
            ));
        }
        if let (Some(enabled), false) = (r.dismiss, dialog) {
            b.push(button(
                "job-row-dismiss",
                "Dismiss",
                "operation-cross",
                cross,
                enabled,
                JobAction::Dismiss(r.job.clone()),
            ));
        }
        b
    };
    div()
        .id(("job-row", ix))
        .test_support()
        .w_full()
        .flex()
        .items_start()
        .gap(tk.px(if dialog { 8. } else { 12. }))
        .child(
            div()
                .id(("job-row-mark", ix))
                .test_support()
                .flex_none()
                // `.job-status` is 20px wide, `.operation-icon` 24px square.
                .w(tk.px(if dialog { 20. } else { 24. }))
                .when(!dialog, |d| d.h(tk.px(24.)).items_center())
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
                // The panel's lines stack on their own margins.
                .when(dialog, |d| d.gap(tk.px(2.)))
                .child(
                    // `.operation-name`: the verb, then the name at 13px.
                    div()
                        .when(!dialog, |d| d.mb(tk.px(4.)))
                        .flex()
                        .items_baseline()
                        .gap(tk.px(6.))
                        .when(!dialog, |d| {
                            d.text_size(tk.text_px(13.)).font_weight(FontWeight::MEDIUM)
                        })
                        .children(r.verb.map(|v| {
                            div()
                                .flex_none()
                                .font_weight(FontWeight::NORMAL)
                                .text_color(secondary)
                                .child(v.test_text(v))
                        }))
                        .child(
                            div()
                                .id(("job-row-label", ix))
                                .test_support()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(tk.c(|t| t.text_primary))
                                .child(r.label.clone().test_text(r.label.clone())),
                        ),
                )
                .when(!r.detail.is_empty(), |d| {
                    d.child(
                        div()
                            .id(("job-row-detail", ix))
                            .min_w_0()
                            .overflow_hidden()
                            .text_color(secondary)
                            // The panel's `.job-prompt`: 12px, two lines
                            // at most, 6px above the bar.
                            .when(dialog, |d| {
                                d.whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(tk.text_px(11.))
                            })
                            .when(!dialog, |d| {
                                d.text_size(tk.text_px(12.)).line_clamp(2).mb(tk.px(6.))
                            })
                            .child(r.detail.clone().test_text(r.detail.clone()))
                            .test_support(),
                    )
                })
                .children(r.progress.as_ref().map(|(percent, estimate)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(tk.px(if dialog { 2. } else { 4. }))
                        .child(
                            div()
                                .id(("job-row-progress", ix))
                                .test_support()
                                .h(tk.px(4.))
                                .w_full()
                                .rounded(tk.radius(2.))
                                // The panel's track is `--subtle-fill-tertiary`.
                                .bg(if dialog {
                                    tk.c(|t| t.divider.over(t.background))
                                } else {
                                    tk.c(|t| t.pressed.over(t.background))
                                })
                                .when_some(tk.bevel, |d, b| {
                                    bevel::sunken(d, &b, tk)
                                        .h(tk.px(16.))
                                        .p(tk.px(3.))
                                        .rounded(px(0.))
                                })
                                .child(
                                    div()
                                        .relative()
                                        .h_full()
                                        .w(relative(f32::from(*percent) / 100.))
                                        .map(|d| match &tk.bevel {
                                            Some(_) => d.child(bevel::blocks(tk)),
                                            None => d.rounded(tk.radius(2.)).bg(tk.c(|t| t.accent)),
                                        }),
                                ),
                        )
                        .child(small(
                            ("job-row-estimate", ix),
                            estimate.clone(),
                            quiet,
                            false,
                            tk,
                        ))
                        .children(r.progress_detail.as_ref().map(|(items, left)| {
                            div()
                                .id(("job-row-progress-detail", ix))
                                .test_support()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(tk.px(8.))
                                .text_size(tk.text_px(11.))
                                .text_color(quiet)
                                .child(items.clone().test_text(items.clone()))
                                .child(left.clone().test_text(left.clone()))
                        }))
                }))
                .when(!r.status.is_empty(), |d| {
                    d.child(small(
                        ("job-row-status", ix),
                        r.status.clone(),
                        status_color,
                        false,
                        tk,
                    ))
                })
                // The panel's `.error-text` keeps to one line.
                .children(
                    r.error
                        .clone()
                        .map(|e| small(("job-row-error", ix), e, critical, !dialog, tk)),
                )
                .when(!r.failed.is_empty(), |d| {
                    d.child(failed_items(ix, &r.failed, tk))
                })
                .children(
                    r.control_error
                        .clone()
                        .map(|e| small(("job-row-alert", ix), e, critical, false, tk)),
                )
                .children(
                    r.output
                        .clone()
                        .filter(|_| dialog)
                        .map(|o| small(("job-row-output", ix), o, secondary, false, tk)),
                )
                .children(
                    r.timing
                        .clone()
                        .map(|t| small(("job-row-timing", ix), t, quiet, false, tk)),
                ),
        )
        .when(!buttons.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .when(dialog, |d| d.gap(tk.px(4.)))
                    .children(buttons),
            )
        })
        .into_any_element()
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
        .rounded(tk.radius(crate::ui::modal::RADIUS_SM))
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
pub fn render(tk: &Tokens, client: u64, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let now = AppState::clock_ms(cx);
    let state = &AppState::get(cx).jobs;
    let files = state.file_rows(now);
    let background = state.background_rows(client, now);
    let title = match (background.is_empty(), files.is_empty()) {
        (true, true) => return None,
        (false, false) => "Background Operations",
        (false, true) => "Image generation",
        _ => "File Operations",
    };
    let has_background = !background.is_empty();
    // While a file operation runs the header stops every running one.
    let running: Vec<JobRef> = files
        .iter()
        .filter(|r| r.active)
        .map(|r| r.job.clone())
        .collect();
    // File operations first, then the background jobs.
    let rows: Vec<Row> = files.into_iter().chain(background).collect();
    let active = rows.iter().any(|r| r.active);
    // `handleClearAll` and `handleClose`: both drop the settled file jobs
    // and dismiss the settled background jobs.
    let clear = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        jobs::clear_completed(client, cx);
        cx.global_mut::<AppState>().jobs.dismiss();
    };
    // `.header-btn.close`: a 14px cross in 4px, while nothing runs.
    let close = (!active).then(|| {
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
            .rounded(tk.radius(crate::ui::modal::RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(fill))
            .on_click(clear)
            .children(icons::hover_swap(
                group,
                icons::glyph("operation-cross", rest),
                icons::glyph("operation-cross", hovered),
                f32::from(tk.px(14.)),
            ))
    });
    // `.header-btn.cancel-all` (`ProgressDialog.svelte:86-95`): while a
    // file operation runs, the header stops every running one ("Cancel
    // files" beside image jobs); otherwise it offers Clear.
    let action = if running.is_empty() {
        header_button("jobs-clear", "Clear", tk)
            .gtk_tooltip("Clear All")
            .test_support()
            .on_click(clear)
    } else {
        let label = if has_background {
            "Cancel files"
        } else {
            "Cancel All"
        };
        header_button("jobs-cancel-all", label, tk)
            .gtk_tooltip("Cancel All")
            .test_support()
            .text_color(tk.c(|t| t.status_text.critical))
            .on_click(move |_, w, cx| {
                for job in &running {
                    run(JobAction::Cancel(job.clone()), client, w, cx);
                }
            })
    };
    // One `.operation-item` each, 12px by 16px, a divider between, a failed one tinted. GPUI does not
    // clip to the card's corners, so the last row rounds to its inside.
    let (count, inner) = (rows.len(), tk.px(crate::ui::modal::RADIUS_LG - 1.));
    let scroll = window
        .use_keyed_state("jobs-panel-scroll", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let item = |ix: usize, r: &Row| {
        div()
            .px(tk.px(16.))
            .py(tk.px(12.))
            .when(ix + 1 < count, |d| {
                d.border_b_1().border_color(tk.c(|t| t.divider))
            })
            .when(ix + 1 == count, |d| d.rounded_b(inner))
            .when(r.icon == RowIcon::Failed, |d| {
                d.bg(hsla(Rgba::with_alpha(0xdc3545, 0.05)))
            })
            .child(row(ix, r, false, tk, client))
    };
    // `.operations-list { overflow-y: auto }`: its rows end at the bar's
    // gutter once they overflow.
    let list = div()
        .id("jobs-panel-list")
        .test_support()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .when(crate::ui::scrollbar::shows(&scroll, true), |d| {
            d.pr(tk.px(tk.scrollbar().gutter))
        })
        .children(rows.iter().enumerate().map(|(ix, r)| item(ix, r)));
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
                .child(list)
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

/// The Background Jobs dialog (Ctrl+J).
pub struct JobsView {
    client: u64,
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
        let client = crate::ui::mutations::session(window, cx).client;
        Self { client, focus }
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
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let client = self.client;
        let state = &AppState::get(cx).jobs;
        let rows = state.background_rows(client, AppState::clock_ms(cx));
        let monitoring = state.monitoring_error(client);
        let any_settled = rows.iter().any(|r| !r.active);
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
                        .rounded(tk.radius(8.))
                        .bg(tk.c(|t| t.control_fill.over(t.background)))
                        .text_size(tk.text_px(13.))
                        .child(row(ix, r, true, &tk, client))
                        .into_any_element()
                })
                .collect()
        };
        let mut frame = DialogFrame::new("background-jobs", 520.)
            .card(Card::Panel)
            .title("Background Jobs")
            .focus(self.focus.clone())
            .header_extra(action_button(
                "background-jobs-reload",
                "Reload job status",
                true,
                &tk,
                move |_, cx| jobs::refresh_packages(client, cx),
            ));
        if any_settled {
            frame = frame.header_extra(action_button(
                "background-jobs-clear",
                "Clear Completed",
                true,
                &tk,
                move |_, cx| jobs::clear_completed(client, cx),
            ));
        }
        frame
            .body_children(monitoring.map(|m| {
                small(
                    "background-jobs-monitoring",
                    m,
                    tk.c(|t| t.critical),
                    false,
                    &tk,
                )
            }))
            .body_children(body)
            .build_with(
                window,
                cx,
                |this, cx| this.close(cx),
                |c, cx| c.capture_key_down(cx.listener(Self::key)),
            )
    }
}
