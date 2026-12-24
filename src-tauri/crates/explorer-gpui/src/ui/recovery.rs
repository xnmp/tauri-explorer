//! File recovery (`FileRecoveryDialog.svelte`, "File Recovery" in the
//! palette, and the status bar's "N to recover" notice): operations the
//! recovery runtime could not finish, such as a replacement interrupted by a
//! crash, listed for Inspect, Restore, Discard or Forget. The records and
//! every effect are the platform runtime's (`model::mutations`); the view
//! state is `model::recovery`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::model::mutations::{RecoveryChoice, RecoveryItem};
use crate::model::recovery::{confirmation, format_bytes, StorageSummary};
use crate::ui::app_state::AppState;
use crate::ui::button;
use crate::ui::modal::{dialog_pane, Card, DialogFrame};
use crate::ui::settings::DialogEvent;
use crate::ui::theme::Tokens;

/// `.recovery-dialog { width: min(620px, calc(100vw - 32px)) }` on the
/// `.modal-card` (`FileRecoveryDialog.svelte`).
const WIDTH: f32 = 620.;

/// Subscribes to the runtime's records for the life of the app: the
/// current list now, every change later. The notice and the dialog read it.
pub fn start(cx: &mut App) {
    use futures::StreamExt as _;
    let owner = explorer_platform::lifetime::Owner::default();
    let (tx, mut updates) = futures::channel::mpsc::unbounded();
    let first = AppState::get(cx)
        .mutations
        .recovery_subscribe(owner.clone(), move |snapshot| {
            tx.unbounded_send(snapshot.clone()).is_ok()
        });
    let first = crate::ui::mutations::tracked(first, cx);
    cx.global_mut::<AppState>().recovery_owner = Some(owner);
    cx.spawn(async move |cx| {
        let result = first.await;
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            match result {
                Ok(snapshot) => state.recovery.apply(snapshot),
                Err(error) => state.recovery.error = Some(error),
            }
        });
        while let Some(snapshot) = updates.next().await {
            cx.update(|cx| cx.global_mut::<AppState>().recovery.apply(snapshot));
        }
    })
    .detach();
}

/// Inspects `id`.
pub fn inspect(id: String, cx: &mut App) {
    if !cx.global_mut::<AppState>().recovery.begin(&id) {
        return;
    }
    let work = AppState::get(cx).mutations.recovery_inspect(id.clone());
    let work = crate::ui::mutations::tracked(work, cx);
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| cx.global_mut::<AppState>().recovery.inspected(&id, result));
    })
    .detach();
}

/// Restores, discards or forgets `item` at the generation shown.
pub fn resolve(item: &RecoveryItem, choice: RecoveryChoice, cx: &mut App) {
    if !cx.global_mut::<AppState>().recovery.begin(&item.id) {
        return;
    }
    let work =
        AppState::get(cx)
            .mutations
            .recovery_resolve(item.id.clone(), item.generation, choice);
    let work = crate::ui::mutations::tracked(work, cx);
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| {
            cx.global_mut::<AppState>().recovery.resolved(result);
            AppState::trash_changed(cx);
        });
    })
    .detach();
}

/// Lists again ("Refresh"), or runs a retention pass first ("Reclaim space").
fn refresh(reclaim: bool, cx: &mut App) {
    if !cx.global_mut::<AppState>().recovery.begin("") {
        return;
    }
    let mutations = AppState::get(cx).mutations.clone();
    let work = if reclaim {
        futures::future::Either::Left(mutations.recovery_retire_eligible())
    } else {
        futures::future::Either::Right(mutations.recovery_list())
    };
    let work = crate::ui::mutations::tracked(work, cx);
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| cx.global_mut::<AppState>().recovery.resolved(result));
    })
    .detach();
}

pub struct RecoveryView {
    focus: FocusHandle,
    _observe: Subscription,
}

impl EventEmitter<DialogEvent> for RecoveryView {}

