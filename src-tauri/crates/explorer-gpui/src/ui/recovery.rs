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
use crate::model::recovery::confirmation;
use crate::ui::app_state::AppState;
use crate::ui::settings::{backdrop, card, DialogEvent};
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
    scroll: ScrollHandle,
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
            scroll: ScrollHandle::new(),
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
        div()
            .id(id)
            .test_support()
            .px(tk.px(10.))
            .py(tk.px(4.))
            .rounded(tk.px(4.))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .text_size(tk.text_px(12.))
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(if danger {
                tk.c(|t| t.critical)
            } else {
                tk.c(|t| t.text_primary)
            })
            .when(!enabled, |d| d.opacity(0.5))
            .when(enabled, |d| {
                d.cursor_pointer().on_click(move |_, window, cx| {
                    // Keep focus inside the modal when an accepted action disables or
                    // removes its trigger (`FileRecoveryDialog.svelte::runItemAction`).
                    focus.focus(window, cx);
                    on_click(cx);
                })
            })
            .child(label.clone().test_text(label))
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
            .rounded(tk.px(6.))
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
            .child(text(item.message.clone(), 12., tk.c(|t| t.text_secondary)));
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(ix, item)| self.render_item(ix, item, &tk, cx))
            .collect();
        backdrop("recovery-backdrop", cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            crate::ui::motion::reveal(
                card("file-recovery", WIDTH, crate::ui::modal::Card::Modal, &tk)
                    .test_support()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key))
                    .child(
                        div()
                            .id("file-recovery-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .px(tk.px(24.))
                            .py(tk.px(20.))
                            .flex()
                            .flex_col()
                            .gap(tk.px(12.))
                            .child(
                                div()
                                    .text_size(tk.text_px(16.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(tk.c(|t| t.text_primary))
                                    .child("File recovery".test_text("File recovery")),
                            )
                            .child(
                                div()
                                    .text_size(tk.text_px(12.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child("Review file operations that need your attention."),
                            )
                            .children(error.map(|e| {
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
                            .child(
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
                            .children(status.map(|s| {
                                div()
                                    .text_size(tk.text_px(13.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child(s.test_text(s))
                            }))
                            .children(rows),
                    ),
                "recovery-reveal",
                tk.px(1.),
                crate::ui::motion::MODAL_CARD_IN,
            ),
        )
    }
}
