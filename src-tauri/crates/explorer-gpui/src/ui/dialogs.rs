//! Modal dialogs: delete confirmation (`DeleteDialog.svelte`) and the paste
//! conflict prompt (`ConflictDialog.svelte`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogButtonProps, DialogFooter};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{div, App, ParentElement as _, Styled as _, WeakEntity, Window};

use crate::domain::format::{compact_relative_time, format_size};
use crate::domain::paths;
use crate::model::fs_ops::{self, EntryFacts, PasteItem, Resolution, TransferMode};
use crate::model::transfer::{Answer, Step, TransferRun};
use crate::ui::app_state::AppState;
use crate::ui::pane::PaneView;
use crate::ui::pane::{PaneEvent, ToastKind};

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
    confirm_danger(title, body, ok, window, cx, move |window, cx| {
        pane.update(cx, |p, cx| p.delete(entries.clone(), permanent, window, cx))
            .ok();
    });
}

/// Asks before permanently deleting Recycle Bin items.
pub fn confirm_purge(
    pane: WeakEntity<PaneView>,
    entries: Vec<crate::model::trash::TrashEntry>,
    window: &mut Window,
    cx: &mut App,
) {
    let named: Vec<(String, bool)> = entries
        .iter()
        .map(|e| (e.name.clone(), e.kind == "directory"))
        .collect();
    let (title, body, ok) = delete_texts(&named, true);
    confirm_danger(title, body, ok, window, cx, move |_, cx| {
        pane.update(cx, |p, cx| p.purge(entries.clone(), cx)).ok();
    });
}

