//! Keyboard movement in the file views. Port of
//! `src/lib/domain/file-list-navigation.ts` (`resolveFileListMove`) for the
//! classic layouts (Details rows, row-major List and Tiles grids).

use super::selection::SelectionChange;

/// PageUp/PageDown distance in visual lines, shared by every grid view.
pub const PAGE_LINES: usize = 10;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Details,
    List,
    Tiles,
}

impl ViewMode {
    pub const ALL: [ViewMode; 3] = [ViewMode::Details, ViewMode::List, ViewMode::Tiles];

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Details => "Details",
            ViewMode::List => "List",
            ViewMode::Tiles => "Tiles",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NavModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavLayout {
    pub view: ViewMode,
    /// Items per visual row (1 for Details).
    pub columns: usize,
    pub count: usize,
    /// Current cursor, `None` when nothing is focused yet.
    pub cursor: Option<usize>,
    /// Yazi navigation (default on): in Details and one-column List, plain
    /// Left goes to the parent and Right enters the folder under the cursor.
    pub yazi: bool,
    /// Whether the row under the cursor is a directory.
    pub cursor_is_dir: bool,
}

/// What a navigation key resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavOutcome {
    Focus(FocusMove),
    /// Yazi Left: go to the parent directory.
    Parent,
    /// Yazi Right on a directory: open it.
    Open(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusMove {
    pub index: usize,
    pub change: SelectionChange,
}

/// Port of `resolveFileListMove`: `None` when the key does nothing here
/// (Alt-modified keys belong to pane focus and history).
pub fn resolve_nav(key: NavKey, mods: NavModifiers, layout: NavLayout) -> Option<NavOutcome> {
    if mods.alt || layout.cursor.is_some_and(|c| c >= layout.count) {
        return None;
    }
    let columns = layout.columns.max(1);
    let row_view =
        layout.view == ViewMode::Details || (layout.view == ViewMode::List && columns == 1);
    if layout.yazi && row_view && !mods.ctrl && !mods.shift {
        match (key, layout.cursor) {
            (NavKey::Left, _) => return Some(NavOutcome::Parent),
            (NavKey::Right, Some(c)) if layout.cursor_is_dir => return Some(NavOutcome::Open(c)),
            _ => {}
        }
    }
    resolve_move(key, mods, layout).map(NavOutcome::Focus)
}

/// The focus move for `key` ignoring Yazi parent/open semantics.
pub fn resolve_move(key: NavKey, mods: NavModifiers, layout: NavLayout) -> Option<FocusMove> {
    if mods.alt || layout.count == 0 {
        return None;
    }
    if layout.cursor.is_some_and(|c| c >= layout.count) {
        return None;
    }
    let columns = layout.columns.max(1);
    let details = layout.view == ViewMode::Details;
    let row_step = if details { 1 } else { columns };
    let index = match key {
        // Only Ctrl+Home/End move in the grid views; plain Home/End are
        // left to the scroll container (file-list-navigation.ts:56).
        NavKey::Home | NavKey::End if mods.ctrl => edge(key, layout.count),
        NavKey::Home | NavKey::End => return None,
        NavKey::Left | NavKey::Right if details => return None,
        NavKey::Up | NavKey::Down | NavKey::Left | NavKey::Right => {
            let step = if matches!(key, NavKey::Left | NavKey::Right) {
                1
            } else {
                row_step
            };
            let forward = matches!(key, NavKey::Down | NavKey::Right);
            match layout.cursor {
                None => 0,
                Some(c) if forward => {
                    let next = c + step;
                    if next >= layout.count {
                        return None;
                    }
                    next
                }
                Some(c) => c.checked_sub(step)?,
            }
        }
        NavKey::PageUp | NavKey::PageDown if mods.ctrl => return None,
        NavKey::PageUp | NavKey::PageDown => {
            let page = PAGE_LINES * row_step;
            match layout.cursor {
                None => 0,
                Some(c) if key == NavKey::PageDown => (c + page).min(layout.count - 1),
                Some(c) => c.saturating_sub(page),
            }
        }
    };
    let arrow = matches!(
        key,
        NavKey::Up | NavKey::Down | NavKey::Left | NavKey::Right
    );
    let change = if mods.shift {
        SelectionChange::Extend
    } else if mods.ctrl && arrow {
        SelectionChange::Preserve
    } else {
        SelectionChange::Replace
    };
    Some(FocusMove { index, change })
}

/// Folder Peek List (column flow, `list-column-flow.ts`): entries fill each
/// column top to bottom. Up/Down move within the column without spilling,
/// Left/Right move to the same row of the neighbouring column (clamped to the
/// last entry), plain Home/End go to the first/last entry, Page keys move by
/// `page_columns` whole columns.
pub fn resolve_column_flow_move(
    key: NavKey,
    mods: NavModifiers,
    count: usize,
    rows_per_column: usize,
    page_columns: usize,
    cursor: Option<usize>,
) -> Option<FocusMove> {
    if mods.alt || count == 0 || cursor.is_some_and(|c| c >= count) {
        return None;
    }
    let rows = rows_per_column.max(1);
    let index = match (key, cursor) {
        (NavKey::Home, _) => 0,
        (NavKey::End, _) => count - 1,
        (_, None) => 0,
        (NavKey::Up, Some(c)) => {
            if c % rows == 0 {
                return None;
            }
            c - 1
        }
        (NavKey::Down, Some(c)) => {
            if c % rows == rows - 1 || c + 1 >= count {
                return None;
            }
            c + 1
        }
        (NavKey::Left, Some(c)) => c.checked_sub(rows)?,
        (NavKey::Right, Some(c)) => {
            if c / rows == (count - 1) / rows {
                return None;
            }
            (c + rows).min(count - 1)
        }
        (NavKey::PageUp, Some(c)) => c.saturating_sub(rows * page_columns.max(1)),
        (NavKey::PageDown, Some(c)) => (c + rows * page_columns.max(1)).min(count - 1),
    };
    let arrow = matches!(
        key,
        NavKey::Up | NavKey::Down | NavKey::Left | NavKey::Right
    );
    let change = if mods.shift {
        SelectionChange::Extend
    } else if mods.ctrl && arrow {
        SelectionChange::Preserve
    } else {
        SelectionChange::Replace
    };
    Some(FocusMove { index, change })
}

fn edge(key: NavKey, count: usize) -> usize {
    if key == NavKey::Home {
        0
    } else {
        count - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(view: ViewMode, columns: usize, count: usize, cursor: Option<usize>) -> NavLayout {
        NavLayout {
            view,
            columns,
            count,
            cursor,
            yazi: false,
            cursor_is_dir: false,
        }
    }
    const NONE: NavModifiers = NavModifiers {
        ctrl: false,
        shift: false,
        alt: false,
    };

    fn idx(key: NavKey, mods: NavModifiers, l: NavLayout) -> Option<usize> {
        resolve_move(key, mods, l).map(|m| m.index)
    }

    /// `76ceaea96`: Ctrl/Alt+PageUp/Down are not file navigation (they
    /// belong to tab switching and other commands); plain and Shift pages move.
    #[test]
    fn modified_page_keys_are_not_file_navigation() {
        for view in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
            let l = layout(view, 3, 60, Some(30));
            for key in [NavKey::PageUp, NavKey::PageDown] {
                for mods in [
                    NavModifiers { ctrl: true, ..NONE },
                    NavModifiers { alt: true, ..NONE },
                ] {
                    assert_eq!(resolve_nav(key, mods, l), None, "{view:?} {key:?} {mods:?}");
                }
                assert!(idx(key, NONE, l).is_some(), "{view:?} {key:?}");
                let shift = NavModifiers {
                    shift: true,
                    ..NONE
                };
                assert!(idx(key, shift, l).is_some(), "{view:?} {key:?} shift");
            }
        }
    }

    #[test]
    fn details_moves_by_rows_and_ignores_horizontal() {
        let l = layout(ViewMode::Details, 4, 20, Some(5));
        assert_eq!(idx(NavKey::Down, NONE, l), Some(6));
        assert_eq!(idx(NavKey::Up, NONE, l), Some(4));
        assert_eq!(idx(NavKey::Left, NONE, l), None);
        assert_eq!(idx(NavKey::PageDown, NONE, l), Some(15));
        assert_eq!(idx(NavKey::PageUp, NONE, l), Some(0));
    }

    #[test]
    fn grid_views_step_by_columns_and_stop_at_edges() {
        let l = layout(ViewMode::Tiles, 4, 10, Some(5));
        assert_eq!(idx(NavKey::Down, NONE, l), Some(9));
        assert_eq!(idx(NavKey::Up, NONE, l), Some(1));
        assert_eq!(idx(NavKey::Right, NONE, l), Some(6));
        assert_eq!(
            idx(NavKey::Down, NONE, layout(ViewMode::Tiles, 4, 10, Some(7))),
            None
        );
        assert_eq!(
            idx(NavKey::Up, NONE, layout(ViewMode::List, 4, 10, Some(2))),
            None
        );
        assert_eq!(
            idx(
                NavKey::PageDown,
                NONE,
                layout(ViewMode::List, 3, 100, Some(0))
            ),
            Some(30)
        );
    }

    #[test]
    fn first_key_focuses_the_first_row() {
        assert_eq!(
            idx(NavKey::Down, NONE, layout(ViewMode::Details, 1, 3, None)),
            Some(0)
        );
        let ctrl = NavModifiers { ctrl: true, ..NONE };
        assert_eq!(
            idx(NavKey::End, ctrl, layout(ViewMode::Details, 1, 3, None)),
            Some(2)
        );
        assert_eq!(
            idx(NavKey::End, NONE, layout(ViewMode::Details, 1, 3, Some(0))),
            None
        );
    }

    #[test]
    fn modifiers_pick_the_selection_change() {
        let l = layout(ViewMode::Details, 1, 5, Some(2));
        let shift = NavModifiers {
            shift: true,
            ..NONE
        };
        let ctrl = NavModifiers { ctrl: true, ..NONE };
        assert_eq!(
            resolve_move(NavKey::Down, shift, l).unwrap().change,
            SelectionChange::Extend
        );
        assert_eq!(
            resolve_move(NavKey::Down, ctrl, l).unwrap().change,
            SelectionChange::Preserve
        );
        assert_eq!(
            resolve_move(NavKey::End, ctrl, l).unwrap(),
            FocusMove {
                index: 4,
                change: SelectionChange::Replace
            }
        );
        assert_eq!(
            resolve_move(NavKey::Down, NavModifiers { alt: true, ..NONE }, l),
            None
        );
    }

    #[test]
    fn yazi_left_goes_up_and_right_enters_directories() {
        let mut l = layout(ViewMode::Details, 1, 5, Some(2));
        l.yazi = true;
        assert_eq!(resolve_nav(NavKey::Left, NONE, l), Some(NavOutcome::Parent));
        assert_eq!(
            resolve_nav(NavKey::Right, NONE, l),
            None,
            "Right on a file does nothing in Details"
        );
        l.cursor_is_dir = true;
        assert_eq!(
            resolve_nav(NavKey::Right, NONE, l),
            Some(NavOutcome::Open(2))
        );
        let shift = NavModifiers {
            shift: true,
            ..NONE
        };
        assert_eq!(
            resolve_nav(NavKey::Left, shift, l),
            None,
            "modified arrows keep classic semantics"
        );
        let tiles = NavLayout {
            view: ViewMode::Tiles,
            columns: 4,
            ..l
        };
        assert!(matches!(
            resolve_nav(NavKey::Left, NONE, tiles),
            Some(NavOutcome::Focus(_))
        ));
        assert!(resolve_nav(NavKey::Left, NONE, layout(ViewMode::Details, 1, 0, None)).is_none());
    }

    #[test]
    fn column_flow_moves_within_and_across_columns() {
        let f = |k, c| resolve_column_flow_move(k, NONE, 10, 4, 1, c).map(|m| m.index);
        // columns: [0..4] [4..8] [8..10]
        assert_eq!(f(NavKey::Down, Some(2)), Some(3));
        assert_eq!(
            f(NavKey::Down, Some(3)),
            None,
            "no spill into the next column"
        );
        assert_eq!(f(NavKey::Up, Some(4)), None);
        assert_eq!(f(NavKey::Right, Some(1)), Some(5));
        assert_eq!(
            f(NavKey::Right, Some(7)),
            Some(9),
            "clamped to the last entry"
        );
        assert_eq!(f(NavKey::Right, Some(9)), None);
        assert_eq!(f(NavKey::Left, Some(2)), None);
        assert_eq!(f(NavKey::Home, Some(6)), Some(0));
        assert_eq!(f(NavKey::End, None), Some(9));
        assert_eq!(f(NavKey::PageDown, Some(0)), Some(4));
        assert_eq!(f(NavKey::Down, Some(9)), None);
        assert_eq!(
            resolve_column_flow_move(NavKey::Down, NONE, 0, 4, 1, None),
            None
        );
    }

    #[test]
    fn malformed_layouts_are_rejected() {
        assert_eq!(
            idx(NavKey::Down, NONE, layout(ViewMode::Details, 1, 0, None)),
            None
        );
        assert_eq!(
            idx(NavKey::Down, NONE, layout(ViewMode::Details, 1, 3, Some(9))),
            None
        );
        assert_eq!(
            idx(NavKey::Down, NONE, layout(ViewMode::Tiles, 0, 3, Some(0))),
            Some(1)
        );
    }
}
