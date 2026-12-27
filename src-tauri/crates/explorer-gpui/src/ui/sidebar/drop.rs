//! Bookmarks drag and drop (AUD-2; `FilesSidebarView.svelte`,
//! `use-sidebar-drag.svelte.ts`, `use-sidebar-file-drop.ts`): user
//! bookmarks reorder, folders dropped on Bookmarks pin, files dropped on a
//! bookmark row move into its folder, and Recent rows drag to be pinned.
//! What a drop does is `domain::bookmark_drop`; transfers go through the
//! active pane's transfer path like every other drop.
//!
//! A row draws its own ring under the drag (`drag_over`). The header's hint
//! and the insertion line are elements of their own, so they are drawn from
//! the drag in flight (`App::active_drag_value`) and where the last frame
//! drew the section and its rows.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::*;

use super::{BookmarkDrag, RowDrag};
use crate::domain::bookmark_drop::{self, Action, Source};
use crate::domain::trash_label::TRASH_NEEDS_FOLDER;
use crate::domain::wire;
use crate::model::mutations::drop_sources;
use crate::ui::app_state::AppState;
use crate::ui::mutations;
use crate::ui::pane::{folder_drop, EntryDrag, TrashDrag};
use crate::ui::workspace::WorkspaceView;

/// The Bookmarks section (`None`) or a drop-target row by its place in it,
/// as drawn.
type SeenBox = (Option<usize>, Bounds<Pixels>);

/// Where the last frame drew the section and its rows.
#[derive(Default, Clone)]
pub(super) struct Seen(Rc<RefCell<Vec<SeenBox>>>);

/// What of Bookmarks lies under the pointer.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Over {
    section: bool,
    row: Option<usize>,
}

impl Seen {
    /// What the pointer is over, from the last frame's bounds; starts
    /// recording this frame's.
    pub(super) fn over(&self, window: &Window) -> Over {
        let pointer = window.mouse_position();
        let mut over = Over::default();
        for (place, bounds) in self.0.take() {
            if bounds.contains(&pointer) {
                match place {
                    None => over.section = true,
                    row => over.row = row,
                }
            }
        }
        over
    }

    /// Records the section, or the row at `place` in it.
    pub(super) fn record(
        &self,
        place: Option<usize>,
    ) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
        let seen = self.0.clone();
        move |bounds, _, _| {
            let mut seen = seen.borrow_mut();
            seen.retain(|(p, _)| *p != place);
            seen.push((place, bounds));
        }
    }
}

impl Over {
    /// The section's outline and its header's `.drop-hint`, while a drag it
    /// may take is over it.
    pub(super) fn hint(self, cx: &App) -> Option<&'static str> {
        let source = active_source(cx).filter(|_| self.section)?;
        Some(bookmark_drop::hint(source, self.row.is_some()))
    }

    /// How the user bookmark `path` at `place` shows a reorder: whether it
    /// is the one dragged (`.dragging`), and whether that one would land on
    /// it (`.user-bookmark.drop-target`'s insertion line).
    pub(super) fn reorder(self, place: usize, path: &str, cx: &App) -> (bool, bool) {
        match cx.active_drag_value::<BookmarkDrag>() {
            Some(d) if d.row == RowDrag::Bookmark => {
                (d.path == path, d.path != path && self.row == Some(place))
            }
            _ => (false, false),
        }
    }
}

/// `.bookmark-drop-target.drop-target`: `el`, the row of folder `path`,
/// takes `ring` under a drag it has a use for. An entry drop that would
/// leave the folder unchanged has none (`refreshHover`'s `isNoOpDropPath`),
/// and a reorder draws its own line.
pub(super) fn ringed<E: InteractiveElement>(
    el: E,
    path: &str,
    ring: impl Fn(StyleRefinement) -> StyleRefinement + Copy + 'static,
) -> E {
    let folder = wire::native(path);
    el.drag_over::<EntryDrag>(move |s, d, _, _| {
        if !d.folder && drop_sources(d.paths(), &folder, true).is_empty() {
            s
        } else {
            ring(s)
        }
    })
    .drag_over::<TrashDrag>(move |s, _, _, _| ring(s))
    .drag_over::<ExternalPaths>(move |s, _, _, _| ring(s))
    .drag_over::<BookmarkDrag>(
        move |s, d, _, _| {
            if d.row == RowDrag::Recent {
                ring(s)
            } else {
                s
            }
        },
    )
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
        return (d.row == RowDrag::Recent).then_some(Source::Folders);
    }
    let paths = cx.active_drag_value::<ExternalPaths>()?.paths();
    Some(mutations::os_drag_kind(paths, cx))
}

/// Bookmarks the dragged folders; dragged files are never bookmarked
/// (`domain::bookmark_drop`). Into bookmark folder `folder`, if it names one;
/// else one that is a bookmark already stays where it is.
fn pin(paths: &[PathBuf], folder: Option<&str>, cx: &mut App) {
    let dirs: Vec<String> = paths
        .iter()
        .filter(|p| p.is_dir())
        .map(|p| wire::to_wire(p))
        .collect();
    pin_paths(&dirs, folder, cx);
}

/// The bookmark folder that holds the bookmark `path`: a folder dropped on it
/// is filed beside it.
fn holder(path: &str, cx: &App) -> Option<String> {
    AppState::get(cx).store.folder_of(path)
}

