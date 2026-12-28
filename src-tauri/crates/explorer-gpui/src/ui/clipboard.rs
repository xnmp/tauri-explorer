//! The shell's side of the OS file clipboard (`model::clipboard`): keeps
//! [`AppState::clipboard`] (what rows draw as cut, what Paste offers) in
//! step with the platform worker, as `state/clipboard.svelte.ts` does. Every
//! window shares the one state, so a change repaints them all.

use std::rc::Rc;

use gpui_kit::{App, AsyncApp, AsyncWindowContext, Task, WeakEntity};

use crate::domain::clipboard::{Content, Lead, Offer, Op, Snapshot};
use crate::domain::wire;
use crate::model::clipboard::OsClipboard;
use crate::ui::app_state::AppState;
use crate::ui::pane::{PaneEvent, PaneView, ToastKind};

/// Applies an observation and repaints every window when it changed.
pub fn apply(snapshot: &Snapshot, cx: &mut App) {
    if cx.global_mut::<AppState>().clipboard.apply(snapshot) {
        changed(cx);
    }
}

/// The mirror changed: repaints every window and brings the card's offer in
/// step. The offer waits for a look at its first file, and there is none for
/// a file that is gone, as a finished Cut's are from the OS clipboard's list.
fn changed(cx: &mut App) {
    cx.refresh_windows();
    let state = cx.global_mut::<AppState>();
    let wanted = state.clipboard.offered();
    if wanted.as_ref() == state.clipboard_offer.as_ref().map(|o| &o.content) {
        return;
    }
    state.clipboard_offer = None;
    let Some(content) = wanted else { return };
    let first = wire::native(&content.paths[0]);
    let look = AppState::spawn_blocking(cx, move || {
        let meta = std::fs::metadata(first).ok()?;
        let modified = meta.modified().ok();
        let since = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
        Some(Lead {
            is_dir: meta.is_dir(),
            version: (
                since.map(|d| d.as_secs() as i64),
                since.map_or(0, |d| d.subsec_nanos()),
                meta.len(),
            ),
        })
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let Some(lead) = look.await else { return };
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            if state.clipboard.offered().as_ref() == Some(&content) {
                state.clipboard_offer = Offer::new(content, lead);
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// Shows the card for what was just copied or cut, also when it was
/// dismissed, or pasted, for the same files before.
fn offer_anew(cx: &mut App) {
    cx.global_mut::<AppState>().clipboard_offer = None;
    changed(cx);
}

/// Looks for another program's files as a window gains focus, where that
/// goes unnoticed ([`OsClipboard::observe`]).
pub fn observe(cx: &mut App) {
    let read = AppState::get(cx).os_clipboard.observe();
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok(Some(snapshot)) = read.await {
            cx.update(|cx| apply(&snapshot, cx));
        }
    })
    .detach();
}

/// Changes the card's offer, if there is one, in every window.
pub fn update_offer(cx: &mut App, change: impl FnOnce(&mut Offer)) {
    if let Some(offer) = &mut cx.global_mut::<AppState>().clipboard_offer {
        change(offer);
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
    let state = cx.global_mut::<AppState>();
    let job = state.clipboard.begin(Content {
        paths: paths.clone(),
        op,
    });
    if op == Op::Copy {
        offer_anew(cx);
    }
    let write = AppState::get(cx).os_clipboard.publish(paths, op);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = write.await;
        let latest = cx.update(|cx| {
            let latest = cx
                .global_mut::<AppState>()
                .clipboard
                .finish(job, result.as_ref().ok());
            match latest && op == Op::Cut && result.is_ok() {
                true => offer_anew(cx),
                false => cx.refresh_windows(),
            }
            latest
        });
        // The card waits for this: a refused Cut leaves what was offered.
        if latest && cx.update(reconcile).await.is_none() {
            cx.update(changed);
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