/// A destructive confirmation (`DeleteDialog.svelte`): Cancel and a danger
/// button, Enter confirms and Escape cancels. The buttons are not tab stops,
/// so the dialog keeps focus and Enter confirms, as in the WebView.
fn confirm_danger(
    title: String,
    body: Vec<String>,
    ok: String,
    window: &mut Window,
    cx: &mut App,
    confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let confirm = Rc::new(confirm);
    window.open_dialog(cx, move |dialog, _, _| {
        let on_ok = confirm.clone();
        let on_click = confirm.clone();
        dialog
            .title(title.clone())
            .w(gpui_kit::px(420.))
            .child(
                div().flex().flex_col().gap_1().children(
                    body.iter()
                        .cloned()
                        .map(|l| div().child(l.clone().test_text(l))),
                ),
            )
            .button_props(
                DialogButtonProps::default()
                    .ok_text(ok.clone())
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text("Cancel")
                    .show_cancel(true),
            )
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                true
            })
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("confirm-cancel")
                            .label("Cancel")
                            .tab_stop(false)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("confirm-ok")
                            .label(ok.clone())
                            .danger()
                            .tab_stop(false)
                            .on_click(move |_, window, cx| {
                                on_click(window, cx);
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// Runs a transfer: plans it, executes each item off the UI thread, asks
/// Replace / Skip / Replace All / Skip All / Cancel per conflict, trims a Cut
/// clipboard to the items still unmoved, and reports back to the pane.
/// Driven by `model::transfer::TransferRun`.
///
/// Transfers run one at a time, across all windows: each waits for the
/// previous one and plans only when its turn comes, so its conflicts and
/// Replace answers describe the folder as it is then, not as another
/// transfer is about to leave it.
pub fn run_transfer(
    pane: WeakEntity<PaneView>,
    sources: Vec<PathBuf>,
    mode: TransferMode,
    dest: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let turn = AppState::get(cx).transfers.clone();
    let pool = AppState::get(cx).blocking;
    window
        .spawn(cx, async move |cx| {
            let _turn = turn.lock().await;
            let plan = {
                let (sources, dest) = (sources.clone(), dest.clone());
                pool.spawn(cx.background_executor(), move || {
                    fs_ops::plan_paste(&sources, &dest, mode)
                })
                .await
            };
            let mut run = match plan {
                Ok(items) => TransferRun::new(items, mode),
                Err(e) => {
                    cx.update(|_, cx| {
                        pane.update(cx, |_, cx| cx.emit(PaneEvent::Toast(ToastKind::Error, e)))
                            .ok();
                    })
                    .ok();
                    return;
                }
            };
            loop {
                match run.step() {
                    Step::Done => break,
                    Step::Execute(item, resolution) => {
                        let job = pool.spawn(cx.background_executor(), move || {
                            fs_ops::execute(&item, mode, resolution)
                        });
                        run.record(job.await);
                    }
                    Step::Ask(item, remaining) => {
                        let facts = {
                            let (source, target) = (item.source.clone(), item.target.clone());
                            pool.spawn(cx.background_executor(), move || {
                                (fs_ops::entry_facts(&source), fs_ops::entry_facts(&target))
                            })
                            .await
                        };
                        let (tx, rx) = oneshot::channel();
                        if cx
                            .update(|window, cx| {
                                ask_conflict(&item, facts, remaining, tx, window, cx)
                            })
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
            // The window may be gone; the clipboard is app-wide.
            cx.update(|_, cx| trim_cut_clipboard(&outcome.moved_sources, cx))
                .ok();
            cx.update(|_, cx| {
                pane.update(cx, |p, cx| p.finish_transfer(outcome, &dest, mode, cx))
                    .ok();
            })
            .ok();
        })
        .detach();
}

/// A Cut clipboard keeps only what is still at its old path, so a second
/// paste never acts on sources that already moved.
fn trim_cut_clipboard(moved: &[PathBuf], cx: &mut App) {
    if moved.is_empty() {
        return;
    }
    let clip = &mut cx.global_mut::<AppState>().clipboard;
    if let Some(c) = clip.as_mut().filter(|c| c.mode == TransferMode::Move) {
        c.paths.retain(|p| !moved.contains(p));
        if c.paths.is_empty() {
            *clip = None;
        }
    }
}

/// Opens the conflict prompt; the chosen answer is sent once on `tx`. Every
/// way of dismissing the dialog without a button answers `Cancel`.
fn ask_conflict(
    item: &PasteItem,
    (source, existing): (EntryFacts, EntryFacts),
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
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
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
            .children(conflict_details(source, existing, now_ms).into_iter().map(
                |(label, meta)| {
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .w(gpui_kit::px(64.))
                                .child(label.to_string().test_text(label)),
                        )
                        .children(
                            meta.into_iter()
                                .map(|m| div().child(m.clone().test_text(m))),
                        )
                },
            ))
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

/// The conflict prompt's comparison lines, as `ConflictDialog.svelte`
/// shows them: a "Source" and an "Existing" line, each with the size (files
/// with content only) and the compact modified age; a side with neither is
/// left out.
pub fn conflict_details(
    source: EntryFacts,
    existing: EntryFacts,
    now_ms: i64,
) -> Vec<(&'static str, Vec<String>)> {
    [("Source", source), ("Existing", existing)]
        .into_iter()
        .filter_map(|(label, facts)| {
            let meta: Vec<String> = facts
                .size
                .filter(|&s| s > 0)
                .map(format_size)
                .into_iter()
                .chain(
                    facts
                        .modified_ms
                        .map(|at| compact_relative_time(now_ms - at)),
                )
                .collect();
            (!meta.is_empty()).then_some((label, meta))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{conflict_details, delete_texts, EntryFacts};

    #[test]
    fn conflict_details_compare_size_and_age_of_both_sides() {
        let now = 10 * 86_400_000;
        let source = EntryFacts {
            size: Some(2048),
            modified_ms: Some(now - 5 * 60_000),
        };
        let existing = EntryFacts {
            size: Some(10),
            modified_ms: Some(now - 3 * 86_400_000),
        };
        assert_eq!(
            conflict_details(source, existing, now),
            [
                ("Source", vec!["2 KB".to_string(), "5m".to_string()]),
                ("Existing", vec!["10 bytes".to_string(), "3d".to_string()]),
            ]
        );
        // Empty files and folders show no size; a side with nothing known
        // is left out.
        let folder = EntryFacts {
            size: None,
            modified_ms: Some(now),
        };
        let empty = EntryFacts {
            size: Some(0),
            modified_ms: None,
        };
        assert_eq!(
            conflict_details(folder, empty, now),
            [("Source", vec!["now".to_string()])]
        );
    }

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