impl Focusable for RecoveryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RecoveryView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            focus,
            _observe: cx.observe_global::<AppState>(|_, cx| cx.notify()),
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            cx.emit(DialogEvent::Close);
        }
    }

    fn button(
        id: impl Into<ElementId>,
        label: &str,
        danger: bool,
        enabled: bool,
        focus: FocusHandle,
        tk: &Tokens,
        on_click: impl Fn(&mut App) + 'static,
    ) -> AnyElement {
        let label = label.to_string();
        let kind = if danger {
            button::Kind::Danger
        } else {
            button::Kind::Secondary
        };
        button::sized_frame_enabled(
            id,
            button::Family::Modal,
            kind,
            button::Size::Compact,
            enabled,
            dialog_pane(&tk.t),
            tk,
        )
        .test_support()
        .when(enabled, |d| {
            d.on_click(move |_, window, cx| {
                // Keep focus inside the modal when an accepted action disables or
                // removes its trigger (`FileRecoveryDialog.svelte::runItemAction`).
                focus.focus(window, cx);
                on_click(cx);
            })
        })
        .child(label.clone().test_text(label))
        .into_any_element()
    }

    /// `.storage`: what the retained files use of their budget.
    fn render_storage(storage: StorageSummary, tk: &Tokens) -> AnyElement {
        let line = |s: String, size: f32, color: Hsla| {
            div()
                .text_size(tk.text_px(size))
                .text_color(color)
                .child(s.clone().test_text(s))
        };
        let (fill, note) = if storage.at_capacity {
            (tk.c(|t| t.critical), tk.c(|t| t.critical))
        } else {
            (tk.c(|t| t.accent), tk.c(|t| t.text_secondary))
        };
        div()
            .id("recovery-storage")
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .px(tk.px(12.))
            .py(tk.px(8.))
            .rounded(tk.radius(4.))
            .border_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(tk.px(12.))
                    .child(
                        line("Retained files".into(), 14., tk.c(|t| t.text_primary))
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(line(storage.usage, 12., tk.c(|t| t.text_secondary))),
            )
            .child(
                div()
                    .id("recovery-storage-meter")
                    .aria_label(format!(
                        "{}% of the retained file budget is in use",
                        storage.percent.round()
                    ))
                    .test_support()
                    .w_full()
                    .h(tk.px(6.))
                    .rounded(tk.radius(3.))
                    .overflow_hidden()
                    .bg(tk.c(|t| t.hover))
                    .child(
                        div()
                            .id("recovery-storage-fill")
                            .test_support()
                            .h_full()
                            .w(relative(storage.percent / 100.))
                            .bg(fill),
                    ),
            )
            .children(storage.notes.into_iter().map(|n| line(n, 12., note)))
            .into_any_element()
    }

    fn render_item(&self, ix: usize, item: &RecoveryItem, tk: &Tokens, cx: &App) -> AnyElement {
        let state = &AppState::get(cx).recovery;
        let idle = state.busy.is_none();
        let text = |s: String, size: f32, color: Hsla| {
            div()
                .text_size(tk.text_px(size))
                .text_color(color)
                .child(s.clone().test_text(s))
        };
        let mut body = div()
            .id(("recovery-item", ix))
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(6.))
            .p(tk.px(12.))
            .rounded(tk.radius(6.))
            .border_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(tk.px(8.))
                    .child(text(
                        item.original_path.clone(),
                        13.,
                        tk.c(|t| t.text_primary),
                    ))
                    .child(text(
                        item.status.to_string(),
                        11.,
                        tk.c(|t| t.text_secondary),
                    )),
            )
            .child(text(item.message.clone(), 12., tk.c(|t| t.text_secondary)))
            .children(item.retained_path.is_some().then(|| {
                let size = format_bytes(item.retained_bytes);
                text(format!("Retained: {size}"), 12., tk.c(|t| t.text_secondary))
            }));
        if let Some(folders) = state.inspection(item) {
            body = body
                .child(text(
                    format!("Original: {}", item.original_path),
                    12.,
                    tk.c(|t| t.text_secondary),
                ))
                .children(
                    folders
                        .into_iter()
                        .map(|f| text(f, 12., tk.c(|t| t.text_secondary))),
                );
        } else if let Some(error) = state.inspection_error(item) {
            body = body.child(text(error.to_string(), 12., tk.c(|t| t.critical)));
        }
        if let Some(choice) = state.pending(item) {
            let c = confirmation(choice, item).expect("pending choices confirm");
            let confirm_item = item.clone();
            return body
                .child(text(c.title.into(), 13., tk.c(|t| t.text_primary)))
                .child(text(c.body, 12., tk.c(|t| t.text_secondary)))
                .child(
                    div()
                        .flex()
                        .gap(tk.px(8.))
                        .child(Self::button(
                            "recovery-cancel",
                            "Cancel",
                            false,
                            true,
                            self.focus.clone(),
                            tk,
                            |cx| cx.global_mut::<AppState>().recovery.cancel_request(),
                        ))
                        .child(Self::button(
                            "recovery-confirm",
                            c.confirm,
                            true,
                            idle,
                            self.focus.clone(),
                            tk,
                            move |cx| resolve(&confirm_item, choice, cx),
                        )),
                )
                .into_any_element();
        }
        let inspecting = state.busy.as_deref() == Some(item.id.as_str());
        let id = item.id.clone();
        let mut actions = div().flex().gap(tk.px(8.)).child(Self::button(
            ("recovery-inspect", ix),
            if inspecting {
                "Inspecting…"
            } else {
                "Inspect"
            },
            false,
            idle,
            self.focus.clone(),
            tk,
            move |cx| inspect(id.clone(), cx),
        ));
        for (choice, label, name, danger) in [
            (
                RecoveryChoice::Restore,
                "Restore",
                "recovery-restore",
                false,
            ),
            (
                RecoveryChoice::Discard,
                "Discard…",
                "recovery-discard",
                true,
            ),
            (RecoveryChoice::Release, "Forget…", "recovery-release", true),
        ] {
            if !item.actions.contains(&choice) {
                continue;
            }
            let item = item.clone();
            actions = actions.child(Self::button(
                (name, ix),
                label,
                danger,
                idle,
                self.focus.clone(),
                tk,
                move |cx| {
                    if choice == RecoveryChoice::Restore {
                        resolve(&item, choice, cx);
                    } else {
                        cx.global_mut::<AppState>().recovery.request(&item, choice);
                    }
                },
            ));
        }
        body.child(actions).into_any_element()
    }
}

