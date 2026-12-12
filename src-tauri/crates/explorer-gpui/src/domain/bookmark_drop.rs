//! What a drop on the sidebar's Bookmarks does, and the hint it shows
//! (AUD-2; `bookmark-drop-feedback.ts`, `use-pointer-drag.svelte.ts`,
//! `use-sidebar-file-drop.ts`). A specific bookmark row keeps its identity:
//! folders dropped there pin, files move into its folder and Recycle Bin
//! entries restore into it. The section's other space only pins folders
//! (L:675, `src/lib/components/CLAUDE.md` § Drag and drop).

/// What is being dragged, as the drop decides by it: the drag's front
/// entry's kind (`dragState.current.kind`), or Recycle Bin entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Folders,
    Files,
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
        (Source::Files, true) => Some(Action::Transfer),
        (Source::Trash, true) => Some(Action::Restore),
        (_, false) => None,
    }
}

/// `getBookmarkDropHint`: the hint states the drop's action for the source
/// kind; folders always say `Drop to pin`, even over a row (R:domain-07).
pub fn hint(source: Source, on_row: bool) -> &'static str {
    match (source, action(source, on_row)) {
        (_, Some(Action::Pin)) => "Drop to pin",
        (_, Some(Action::Transfer)) => "Move to bookmark",
        (_, Some(Action::Restore)) => "Restore to bookmark",
        (Source::Trash, None) => "Drop on a bookmark to restore",
        (_, None) => "Drop not allowed",
    }
}

/// `reorderBookmarks(from, to)`: `items` with the one at `from` taken out
/// and put back at `to`; unchanged when either index is out of range.
pub fn reorder<T: Clone>(items: &[T], from: usize, to: usize) -> Vec<T> {
    let mut out = items.to_vec();
    if from < out.len() && to < out.len() {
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
        assert_eq!(hint(Source::Trash, true), "Restore to bookmark");
        assert_eq!(hint(Source::Trash, false), "Drop on a bookmark to restore");
    }

    #[test]
    fn rows_keep_their_identity_and_the_section_only_pins() {
        assert_eq!(action(Source::Folders, true), Some(Action::Pin));
        assert_eq!(action(Source::Folders, false), Some(Action::Pin));
        assert_eq!(action(Source::Files, true), Some(Action::Transfer));
        assert_eq!(action(Source::Files, false), None);
        assert_eq!(action(Source::Trash, true), Some(Action::Restore));
        assert_eq!(action(Source::Trash, false), None);
    }

    #[test]
    fn reorder_moves_one_item_either_way_and_ignores_bad_indices() {
        let v = ["a", "b", "c", "d"];
        assert_eq!(reorder(&v, 0, 2), ["b", "c", "a", "d"]);
        assert_eq!(reorder(&v, 3, 1), ["a", "d", "b", "c"]);
        assert_eq!(reorder(&v, 1, 1), v);
        assert_eq!(reorder(&v, 4, 0), v);
        assert_eq!(reorder(&v, 0, 9), v);
        assert_eq!(reorder::<&str>(&[], 0, 0), Vec::<&str>::new());
    }
}
