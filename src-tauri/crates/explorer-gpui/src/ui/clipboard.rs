//! The shell's side of the OS file clipboard (`model::clipboard`): keeps
//! [`AppState::clipboard`] (what rows draw as cut, what Paste offers) in
//! step with the platform worker, as `state/clipboard.svelte.ts` does. Every
//! window shares the one state, so a change repaints them all.

use gpui_kit::{App, AsyncApp, Task};

use crate::domain::clipboard::{Content, Op, Snapshot};
use crate::ui::app_state::AppState;

/// Applies an observation and repaints every window when it changed.
pub fn apply(snapshot: &Snapshot, cx: &mut App) {
    if cx.global_mut::<AppState>().clipboard.apply(snapshot) {
        cx.refresh_windows();
    }
}

/// Re-reads the worker (after a failure, or once another job may have
/// changed it). A failed read leaves the shown state alone.
pub fn reconcile(cx: &mut App) -> Task<Option<Snapshot>> {
    let read = AppState::get(cx).os_clipboard.snapshot();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let snapshot = read.await.ok()?;
        cx.update(|cx| apply(&snapshot, cx));
        Some(snapshot)
    })
}

/// Publishes `paths` (wire) as a Copy or Cut. A Copy shows at once; a Cut
/// shows once the worker proved it owns the OS clipboard. The latest job
/// re-reads the worker afterwards, success or not.
pub fn publish(paths: Vec<String>, op: Op, cx: &mut App) -> Task<Result<Snapshot, String>> {
    let job = cx.global_mut::<AppState>().clipboard.begin(Content {
        paths: paths.clone(),
        op,
    });
    cx.refresh_windows();
    let write = AppState::get(cx).os_clipboard.publish(paths, op);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = write.await;
        let latest = cx.update(|cx| {
            let latest = cx
                .global_mut::<AppState>()
                .clipboard
                .finish(job, result.as_ref().ok());
            cx.refresh_windows();
            latest
        });
        if latest {
            cx.update(reconcile).await;
        }
        result
    })
}

/// Follows a rename of a clipboard entry, so a Cut still moves the file
/// under its new name (`rekeyPath`).
pub fn rekey(old: String, new: String, cx: &mut App) {
    let mirror = &AppState::get(cx).clipboard;
    if !mirror.content().is_some_and(|c| c.paths.contains(&old)) {
        return;
    }
    let job = AppState::get(cx)
        .os_clipboard
        .rekey(mirror.revision(), old, new);
    cx.spawn(async move |cx: &mut AsyncApp| match job.await {
        Ok(Some(snapshot)) => cx.update(|cx| apply(&snapshot, cx)),
        _ => {
            cx.update(reconcile).await;
        }
    })
    .detach();
}
