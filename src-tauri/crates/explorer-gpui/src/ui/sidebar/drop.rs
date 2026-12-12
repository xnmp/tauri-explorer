//! Bookmarks drag and drop (AUD-2; `FilesSidebarView.svelte`,
//! `use-sidebar-drag.svelte.ts`, `use-sidebar-file-drop.ts`): user
//! bookmarks reorder, folders dropped on Bookmarks pin, files dropped on a
//! bookmark row move into its folder, and Recent rows drag to be pinned.
//! What a drop does is `domain::bookmark_drop`; transfers go through the
//! active pane's transfer path like every other drop.
//!
//! The header's hint and the row highlights are drawn from the drag in
//! flight (`App::active_drag_value`) and where the last frame drew the
//! section and its rows, because the hint is not on the hovered element.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::*;

use super::{BookmarkDrag, RowDrag};
use crate::domain::bookmark_drop::{self, Action, Source};
use crate::domain::wire;
use crate::ui::app_state::AppState;
use crate::ui::mutations;
use crate::ui::pane::{EntryDrag, TrashDrag};
use crate::ui::workspace::WorkspaceView;

/// A drop-target row as drawn: its box, kind and place in the section.
type SeenRow = (Bounds<Pixels>, RowDrag, usize);

/// Where the last frame drew the Bookmarks section and its drop-target
/// rows.
#[derive(Default, Clone)]
pub(super) struct Seen {
    section: Rc<Cell<Option<Bounds<Pixels>>>>,
    rows: Rc<RefCell<Vec<SeenRow>>>,
}

/// The drag feedback a frame draws.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Feedback {
    /// The section's outline and its header's `.drop-hint`.
    pub hint: Option<&'static str>,
    /// The drop-target row under the pointer, by its place in the section
    /// (`.drop-target`'s ring).
    pub ring: Option<usize>,
    /// The user bookmark being reordered (`.dragging`) and the one it would
    /// land on (`.user-bookmark.drop-target`'s insertion line).
    pub dragged: Option<usize>,
    pub insert_at: Option<usize>,
}

impl Seen {
    /// This frame's feedback, from the last frame's bounds; starts
    /// recording this frame's.
    pub(super) fn feedback(&self, window: &Window, cx: &App) -> Feedback {
        let pointer = window.mouse_position();
        let section = self.section.take();
        let rows = std::mem::take(&mut *self.rows.borrow_mut());
        let over = rows
            .iter()
            .find(|(b, _, _)| b.contains(&pointer))
            .map(|&(_, r, i)| (r, i));
        let over_section = section.is_some_and(|b| b.contains(&pointer));
        let dragged = cx.active_drag_value::<BookmarkDrag>().and_then(|d| d.index);
        let source = active_source(cx);
        Feedback {
            hint: source
                .filter(|&(_, section)| section && over_section)
                .map(|(s, _)| bookmark_drop::hint(s, over.is_some())),
            ring: over.filter(|_| source.is_some()).map(|(_, i)| i),
            dragged,
            insert_at: match (dragged, over) {
                (Some(from), Some((RowDrag::Bookmark(to), _))) if from != to => Some(to),
                _ => None,
            },
        }
    }

    pub(super) fn record_section(&self) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
        let cell = self.section.clone();
        move |b, _, _| cell.set(Some(b))
    }

    /// Records the row at place `i` in the section, whose kind is `row`.
    pub(super) fn record_row(
        &self,
        row: RowDrag,
        i: usize,
    ) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
        let rows = self.rows.clone();
        move |b, _, _| rows.borrow_mut().push((b, row, i))
    }
}

/// What the drag in flight drops on Bookmarks, and whether the section's
/// own space takes it (an OS drag from another app is taken by a row
/// only). `None` when Bookmarks take nothing from it.
fn active_source(cx: &App) -> Option<(Source, bool)> {
    if let Some(d) = cx.active_drag_value::<EntryDrag>() {
        return Some((entries_source(&d.paths), true));
    }
    if cx.active_drag_value::<TrashDrag>().is_some() {
        return Some((Source::Trash, true));
    }
    if cx
        .active_drag_value::<BookmarkDrag>()
        .is_some_and(|d| d.index.is_none())
    {
        return Some((Source::Folders, true));
    }
    let paths = cx.active_drag_value::<ExternalPaths>()?.paths();
    Some(external_source(paths, cx))
}

