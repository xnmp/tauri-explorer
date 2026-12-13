//! The "Suggest rename" and "Suggest destination" dialogs
//! (`AiRenameDialog.svelte`, `AiOrganizeDialog.svelte`): ask the default
//! text profile, list its suggestions, and rename or move the file through
//! the ordinary paths (one history entry, conflict prompts, toasts). A
//! failed choice stays visible in the dialog with Retry (#158).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::ai_suggest;
use crate::domain::wire;
use crate::model::ai::{OwnerCheck, TextRequest};
use crate::ui::app_state::AppState;
use crate::ui::pane::PaneView;
use crate::ui::settings::{backdrop, card, text_button, DialogEvent, RADIUS_SM};
use crate::ui::theme::Tokens;
use explorer_platform::ai::TextPrompt;
use explorer_platform::{ai_organize, ai_rename};

const WIDTH: f32 = 440.;

/// What the dialog suggests, for which file (a wire path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    Rename(String),
    Organize(String),
}

impl Purpose {
    fn path(&self) -> &str {
        match self {
            Purpose::Rename(p) | Purpose::Organize(p) => p,
        }
    }

    fn title(&self) -> &'static str {
        match self {
            Purpose::Rename(_) => "Suggest rename",
            Purpose::Organize(_) => "Suggest destination",
        }
    }

    fn feature(&self) -> &'static str {
        match self {
            Purpose::Rename(_) => "AI Rename",
            Purpose::Organize(_) => "AI Organize",
        }
    }

    fn loading(&self) -> &'static str {
        match self {
            Purpose::Rename(_) => "Generating suggestions…",
            Purpose::Organize(_) => "Ranking destinations…",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Loading,
    /// No usable model: the message and an Open Settings link.
    NeedsModel(String),
    Failed(String),
    Ready(Vec<String>),
    /// A choice is being applied.
    Applying,
}

/// What the dialog runs against.
pub struct Context {
    pub pane: WeakEntity<PaneView>,
    pub caller: String,
    pub owner: OwnerCheck,
    /// Destination candidates (Organize).
    pub candidates: Vec<String>,
    /// Suggestions per rename.
    pub count: u8,
}

pub struct SuggestView {
    purpose: Purpose,
    phase: Phase,
    /// The last failed choice ("Source not found"), kept with Retry.
    warning: Option<String>,
    ctx: Context,
    /// The request in flight; a newer one or the dialog closing drops it.
    request: Option<String>,
    generation: u64,
    focus: FocusHandle,
}

impl EventEmitter<DialogEvent> for SuggestView {}

