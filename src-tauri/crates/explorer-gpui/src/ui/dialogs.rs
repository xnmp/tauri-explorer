//! Modal dialogs: delete confirmation (`DeleteDialog.svelte`) and the paste
//! conflict prompt (`ConflictDialog.svelte`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogButtonProps, DialogFooter};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{div, App, ParentElement as _, Styled as _, WeakEntity, Window};

use crate::domain::paths;
use crate::model::fs_ops::{self, PasteItem, Resolution, TransferMode};
use crate::model::transfer::{Answer, Step, TransferRun};
use crate::ui::pane::PaneView;

/// Title, body lines and confirm label for the delete dialog.
pub fn delete_texts(entries: &[(String, bool)], permanent: bool) -> (String, Vec<String>, String) {
    let n = entries.len();
    let any_dir = entries.iter().any(|(_, d)| *d);
    if n == 1 {
        let (path, is_dir) = &entries[0];
        let kind = if *is_dir { "folder" } else { "file" };
        let name = crate::domain::wire::display(paths::basename(path));
        let title = if permanent {
            format!("Permanently delete {kind}?")
        } else {
            format!("Delete {kind}?")
        };
        let mut body = vec![if permanent {
            format!("{name} will be permanently deleted. This cannot be undone.")
        } else {
            format!("{name} will be moved to the Recycle Bin.")
        }];
        if *is_dir {
            body.push(if permanent {
                "All files and folders inside will also be deleted.".into()
            } else {
                "All files and folders inside will also be moved.".into()
            });
        }
        (title, body, "Delete".into())
    } else {
        let title = if permanent {
            format!("Permanently delete {n} items?")
        } else {
            format!("Delete {n} items?")
        };
        let mut body = vec![if permanent {
            format!("These {n} items will be permanently deleted. This cannot be undone.")
        } else {
            format!("These {n} items will be moved to the Recycle Bin.")
        }];
        if any_dir {
            body.push("Folders and all their contents are included.".into());
        }
        for (path, _) in entries.iter().take(5) {
            body.push(format!(
                "\u{2022} {}",
                crate::domain::wire::display(paths::basename(path))
            ));
        }
        if n > 5 {
            body.push(format!("and {} more...", n - 5));
        }
        (title, body, format!("Delete ({n})"))
    }
}

pub fn confirm_delete(
    pane: WeakEntity<PaneView>,
    entries: Vec<(String, bool)>,
    permanent: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, body, ok) = delete_texts(&entries, permanent);
    window.open_dialog(cx, move |dialog, _, _| {
        let pane = pane.clone();
        let entries = entries.clone();
        dialog
            .title(title.clone())
            .w(gpui_kit::px(420.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(body.iter().cloned().map(|l| div().child(l))),
            )
            .button_props(
                DialogButtonProps::default()
                    .ok_text(ok.clone())
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text("Cancel")
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                pane.update(cx, |p, cx| p.delete(entries.clone(), permanent, cx))
                    .ok();
                true
            })
    });
}

/// Runs a planned transfer: each item executes off the UI thread, each
/// conflict asks Replace / Skip / Replace All / Skip All / Cancel, and the
/// outcome goes back to the pane. Driven by `model::transfer::TransferRun`.
pub fn run_transfer(
    pane: WeakEntity<PaneView>,
    items: Vec<PasteItem>,
    mode: TransferMode,
    dest: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let mut run = TransferRun::new(items, mode);
            loop {
                match run.step() {
                    Step::Done => break,
                    Step::Execute(item, resolution) => {
                        let job = cx
                            .background_executor()
                            .spawn(async move { fs_ops::execute(&item, mode, resolution) });
                        run.record(job.await);
                    }
                    Step::Ask(item, remaining) => {
                        let (tx, rx) = oneshot::channel();
                        if cx
                            .update(|window, cx| ask_conflict(&item, remaining, tx, window, cx))
                            .is_err()
                        {
                            // The window closed: nothing can answer.
                            run.answer(Answer::Cancel);
                            continue;
                        }
                        run.answer(rx.await.unwrap_or(Answer::Cancel));
                    }
                }
            }
            let outcome = run.finish();
            cx.update(|_, cx| {
                pane.update(cx, |p, cx| p.finish_transfer(outcome, &dest, mode, cx))
                    .ok();
            })
            .ok();
        })
        .detach();
}

/// Opens the conflict prompt; the chosen answer is sent once on `tx`. Every
/// way of dismissing the dialog without a button answers `Cancel`.
fn ask_conflict(
    item: &PasteItem,
    remaining: usize,
    tx: oneshot::Sender<Answer>,
    window: &mut Window,
    cx: &mut App,
) {
    let name = item
        .target
        .file_name()
        .map(|n| crate::domain::wire::display(&crate::domain::wire::name_to_wire(n)))
        .unwrap_or_default();
    let tx = Rc::new(RefCell::new(Some(tx)));
    let send = {
        let tx = tx.clone();
        move |answer: Answer| {
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(answer);
            }
        }
    };
    window.open_dialog(cx, move |dialog, _, _| {
        let button = |answer: Answer| {
            let send = send.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                send(answer);
                window.close_dialog(cx);
            }
        };
        let more = remaining > 1;
        let dismiss = send.clone();
        dialog
            .title("File already exists")
            .w(gpui_kit::px(440.))
            .child(div().child(format!("{name} already exists in this folder.")))
            .on_cancel(move |_, _, _| {
                dismiss(Answer::Cancel);
                true
            })
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conflict-replace")
                            .label("Replace")
                            .on_click(button(Answer::Once(Resolution::Replace))),
                    )
                    .child(
                        Button::new("conflict-skip")
                            .label("Skip")
                            .on_click(button(Answer::Once(Resolution::Skip))),
                    )
                    .children(more.then(|| {
                        Button::new("conflict-replace-all")
                            .label(format!("Replace All ({remaining})"))
                            .on_click(button(Answer::All(Resolution::Replace)))
                    }))
                    .children(more.then(|| {
                        Button::new("conflict-skip-all")
                            .label(format!("Skip All ({remaining})"))
                            .on_click(button(Answer::All(Resolution::Skip)))
                    }))
                    .child(
                        Button::new("conflict-cancel")
                            .label("Cancel")
                            .primary()
                            .on_click(button(Answer::Cancel)),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::delete_texts;

    #[test]
    fn delete_dialog_texts_match_the_webview_shell() {
        let (t, b, ok) = delete_texts(&[("/a/x.txt".into(), false)], false);
        assert_eq!(t, "Delete file?");
        assert_eq!(b, ["x.txt will be moved to the Recycle Bin."]);
        assert_eq!(ok, "Delete");
        let (t, b, _) = delete_texts(&[("/a/d".into(), true)], true);
        assert_eq!(t, "Permanently delete folder?");
        assert_eq!(b[1], "All files and folders inside will also be deleted.");
        let many: Vec<(String, bool)> = (0..7).map(|i| (format!("/a/{i}"), i == 0)).collect();
        let (t, b, ok) = delete_texts(&many, false);
        assert_eq!(t, "Delete 7 items?");
        assert_eq!(ok, "Delete (7)");
        assert_eq!(b[1], "Folders and all their contents are included.");
        assert_eq!(b.last().unwrap(), "and 2 more...");
    }
}
