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
use crate::model::mutations::drop_sources;
use crate::ui::app_state::AppState;
use crate::ui::mutations;
use crate::ui::pane::{folder_drop, EntryDrag, TrashDrag};
use crate::ui::workspace::WorkspaceView;

/// A drop-target row as drawn.
struct SeenRow {
    bounds: Bounds<Pixels>,
    kind: RowDrag,
    /// Its place in the section.
    place: usize,
    path: String,
}

/// Where the last frame drew the Bookmarks section and its drop-target
/// rows.
#[derive(Default, Clone)]
pub(super) struct Seen {
    section: Rc<Cell<Option<Bounds<Pixels>>>>,
    rows: Rc<RefCell<Vec<SeenRow>>>,
}

/// The drag feedback a frame draws.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Feedback {
    /// The section's outline and its header's `.drop-hint`.
    pub hint: Option<&'static str>,
    /// The drop-target row under the pointer, by its place in the section
    /// (`.drop-target`'s ring).
    pub ring: Option<usize>,
    /// The user bookmark being reordered (`.dragging`), by its path, and
    /// the place of the one it would land on
    /// (`.user-bookmark.drop-target`'s insertion line).
    pub dragged: Option<String>,
    pub insert_at: Option<usize>,
}

impl Seen {
    /// This frame's feedback, from the last frame's bounds; starts
    /// recording this frame's.
    pub(super) fn feedback(&self, window: &Window, cx: &App) -> Feedback {
        let pointer = window.mouse_position();
        let section = self.section.take();
        let rows = std::mem::take(&mut *self.rows.borrow_mut());
        let over = rows.iter().find(|r| r.bounds.contains(&pointer));
        let over_section = section.is_some_and(|b| b.contains(&pointer));
        let dragged = cx
            .active_drag_value::<BookmarkDrag>()
            .filter(|d| d.reorders)
            .map(|d| d.path.clone());
        let source = active_source(cx);
        // `refreshHover`: no ring on a row an entry drop would leave
        // unchanged (`isNoOpDropPath`).
        let idle = |row: &SeenRow| {
            cx.active_drag_value::<EntryDrag>().is_some_and(|d| {
                !d.folder && drop_sources(&d.paths, &wire::native(&row.path), true).is_empty()
            })
        };
        Feedback {
            hint: source
                .filter(|_| over_section)
                .map(|s| bookmark_drop::hint(s, over.is_some())),
            ring: over
                .filter(|r| source.is_some() && !idle(r))
                .map(|r| r.place),
            insert_at: over
                .filter(|r| r.kind == RowDrag::Bookmark)
                .filter(|r| dragged.as_ref().is_some_and(|p| *p != r.path))
                .map(|r| r.place),
            dragged,
        }
    }

    pub(super) fn record_section(&self) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
        let cell = self.section.clone();
        move |b, _, _| cell.set(Some(b))
    }

    /// Records the row at `place` in the section: its kind and folder. The
    /// last prepaint wins: the sidebar may lay a build out and discard it
    /// for its gutter (`scrollbar::auto_gutter`).
    pub(super) fn record_row(
        &self,
        kind: RowDrag,
        place: usize,
        path: String,
    ) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
        let rows = self.rows.clone();
        move |bounds, _, _| {
            let mut rows = rows.borrow_mut();
            rows.retain(|r| r.place != place);
            rows.push(SeenRow {
                bounds,
                kind,
                place,
                path,
            })
        }
    }
}

/// What the drag in flight drops on Bookmarks; `None` when they take
/// nothing from it (a bookmark being reordered draws its own feedback).
fn active_source(cx: &App) -> Option<Source> {
    if let Some(d) = cx.active_drag_value::<EntryDrag>() {
        return Some(d.kind());
    }
    if cx.active_drag_value::<TrashDrag>().is_some() {
        return Some(Source::Trash);
    }
    if let Some(d) = cx.active_drag_value::<BookmarkDrag>() {
        return (!d.reorders).then_some(Source::Folders);
    }
    let paths = cx.active_drag_value::<ExternalPaths>()?.paths();
    Some(mutations::os_drag_kind(paths, cx))
}

/// Bookmarks the dragged folders; dragged files are never bookmarked
/// (`domain::bookmark_drop`).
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
/// folder, `move` for a reorder (the HTML5 drag's `dropEffect: move`), and
/// `not-allowed` elsewhere.
pub(super) fn drag_cursor(reorder: bool, inside: bool) -> CursorStyle {
    match (inside, reorder) {
        (false, _) => CursorStyle::OperationNotAllowed,
        (true, false) => CursorStyle::DragCopy,
        (true, true) => CursorStyle::Move,
    }
}

/// Makes `el` (the Bookmarks section, or with `row` one of its drop-target
/// rows: its kind and folder) take drops, as `bookmark_drop::action` says:
/// pins through the store, transfers and restores through the active pane
/// like every folder drop. A row's drop stops there, so the section's own
/// handling is for its other space.
pub(super) fn drop_target<E: InteractiveElement>(
    el: E,
    row: Option<(RowDrag, String)>,
    cx: &mut Context<WorkspaceView>,
) -> E {
    let ws = cx.weak_entity();
    let folder = row.as_ref().map(|(_, p)| p.clone());
    let el = folder_drop(
        el,
        true,
        move |source, paths, _, cx| match bookmark_drop::action(source, folder.is_some())? {
            Action::Pin => {
                pin(paths, cx);
                None
            }
            Action::Transfer | Action::Restore => {
                Some((ws.upgrade()?.read(cx).active_pane(), folder.clone()?))
            }
        },
    );
    el.on_drop(move |d: &BookmarkDrag, _, cx| match &row {
        _ if !d.reorders => AppState::update_store(cx, |s| {
            s.add_bookmark(&d.path);
        }),
        Some((RowDrag::Bookmark, onto)) => AppState::update_store(cx, |s| {
            s.bookmarks = bookmark_drop::reorder(&s.bookmarks, &d.path, onto)
        }),
        _ => {}
    })
}
