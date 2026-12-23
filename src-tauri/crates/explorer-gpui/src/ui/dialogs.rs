//! The confirmations: delete (`DeleteDialog.svelte`), the paste conflict
//! prompt (`ConflictDialog.svelte`) and the Cancel-first confirmations
//! (`ScmSidebarView.svelte`'s Discard / Remove). Each is a
//! [`modal::Dialog`]: the shared modal draws them all.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::{App, WeakEntity, Window};

use crate::domain::dialog::{self, conflict_buttons, ConflictButton, DeleteDialog, Span};
use crate::domain::format::{compact_relative_time, format_size};
use crate::model::mutations::{self, Answer, Conflict, EntryFacts};
use crate::ui::modal::{self, Action, Block, Callback, Card, Icon, Kind, ModalId};
use crate::ui::pane::PaneView;

/// The delete dialog for `content`; `confirm` runs on Delete or Enter.
pub fn delete_dialog(content: DeleteDialog, confirm: Callback) -> modal::Dialog {
    let mut body = vec![Block::Message(content.message)];
    body.extend(content.notes.into_iter().map(Block::Note));
    if !content.entries.is_empty() {
        body.push(Block::Entries {
            names: content.entries,
            more: content.more,
        });
    }
    modal::Dialog {
        id: "delete-dialog",
        card: Card::Delete,
        icon: Icon::Critical,
        title: content.title,
        body,
        rows: vec![vec![
            Action::new("confirm-cancel", "Cancel", Kind::Secondary, None),
            Action::new("confirm-ok", content.confirm, Kind::Danger, Some(confirm)),
        ]],
        // The dialog itself has focus, so Enter confirms; Tab reaches the
        // buttons, and a focused one takes Enter instead.
        initial: None,
        enter: Some(1),
        backdrop_closes: true,
        on_dismiss: None,
    }
}

pub fn confirm_delete(
    pane: WeakEntity<PaneView>,
    entries: Vec<(String, bool)>,
    permanent: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let content = dialog::delete_dialog(&entries, permanent, cfg!(windows));
    let owner: gpui_kit::AnyWeakEntity = pane.clone().into();
    let confirm: Callback = Rc::new(move |window, cx| {
        pane.update(cx, |p, cx| p.delete(entries.clone(), permanent, window, cx))
            .ok();
    });
    modal::open_for(owner, delete_dialog(content, confirm), window, cx);
}

/// Asks before permanently deleting Recycle Bin items (the WebView's
/// `DeleteDialog` for entries in the trash location).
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
    let content = dialog::delete_dialog(&named, true, false);
    let client = crate::ui::mutations::session(window, cx).client;
    let owner: gpui_kit::AnyWeakEntity = pane.clone().into();
    let confirm: Callback = Rc::new(move |_, cx| {
        pane.update(cx, |p, cx| p.purge(entries.clone(), client, cx))
            .ok();
    });
    modal::open_for(owner, delete_dialog(content, confirm), window, cx);
}

/// A destructive confirmation whose default is Cancel
/// (`ScmSidebarView.svelte` focuses Cancel): Enter presses the focused
/// button, so Enter and Escape both cancel until the user moves to the
/// danger button. `card` is the stylesheet it follows.
#[allow(clippy::too_many_arguments)]
pub fn confirm_cancel_first(
    card: Card,
    title: String,
    body: Vec<Span>,
    ok: String,
    window: &mut Window,
    cx: &mut App,
    confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    modal::open(
        modal::Dialog {
            id: "confirm-dialog",
            card,
            icon: Icon::None,
            title,
            body: vec![Block::Message(body)],
            rows: vec![vec![
                Action::new("confirm-cancel", "Cancel", Kind::Secondary, None),
                Action::new("confirm-ok", ok, Kind::Danger, Some(Rc::new(confirm))),
            ]],
            initial: Some(0),
            enter: None,
            backdrop_closes: true,
            on_dismiss: None,
        },
        window,
        cx,
    );
}

/// The conflict prompt for `conflict`; `answer` receives the choice.
pub fn conflict_dialog(
    conflict: &Conflict,
    now_ms: i64,
    answer: Rc<dyn Fn(Answer)>,
) -> modal::Dialog {
    let (source, existing) = mutations::conflict_facts(conflict);
    let details = conflict_details(source, existing, now_ms);
    let mut body = vec![Block::Message(vec![
        Span::strong(conflict.file_name.clone()),
        Span::plain(" already exists in this folder."),
    ])];
    if !details.is_empty() {
        body.push(Block::Facts(
            details
                .into_iter()
                .map(|(label, facts)| (label.to_string(), facts))
                .collect(),
        ));
    }
    let rows: Vec<Vec<Action>> = conflict_buttons(conflict.remaining)
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|b| {
                    let (id, kind, choice) = match b {
                        ConflictButton::Replace => (
                            "conflict-replace",
                            Kind::Primary,
                            Answer::Replace { all: false },
                        ),
                        ConflictButton::Skip => (
                            "conflict-skip",
                            Kind::Secondary,
                            Answer::Skip { all: false },
                        ),
                        ConflictButton::ReplaceAll(_) => (
                            "conflict-replace-all",
                            Kind::Primary,
                            Answer::Replace { all: true },
                        ),
                        ConflictButton::SkipAll(_) => (
                            "conflict-skip-all",
                            Kind::Secondary,
                            Answer::Skip { all: true },
                        ),
                        ConflictButton::Cancel => ("conflict-cancel", Kind::Quiet, Answer::Cancel),
                    };
                    let answer = answer.clone();
                    let run: Callback = Rc::new(move |_, _| answer(choice));
                    Action::new(id, b.label(), kind, Some(run))
                })
                .collect()
        })
        .collect();
    let cancel = rows.iter().map(Vec::len).sum::<usize>() - 1;
    let dismiss = answer.clone();
    modal::Dialog {
        id: "conflict-dialog",
        card: Card::Conflict,
        icon: Icon::Caution,
        title: "File already exists".into(),
        body,
        rows,
        // The safe default: Cancel has focus, so Enter cancels.
        initial: Some(cancel),
        enter: None,
        backdrop_closes: false,
        on_dismiss: Some(Rc::new(move |_, _| dismiss(Answer::Cancel))),
    }
}

/// Opens the conflict prompt, after any already open have been answered
/// (first in, first out); the chosen answer is sent once on `tx`. Every
/// way of dismissing the dialog without a button answers `Cancel` (so does
/// closing it with [`modal::close`]: the channel drops).
pub fn ask_conflict(
    conflict: &Conflict,
    tx: oneshot::Sender<Answer>,
    window: &mut Window,
    cx: &mut App,
) -> ModalId {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let tx = RefCell::new(Some(tx));
    let answer: Rc<dyn Fn(Answer)> = Rc::new(move |answer| {
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(answer);
        }
    });
    modal::open_queued(conflict_dialog(conflict, now_ms, answer), window, cx)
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
    use super::{conflict_details, EntryFacts};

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
}
