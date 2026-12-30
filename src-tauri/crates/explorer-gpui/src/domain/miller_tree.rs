//! The last Miller column as a folder tree (#2625): where its root is, its
//! rows, its depth lines and its keys. The root stays while the user moves
//! about in the tree and the file list, and is taken anew when they jump.

use super::miller::{self, visible, ColumnEntry, ColumnSpec};
use crate::domain::folder_peek::BranchEnd;
use crate::domain::paths;

/// How a pane came to a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Move {
    /// From the tree, the file list, or Up: the root stays if it can.
    Browse,
    /// Any other way: a breadcrumb, a bookmark, a typed path.
    #[default]
    Jump,
    /// "Open as Root": the folder is the root.
    Root,
}

/// The root that shows `path` in its parent: the last of its columns. A
/// folder that has none (`miller::columns`) has no tree either.
pub fn root_around(path: &str) -> Option<String> {
    let nearest = miller::columns(path, 1).pop()?;
    Some(nearest.path)
}

/// The root to keep once a pane with `root` has gone to `path`; `None` for
/// the one around it.
pub fn root_after(root: Option<&str>, path: &str, how: Move) -> Option<String> {
    match how {
        Move::Root => Some(path.to_string()),
        Move::Browse => root
            .filter(|root| paths::is_within(path, root))
            .map(str::to_string),
        Move::Jump => None,
    }
}

/// The columns of a pane at `path` with `layers` of them, the last one the
/// tree under `root`: the ones before it lead to the root.
pub fn columns(root: &str, path: &str, layers: u8) -> Vec<ColumnSpec> {
    let mut columns = miller::columns(root, layers.saturating_sub(1));
    columns.push(ColumnSpec {
        name: paths::basename(root).to_string(),
        path: root.to_string(),
        active_child: path.to_string(),
    });
    columns
}

/// The folders between `root` and `path`, outermost first, `root` and `path`
/// left out: what must be open for `path` to have a row.
pub fn parents_below(root: &str, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = path.to_string();
    while let Some(parent) = paths::parent(&at) {
        if parent == root || !paths::is_within(&parent, root) || parent.len() >= at.len() {
            break;
        }
        out.push(parent.clone());
        at = parent;
    }
    out.reverse();
    out
}

/// What decides which folders of a level show, by the level's folder.
pub struct Filter<'a> {
    pub show_hidden: bool,
    pub hide_empty: bool,
    pub manually_hidden: &'a dyn Fn(&str, &str) -> bool,
    pub is_empty: &'a dyn Fn(&str) -> Option<bool>,
}

/// One folder of the tree as it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub entry: ColumnEntry,
    /// The root's own folders are at 0.
    pub depth: usize,
    pub open: bool,
}

/// The tree's rows under `root`. `listing` gives a level's folders, none until
/// they are read. `current` and what leads to it show whether empty or not.
pub fn rows<'a>(
    root: &str,
    listing: &dyn Fn(&str) -> Option<&'a [ColumnEntry]>,
    is_open: &dyn Fn(&str) -> bool,
    current: &str,
    filter: &Filter,
) -> Vec<Row> {
    let mut out = Vec::new();
    let mut levels = vec![(root.to_string(), 0)];
    level(&mut levels, &mut out, listing, is_open, current, filter);
    out
}

/// A link to a folder above itself opens no deeper than this.
const DEEPEST: usize = 64;

