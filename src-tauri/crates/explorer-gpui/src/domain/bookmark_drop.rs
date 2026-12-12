//! What a drop on the sidebar's Bookmarks does, and the hint it shows
//! (AUD-2; `bookmark-drop-feedback.ts`, `use-pointer-drag.svelte.ts`,
//! `use-sidebar-file-drop.ts`). A specific bookmark row keeps its identity:
//! folders dropped there pin, files go into its folder and Recycle Bin
//! entries restore into it. The section's other space only pins folders
//! (L:675, `src/lib/components/CLAUDE.md` § Drag and drop).
//!
//! Only folders pin, even when a folder leads a selection with files: the
//! WebView's pointer drag pins every path then, but its sidebar has no file
//! bookmark (every row is a folder that navigates, and the context menu
//! offers Add to Bookmarks for folders only), so a pinned file would be a
//! dead row.

/// What is being dragged, as a folder drop decides by it: the pressed
/// entry's kind (`dragState.current.kind`), Recycle Bin entries, or files
/// from an OS drag, which a drop copies (another app's, or this app's own
/// files from another window: `PaneView::drop_external`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Folders,
    Files,
    OsFiles,
    Trash,
}

/// What the drop does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Bookmark the dragged folders.
    Pin,
    /// Transfer the dragged files into the row's folder.
    Transfer,
    /// Restore the dragged bin entries into the row's folder (#1554).
    Restore,
}

/// The drop's action on a bookmark row (`on_row`) or the section's other
/// space; `None` where nothing happens.
pub fn action(source: Source, on_row: bool) -> Option<Action> {
    match (source, on_row) {
        (Source::Folders, _) => Some(Action::Pin),
        (Source::Files | Source::OsFiles, true) => Some(Action::Transfer),
        (Source::Trash, true) => Some(Action::Restore),
        (_, false) => None,
    }
}

/// `getBookmarkDropHint`: the hint states the drop's action for the source
/// kind; folders always say `Drop to pin`, even over a row (R:domain-07).
/// OS files say `Copy to bookmark`, since their drop copies (the WebView's
/// moves, and says `Move to bookmark`).
pub fn hint(source: Source, on_row: bool) -> &'static str {
    match (source, action(source, on_row)) {
        (_, Some(Action::Pin)) => "Drop to pin",
        (Source::OsFiles, Some(Action::Transfer)) => "Copy to bookmark",
        (_, Some(Action::Transfer)) => "Move to bookmark",
        (_, Some(Action::Restore)) => "Restore to bookmark",
        (Source::Trash, None) => "Drop on a bookmark to restore",
        (_, None) => "Drop not allowed",
    }
}

/// `reorderBookmarks(from, to)`, by the items rather than places taken at
/// the drag's start: `items` with `moved` taken out and put back where
/// `onto` stood; unchanged when either is missing.
pub fn reorder<T: Clone + PartialEq>(items: &[T], moved: &T, onto: &T) -> Vec<T> {
    let mut out = items.to_vec();
    let from = items.iter().position(|i| i == moved);
    let to = items.iter().position(|i| i == onto);
    if let (Some(from), Some(to)) = (from, to) {
        let moved = out.remove(from);
        out.insert(to, moved);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{action, hint, reorder, Action, Source};

    /// `bookmark-drop-feedback.test.ts`: the hint follows the source kind,
    /// not only the target.
    #[test]
    fn the_hint_states_the_action_for_the_source_kind() {
        assert_eq!(hint(Source::Folders, false), "Drop to pin");
        assert_eq!(hint(Source::Folders, true), "Drop to pin");
        assert_eq!(hint(Source::Files, true), "Move to bookmark");
        assert_eq!(hint(Source::Files, false), "Drop not allowed");
        assert_eq!(hint(Source::OsFiles, true), "Copy to bookmark");
        assert_eq!(hint(Source::OsFiles, false), "Drop not allowed");
        assert_eq!(hint(Source::Trash, true), "Restore to bookmark");
        assert_eq!(hint(Source::Trash, false), "Drop on a bookmark to restore");
    }

    #[test]
    fn rows_keep_their_identity_and_the_section_only_pins() {
        assert_eq!(action(Source::Folders, true), Some(Action::Pin));
        assert_eq!(action(Source::Folders, false), Some(Action::Pin));
        assert_eq!(action(Source::Files, true), Some(Action::Transfer));
        assert_eq!(action(Source::Files, false), None);
        assert_eq!(action(Source::OsFiles, true), Some(Action::Transfer));
        assert_eq!(action(Source::OsFiles, false), None);
        assert_eq!(action(Source::Trash, true), Some(Action::Restore));
        assert_eq!(action(Source::Trash, false), None);
    }

    #[test]
    fn reorder_moves_one_item_either_way_and_ignores_missing_ones() {
        let v = ["a", "b", "c", "d"];
        assert_eq!(reorder(&v, &"a", &"c"), ["b", "c", "a", "d"]);
        assert_eq!(reorder(&v, &"d", &"b"), ["a", "d", "b", "c"]);
        assert_eq!(reorder(&v, &"b", &"b"), v);
        assert_eq!(reorder(&v, &"x", &"a"), v);
        assert_eq!(reorder(&v, &"a", &"x"), v);
        assert_eq!(reorder::<&str>(&[], &"a", &"b"), Vec::<&str>::new());
    }
}
