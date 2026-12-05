//! Modal dialogs: delete confirmation (`DeleteDialog.svelte`) and the paste
//! conflict prompt (`ConflictDialog.svelte`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogButtonProps, DialogFooter};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{div, App, ParentElement as _, Styled as _, WeakEntity, Window};

use crate::domain::paths;
use crate::model::fs_ops::{self, PasteItem, Resolution, TransferMode};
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

/// Runs a planned transfer, prompting per conflict (Replace / Skip /
/// Replace All / Skip All / Cancel), then reports back to the pane.
pub fn run_transfer(
    pane: WeakEntity<PaneView>,
    items: Vec<PasteItem>,
    mode: TransferMode,
    dest: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let run = Rc::new(RefCell::new(TransferRun {
        items,
        next: 0,
        sticky: None,
        created: Vec::new(),
        errors: Vec::new(),
    }));
    step(pane, run, mode, dest, window, cx);
}

struct TransferRun {
    items: Vec<PasteItem>,
    next: usize,
    sticky: Option<Resolution>,
    created: Vec<PathBuf>,
    errors: Vec<String>,
}

fn step(
    pane: WeakEntity<PaneView>,
    run: Rc<RefCell<TransferRun>>,
    mode: TransferMode,
    dest: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    loop {
        let item = {
            let r = run.borrow();
            match r.items.get(r.next) {
                Some(item) => item.clone(),
                None => break,
            }
        };
        let sticky = run.borrow().sticky;
        if item.conflict && sticky.is_none() {
            let remaining = run.borrow().items[run.borrow().next..]
                .iter()
                .filter(|i| i.conflict)
                .count();
            return ask_conflict(pane, run, mode, dest, item, remaining, window, cx);
        }
        let resolution = if item.conflict {
            sticky.unwrap_or(Resolution::Skip)
        } else {
            Resolution::Replace
        };
        let mut r = run.borrow_mut();
        match fs_ops::execute(&item, mode, resolution) {
            Ok(Some(p)) => r.created.push(p),
            Ok(None) => {}
            Err(e) => r.errors.push(e),
        }
        r.next += 1;
    }
    let (created, errors) = {
        let mut r = run.borrow_mut();
        (
            std::mem::take(&mut r.created),
            std::mem::take(&mut r.errors),
        )
    };
    pane.update(cx, |p, cx| {
        p.finish_transfer(created, &dest, mode, errors, cx)
    })
    .ok();
}

#[allow(clippy::too_many_arguments)]
fn ask_conflict(
    pane: WeakEntity<PaneView>,
    run: Rc<RefCell<TransferRun>>,
    mode: TransferMode,
    dest: PathBuf,
    item: PasteItem,
    remaining: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let name = item
        .target
        .file_name()
        .map(|n| n.display().to_string())
        .unwrap_or_default();
    window.open_dialog(cx, move |dialog, _, _| {
        let choose = {
            let (pane, run, dest) = (pane.clone(), run.clone(), dest.clone());
            move |resolution: Option<Resolution>, all: bool| {
                let (pane, run, dest) = (pane.clone(), run.clone(), dest.clone());
                move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    match resolution {
                        None => {
                            // Cancel: stop here, report what already happened.
                            let len = run.borrow().items.len();
                            run.borrow_mut().next = len;
                        }
                        Some(res) => {
                            let item = {
                                let r = run.borrow();
                                r.items[r.next].clone()
                            };
                            {
                                let mut r = run.borrow_mut();
                                match fs_ops::execute(&item, mode, res) {
                                    Ok(Some(p)) => r.created.push(p),
                                    Ok(None) => {}
                                    Err(e) => r.errors.push(e),
                                }
                                r.next += 1;
                                if all {
                                    r.sticky = Some(res);
                                }
                            }
                        }
                    }
                    step(pane.clone(), run.clone(), mode, dest.clone(), window, cx);
                }
            }
        };
        let more = remaining > 1;
        dialog
            .title("File already exists")
            .w(gpui_kit::px(440.))
            .child(div().child(format!("{name} already exists in this folder.")))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conflict-replace")
                            .label("Replace")
                            .on_click(choose(Some(Resolution::Replace), false)),
                    )
                    .child(
                        Button::new("conflict-skip")
                            .label("Skip")
                            .on_click(choose(Some(Resolution::Skip), false)),
                    )
                    .children(more.then(|| {
                        Button::new("conflict-replace-all")
                            .label(format!("Replace All ({remaining})"))
                            .on_click(choose(Some(Resolution::Replace), true))
                    }))
                    .children(more.then(|| {
                        Button::new("conflict-skip-all")
                            .label(format!("Skip All ({remaining})"))
                            .on_click(choose(Some(Resolution::Skip), true))
                    }))
                    .child(
                        Button::new("conflict-cancel")
                            .label("Cancel")
                            .primary()
                            .on_click(choose(None, false)),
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
