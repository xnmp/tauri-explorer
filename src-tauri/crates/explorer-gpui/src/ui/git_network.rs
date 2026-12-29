//! The process-wide Git network operation (`domain::git_network`) as app
//! state: [`run`] admits one fetch, pull or push at a time under a fresh
//! cancellation id, follows the pull's phase events, and ends it; graphs of
//! its repository observe [`GitNetwork`] to draw the banner and its Cancel
//! button, which calls [`cancel_active`] (a real platform cancel, ADR 0006).

use std::future::Future;

use explorer_platform::error::AppError;
use futures::channel::mpsc;
use futures::StreamExt as _;
use gpui_kit::{App, AsyncApp, Global, Task};

use crate::domain::git_network::{admit, push_label, NetworkOperation};
use crate::model::git_graph_ops::GitUndoAction;
use crate::model::git_network::{self as model, GitNetworkPhaseEvent};
use crate::ui::pane::ToastKind;

/// A network job of the graph or the `git.fetch` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetJob {
    Fetch,
    /// Fast-forward the checked-out branch.
    Pull,
    DeleteRemote {
        remote: String,
        branch: String,
    },
}

impl NetJob {
    /// The operation's label: "fetch", "pull" or "push to {remote}".
    pub fn label(&self) -> String {
        match self {
            NetJob::Fetch => "fetch".into(),
            NetJob::Pull => "pull".into(),
            NetJob::DeleteRemote { remote, .. } => push_label(remote),
        }
    }
}

/// What a fetch that did not succeed tells.
pub fn fetch_failure(error: AppError) -> (ToastKind, String) {
    match error {
        AppError::Cancelled(_) => (ToastKind::Info, "Git fetch cancelled".into()),
        error => (ToastKind::Error, error.to_string()),
    }
}

/// Runs `job` in `root` as the process-wide operation ([`run`]); a pull's
/// result carries its undo receipt.
pub async fn run_job(
    root: String,
    job: NetJob,
    cx: &mut AsyncApp,
) -> Result<Option<GitUndoAction>, AppError> {
    let label = job.label();
    let repo = root.clone();
    let task = cx.update(|cx| {
        run(
            &repo,
            &label,
            move |task_id, on_phase| async move {
                match job {
                    NetJob::Fetch => model::fetch(root, task_id).await.map(|()| None),
                    NetJob::Pull => model::pull(root, task_id, on_phase).await,
                    NetJob::DeleteRemote { remote, branch } => {
                        model::delete_remote_branch(root, remote, branch, task_id)
                            .await
                            .map(|()| None)
                    }
                }
            },
            cx,
        )
    })?;
    task.await
}

/// The running operation, if any.
#[derive(Default)]
pub struct GitNetwork {
    active: Option<NetworkOperation>,
}

impl Global for GitNetwork {}

/// Delivers a pull's phase events to the UI from the platform worker.
pub type OnPhase = Box<dyn FnOnce(GitNetworkPhaseEvent) -> Result<(), String> + Send>;

/// The running operation.
pub fn active(cx: &App) -> Option<NetworkOperation> {
    cx.try_global::<GitNetwork>().and_then(|n| n.active.clone())
}

/// Runs `work` as the network operation `label` in `repo`: refused with
/// "Git {label} is already running" while another runs. `work` gets the
/// operation's id and its phase sink; the operation ends when it does.
pub fn run<T, Fut>(
    repo: &str,
    label: &str,
    work: impl FnOnce(u64, OnPhase) -> Fut,
    cx: &mut App,
) -> Result<Task<Result<T, AppError>>, AppError>
where
    T: 'static,
    Fut: Future<Output = Result<T, AppError>> + 'static,
{
    let task_id = model::next_task_id();
    let operation = admit(active(cx).as_ref(), task_id, repo, label).map_err(AppError::Other)?;
    cx.default_global::<GitNetwork>().active = Some(operation);
    let (tx, mut rx) = mpsc::unbounded::<GitNetworkPhaseEvent>();
    cx.spawn(async move |cx| {
        while let Some(phase) = rx.next().await {
            cx.update(|cx| apply_phase(phase.task_id, phase.cancellable, cx));
        }
    })
    .detach();
    let on_phase: OnPhase = Box::new(move |phase| {
        tx.unbounded_send(phase)
            .map_err(|_| "the graph that started it is gone".to_string())
    });
    let work = crate::ui::mutations::tracked(work(task_id, on_phase), cx);
    Ok(cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| finish(task_id, cx));
        result
    }))
}

fn apply_phase(task_id: u64, cancellable: bool, cx: &mut App) {
    let network = cx.default_global::<GitNetwork>();
    if let Some(op) = network.active.as_mut() {
        *op = op.with_phase(task_id, cancellable);
    }
}

fn finish(task_id: u64, cx: &mut App) {
    let network = cx.default_global::<GitNetwork>();
    if network
        .active
        .as_ref()
        .is_some_and(|op| op.task_id == task_id)
    {
        network.active = None;
    }
}

/// Cancel pressed: marks the operation cancelling at once, then sends the
/// platform cancel. Does nothing once the operation can no longer be
/// cancelled or a cancel is already on its way.
pub fn cancel_active(cx: &mut App) {
    let Some(task_id) = cx
        .default_global::<GitNetwork>()
        .active
        .as_mut()
        .and_then(NetworkOperation::request_cancel)
    else {
        return;
    };
    let work = crate::ui::mutations::tracked(model::cancel(task_id), cx);
    cx.spawn(async move |_| work.await).detach();
}
