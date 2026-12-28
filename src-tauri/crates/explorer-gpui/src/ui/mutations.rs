//! GPUI glue for `model::mutations`: each window's history session, the
//! in-flight count headless tests settle on, Undo/Redo, and the copy/move
//! runner with its conflict prompt.

use std::cell::Cell;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_platform::lifetime::Owner;
use futures::channel::{mpsc, oneshot};
use futures::StreamExt as _;
use gpui_kit::{App, Task, WeakEntity, Window};

use crate::domain::bookmark_drop::Source;
use crate::domain::wire;
use crate::model::jobs::{Failure, JobKind, Retry};
use crate::model::mutations::{
    self, Answer, ClientId, Control, Direction, HistoryReply, TransferMode, TransferOutcome,
};
use crate::ui::app_state::AppState;
use crate::ui::pane::{PaneEvent, PaneView, ToastKind};

/// One window's history client and the lifetime its sessions follow.
#[derive(Clone)]
pub struct Session {
    pub client: ClientId,
    pub owner: Owner,
}

/// The session of `window`, registered on first use.
pub fn session(window: &Window, cx: &mut App) -> Session {
    let client = window.window_handle().window_id().as_u64();
    let state = cx.global_mut::<AppState>();
    let mutations = state.mutations.clone();
    let owner = state
        .sessions
        .entry(client)
        .or_insert_with(|| {
            mutations.register(client);
            Owner::default()
        })
        .clone();
    Session { client, owner }
}

/// The window closed: its pending conflict prompts cancel and its history
/// goes. Work already running still settles (and refreshes listings).
pub fn retire(client: ClientId, cx: &mut App) {
    if !cx.has_global::<AppState>() {
        return;
    }
    crate::ui::modal::retire(client, cx);
    let state = cx.global_mut::<AppState>();
    state.jobs.close_window(client);
    if let Some(owner) = state.sessions.remove(&client) {
        owner.retire();
        state.mutations.retire(client);
    }
}

/// An entry drag in flight from one of this app's windows, as the other
/// windows may receive it: GPUI promotes a drag that leaves its window to an
/// OS file drag, so another window gets plain paths (the WebView's
/// `dragState.readCrossWindow()`).
#[derive(Clone, Debug)]
pub struct AppDrag {
    pub client: ClientId,
    pub paths: Vec<PathBuf>,
    pub folder: bool,
    pub source: crate::ui::pane::DragSource,
}

/// A row drag started in window `drag.client`.
pub fn drag_started(drag: &crate::ui::pane::EntryDrag, cx: &mut App) {
    cx.global_mut::<AppState>().app_drag = Some(AppDrag {
        client: drag.client,
        paths: drag.paths().to_vec(),
        folder: drag.folder,
        source: drag.source,
    });
}

/// A drop landed in this app: the drag is over.
pub fn drag_ended(cx: &mut App) {
    cx.global_mut::<AppState>().app_drag = None;
}

/// Cancels the drag in flight (Escape, or a dragged source that vanished):
/// no drop follows, and every pane's spring peeks close on their next frame
/// (`PaneView::begin_spring_frame`). Returns whether a drag was stopped.
pub fn cancel_drag(window: &mut Window, cx: &mut App) -> bool {
    let stopped = cx.stop_active_drag(window);
    if stopped {
        drag_ended(cx);
    }
    stopped
}

/// The pointer moved with no button held in one of this app's windows: no
/// drag of ours can still be in flight (an OS drag holds the button), so a
/// record left by a drag that ended outside the app goes.
pub fn pointer_released(cx: &mut App) {
    if AppState::get(cx).app_drag.is_some() {
        drag_ended(cx);
    }
}

/// Whether OS-dropped `paths` are this app's own drag: the same paths as the
/// drag in flight. Returns its origin window and ends the drag.
pub fn claim_app_drag(paths: &[PathBuf], cx: &mut App) -> Option<ClientId> {
    let client = AppState::get(cx).app_drag.as_ref()?.client;
    let same = app_drag(paths, cx).is_some();
    drag_ended(cx);
    same.then_some(client)
}

/// This app's drag in flight, when OS-dropped `paths` are its paths.
fn app_drag<'a>(paths: &[PathBuf], cx: &'a App) -> Option<&'a AppDrag> {
    AppState::get(cx).app_drag.as_ref().filter(|drag| {
        drag.paths.len() == paths.len() && drag.paths.iter().all(|p| paths.contains(p))
    })
}

/// What an OS drag of `paths` carries: this app's own drag from another
/// window keeps its kind (L:675's cross-window kind), so its folders pin;
/// anything else is files the drop copies.
pub fn os_drag_kind(paths: &[PathBuf], cx: &App) -> Source {
    match app_drag(paths, cx) {
        Some(drag) if drag.folder => Source::Folders,
        _ => Source::OsFiles,
    }
}