fn level<'a>(
    path: &mut Vec<(String, usize)>,
    out: &mut Vec<Row>,
    listing: &dyn Fn(&str) -> Option<&'a [ColumnEntry]>,
    is_open: &dyn Fn(&str) -> bool,
    current: &str,
    filter: &Filter,
) {
    let Some((folder, depth)) = path.last().cloned() else {
        return;
    };
    let Some(entries) = listing(&folder) else {
        return;
    };
    let on_path = (entries.iter())
        .find(|e| paths::is_within(current, &e.path))
        .map_or("", |e| e.path.as_str());
    let shown = visible(
        entries,
        filter.show_hidden,
        |name| (filter.manually_hidden)(&folder, name),
        filter.hide_empty,
        filter.is_empty,
        on_path,
    );
    for entry in shown {
        let open = is_open(&entry.path) && depth < DEEPEST;
        out.push(Row {
            entry: entry.clone(),
            depth,
            open,
        });
        if open {
            path.push((entry.path.clone(), depth + 1));
            level(path, out, listing, is_open, current, filter);
            path.pop();
        }
    }
}

/// Every open folder whose parents up to `root` are open too: the levels the
/// tree lists, `root` first.
pub fn levels(root: &str, open: impl IntoIterator<Item = String>) -> Vec<String> {
    let all: std::collections::HashSet<String> = open.into_iter().collect();
    let mut shown: Vec<String> = (all.iter())
        .filter(|path| *path != root && paths::is_within(path, root))
        .filter(|path| parents_below(root, path).iter().all(|p| all.contains(p)))
        .cloned()
        .collect();
    shown.sort();
    shown.insert(0, root.to_string());
    shown
}

/// Where the pane's folder is in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Here {
    /// It is the root: the column's header is lit.
    Root,
    Row(usize),
    /// Inside the closed folder at this row, which is outlined.
    Inside(usize),
    /// Not listed (yet).
    Nowhere,
}

pub fn here(rows: &[Row], root: &str, current: &str) -> Here {
    if current == root {
        return Here::Root;
    }
    // The deepest row on the way is the last: parents come first.
    match (rows.iter()).rposition(|r| paths::is_within(current, &r.entry.path)) {
        Some(at) if rows[at].entry.path == current => Here::Row(at),
        Some(at) => Here::Inside(at),
        None => Here::Nowhere,
    }
}

/// The row whose depth line is the brighter one, as VS Code picks it: `at`
/// itself while it is open over folders, else its parent. `None` for the
/// root's own folders, which hang from no line.
pub fn active_group(rows: &[Row], at: usize) -> Option<usize> {
    let row = rows.get(at)?;
    let has_children = rows.get(at + 1).is_some_and(|next| next.depth > row.depth);
    if row.open && has_children {
        return Some(at);
    }
    parent_of(rows, at)
}

/// The row that holds the row `at`.
pub fn parent_of(rows: &[Row], at: usize) -> Option<usize> {
    let depth = rows.get(at)?.depth;
    rows[..at].iter().rposition(|r| r.depth < depth)
}

/// Whether row `at` is among the folders under row `group`.
pub fn in_group(rows: &[Row], group: usize, at: usize) -> bool {
    at > group
        && rows[group + 1..=at]
            .iter()
            .all(|r| r.depth > rows[group].depth)
}

/// A depth line that crosses a row, from the folder `depth` levels in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub depth: usize,
    /// It is the line of the group the pane is in.
    pub active: bool,
    /// How far a line that ends at the last child goes; `None` past it.
    pub end: Option<BranchEnd>,
}

/// The lines that cross the row `at`: one for each folder it is in, `lit`
/// being the row whose group the pane is in ([`active_group`]).
pub fn lines(rows: &[Row], at: usize, lit: Option<usize>) -> Vec<Line> {
    (0..rows[at].depth)
        .map(|depth| {
            let more = (rows[at + 1..].iter())
                .take_while(|r| r.depth > depth)
                .any(|r| r.depth == depth + 1);
            Line {
                depth,
                active: lit.is_some_and(|g| rows[g].depth == depth && in_group(rows, g, at)),
                end: if more {
                    Some(BranchEnd::Below)
                } else {
                    (rows[at].depth == depth + 1).then_some(BranchEnd::Here)
                },
            }
        })
        .collect()
}

/// A key pressed in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Home,
    End,
    Left,
    Right,
}