impl Focusable for SuggestView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn next_request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("ai-suggest-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The first `HINT_READ_BYTES` of a text file, read without following
/// what the whole file would cost (#1884: cut, never refuse).
pub(crate) fn read_head(path: &str) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let file = std::fs::File::open(wire::native(path)).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut head = Vec::new();
    file.take(ai_suggest::HINT_READ_BYTES)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

impl SuggestView {
    pub fn new(
        purpose: Purpose,
        ctx: Context,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut view = Self {
            purpose,
            phase: Phase::Loading,
            warning: None,
            ctx,
            request: None,
            generation: 0,
            focus,
        };
        view.ask(cx);
        view
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    fn cancel_request(&mut self, cx: &App) {
        if let Some(id) = self.request.take() {
            AppState::get(cx).ai.cancel(&self.ctx.caller, &id);
        }
    }

    /// Asks the model (again).
    fn ask(&mut self, cx: &mut gpui_kit::Context<Self>) {
        self.cancel_request(cx);
        self.generation += 1;
        let generation = self.generation;
        self.phase = Phase::Loading;
        let purpose = self.purpose.clone();
        if let Purpose::Organize(_) = &purpose {
            if self.ctx.candidates.is_empty() {
                self.phase = Phase::Failed(
                    "No candidate folders here — open a directory with subfolders or add bookmarks."
                        .into(),
                );
                cx.notify();
                return;
            }
        }
        let path = purpose.path().to_string();
        let name = wire::display(crate::domain::paths::basename(&path));
        let service = AppState::get(cx).ai.clone();
        let owner = self.ctx.owner.clone();
        let caller = self.ctx.caller.clone();
        let candidates = self.ctx.candidates.clone();
        let count = self.ctx.count;
        let request_id = next_request_id();
        self.request = Some(request_id.clone());
        let hint_wanted = ai_suggest::can_send_hint(&name, false);
        let head_path = path.clone();
        let head = AppState::spawn_blocking(cx, move || {
            hint_wanted.then(|| read_head(&head_path)).flatten()
        });
        cx.spawn(async move |this, cx| {
            let described = service.describe(owner.clone()).await;
            let available = match described {
                Ok(d) if d.available => Ok(d.revision),
                Ok(d) => Err(Phase::NeedsModel(match d.error {
                    Some(e) => format!(
                        "{} ({})",
                        ai_suggest::needs_model(purpose.feature()),
                        e.message
                    ),
                    None => ai_suggest::needs_model(purpose.feature()),
                })),
                Err(e) => Err(Phase::Failed(e.message)),
            };
            let outcome = match available {
                Err(phase) => phase,
                Ok(revision) => {
                    let hint = head.await.as_deref().and_then(ai_suggest::content_hint);
                    let TextPrompt {
                        instructions,
                        input,
                    } = match &purpose {
                        Purpose::Rename(_) => ai_rename::text_prompt(&name, hint.as_deref(), count),
                        Purpose::Organize(_) => ai_organize::text_prompt(
                            &name,
                            hint.as_deref(),
                            &candidates,
                            ai_suggest::DESTINATIONS as u8,
                        ),
                    };
                    let reply = service
                        .generate(
                            caller,
                            owner,
                            TextRequest {
                                request_id,
                                instructions,
                                input,
                                max_output_tokens: ai_suggest::MAX_OUTPUT_TOKENS,
                                expected_revision: Some(revision),
                            },
                        )
                        .await;
                    match reply {
                        Err(e) => Phase::Failed(e.message),
                        Ok(text) => {
                            let list = match &purpose {
                                Purpose::Rename(_) => {
                                    explorer_platform::ai_rename::clean_suggestions(
                                        &text,
                                        &name,
                                        count.clamp(1, 5) as usize,
                                    )
                                }
                                Purpose::Organize(_) => {
                                    explorer_platform::ai_organize::clean_destinations(
                                        &text,
                                        &candidates,
                                        ai_suggest::DESTINATIONS,
                                    )
                                }
                            };
                            if list.is_empty() {
                                Phase::Failed("No suggestions were returned. Try again.".into())
                            } else {
                                Phase::Ready(list)
                            }
                        }
                    }
                }
            };
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.request = None;
                    this.phase = outcome;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn close(&mut self, cx: &mut gpui_kit::Context<Self>) {
        self.cancel_request(cx);
        self.generation += 1;
        cx.emit(DialogEvent::Close);
    }

    /// Applies suggestion `ix`: renames the file, or moves it there.
    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut gpui_kit::Context<Self>) {
        let Phase::Ready(list) = &self.phase else {
            return;
        };
        let Some(choice) = list.get(ix).cloned() else {
            return;
        };
        let Some(pane) = self.ctx.pane.upgrade() else {
            return self.close(cx);
        };
        let ready = self.phase.clone();
        self.phase = Phase::Applying;
        self.warning = None;
        cx.notify();
        let path = self.purpose.path().to_string();
        match &self.purpose {
            Purpose::Rename(_) => {
                let original = wire::display(crate::domain::paths::basename(&path));
                let name = ai_suggest::sanitize_chosen(&choice, &original);
                let task = pane.update(cx, |p, cx| p.rename_path(path, name, window, cx));
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    this.update(cx, |this, cx| match result {
                        Ok(_) => cx.emit(DialogEvent::Close),
                        Err(e) => {
                            this.phase = ready;
                            this.warning = Some(format!("Rename failed: {e}"));
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
            Purpose::Organize(_) => {
                let task = crate::ui::mutations::run_transfer(
                    pane.downgrade(),
                    vec![wire::native(&path)],
                    crate::model::mutations::TransferMode::Move,
                    wire::native(&choice),
                    None,
                    window,
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    let outcome = task.await;
                    this.update(cx, |this, cx| {
                        let error = match &outcome {
                            Some(o) if o.errors.is_empty() && !o.created.is_empty() => None,
                            Some(o) if o.cancelled => Some("The move was cancelled".to_string()),
                            Some(o) => Some(
                                o.errors
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| "Nothing was moved".into()),
                            ),
                            None => Some("The move did not run".into()),
                        };
                        match error {
                            None => cx.emit(DialogEvent::Close),
                            Some(e) => {
                                this.phase = ready;
                                this.warning = Some(e);
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut gpui_kit::Context<Self>) {
        if e.keystroke.key == "escape" {
            self.close(cx);
            cx.stop_propagation();
        }
    }
}

impl Render for SuggestView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let text = |id: &'static str, s: String, size: f32, color: Hsla| {
            div()
                .id(id)
                .test_support()
                .text_size(tk.text_px(size))
                .text_color(color)
                .child(s.clone().test_text(s))
        };
        let name = wire::display(crate::domain::paths::basename(self.purpose.path()));
        let applying = self.phase == Phase::Applying;
        let body: Vec<AnyElement> = match &self.phase {
            Phase::Loading => vec![text(
                "ai-suggest-status",
                self.purpose.loading().into(),
                13.,
                tk.c(|t| t.text_secondary),
            )
            .into_any_element()],
            Phase::Applying => vec![],
            Phase::NeedsModel(message) => vec![
                text(
                    "ai-suggest-warning",
                    message.clone(),
                    13.,
                    tk.c(|t| t.text_primary),
                )
                .into_any_element(),
                text_button("ai-suggest-open-settings", "Open Settings", &tk)
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_request(cx);
                        cx.emit(DialogEvent::OpenSettings);
                    }))
                    .into_any_element(),
            ],
            Phase::Failed(message) => vec![
                text(
                    "ai-suggest-error",
                    message.clone(),
                    13.,
                    tk.c(|t| t.text_primary),
                )
                .into_any_element(),
                text_button("ai-suggest-retry", "Retry", &tk)
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| this.ask(cx)))
                    .into_any_element(),
            ],
            Phase::Ready(list) => list
                .iter()
                .enumerate()
                .map(|(ix, s)| {
                    let hover = tk.c(|t| t.hover.over(t.background));
                    let shown = match &self.purpose {
                        Purpose::Rename(_) => s.clone(),
                        Purpose::Organize(_) => wire::display(s),
                    };
                    div()
                        .id(("ai-suggestion", ix))
                        .test_support()
                        .w_full()
                        .px(tk.px(12.))
                        .py(tk.px(10.))
                        .rounded(tk.px(RADIUS_SM))
                        .bg(tk.c(|t| t.control_fill.over(t.background)))
                        .border_1()
                        .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                        .text_size(tk.text_px(13.))
                        // A <button>: letter-spacing: normal (UA stylesheet).
                        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                        .text_color(tk.c(|t| t.text_primary))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |st| st.bg(hover))
                        .on_click(cx.listener(move |this, _, w, cx| this.choose(ix, w, cx)))
                        .child(shown.clone().test_text(shown))
                        .into_any_element()
                })
                .collect(),
        };
        let warning = self.warning.clone().map(|w| {
            div()
                .id("ai-suggest-warning-row")
                .test_support()
                .flex()
                .items_center()
                .justify_between()
                .gap(tk.px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(tk.text_px(13.))
                        .text_color(tk.c(|t| t.text_primary))
                        .child(w.clone().test_text(w)),
                )
                .child(
                    text_button("ai-suggest-warning-retry", "Retry", &tk)
                        .test_support()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.warning = None;
                            this.ask(cx);
                        })),
                )
        });
        backdrop("ai-suggest-backdrop", cx, |this: &mut Self, cx| {
            this.close(cx)
        })
        .child(crate::ui::motion::reveal(
            card("ai-suggest", WIDTH, crate::ui::modal::Card::Panel, &tk)
                .test_support()
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key))
                .on_action(|_: &crate::ui::actions::Run, _, _| {})
                .child(
                    div()
                        .id("ai-suggest-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(tk.px(24.))
                        .py(tk.px(20.))
                        .flex()
                        .flex_col()
                        .gap(tk.px(8.))
                        .child(
                            div()
                                .id("ai-suggest-title")
                                .test_support()
                                .text_size(tk.text_px(16.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(tk.c(|t| t.text_primary))
                                .child(self.purpose.title().test_text(self.purpose.title())),
                        )
                        .child(text(
                            "ai-suggest-file",
                            name,
                            13.,
                            tk.c(|t| t.text_secondary),
                        ))
                        .children(warning)
                        .child(
                            div()
                                .id("ai-suggestions")
                                .test_support()
                                .flex()
                                .flex_col()
                                .gap(tk.px(4.))
                                .when(applying, |d| d.opacity(0.6))
                                .children(body),
                        )
                        .child(
                            div().flex().justify_end().child(
                                text_button("ai-suggest-cancel", "Cancel", &tk)
                                    .test_support()
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                            ),
                        ),
                ),
            "ai-suggest-reveal",
            tk.px(1.),
            crate::ui::motion::MODAL_CARD_QUICK,
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hint_read_stops_at_its_budget_instead_of_refusing_a_large_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.txt");
        std::fs::write(&path, "x".repeat(1 << 20)).unwrap();
        let head = super::read_head(&crate::domain::wire::to_wire(&path)).unwrap();
        assert_eq!(
            head.len() as u64,
            crate::domain::ai_suggest::HINT_READ_BYTES
        );
        assert!(super::read_head(&crate::domain::wire::to_wire(dir.path())).is_none());
    }
}