impl Render for RecoveryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let state = &AppState::get(cx).recovery;
        let idle = state.busy.is_none();
        let items: Vec<RecoveryItem> = state.items().to_vec();
        let status = if !state.is_loaded() && state.error.is_none() {
            Some("Loading recovery items…")
        } else if items.is_empty() && state.error.is_none() {
            Some("No file recovery actions are pending.")
        } else {
            None
        };
        let error = state.error.clone();
        let storage = state.storage().map(|s| Self::render_storage(s, &tk));
        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(ix, item)| self.render_item(ix, item, &tk, cx))
            .collect();
        DialogFrame::new("file-recovery", WIDTH)
            .card(Card::Modal)
            .title("File recovery")
            .subtitle("Review file operations that need your attention.")
            .focus(self.focus.clone())
            .body_children(error.map(|e| {
                div()
                    .id("recovery-error-panel")
                    .test_support()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.critical))
                            .child(e.clone().test_text(e)),
                    )
                    .child(Self::button(
                        "recovery-retry",
                        "Retry",
                        false,
                        idle,
                        self.focus.clone(),
                        &tk,
                        |cx| refresh(false, cx),
                    ))
            }))
            .body_children(storage)
            .body(
                div()
                    .flex()
                    .gap(tk.px(8.))
                    .child(Self::button(
                        "recovery-reclaim",
                        "Reclaim space",
                        false,
                        idle,
                        self.focus.clone(),
                        &tk,
                        |cx| refresh(true, cx),
                    ))
                    .child(Self::button(
                        "recovery-refresh",
                        "Refresh",
                        false,
                        idle,
                        self.focus.clone(),
                        &tk,
                        |cx| refresh(false, cx),
                    )),
            )
            .body_children(status.map(|s| {
                div()
                    .text_size(tk.text_px(13.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(s.test_text(s))
            }))
            .body_children(rows)
            .build_with(
                window,
                cx,
                |_, cx| cx.emit(DialogEvent::Close),
                |c, cx| c.on_key_down(cx.listener(Self::key)),
            )
    }
}
