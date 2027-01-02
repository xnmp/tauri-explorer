//! The filter bar's AI filter (#1506, `state/ai-filter.svelte.ts`):
//! Alt+Enter sends the box's text and the folder's listing to the default
//! text profile and shows only the entries the model names. Every outcome
//! that is not a non-empty result raises a toast (#1522), and the request
//! belongs to this window: its caller is the window's, its owner check turns
//! true when the window closes, and closing cancels it.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use crate::domain::ai_filter::{self, Outcome, Target};
use crate::domain::toast::ToastKind;
use crate::model::ai::{self, TextRequest, WindowOwner};
use crate::ui::app_state::AppState;
use crate::ui::spinner;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;

/// The filter bar's `.ai-chip` (`FilterBar.svelte:80-84,172-198`), shown
/// in place of the search icon while the AI filter is not idle: "AI" on an
/// accent pill, after a spinner while the request runs and before the
/// match count once it is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Chip {
    Loading,
    Applied(usize),
    Error,
}

impl Chip {
    pub(super) fn of(state: &ai_filter::State) -> Option<Self> {
        match state {
            ai_filter::State::Idle => None,
            ai_filter::State::Loading(_) => Some(Chip::Loading),
            ai_filter::State::Applied { names, .. } => Some(Chip::Applied(names.len())),
            ai_filter::State::Error { .. } => Some(Chip::Error),
        }
    }

    /// 20px tall, 0 7px, `--radius-pill`, `--accent` under
    /// `--text-on-accent` 11px semibold at 0.02em, its parts 4px apart; the
    /// count is set off by a 4px inset and a 40% `currentColor` rule.
    pub(super) fn render(self, title: String, tk: &Tokens) -> AnyElement {
        let on_accent = tk.t.text_on_accent;
        let label = "AI";
        div()
            .id("filter-ai-chip")
            .gtk_tooltip(title)
            .test_support()
            .flex_none()
            .flex()
            .items_center()
            .gap(tk.px(4.))
            .h(tk.px(20.))
            .px(tk.px(7.))
            .rounded_full()
            .bg(tk.c(|t| t.accent))
            .text_color(hsla(on_accent))
            .text_size(tk.text_px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .letter_spacing(tk.tracking(0.02, 11.))
            .when(self == Chip::Loading, |d| {
                d.child(spinner::spinner(
                    "filter-ai-spinner",
                    spinner::Size::AiChip,
                    tk,
                ))
            })
            .child(label.test_text(label))
            .when_some(
                match self {
                    Chip::Applied(n) => Some(n.to_string()),
                    _ => None,
                },
                |d, count| {
                    d.child(
                        div()
                            .id("filter-ai-count")
                            .test_support()
                            .pl(tk.px(4.))
                            .border_l_1()
                            .border_color(hsla(on_accent.mix_transparent(40.)))
                            .child(count.clone().test_text(count)),
                    )
                },
            )
            .into_any_element()
    }
}

/// What shows under the filter box.
pub(super) enum FilterNote {
    Status(String),
    /// What keys do: a label and its shortcut each.
    Keys(Vec<(&'static str, &'static str)>),
}

/// Shows the filter's results alone (#2684).
const RESULTS_KEY: &str = if cfg!(target_os = "macos") {
    "Cmd+Enter"
} else {
    "Ctrl+Enter"
};

/// One window's AI identity: its caller name and lifetime.
pub(crate) struct WindowAi {
    pub client: u64,
    pub owner: WindowOwner,
    _closed: gpui_kit::Subscription,
}

impl WindowAi {
    /// Ties the window's AI requests to its life: when the window closes
    /// (or the view is released) the owner check turns true and every
    /// request the window started is cancelled. Entity release alone is not
    /// enough: anything still holding the view would keep it alive.
    pub fn new(client: u64, window: &gpui_kit::Window, cx: &mut Context<WorkspaceView>) -> Self {
        let owner = WindowOwner::default();
        cx.global_mut::<AppState>()
            .ai_owners
            .insert(client, owner.clone());
        let end = {
            let owner = owner.clone();
            move |cx: &mut App| {
                cx.global_mut::<AppState>().ai_owners.remove(&client);
                if !owner.is_closed() {
                    owner.close();
                    let service = AppState::get(cx).ai.clone();
                    service.cancel_caller(&ai::window_caller(client));
                    service.cancel_caller(&ai::agent_caller(client));
                }
            }
        };
        let window_id = window.window_handle().window_id();
        let on_close = end.clone();
        let closed = cx.on_window_closed(move |cx, closed| {
            if closed == window_id {
                on_close(cx);
            }
        });
        cx.on_release(move |_, cx| end(cx)).detach();
        Self {
            client,
            owner,
            _closed: closed,
        }
    }

