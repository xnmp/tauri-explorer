//! GPUI glue for `model::mutations`: each window's history session, the
//! in-flight count headless tests settle on, Undo/Redo, and the copy/move
//! runner with its conflict prompt.

use std::cell::Cell;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use explorer_platform::lifetime::Owner;
use futures::channel::{mpsc, oneshot};
use futures::StreamExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Task, WeakEntity, Window};

use crate::domain::wire;
use crate::model::jobs::JobKind;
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
    let state = cx.global_mut::<AppState>();
    state.workspaces.remove(&client);
    if let Some(owner) = state.sessions.remove(&client) {
        owner.retire();
        state.mutations.retire(client);
    }
}

/// Counts one unit of platform work in flight while it lives.
struct Counted(Rc<Cell<usize>>);

impl Counted {
    fn new(counter: &Rc<Cell<usize>>) -> Self {
        counter.set(counter.get() + 1);
        Self(counter.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

/// Whether every platform mutation this process started has finished or
/// waits on the user. Headless tests poll it: the work runs on the platform
/// runtime, off GPUI's test scheduler.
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
    let workspace = AppState::get(cx).workspaces.get(&client).cloned();
    if let Some(workspace) = workspace {
        workspace
            .update(cx, |ws, cx| ws.show_toast(kind, message, cx))
            .ok();
    }
}

/// Copies or moves `sources` into `dest` through the platform's ordered
/// session (`files::copy_session`), asking Replace / Skip / Replace All /
/// Skip All / Cancel per conflict, and reports the outcome to `pane`
/// (`PaneView::finish_transfer`). One history entry covers the whole
/// transfer, so one Undo reverts it (#163).
///
/// Transfers run one at a time across all windows: each waits for the
/// previous one, so its conflicts describe the folder as the previous one
/// left it.
pub fn run_transfer(
    pane: WeakEntity<PaneView>,
    sources: Vec<PathBuf>,
    mode: TransferMode,
    dest: PathBuf,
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
    window.spawn(cx, async move |cx| {
        let _turn = turn.lock().await;
        // Counted from its turn: a transfer queued behind a prompt waits on
        // the user too.
        let _busy = Counted::new(&work_count);
        let control = Arc::new(Control::new(session.owner.clone()));
        let total = wire_sources.len();
        let job = cx
            .update(|_, cx| {
                let label = match wire_sources.as_slice() {
                    [one] => wire::display(crate::domain::paths::basename(one)),
                    many => format!("{} items", many.len()),
                };
                let kind = match mode {
                    TransferMode::Copy => JobKind::Copy,
                    TransferMode::Move => JobKind::Move,
                };
                let dest_name = wire::display(crate::domain::paths::basename(&wire_dest));
                crate::ui::jobs::start(
                    kind,
                    label,
                    Some(dest_name),
                    Some((control.clone(), session.owner.clone())),
                    cx,
                )
            })
            .unwrap_or_default();
        let (tx, mut events) = mpsc::unbounded();
        let request = mutations::Transfer {
            mode,
            sources: wire_sources.clone(),
            destination: wire_dest.clone(),
            shared: false,
        };
        let work = mutations.transfer(session.client, request, control.clone(), move |event| {
            tx.unbounded_send(event).is_ok()
        });
        // Conflicts arrive while the session runs; it waits for the answer.
        let prompt_open = Rc::new(Cell::new(false));
        let handler = {
            let owner = session.owner.clone();
            let prompt_open = prompt_open.clone();
            cx.spawn(async move |cx| {
                while let Some(event) = events.next().await {
                    let (item, nonce, conflict) = match event {
                        mutations::Event::Conflict {
                            item,
                            nonce,
                            conflict,
                        } => (item, nonce, conflict),
                        mutations::Event::Progress { item, progress } => {
                            cx.update(|_, cx| {
                                cx.global_mut::<AppState>().jobs.bytes(
                                    job,
                                    item,
                                    total,
                                    progress.bytes_done,
                                    progress.bytes_total,
                                )
                            })
                            .ok();
                            continue;
                        }
                        mutations::Event::Completed { item, total, .. } => {
                            cx.update(|_, cx| {
                                cx.global_mut::<AppState>().jobs.item_done(job, item, total)
                            })
                            .ok();
                            continue;
                        }
                        _ => continue,
                    };
                    let _waiting = Counted::new(&prompts);
                    let (answer_tx, answer_rx) = oneshot::channel();
                    let opened = cx.update(|window, cx| {
                        crate::ui::dialogs::ask_conflict(&conflict, answer_tx, window, cx)
                    });
                    let answer = if opened.is_ok() {
                        prompt_open.set(true);
                        let answer = answer_rx.await.unwrap_or(Answer::Cancel);
                        prompt_open.set(false);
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
        if prompt_open.get() {
            drop(handler);
            cx.update(|window, cx| window.close_dialog(cx)).ok();
        } else {
            handler.await;
        }
        let outcome = mutations::transfer_outcome(forward, &wire_sources, mode);
        // App-level, so it happens even if this window closed meanwhile.
        app.update(|cx| {
            let result = match outcome.errors.first() {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            };
            crate::ui::jobs::finish(job, result, outcome.cancelled, cx);
            publish(outcome.affected.clone(), cx);
            // Moved entries keep their Date opened (`moveOpenHistory`).
            for (from, to) in outcome.moved_sources.iter().zip(&outcome.created) {
                crate::ui::opened::moved(from, to, cx);
            }
        });
        cx.update(|_, cx| {
            pane.update(cx, |p, cx| {
                p.finish_transfer(outcome.clone(), &dest, mode, cx)
            })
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