/// "Moved 2 items to alpha" for a transfer that created `created` items.
pub fn transfer_message(
    created: usize,
    mode: TransferMode,
    dest: &std::path::Path,
) -> Option<String> {
    if created == 0 {
        return None;
    }
    let verb = match mode {
        TransferMode::Copy => "Copied",
        TransferMode::Move => "Moved",
    };
    let dest_name = dest
        .file_name()
        .map_or_else(|| dest.display().to_string(), |n| n.display().to_string());
    Some(format!(
        "{verb} {created} item{} to {dest_name}",
        if created == 1 { "" } else { "s" }
    ))
}

/// Counts one unit of platform work in flight while it lives.
pub(crate) struct Counted(Rc<Cell<usize>>);

impl Counted {
    pub(crate) fn new(counter: &Rc<Cell<usize>>) -> Self {
        counter.set(counter.get() + 1);
        Self(counter.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

/// Whether every platform mutation and blocking job (a listing, a watch
/// registration: `AppState::spawn_blocking`) this process started has
/// finished or waits on the user or the test. Headless tests poll it: the
/// work runs on the platform runtime, off GPUI's test scheduler.
pub fn settled(cx: &App) -> bool {
    let state = AppState::get(cx);
    state.platform_work.get() == state.platform_prompts.get()
}

/// Awaits `work` (running on the platform runtime), counted as in flight
/// until the caller has handled its output.
pub fn tracked<F: Future>(work: F, cx: &App) -> impl Future<Output = F::Output> {
    let busy = Counted::new(&AppState::get(cx).platform_work);
    async move {
        let output = work.await;
        drop(busy);
        output
    }
}

/// [`tracked`], after the transfers ahead of it (`AppState::transfers`):
/// file mutations from this process run one at a time. It counts as in
/// flight only from its turn, since one queued behind a prompt waits on the
/// user too.
pub fn in_turn<F: Future>(work: F, cx: &App) -> impl Future<Output = F::Output> {
    let turn = AppState::get(cx).transfers.clone();
    let counter = AppState::get(cx).platform_work.clone();
    async move {
        let _turn = turn.lock().await;
        let _busy = Counted::new(&counter);
        work.await
    }
}

/// After an effect landed: every view showing one of `affected` re-reads it
/// (`af008e067`: Undo refreshes every pane, not only the one that asked).
pub fn publish(affected: Vec<String>, cx: &mut App) {
    if !affected.is_empty() {
        AppState::dirs_changed(cx, affected);
    }
}

/// Undo or Redo the window's newest file operation (`explorer-history.ts`):
/// "Undo: <label>" on success, the error otherwise, and every affected
/// listing refreshed.
pub fn run_history(direction: Direction, window: &mut Window, cx: &mut App) {
    let session = session(window, cx);
    let work = AppState::get(cx)
        .mutations
        .execute(session.client, direction);
    let work = tracked(work, cx);
    // App-level: the listings refresh even if this window closes meanwhile.
    cx.spawn(async move |cx| {
        let reply: HistoryReply = work.await;
        cx.update(|cx| {
            AppState::trash_changed(cx);
            AppState::request_prune(cx);
            publish(reply.affected, cx);
            let warnings = reply.warnings.join("\n");
            let client = session.client;
            if let Some(action) = &reply.action {
                if reply.error.is_none() {
                    let verb = match direction {
                        Direction::Undo => "Undo",
                        Direction::Redo => "Redo",
                    };
                    let done = format!("{verb}: {}", mutations::action_label(action));
                    let message = if warnings.is_empty() {
                        done
                    } else {
                        format!("{done}\n{warnings}")
                    };
                    toast(client, ToastKind::Info, message, cx);
                    if let (Direction::Undo, mutations::Action::Delete { paths, .. }) =
                        (direction, action)
                    {
                        if let Some(workspace) = AppState::get(cx).workspace(client) {
                            let _ = workspace.update(cx, |ws, cx| {
                                let pane = ws.active_pane();
                                pane.update(cx, |p, cx| p.select_restored(paths, cx))
                            });
                        }
                    }
                }
            }
            if let Some(error) = reply.error {
                if !warnings.is_empty() {
                    toast(client, ToastKind::Info, warnings, cx);
                }
                toast(client, ToastKind::Error, error, cx);
            }
        });
    })
    .detach();
}

/// Shows a toast in the window of history client `client`, whatever has
/// focus there (a conflict prompt would swallow a dispatched action).
pub fn toast(client: ClientId, kind: ToastKind, message: String, cx: &mut App) {
    let workspace = AppState::get(cx).workspace(client);
    if let Some(workspace) = workspace {
        workspace
            .update(cx, |ws, cx| ws.show_toast(kind, message, cx))
            .ok();
    }
}

/// Says why a drag out of the trash was refused.
pub fn trash_refused(why: &str, window: &Window, cx: &mut App) {
    let text = crate::domain::trash_label::platform_trash_text(why);
    toast(session(window, cx).client, ToastKind::Info, text, cx);
}

/// [`toast`], gone after `shown`.
pub fn toast_for(
    client: ClientId,
    kind: ToastKind,
    message: String,
    shown: Duration,
    cx: &mut App,
) {
    if let Some(workspace) = AppState::get(cx).workspace(client) {
        workspace
            .update(cx, |ws, cx| ws.show_toast_for(kind, message, shown, cx))
            .ok();
    }
}

/// What `outcome` leaves in the jobs panel, whose Retry runs the failed
/// items again as a new transfer.
pub fn transfer_failure(
    outcome: &TransferOutcome,
    sources: &[String],
    mode: TransferMode,
    pane: WeakEntity<PaneView>,
) -> Option<Failure> {
    let (text, items) = mutations::transfer_report(outcome, sources, mode)?;
    let groups = mutations::retries(outcome);
    let retry = (!groups.is_empty()).then(|| {
        let left = mutations::transfer_report(
            &TransferOutcome {
                failures: outcome
                    .failures
                    .iter()
                    .filter(|f| !f.retryable)
                    .cloned()
                    .collect(),
                ..Default::default()
            },
            &[],
            mode,
        );
        Retry {
            run: Rc::new(move |window, cx| {
                for (dest, sources) in &groups {
                    let sources = sources.iter().map(|s| wire::native(s)).collect();
                    let dest = wire::native(dest);
                    run_transfer(pane.clone(), sources, mode, dest, None, window, cx).detach();
                }
            }),
            left,
        }
    });
    Some(Failure { text, items, retry })
}

/// Copies or moves `sources` into `dest` through the platform's ordered
/// session (`files::copy_session`), asking what to do with each conflict
/// (`ui::dialogs::conflict_dialog`), and reports the outcome to `pane`
/// (`PaneView::finish_transfer`). One history entry covers the whole
/// transfer, so one Undo reverts it (#163).
///
/// Transfers run one at a time across all windows: each waits for the
/// previous one, so its conflicts describe the folder as the previous one
/// left it.
///
/// `origin` is the window a cross-window drag started in: the entry goes
/// into every window's history, so either window can undo it, and the
/// origin window shows the outcome too (`62370dd2b`).
#[allow(clippy::too_many_arguments)]
pub fn run_transfer(
    pane: WeakEntity<PaneView>,
    sources: Vec<PathBuf>,
    mode: TransferMode,
    dest: PathBuf,
    origin: Option<ClientId>,
    window: &mut Window,
    cx: &mut App,
) -> Task<Option<TransferOutcome>> {
    let turn = AppState::get(cx).transfers.clone();
    let session = session(window, cx);
    let mutations = AppState::get(cx).mutations.clone();
    let prompts = AppState::get(cx).platform_prompts.clone();
    let work_count = AppState::get(cx).platform_work.clone();
    let wire_sources: Vec<String> = sources.iter().map(|p| wire::to_wire(p)).collect();
    let wire_dest = wire::to_wire(&dest);
    let app = cx.to_async();
    let control = Arc::new(Control::new(session.owner.clone()));
    let label = match wire_sources.as_slice() {
        [one] => wire::display(crate::domain::paths::basename(one)),
        many => format!("{} items", many.len()),
    };
    let kind = match mode {
        TransferMode::Copy => JobKind::Copy,
        TransferMode::Move => JobKind::Move,
    };
    let cancel = crate::ui::jobs::session_canceller(control.clone(), session.owner.clone());
    let held = turn.try_lock_owned();
    let job = if held.is_some() {
        crate::ui::jobs::start(kind, label, Some(cancel), cx)
    } else {
        crate::ui::jobs::start_waiting(kind, label, Some(cancel), cx)
    };
    window.spawn(cx, async move |cx| {
        // Listed while it waits, so that it can be cancelled there.
        let _turn = match held {
            Some(turn) => turn,
            None => {
                let next = std::pin::pin!(turn.lock_owned());
                let stopped = std::pin::pin!(async {
                    futures::future::select(
                        std::pin::pin!(control.cancelled.retired()),
                        std::pin::pin!(session.owner.retired()),
                    )
                    .await;
                });
                match futures::future::select(stopped, next).await {
                    futures::future::Either::Left(_) => {
                        app.update(|cx| crate::ui::jobs::finish(job, Ok(()), true, cx));
                        return Some(TransferOutcome {
                            cancelled: true,
                            ..Default::default()
                        });
                    }
                    futures::future::Either::Right((turn, _)) => {
                        app.update(|cx| {
                            let now = AppState::clock_ms(cx);
                            cx.global_mut::<AppState>().jobs.begin(job, now);
                            cx.refresh_windows();
                        });
                        turn
                    }
                }
            }
        };
        // Counted from its turn: a transfer queued behind a prompt waits on
        // the user too.
        let _busy = Counted::new(&work_count);
        let (tx, mut events) = mpsc::unbounded();
        let request = mutations::Transfer {
            mode,
            sources: wire_sources.clone(),
            destination: wire_dest.clone(),
            shared: origin.is_some(),
        };
        let work = mutations.transfer(session.client, request, control.clone(), move |event| {
            tx.unbounded_send(event).is_ok()
        });
        // Conflicts arrive while the session runs; it waits for the answer.
        let prompt_open: Rc<Cell<Option<crate::ui::modal::ModalId>>> = Rc::new(Cell::new(None));
        let handler = {
            let owner = session.owner.clone();
            let prompt_open = prompt_open.clone();
            cx.spawn(async move |cx| {
                // Merging a folder adds its files to the count.
                let mut total = 0;
                while let Some(event) = events.next().await {
                    let (item, nonce, conflict) = match event {
                        mutations::Event::Conflict {
                            item,
                            nonce,
                            conflict,
                        } => (item, nonce, conflict),
                        event @ (mutations::Event::Progress { .. }
                        | mutations::Event::Completed { .. }) => {
                            cx.update(|_, cx| {
                                cx.global_mut::<AppState>().jobs.apply(job, total, &event)
                            })
                            .ok();
                            continue;
                        }
                        mutations::Event::Started { total: now, .. } => {
                            total = now;
                            continue;
                        }
                        _ => continue,
                    };
                    let _waiting = Counted::new(&prompts);
                    let (answer_tx, answer_rx) = oneshot::channel();
                    let opened = cx.update(|window, cx| {
                        crate::ui::dialogs::ask_conflict(&conflict, answer_tx, window, cx)
                    });
                    let answer = if let Ok(id) = opened {
                        prompt_open.set(Some(id));
                        let answer = answer_rx.await.unwrap_or(Answer::Cancel);
                        prompt_open.set(None);
                        answer
                    } else {
                        Answer::Cancel
                    };
                    // A stale answer (the session ended) is refused; fine.
                    let _ = control.resolve(&owner, item, &nonce, answer.decision());
                }
            })
        };
        let forward = work.await;
        // The session dropped its emitter: the handler ends once it has
        // seen every event. A prompt still open belongs to a session that
        // no longer waits (cancelled from elsewhere): close it.
        if let Some(id) = prompt_open.get() {
            drop(handler);
            cx.update(|window, cx| crate::ui::modal::close(id, window, cx))
                .ok();
        } else {
            handler.await;
        }
        let outcome = mutations::transfer_outcome(forward, &wire_sources, &wire_dest, mode);
        // App-level, so it happens even if this window closed meanwhile.
        app.update(|cx| {
            let failure = transfer_failure(&outcome, &wire_sources, mode, pane.clone());
            // What failed before a cancel failed all the same.
            let cancelled = outcome.cancelled && failure.is_none();
            crate::ui::jobs::finish(job, failure.map_or(Ok(()), Err), cancelled, cx);
            publish(outcome.affected.clone(), cx);
            // Moved entries keep their Date opened (`moveOpenHistory`).
            for (from, to) in &outcome.moved {
                crate::ui::opened::moved(from, to, cx);
            }
            if let Some(origin) = origin {
                let message = transfer_message(outcome.created.len(), mode, &dest);
                if let (None, Some(message)) = (outcome.first_error(), message) {
                    toast(origin, ToastKind::Info, message, cx);
                }
            }
        });
        cx.update(|_, cx| {
            pane.update(cx, |p, cx| p.finish_transfer(&outcome, &dest, mode, cx))
                .ok();
        })
        .ok();
        Some(outcome)
    })
}

/// Reports a mutation's warning as an info toast on `pane`.
pub fn warn(pane: &WeakEntity<PaneView>, warning: Option<String>, cx: &mut App) {
    if let Some(warning) = warning {
        pane.update(cx, |_, cx| {
            cx.emit(PaneEvent::Toast(ToastKind::Info, warning))
        })
        .ok();
    }
}