    pub fn caller(&self) -> String {
        ai::window_caller(self.client)
    }
}

fn next_request_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("ai-filter-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The request's clock, in the user's time zone.
fn now() -> ai_filter::Now {
    let now = chrono::Local::now();
    ai_filter::Now {
        local: now.format("%Y-%m-%d %H:%M").to_string(),
        offset_secs: now.offset().local_minus_utc(),
        weekday: now.format("%A").to_string(),
    }
}

impl WorkspaceView {
    /// Asks whether the default text profile is usable, for the box's hint.
    pub(super) fn refresh_ai_availability(&mut self, cx: &mut Context<Self>) {
        let service = AppState::get(cx).ai.clone();
        let described = service.describe(self.ai.owner.check());
        cx.spawn(async move |this, cx| {
            let available = described.await.is_ok_and(|d| d.available);
            this.update(cx, |this, cx| {
                if this.ai_available != available {
                    this.ai_available = available;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// What shows under the input (`FilterBar.svelte`): the AI status while
    /// the box is focused or the filter is not settled (an applied one hides
    /// when focus leaves), else what the keys do in a focused box.
    pub(super) fn filter_note(&self, focused: bool, cx: &App) -> Option<FilterNote> {
        let pane = &self.active_pane().read(cx).state;
        let ai = pane.ai_filter();
        if let Some(text) = ai.status() {
            return (focused || !matches!(ai, ai_filter::State::Applied { .. }))
                .then_some(FilterNote::Status(text));
        }
        let results = match pane.shows_results() {
            true => Some(("Back to folder", "Esc")),
            false => (pane.can_show_results()).then_some(("Only results", RESULTS_KEY)),
        };
        let keys: Vec<_> = (results.into_iter())
            .chain(self.ai_available.then_some(ai_filter::HINT))
            .collect();
        (focused && !keys.is_empty()).then_some(FilterNote::Keys(keys))
    }

    /// Ends the active pane's AI filter, cancelling a request in flight.
    pub(super) fn clear_ai_filter(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.filter_owner() else {
            return;
        };
        let pending = pane.update(cx, |p, cx| {
            let id = p.state.clear_ai_filter();
            cx.notify();
            id
        });
        if let Some(id) = pending {
            AppState::get(cx).ai.cancel(&self.ai.caller(), &id);
        }
    }

    /// F5 read the folder again: a settled AI filter asks about it anew.
    pub(super) fn rerun_ai_filter(&mut self, cx: &mut Context<Self>) {
        let settled = |s: &ai_filter::State| {
            use ai_filter::State::{Applied, Error};
            matches!(s, Applied { .. } | Error { .. })
        };
        if settled(self.active_pane().read(cx).state.ai_filter()) {
            self.run_ai_filter(cx);
        }
    }

    /// Alt+Enter in the filter box.
    pub(super) fn run_ai_filter(&mut self, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.filter else {
            return;
        };
        let query = ai_filter::normalize_query(&input.read(cx).value());
        if query.is_empty() {
            self.show_toast(ToastKind::Info, ai_filter::EMPTY_QUERY.into(), cx);
            return;
        }
        self.clear_ai_filter(cx);
        let pane = self.active_pane();
        let request_id = next_request_id();
        let path = pane.read(cx).state.path().to_string();
        pane.update(cx, |p, cx| {
            p.state.begin_ai_filter(Target {
                request_id: request_id.clone(),
                query: query.clone(),
                path: path.clone(),
            });
            cx.notify();
        });
        cx.notify();
        let service = AppState::get(cx).ai.clone();
        let caller = self.ai.caller();
        let owner = self.ai.owner.check();
        let weak_pane = pane.downgrade();
        cx.spawn(async move |this, cx| {
            let settle = |outcome: Outcome, cx: &mut gpui_kit::AsyncApp| {
                let id = request_id.clone();
                let state = weak_pane
                    .update(cx, |p, cx| {
                        let state = p.state.settle_ai_filter(&id, outcome);
                        cx.notify();
                        state
                    })
                    .ok()
                    .flatten();
                let Some(state) = state else {
                    return;
                };
                this.update(cx, |this, cx| {
                    if let Some((message, error)) = ai_filter::notice(&state) {
                        let kind = if error {
                            ToastKind::Error
                        } else {
                            ToastKind::Info
                        };
                        this.show_toast(kind, message, cx);
                    }
                    cx.notify();
                })
                .ok();
            };
            let described = match service.describe(owner.clone()).await {
                Ok(d) => d,
                Err(e) => {
                    settle(Outcome::Failed(format!("AI filter failed: {e}")), cx);
                    return;
                }
            };
            this.update(cx, |this, cx| {
                if this.ai_available != described.available {
                    this.ai_available = described.available;
                    cx.notify();
                }
            })
            .ok();
            if !described.available {
                let reason = described.error.as_ref().map(|e| e.message.as_str());
                settle(Outcome::Failed(ai_filter::unavailable(reason)), cx);
                return;
            }
            // The listing as the pane shows it now, if the request is
            // still the live one.
            let entries = weak_pane
                .update(cx, |p, _| match p.state.ai_filter() {
                    ai_filter::State::Loading(t)
                        if t.request_id == request_id && p.state.path() == path =>
                    {
                        Some(p.state.ai_filter_entries())
                    }
                    _ => None,
                })
                .ok()
                .flatten();
            let Some(entries) = entries else {
                return;
            };
            let prompt = ai_filter::build_prompt(&query, &path, &entries, &now());
            let reply = service
                .generate(
                    caller,
                    owner,
                    TextRequest {
                        request_id: request_id.clone(),
                        instructions: prompt.instructions.clone(),
                        input: prompt.input.clone(),
                        max_output_tokens: ai_filter::MAX_OUTPUT_TOKENS,
                        expected_revision: Some(described.revision),
                    },
                )
                .await;
            let outcome = match reply {
                Ok(text) => match ai_filter::parse_response(&text, &prompt.sent) {
                    Ok(m) => Outcome::Matched {
                        names: m.names,
                        sent: prompt.sent.len(),
                        total: prompt.total,
                        truncated: prompt.truncated,
                    },
                    Err(message) => Outcome::Failed(message),
                },
                Err(e) => Outcome::Failed(format!("AI filter failed: {e}")),
            };
            settle(outcome, cx);
        })
        .detach();
    }
}
