//! The shell's side of the OS file clipboard (`model::clipboard`): keeps
//! [`AppState::clipboard`] (what rows draw as cut, what Paste offers) in
//! step with the platform worker, as `state/clipboard.svelte.ts` does. Every
//! window shares the one state, so a change repaints them all.

use std::rc::Rc;

use gpui_kit::{App, AsyncApp, AsyncWindowContext, Task, WeakEntity};

use crate::domain::clipboard::{Content, Op, Snapshot};
use crate::domain::wire;
use crate::model::clipboard::OsClipboard;
use crate::ui::app_state::AppState;
use crate::ui::pane::{PaneEvent, PaneView, ToastKind};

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

/// How a clipboard-image paste ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImagePaste {
    /// The probe found no image: Paste goes on to "Nothing in clipboard".
    Absent,
    Saved,
    Failed,
}

/// `pasteImageAt`: saves the clipboard image into `dest` (wire), with its
/// progress shown in window `client` from before the inspection until the
/// write settles (#722). `probe` (Paste, not Paste Image) first asks
/// whether there is an image at all. The captured folder is refreshed
/// wherever it is shown; the pane is never navigated.
pub async fn paste_image(
    os: Rc<dyn OsClipboard>,
    dest: String,
    probe: bool,
    client: u64,
    pane: WeakEntity<PaneView>,
    cx: &mut AsyncWindowContext,
) -> ImagePaste {
    let Ok(id) = cx.update(|_, cx| {
        let id = cx
            .global_mut::<AppState>()
            .image_pastes
            .begin(client, dest.clone());
        cx.refresh_windows();
        id
    }) else {
        return ImagePaste::Failed;
    };
    let name = wire::display(crate::domain::paths::basename(&dest));
    let name = if name.is_empty() { dest.clone() } else { name };
    let outcome = async {
        if probe {
            match os.has_image().await {
                Err(e) => {
                    return (
                        ImagePaste::Failed,
                        Some((
                            ToastKind::Error,
                            format!("Could not read clipboard image: {e}"),
                        )),
                    )
                }
                Ok(false) => return (ImagePaste::Absent, None),
                Ok(true) => {}
            }
        }
        match os.paste_image(dest.clone()).await {
            Ok(_) => (
                ImagePaste::Saved,
                Some((
                    ToastKind::Success,
                    format!("Clipboard image saved to {name}"),
                )),
            ),
            Err(e) => (
                ImagePaste::Failed,
                Some((
                    ToastKind::Error,
                    format!("Could not paste clipboard image into {name}: {e}"),
                )),
            ),
        }
    }
    .await;
    let (result, toast) = outcome;
    // The window may have closed meanwhile: its progress still ends, and a
    // saved image still reaches the other windows showing the folder.
    let app: &AsyncApp = cx;
    app.update(|cx| {
        if cx.global_mut::<AppState>().image_pastes.end(id) {
            cx.refresh_windows();
        }
        if result == ImagePaste::Saved {
            AppState::dirs_changed(cx, [dest.clone()]);
        }
    });
    cx.update(|_, cx| {
        if result == ImagePaste::Saved {
            pane.update(cx, |p, cx| {
                if p.state.path() == dest {
                    p.refresh(cx);
                }
            })
            .ok();
        }
        if let Some((kind, message)) = toast {
            let shown = pane
                .update(cx, |_, cx| cx.emit(PaneEvent::Toast(kind, message.clone())))
                .is_ok();
            if !shown {
                crate::ui::mutations::toast(client, kind, message, cx);
            }
        }
    })
    .ok();
    result
}