/// Whether what is dragged is a bookmark or a bookmark folder in a folder.
fn comes_out(d: &BookmarkDrag, cx: &App) -> bool {
    let folders = &AppState::get(cx).store.bookmark_folders;
    match d.row {
        RowDrag::Bookmark => holder(&d.path, cx).is_some(),
        RowDrag::Folder => folders
            .iter()
            .any(|f| f.name == d.path && f.parent.is_some()),
        _ => false,
    }
}

fn pin_paths(dirs: &[String], folder: Option<&str>, cx: &mut App) {
    if !dirs.is_empty() {
        AppState::update_store(cx, |s| {
            for d in dirs {
                match folder {
                    Some(_) => s.file_bookmark(d, folder),
                    None => {
                        s.add_bookmark(d);
                    }
                }
            }
        });
    }
}

/// The drag's cursor while a sidebar row is dragged
/// (`use-sidebar-drag.svelte.ts`): `copy` over Bookmarks for a Recent
/// folder, `move` for a reorder (the HTML5 drag's `dropEffect: move`), and
/// `not-allowed` elsewhere but over a pane it would split. Bookmarks
/// take no other row.
pub(super) fn drag_cursor(row: RowDrag, inside: bool) -> CursorStyle {
    match row {
        RowDrag::Recent if inside => CursorStyle::DragCopy,
        RowDrag::Bookmark | RowDrag::Folder if inside => CursorStyle::Move,
        _ => CursorStyle::OperationNotAllowed,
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
        move |source, paths, window, cx| match bookmark_drop::action(source, folder.is_some()) {
            Some(Action::Pin) => {
                let into = folder.as_deref().and_then(|onto| holder(onto, cx));
                pin(paths, into.as_deref(), cx);
                None
            }
            Some(Action::Transfer | Action::Restore) => {
                Some((ws.upgrade()?.read(cx).active_pane(), folder.clone()?))
            }
            None => {
                if source == Source::Trash {
                    mutations::trash_refused(TRASH_NEEDS_FOLDER, window, cx);
                }
                None
            }
        },
    );
    el.on_drop(move |d: &BookmarkDrag, _, cx| match (d.row, &row) {
        (RowDrag::Recent, row) => {
            let into = row.as_ref().and_then(|(_, onto)| holder(onto, cx));
            pin_paths(std::slice::from_ref(&d.path), into.as_deref(), cx)
        }
        (RowDrag::Bookmark, Some((RowDrag::Bookmark, onto))) => {
            AppState::update_store(cx, |s| s.move_bookmark_onto(&d.path, onto))
        }
        _ => {}
    })
}

/// Makes `el`, the bookmark folder `name`'s row, take bookmarks, recent
/// folders and dragged folders, each filed in it, with `ring` round it under
/// one (#2426).
pub(super) fn folder_target<E: InteractiveElement>(
    el: E,
    name: String,
    ring: impl Fn(StyleRefinement) -> StyleRefinement + Copy + 'static,
) -> E {
    let el = el
        .drag_over::<EntryDrag>(move |s, d, _, _| if d.folder { ring(s) } else { s })
        .drag_over::<ExternalPaths>(move |s, d, _, cx| {
            match mutations::os_drag_kind(d.paths(), cx) {
                Source::Folders => ring(s),
                _ => s,
            }
        })
        .drag_over::<BookmarkDrag>({
            let name = name.clone();
            move |s, d, _, cx| match d.row {
                RowDrag::Bookmark | RowDrag::Recent => ring(s),
                RowDrag::Folder if AppState::get(cx).store.folder_fits(&d.path, &name) => ring(s),
                _ => s,
            }
        });
    let folder = name.clone();
    let el = folder_drop(el, true, move |source, paths, window, cx| {
        match source {
            Source::Folders => pin(paths, Some(&folder), cx),
            Source::Trash => mutations::trash_refused(TRASH_NEEDS_FOLDER, window, cx),
            Source::Files | Source::OsFiles => {}
        }
        None
    });
    el.on_drop(move |d: &BookmarkDrag, _, cx| {
        AppState::update_store(cx, |s| match d.row {
            RowDrag::Bookmark | RowDrag::Recent => s.file_bookmark(&d.path, Some(&name)),
            RowDrag::Folder => s.file_folder(&d.path, Some(&name)),
            _ => {}
        });
    })
}

/// Makes `el`, the Bookmarks header, take a bookmark or a bookmark folder out
/// of the folder it is in, lit while one is over it, and pin a recent folder.
pub(super) fn header_target<E: InteractiveElement>(el: E, lit: Hsla) -> E {
    el.drag_over::<BookmarkDrag>(move |s, d, _, cx| match comes_out(d, cx) {
        true => s.bg(lit),
        false => s,
    })
    .on_drop(|d: &BookmarkDrag, _, cx| match d.row {
        RowDrag::Bookmark if comes_out(d, cx) => {
            AppState::update_store(cx, |s| s.file_bookmark(&d.path, None))
        }
        RowDrag::Folder if comes_out(d, cx) => {
            AppState::update_store(cx, |s| s.file_folder(&d.path, None))
        }
        RowDrag::Recent => pin_paths(std::slice::from_ref(&d.path), None, cx),
        _ => {}
    })
}