/// What a key does from the row `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    To(usize),
    Toggle(usize),
    Nothing,
}

pub fn key(rows: &[Row], at: usize, key: Key) -> Act {
    let Some(last) = rows.len().checked_sub(1) else {
        return Act::Nothing;
    };
    let at = at.min(last);
    let row = &rows[at];
    let to = |to: usize| if to == at { Act::Nothing } else { Act::To(to) };
    match key {
        Key::Up => to(at.saturating_sub(1)),
        Key::Down => to((at + 1).min(last)),
        Key::Home => to(0),
        Key::End => to(last),
        Key::Right if !row.open => Act::Toggle(at),
        Key::Right => match rows.get(at + 1) {
            Some(next) if next.depth > row.depth => Act::To(at + 1),
            _ => Act::Nothing,
        },
        Key::Left if row.open => Act::Toggle(at),
        Key::Left => parent_of(rows, at).map_or(Act::Nothing, Act::To),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    fn entry(path: &str) -> ColumnEntry {
        ColumnEntry {
            name: paths::basename(path).to_string(),
            path: path.to_string(),
            is_git_repo: false,
            is_symlink: false,
            diff_at: 0,
        }
    }

    /// The tree of `folders` under `root` with `open` ones open: each row as
    /// its depth in dots, its name, and `+` where it is open.
    struct Tree {
        listings: HashMap<String, Vec<ColumnEntry>>,
    }

    impl Tree {
        fn new(folders: &[&str]) -> Self {
            let mut listings: HashMap<String, Vec<ColumnEntry>> = HashMap::new();
            for path in folders {
                let parent = paths::parent(path).unwrap();
                listings.entry(parent).or_default().push(entry(path));
            }
            Tree { listings }
        }

        fn rows(&self, root: &str, open: &[&str], current: &str, hide_empty: bool) -> Vec<Row> {
            let open: HashSet<&str> = open.iter().copied().collect();
            let filter = Filter {
                show_hidden: false,
                hide_empty,
                manually_hidden: &|dir, name| dir == "/h/docs" && name == "private",
                is_empty: &|p| Some(!self.listings.contains_key(p)),
            };
            rows(
                root,
                &|p| self.listings.get(p).map(Vec::as_slice),
                &|p| open.contains(p),
                current,
                &filter,
            )
        }
    }

    fn text(rows: &[Row]) -> Vec<String> {
        (rows.iter())
            .map(|r| {
                let open = if r.open { "+" } else { "" };
                format!("{}{}{open}", ".".repeat(r.depth), r.entry.name)
            })
            .collect()
    }

    const HOME: &[&str] = &[
        "/h/docs",
        "/h/docs/archive",
        "/h/docs/notes",
        "/h/docs/notes/2025",
        "/h/docs/notes/2026",
        "/h/docs/notes/2026/drafts",
        "/h/docs/private",
        "/h/docs/.git",
        "/h/music",
    ];

    /// Every row of the issue's table that is a rule about the two folders.
    #[test]
    fn the_root_stays_while_browsing_and_is_taken_anew_by_a_jump() {
        let after = |root, path: &str, how| {
            root_after(Some(root), path, how)
                .or_else(|| root_around(path))
                .unwrap()
        };
        use Move::{Browse, Jump, Root};
        // From the tree or the file list, however deep.
        assert_eq!(after("/h/docs", "/h/docs/notes/2026", Browse), "/h/docs");
        // Up, to the root and below it.
        assert_eq!(after("/h/docs", "/h/docs/notes", Browse), "/h/docs");
        assert_eq!(after("/h/docs", "/h/docs", Browse), "/h/docs");
        // Up, above the root.
        assert_eq!(after("/h/me/docs", "/h/me", Browse), "/h");
        // A jump, to a folder of the tree too, and a folder of an outer column.
        assert_eq!(
            after("/h/docs", "/h/docs/notes/2026", Jump),
            "/h/docs/notes"
        );
        assert_eq!(after("/h/docs", "/h/music/live", Jump), "/h/music");
        assert_eq!(after("/h/docs", "/h/docs/notes", Root), "/h/docs/notes");
        // A name that starts the same is another folder.
        assert_eq!(after("/h/me/doc", "/h/me/docs/a", Browse), "/h/me/docs");
    }

    #[test]
    fn a_folder_with_no_column_has_no_tree() {
        for path in ["/", "/home", "trash://"] {
            assert_eq!(root_around(path), None, "{path}");
        }
        assert_eq!(root_around("/home/me/").as_deref(), Some("/home"));
    }

    #[test]
    fn the_outer_columns_lead_to_the_root() {
        let at = |layers| {
            columns("/h/me/docs", "/h/me/docs/a/b", layers)
                .into_iter()
                .map(|c| (c.path, c.active_child))
                .collect::<Vec<_>>()
        };
        let tree = ("/h/me/docs".to_string(), "/h/me/docs/a/b".to_string());
        assert_eq!(at(1), std::slice::from_ref(&tree));
        assert_eq!(at(2), [("/h/me".into(), "/h/me/docs".into()), tree.clone()]);
        assert_eq!(at(3).len(), 3);
        assert_eq!(columns("/h", "/h/me", 3).len(), 1, "/ is no column");
    }

    #[test]
    fn rows_are_the_open_folders_under_the_root() {
        let t = Tree::new(HOME);
        let open = ["/h/docs/notes", "/h/docs/notes/2026", "/h/music"];
        let rows = t.rows("/h/docs", &open, "/h/docs/notes/2026", false);
        assert_eq!(
            text(&rows),
            ["archive", "notes+", ".2025", ".2026+", "..drafts"],
            "nothing hidden, at any level"
        );
        // A folder open under a closed one is out of sight.
        let rows = t.rows("/h/docs", &open[1..], "/h/docs", false);
        assert_eq!(text(&rows), ["archive", "notes"]);
        // Empty folders go, but for the one the pane is in.
        let rows = t.rows("/h/docs", &open, "/h/docs/notes/2025", true);
        assert_eq!(text(&rows), ["notes+", ".2025", ".2026+"]);
        assert!(t.rows("/unread", &[], "/unread", false).is_empty());
    }

    #[test]
    fn a_folder_that_lists_itself_does_not_open_for_ever() {
        let loops = [entry("/a/loop")];
        let filter = Filter {
            show_hidden: true,
            hide_empty: false,
            manually_hidden: &|_, _| false,
            is_empty: &|_| None,
        };
        let all = rows("/a", &|_| Some(&loops), &|_| true, "/a", &filter);
        assert_eq!(all.len(), DEEPEST + 1);
    }

    #[test]
    fn only_levels_in_sight_are_listed() {
        let open = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let all = open(&["/h/docs/notes/2026", "/h/docs/notes", "/h/music", "/h/docs"]);
        assert_eq!(
            levels("/h/docs", all),
            ["/h/docs", "/h/docs/notes", "/h/docs/notes/2026"]
        );
        assert_eq!(
            levels("/h/docs", open(&["/h/docs/notes/2026"])),
            ["/h/docs"]
        );
        assert_eq!(
            parents_below("/h", "/h/docs/notes/2026"),
            ["/h/docs", "/h/docs/notes"]
        );
        assert!(parents_below("/h", "/h").is_empty());
        assert!(parents_below("/h", "/elsewhere/a").is_empty());
    }

    #[test]
    fn the_folder_shown_or_the_closed_one_it_is_in_is_marked() {
        let t = Tree::new(HOME);
        let open = ["/h/docs/notes"];
        let at = |open: &[&str], current: &str| {
            here(&t.rows("/h/docs", open, current, false), "/h/docs", current)
        };
        assert_eq!(at(&open, "/h/docs"), Here::Root);
        assert_eq!(at(&open, "/h/docs/notes/2026"), Here::Row(3));
        assert_eq!(at(&open, "/h/docs/notes/2026/drafts"), Here::Inside(3));
        assert_eq!(at(&[], "/h/docs/notes/2026/drafts"), Here::Inside(1));
        assert_eq!(at(&open, "/h/docs/private/x"), Here::Nowhere);
    }

    #[test]
    fn the_bright_line_is_the_open_folders_own_or_its_parents() {
        let t = Tree::new(HOME);
        let open = ["/h/docs/notes", "/h/docs/notes/2026"];
        let rows = t.rows("/h/docs", &open, "/h/docs/notes", false);
        assert_eq!(
            text(&rows),
            ["archive", "notes+", ".2025", ".2026+", "..drafts"]
        );
        let group = |at| active_group(&rows, at);
        assert_eq!([group(0), group(1), group(2)], [None, Some(1), Some(1)]);
        assert_eq!([group(3), group(4), group(9)], [Some(3), Some(3), None]);
        let lit: Vec<bool> = (0..5).map(|at| in_group(&rows, 1, at)).collect();
        assert_eq!(lit, [false, false, true, true, true]);
        // An open folder with nothing in it has no line of its own.
        let rows = t.rows(
            "/h/docs",
            &["/h/docs/notes", "/h/docs/notes/2025"],
            "",
            false,
        );
        assert_eq!(active_group(&rows, 2), Some(1));
    }

    #[test]
    fn a_line_hangs_from_each_open_folder_a_row_is_in() {
        let t = Tree::new(HOME);
        let open = ["/h/docs", "/h/docs/notes", "/h/docs/notes/2025"];
        let folders = t.rows("/h", &open, "/h/docs/notes/2026", false);
        assert_eq!(
            text(&folders),
            ["docs+", ".archive", ".notes+", "..2025+", "..2026", "music"]
        );
        let lit = active_group(&folders, 4);
        let at = |row| {
            (lines(&folders, row, lit).iter())
                .map(|l| (l.depth, l.active, l.end))
                .collect::<Vec<_>>()
        };
        use BranchEnd::{Below, Here};
        assert_eq!(at(0), []);
        assert_eq!(at(1), [(0, false, Some(Below))]);
        assert_eq!(at(2), [(0, false, Some(Here))]);
        // Past `notes`, the last in `docs`, nothing hangs from `docs`.
        assert_eq!(at(3), [(0, false, None), (1, true, Some(Below))]);
        assert_eq!(at(4), [(0, false, None), (1, true, Some(Here))]);
        assert_eq!(at(5), []);
    }

    #[test]
    fn keys_move_open_and_close_as_in_any_tree() {
        let t = Tree::new(HOME);
        let rows = t.rows("/h/docs", &["/h/docs/notes"], "/h/docs", false);
        assert_eq!(text(&rows), ["archive", "notes+", ".2025", ".2026"]);
        let press = |at, k| key(&rows, at, k);
        assert_eq!(press(0, Key::Up), Act::Nothing);
        assert_eq!(press(0, Key::Down), Act::To(1));
        assert_eq!(press(3, Key::Down), Act::Nothing);
        assert_eq!(
            (press(2, Key::Home), press(1, Key::End)),
            (Act::To(0), Act::To(3))
        );
        // Right opens, then goes in; Left closes, else goes out.
        assert_eq!(
            (press(0, Key::Right), press(1, Key::Right)),
            (Act::Toggle(0), Act::To(2))
        );
        assert_eq!(
            (press(1, Key::Left), press(3, Key::Left)),
            (Act::Toggle(1), Act::To(1))
        );
        assert_eq!(press(0, Key::Left), Act::Nothing);
        assert_eq!(key(&[], 0, Key::Down), Act::Nothing);
        assert_eq!(press(99, Key::Up), Act::To(2), "a row that went away");
    }
}