/// The drag's kind is its front entry's (`dragState.current.kind`).
fn entries_source(paths: &[PathBuf]) -> Source {
    if paths.first().is_some_and(|p| p.is_dir()) {
        Source::Folders
    } else {
        Source::Files
    }
}

/// An OS drag: this app's own (from another window) acts as an entry drag
/// (L:675's cross-window kind); one from another app only transfers into a
/// row's folder.
fn external_source(paths: &[PathBuf], cx: &App) -> (Source, bool) {
    if mutations::is_app_drag(paths, cx) {
        (entries_source(paths), true)
    } else {
        (Source::Files, false)
    }
}

/// Bookmarks the dragged folders; dragged files are never bookmarked.
fn pin(paths: &[PathBuf], cx: &mut App) {
    let dirs: Vec<String> = paths
        .iter()
        .filter(|p| p.is_dir())
        .map(|p| wire::to_wire(p))
        .collect();
    if !dirs.is_empty() {
        AppState::update_store(cx, |s| {
            for d in &dirs {
                s.add_bookmark(d);
            }
        });
    }
}

/// The drag's cursor while a sidebar row is dragged
/// (`use-sidebar-drag.svelte.ts`): `copy` over Bookmarks for a Recent
/// folder, the arrow for a reorder, and `not-allowed` elsewhere.
pub(super) fn drag_cursor(reorder: bool, inside: bool) -> CursorStyle {
    match (inside, reorder) {
        (false, _) => CursorStyle::OperationNotAllowed,
        (true, false) => CursorStyle::DragCopy,
        (true, true) => CursorStyle::Arrow,
    }
}

/// Makes `el` (the Bookmarks section, or with `row` one of its drop-target
/// rows, `path` its folder) take drops. A row's drop stops there, so the
/// section's own handling is for its other space.
pub(super) fn drop_target<E: InteractiveElement>(
    el: E,
    row: Option<(RowDrag, String)>,
    cx: &mut Context<WorkspaceView>,
) -> E {
    let on_row = row.is_some();
    let (entries, trash, bookmark, external) = (row.clone(), row.clone(), row.clone(), row);
    el.on_drop(cx.listener(move |ws, d: &EntryDrag, w, cx| {
        if on_row {
            cx.stop_propagation();
        }
        let row = entries.as_ref().map(|(_, p)| p.as_str());
        match bookmark_drop::action(entries_source(&d.paths), on_row) {
            Some(Action::Pin) => {
                mutations::drag_ended(cx);
                pin(&d.paths, cx);
            }
            Some(Action::Transfer) => {
                let dest = row.unwrap_or_default().to_string();
                ws.active_pane()
                    .update(cx, |p, cx| p.drop_into_folder(d, &dest, w, cx));
            }
            _ => mutations::drag_ended(cx),
        }
        cx.notify();
    }))
    .on_drop(cx.listener(move |ws, d: &TrashDrag, w, cx| {
        // Bin entries restore into a bookmark's folder, never pin (#1554).
        if let Some((_, path)) = &trash {
            cx.stop_propagation();
            let dest = path.clone();
            ws.active_pane()
                .update(cx, |p, cx| p.restore_dropped(d, dest, w, cx));
        }
    }))
    .on_drop(cx.listener(move |_, d: &BookmarkDrag, _, cx| {
        if on_row {
            cx.stop_propagation();
        }
        match (d.index, bookmark.as_ref().map(|(r, _)| *r)) {
            (None, _) => AppState::update_store(cx, |s| {
                s.add_bookmark(&d.path);
            }),
            (Some(from), Some(RowDrag::Bookmark(to))) if from != to => {
                AppState::update_store(cx, |s| {
                    s.bookmarks = bookmark_drop::reorder(&s.bookmarks, from, to)
                })
            }
            _ => {}
        }
        cx.notify();
    }))
    .on_drop(cx.listener(move |ws, p: &ExternalPaths, w, cx| {
        if on_row {
            cx.stop_propagation();
        }
        let paths = p.paths().to_vec();
        let (source, _) = external_source(&paths, cx);
        match bookmark_drop::action(source, on_row) {
            Some(Action::Pin) => {
                mutations::drag_ended(cx);
                pin(&paths, cx);
            }
            Some(Action::Transfer) => {
                let dest = wire::native(external.as_ref().map_or("", |(_, p)| p));
                ws.active_pane()
                    .update(cx, |pane, cx| pane.drop_external(paths, dest, w, cx));
            }
            _ => {
                mutations::claim_app_drag(&paths, cx);
            }
        }
        cx.notify();
    }))
}
