//! Miller columns: the ancestor-directory columns a pane shows to the left
//! of its main view (`MillerColumns.svelte`, `settings.svelte.ts`,
//! `explorer.svelte.ts` § Miller columns, #229, #1964).
//!
//! Each pane has a layer count: its own choice, or the Settings count while
//! it has none. A column lists the folders of one ancestor of the browsed
//! folder, nearest last, and marks the folder on the path.

use explorer_core::is_hidden_name;

use crate::domain::folder_peek::{PeekRow, PeekRows};
use crate::domain::panel_resize::ResizeSize;
use crate::domain::paths;

/// `millerLayers` bounds (`settings-numbers.ts`).
pub const MAX_LAYERS: u8 = 3;
/// Indentation per nesting level in the Miller folder tree (design px, #2625).
pub const TREE_INDENT: f32 = 16.0;
/// `MILLER_WIDTH` (`domain/inline-panels.ts`): the panel's width
/// preference, dragged or stepped by its separator's keys.
pub const WIDTH: ResizeSize = ResizeSize {
    min: 120.0,
    max: 600.0,
    default: 200.0,
};

/// How a navigation happened, which decides whether the Miller tree's root
/// stays put or rebuilds around the target (#2625).
///
/// Defaults to [`NavKind::Jump`] so any new caller automatically rebuilds
/// the root unless explicitly marked as browsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavKind {
    /// Breadcrumb, address bar, Ctrl+P, bookmark, outer Miller column, or
    /// anything else not listed as browsing: rebuild around the target.
    #[default]
    Jump,
    /// Opening a folder from the tree or file list, or going Up: keep the
    /// current root while the target is the root or inside it; rebuild when
    /// stepping above it (or when there was no root).
    Browse,
    /// Right-click > "Open as Root" on a folder in a Miller column: that
    /// folder becomes the root.
    OpenAsRoot,
}

/// The default tree root for `path` ("rebuilt around `path`"): its parent
/// folder, or `None` when `path` is not absolute or sits directly under `/`.
pub fn default_root(path: &str) -> Option<String> {
    default_root_in(paths::Grammar::HOST, path)
}

fn default_root_in(grammar: paths::Grammar, path: &str) -> Option<String> {
    if !grammar.is_absolute(path) {
        return None;
    }
    let trimmed = if grammar == paths::Grammar::POSIX {
        path.trim_end_matches('/')
    } else {
        path
    };
    let parent = grammar.parent(trimmed)?;
    (parent != "/").then_some(parent)
}

/// The Miller tree's next root after navigating to `target` via `kind`.
pub fn next_root(current_root: Option<&str>, target: &str, kind: NavKind) -> Option<String> {
    next_root_in(paths::Grammar::HOST, current_root, target, kind)
}

fn next_root_in(
    grammar: paths::Grammar,
    current_root: Option<&str>,
    target: &str,
    kind: NavKind,
) -> Option<String> {
    let normalize = |p: &str| {
        if grammar == paths::Grammar::POSIX && p != "/" {
            p.trim_end_matches('/').to_string()
        } else {
            p.to_string()
        }
    };
    match kind {
        NavKind::Jump => default_root_in(grammar, target),
        NavKind::Browse => match current_root {
            Some(root) if root != "/" && grammar.is_within(target, root) => Some(normalize(root)),
            _ => default_root_in(grammar, target),
        },
        NavKind::OpenAsRoot => {
            if !grammar.is_absolute(target) {
                return None;
            }
            let norm = normalize(target);
            (norm != "/" && !norm.is_empty()).then_some(norm)
        }
    }
}

/// Strict ancestors of `target` that lie strictly inside `root`, outermost
/// first: the folders to expand in the tree so `target` becomes visible.
pub fn ancestors_in_root(root: &str, target: &str) -> Vec<String> {
    ancestors_in_root_in(paths::Grammar::HOST, root, target)
}

fn same_path(grammar: paths::Grammar, a: &str, b: &str) -> bool {
    grammar.is_within(a, b) && grammar.is_within(b, a)
}

fn ancestors_in_root_in(grammar: paths::Grammar, root: &str, target: &str) -> Vec<String> {
    if !grammar.is_within(target, root) {
        return Vec::new();
    }
    let norm_root = if grammar == paths::Grammar::POSIX && root != "/" {
        root.trim_end_matches('/')
    } else {
        root
    };
    let mut out = Vec::new();
    let mut cur = if grammar == paths::Grammar::POSIX && target != "/" {
        target.trim_end_matches('/').to_string()
    } else {
        target.to_string()
    };
    while let Some(parent) = grammar.parent(&cur) {
        if same_path(grammar, &parent, norm_root) || !grammar.is_within(&parent, norm_root) {
            break;
        }
        out.push(parent.clone());
        cur = parent;
    }
    out.reverse();
    out
}

pub fn clamp_layers(n: i64) -> u8 {
    n.clamp(0, MAX_LAYERS as i64) as u8
}

/// The layers a pane shows: its choice, else the Settings count.
pub fn effective_layers(choice: Option<u8>, settings: u8) -> u8 {
    choice.unwrap_or(settings).min(MAX_LAYERS)
}

/// "Toggle Miller Columns" on a pane (`toggleMillerColumns`): off when on,
/// else the remembered preferred count. The result is the pane's choice.
pub fn toggled(choice: Option<u8>, settings: u8, preferred: u8) -> u8 {
    if effective_layers(choice, settings) > 0 {
        0
    } else {
        preferred.clamp(1, MAX_LAYERS)
    }
}

/// One column: the ancestor it lists and the folder on the browsed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnSpec {
    pub path: String,
    pub name: String,
    /// The child of `path` that leads to the browsed folder (highlighted).
    pub active_child: String,
}

/// The columns for `path` with `layers` layers: its nearest ancestors,
/// outermost first. The filesystem root is never a column (its crumbs start
/// below it, `parseBreadcrumbs`), so a folder directly under it has none.
/// Virtual locations (`trash://`) have none. On Windows a drive or share is
/// the first column, as in the WebView.
pub fn columns(path: &str, layers: u8) -> Vec<ColumnSpec> {
    columns_in(paths::Grammar::HOST, path, layers)
}

/// The columns for `browsed` anchored at tree `root`, outermost first (#2625).
/// The last column is `root` (or `default_root(browsed)` when `root` is `None`
/// or does not contain `browsed`); outer columns are `root`'s ancestors,
/// stopping before `/`.
pub fn columns_from_root(root: Option<&str>, browsed: &str, layers: u8) -> Vec<ColumnSpec> {
    columns_from_root_in(paths::Grammar::HOST, root, browsed, layers)
}

fn columns_in(grammar: paths::Grammar, path: &str, layers: u8) -> Vec<ColumnSpec> {
    columns_from_root_in(grammar, None, path, layers)
}

fn columns_from_root_in(
    grammar: paths::Grammar,
    root: Option<&str>,
    browsed: &str,
    layers: u8,
) -> Vec<ColumnSpec> {
    if layers == 0 || !grammar.is_absolute(browsed) {
        return Vec::new();
    }
    let trimmed = if grammar == paths::Grammar::POSIX && browsed != "/" {
        browsed.trim_end_matches('/')
    } else {
        browsed
    };
    let effective_root = root
        .filter(|r| *r != "/" && grammar.is_within(trimmed, r))
        .map(|r| {
            if grammar == paths::Grammar::POSIX {
                r.trim_end_matches('/').to_string()
            } else {
                r.to_string()
            }
        })
        .or_else(|| default_root_in(grammar, trimmed));
    let Some(root_path) = effective_root else {
        return Vec::new();
    };
    let mut chain = vec![ColumnSpec {
        name: grammar.basename(&root_path).to_string(),
        path: root_path.clone(),
        active_child: trimmed.to_string(),
    }];
    let mut child = root_path;
    while chain.len() < layers as usize {
        let Some(parent) = grammar.parent(&child) else {
            break;
        };
        if parent == "/" {
            break;
        }
        chain.push(ColumnSpec {
            name: grammar.basename(&parent).to_string(),
            path: parent.clone(),
            active_child: child,
        });
        child = parent;
    }
    chain.reverse();
    chain
}

/// A folder listed in a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnEntry {
    pub name: String,
    pub path: String,
    /// The listing's flags, which its icon draws (`FileIcon {entry}`).
    pub is_git_repo: bool,
    pub is_symlink: bool,
    /// Where `name` starts to differ from its neighbours' (`distinct_name`).
    pub diff_at: usize,
}

/// Whether `name` is hidden from listings while hidden files are off: the
/// same rule the file list uses (A:053).
pub fn is_hidden(name: &str) -> bool {
    is_hidden_name(name.as_bytes())
}

/// What a column shows of its folders (`filterEntries`): hidden ones only
/// with hidden files on, none manually hidden (`manually_hidden` names it,
/// already `false` while those show), and with "hide empty" on, none known
/// to be empty except the one on the path.
pub fn visible<'a>(
    entries: &'a [ColumnEntry],
    show_hidden: bool,
    manually_hidden: impl Fn(&str) -> bool,
    hide_empty: bool,
    is_empty: impl Fn(&str) -> Option<bool>,
    active_child: &str,
) -> Vec<&'a ColumnEntry> {
    visible_for(
        entries,
        show_hidden,
        manually_hidden,
        hide_empty,
        is_empty,
        |p| p == active_child,
    )
}

/// Like [`visible`], keeping any folder for which `on_path` holds even when
/// `hide_empty` is on (every ancestor of the browsed folder in the tree).
pub fn visible_for(
    entries: &[ColumnEntry],
    show_hidden: bool,
    manually_hidden: impl Fn(&str) -> bool,
    hide_empty: bool,
    is_empty: impl Fn(&str) -> Option<bool>,
    on_path: impl Fn(&str) -> bool,
) -> Vec<&ColumnEntry> {
    entries
        .iter()
        .filter(|e| show_hidden || !is_hidden(&e.name))
        .filter(|e| !manually_hidden(&e.name))
        .filter(|e| !hide_empty || on_path(&e.path) || is_empty(&e.path) != Some(true))
        .collect()
}

/// When `current` is inside a collapsed folder in `rows` (not itself visible),
/// returns the nearest visible ancestor's path, which receives an outline.
pub fn collapsed_ancestor<I>(rows: &PeekRows<I>, current: &str) -> Option<String> {
    let mut deepest: Option<(usize, &str)> = None;
    for row in &rows.rows {
        let PeekRow::Entry { path, depth, .. } = row else {
            continue;
        };
        if same_path(paths::Grammar::HOST, path, current) {
            return None;
        }
        if paths::is_within(current, path)
            && deepest.is_none_or(|(d, _)| *depth >= d)
        {
            deepest = Some((*depth, path.as_str()));
        }
    }
    deepest.map(|(_, p)| p.to_string())
}

/// The open group whose vertical depth line is highlighted (`--tree-line-active`):
/// `current`'s own children if `current` is expanded with visible children, else
/// the parent group of `current` (or of its nearest visible collapsed ancestor).
pub fn active_tree_group<I>(rows: &PeekRows<I>, current: &str) -> Option<String> {
    let has_visible_group = |path: &str| {
        rows.groups.iter().find_map(|g| {
            (g.start_row < g.end_row && same_path(paths::Grammar::HOST, &g.path, path))
                .then(|| g.path.clone())
        })
    };
    if let Some(group) = has_visible_group(current) {
        return Some(group);
    }
    let anchor = collapsed_ancestor(rows, current);
    let target = anchor.as_deref().unwrap_or(current);
    rows.rows.iter().find_map(|row| match row {
        PeekRow::Entry { path, parent, .. } if same_path(paths::Grammar::HOST, path, target) => {
            has_visible_group(parent)
        }
        _ => None,
    })
}

/// The keyboard cursor row in `rows`: `cursor` if still visible, else
/// `current`, else its nearest visible collapsed ancestor, else the first row.
pub fn resolve_tree_cursor<I>(
    rows: &PeekRows<I>,
    cursor: Option<&str>,
    current: &str,
) -> Option<usize> {
    let find = |target: &str| {
        rows.rows.iter().position(|r| match r {
            PeekRow::Entry { path, .. } => path == target,
            _ => false,
        })
    };
    if let Some(ix) = cursor.and_then(find) {
        return Some(ix);
    }
    if let Some(ix) = find(current) {
        return Some(ix);
    }
    if let Some(parent) = collapsed_ancestor(rows, current) {
        if let Some(ix) = find(&parent) {
            return Some(ix);
        }
    }
    rows.rows
        .iter()
        .position(|r| matches!(r, PeekRow::Entry { .. }))
}

/// Keys the Miller folder tree handles when it has focus (#2625).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeKey {
    Up,
    Down,
    Home,
    End,
    Left,
    Right,
    Activate,
}

/// The effect of a key on the Miller folder tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeKeyOutcome {
    None,
    /// Move the tree keyboard cursor without changing the file list.
    Move(String),
    /// Expand a collapsed folder without changing the file list.
    Expand(String),
    /// Collapse an expanded folder without changing the file list.
    Collapse(String),
    /// Activate the cursor row (same as clicking it).
    Activate(String),
}

/// Resolves a key press in the focused Miller folder tree.
pub fn tree_key<I>(
    rows: &PeekRows<I>,
    cursor: Option<&str>,
    current: &str,
    key: TreeKey,
) -> TreeKeyOutcome {
    let Some(ix) = resolve_tree_cursor(rows, cursor, current) else {
        return TreeKeyOutcome::None;
    };
    let entry_at = |i: usize| match rows.rows.get(i) {
        Some(PeekRow::Entry {
            path,
            parent,
            depth,
            expanded,
            ..
        }) => Some((path.as_str(), parent.as_str(), *depth, *expanded)),
        _ => None,
    };
    let Some((path, parent, depth, expanded)) = entry_at(ix) else {
        return TreeKeyOutcome::None;
    };
    match key {
        TreeKey::Up => {
            let prev = (0..ix).rev().find(|&i| entry_at(i).is_some()).unwrap_or(ix);
            TreeKeyOutcome::Move(entry_at(prev).unwrap().0.to_string())
        }
        TreeKey::Down => {
            let next = ((ix + 1)..rows.rows.len())
                .find(|&i| entry_at(i).is_some())
                .unwrap_or(ix);
            TreeKeyOutcome::Move(entry_at(next).unwrap().0.to_string())
        }
        TreeKey::Home => {
            let first = (0..rows.rows.len())
                .find(|&i| entry_at(i).is_some())
                .unwrap_or(ix);
            TreeKeyOutcome::Move(entry_at(first).unwrap().0.to_string())
        }
        TreeKey::End => {
            let last = (0..rows.rows.len())
                .rev()
                .find(|&i| entry_at(i).is_some())
                .unwrap_or(ix);
            TreeKeyOutcome::Move(entry_at(last).unwrap().0.to_string())
        }
        TreeKey::Right => {
            if !expanded {
                TreeKeyOutcome::Expand(path.to_string())
            } else if let Some((child_path, _, child_depth, _)) = entry_at(ix + 1) {
                if child_depth == depth + 1 {
                    TreeKeyOutcome::Move(child_path.to_string())
                } else {
                    TreeKeyOutcome::None
                }
            } else {
                TreeKeyOutcome::None
            }
        }
        TreeKey::Left => {
            if expanded {
                TreeKeyOutcome::Collapse(path.to_string())
            } else if depth > 0 {
                TreeKeyOutcome::Move(parent.to_string())
            } else {
                TreeKeyOutcome::None
            }
        }
        TreeKey::Activate => TreeKeyOutcome::Activate(path.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(cols: &[ColumnSpec]) -> Vec<(&str, &str)> {
        cols.iter()
            .map(|c| (c.path.as_str(), c.active_child.as_str()))
            .collect()
    }

    #[test]
    fn columns_are_the_nearest_ancestors_outermost_first() {
        let path = "/home/user/docs/notes";
        assert_eq!(
            names(&columns(path, 2)),
            [
                ("/home/user", "/home/user/docs"),
                ("/home/user/docs", "/home/user/docs/notes")
            ]
        );
        assert_eq!(columns(path, 1)[0].name, "docs");
        assert_eq!(columns(path, 3).len(), 3);
        assert!(columns(path, 0).is_empty());
    }

    #[test]
    fn the_root_is_never_a_column() {
        assert_eq!(names(&columns("/home/user", 3)), [("/home", "/home/user")]);
        assert!(columns("/home", 3).is_empty());
        assert!(columns("/", 3).is_empty());
        assert!(columns("trash://", 3).is_empty());
        assert_eq!(names(&columns("/home/user/", 1)), [("/home", "/home/user")]);
    }

    #[test]
    fn windows_columns_start_at_the_drive() {
        let w = paths::Grammar::WINDOWS;
        let got = columns_in(w, "C:\\Users\\me", 3);
        assert_eq!(
            names(&got),
            [("C:\\", "C:\\Users"), ("C:\\Users", "C:\\Users\\me")]
        );
        assert_eq!(got[0].name, "C:");
        assert_eq!(got[1].name, "Users");
        assert_eq!(
            names(&columns_in(w, "C:\\Users\\me", 1)),
            [("C:\\Users", "C:\\Users\\me")]
        );
        assert!(columns_in(w, "C:\\", 3).is_empty());
        assert!(columns_in(w, "trash://", 3).is_empty());
    }

    #[test]
    fn a_pane_choice_overrides_settings_and_toggle_restores_the_preference() {
        assert_eq!(effective_layers(None, 2), 2);
        assert_eq!(effective_layers(Some(0), 2), 0);
        assert_eq!(effective_layers(Some(9), 0), 3);
        assert_eq!(toggled(None, 2, 2), 0, "on via settings: off");
        assert_eq!(toggled(Some(0), 2, 3), 3, "off by choice: preferred");
        assert_eq!(toggled(None, 0, 0), 1, "a broken preference still turns on");
    }

    #[test]
    fn bounds() {
        assert_eq!(clamp_layers(-1), 0);
        assert_eq!(clamp_layers(7), 3);
        assert_eq!(WIDTH.clamp(50.0), 120.0);
        assert_eq!(WIDTH.clamp(f32::NAN), 200.0);
        assert_eq!(WIDTH.clamp(900.0), 600.0);
    }

    #[test]
    fn hidden_and_empty_folders_follow_the_settings() {
        let e = |n: &str| ColumnEntry {
            name: n.into(),
            path: format!("/a/{n}"),
            is_git_repo: false,
            is_symlink: false,
            diff_at: 0,
        };
        let entries = [
            e(".git"),
            e("empty"),
            e("on-path"),
            e("src"),
            e("Thumbs.db"),
        ];
        let empty = |p: &str| Some(p == "/a/empty" || p == "/a/on-path");
        let shown = |hidden, hide_empty| {
            visible(&entries, hidden, |_| false, hide_empty, empty, "/a/on-path")
                .iter()
                .map(|e| e.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(false, false), ["empty", "on-path", "src"]);
        assert_eq!(shown(true, false).len(), 5);
        // The folder on the path stays even when empty.
        assert_eq!(shown(false, true), ["on-path", "src"]);
        // Unknown emptiness keeps the folder.
        let unknown = visible(&entries, false, |_| false, true, |_| None, "");
        assert_eq!(unknown.len(), 3);
        // Manually hidden folders leave the column, the one on the path too
        // (`MillerColumns.svelte` exempts none).
        let manual = visible(
            &entries,
            false,
            |n| n == "src" || n == "on-path",
            false,
            empty,
            "/a/on-path",
        );
        let names: Vec<&str> = manual.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["empty"]);
    }

    /// #2625: every row of the Miller tree root table, plus Windows paths.
    #[test]
    fn root_rules_cover_every_navigation_action() {
        let p = paths::Grammar::POSIX;
        // Default root ("rebuilt around") is the target's parent (never `/`).
        assert_eq!(
            default_root_in(p, "/home/u/docs/notes").as_deref(),
            Some("/home/u/docs")
        );
        assert_eq!(default_root_in(p, "/home"), None);
        assert_eq!(default_root_in(p, "/"), None);
        assert_eq!(default_root_in(p, "trash://"), None);

        // Open from tree or file list (Browse): root stays while inside it.
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u/docs/notes/2026", NavKind::Browse)
                .as_deref(),
            Some("/home/u/docs")
        );
        // Up to the root itself or below it: root stays.
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u/docs", NavKind::Browse).as_deref(),
            Some("/home/u/docs")
        );
        // Up above the root: rebuilt around the new folder.
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u", NavKind::Browse).as_deref(),
            Some("/home")
        );
        // Browse when there was no root (e.g. from `/home` into `/home/u`): rebuilds.
        assert_eq!(
            next_root_in(p, None, "/home/u", NavKind::Browse).as_deref(),
            Some("/home")
        );
        // Jump (breadcrumb, address bar, Ctrl+P, bookmark, outer column):
        // always rebuilt around the target, even if already inside the tree.
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u/docs/notes/2026", NavKind::Jump)
                .as_deref(),
            Some("/home/u/docs/notes")
        );
        // Clicking the breadcrumb of the folder you are in moves root to its parent.
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u/docs/notes", NavKind::Jump).as_deref(),
            Some("/home/u/docs")
        );
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u/docs", NavKind::Jump).as_deref(),
            Some("/home/u")
        );
        // Open as Root: the target itself becomes the root.
        assert_eq!(
            next_root_in(p, Some("/home/u/docs"), "/home/u/docs/notes", NavKind::OpenAsRoot)
                .as_deref(),
            Some("/home/u/docs/notes")
        );
        assert_eq!(next_root_in(p, Some("/home/u"), "/", NavKind::OpenAsRoot), None);

        // Columns anchored at a root: outer columns walk up from the root,
        // and the last column is the root itself.
        let cols = columns_from_root_in(p, Some("/home/u/docs"), "/home/u/docs/notes/2026", 3);
        assert_eq!(
            names(&cols),
            [
                ("/home", "/home/u"),
                ("/home/u", "/home/u/docs"),
                ("/home/u/docs", "/home/u/docs/notes/2026"),
            ]
        );
        // In the root itself: outer columns still lead to it.
        let at_root = columns_from_root_in(p, Some("/home/u/docs"), "/home/u/docs", 2);
        assert_eq!(
            names(&at_root),
            [
                ("/home/u", "/home/u/docs"),
                ("/home/u/docs", "/home/u/docs"),
            ]
        );
        // Unrelated root falls back to default around browsed.
        let stale = columns_from_root_in(p, Some("/other"), "/home/u/docs/notes", 1);
        assert_eq!(names(&stale), [("/home/u/docs", "/home/u/docs/notes")]);

        // Windows root rules.
        let w = paths::Grammar::WINDOWS;
        assert_eq!(
            next_root_in(w, Some("C:\\Users\\me"), "C:\\Users\\me\\docs\\a", NavKind::Browse)
                .as_deref(),
            Some("C:\\Users\\me")
        );
        assert_eq!(
            next_root_in(w, Some("C:\\Users\\me"), "C:\\Users", NavKind::Browse).as_deref(),
            Some("C:\\")
        );
        assert_eq!(
            next_root_in(w, Some("C:\\Users\\me"), "C:\\Users\\me\\docs", NavKind::OpenAsRoot)
                .as_deref(),
            Some("C:\\Users\\me\\docs")
        );
    }

    #[test]
    fn ancestors_in_root_lists_intermediate_folders_outermost_first() {
        let p = paths::Grammar::POSIX;
        assert_eq!(
            ancestors_in_root_in(p, "/a/docs", "/a/docs/notes/2026/drafts"),
            ["/a/docs/notes", "/a/docs/notes/2026"]
        );
        assert!(ancestors_in_root_in(p, "/a/docs", "/a/docs/notes").is_empty());
        assert!(ancestors_in_root_in(p, "/a/docs", "/a/docs").is_empty());
        assert!(ancestors_in_root_in(p, "/a/docs", "/a/music").is_empty());
        // Windows mixed case / separator root must never include root itself.
        let w = paths::Grammar::WINDOWS;
        assert_eq!(
            ancestors_in_root_in(w, "c:/users/me/", "C:\\Users\\me\\docs\\notes"),
            ["C:\\Users\\me\\docs"]
        );
    }

    #[test]
    fn tree_outline_active_group_and_keyboard_navigation() {
        use crate::domain::folder_peek::{flatten, Child, ExpandedPaths, Level, PeekCapability};
        let entry = |path: &str| Child {
            item: path.to_string(),
            path: path.to_string(),
            is_dir: true,
        };
        let mut expanded = ExpandedPaths::default();
        expanded.open("/docs/notes");
        expanded.open("/docs/notes/2026");

        let build = |exp: &ExpandedPaths| {
            flatten(
                "/docs",
                vec![entry("/docs/archive"), entry("/docs/notes"), entry("/docs/photos")],
                exp,
                PeekCapability::Tree,
                false,
                None,
                |dir| match dir {
                    "/docs/notes" => Some(Level::Loaded(vec![
                        entry("/docs/notes/2025"),
                        entry("/docs/notes/2026"),
                    ])),
                    "/docs/notes/2026" => Some(Level::Loaded(vec![entry("/docs/notes/2026/drafts")])),
                    _ => None,
                },
            )
        };

        let tree = build(&expanded);
        // Active folder `2026` is expanded with visible child `drafts`: its own group is active.
        assert_eq!(
            active_tree_group(&tree, "/docs/notes/2026").as_deref(),
            Some("/docs/notes/2026")
        );
        assert_eq!(collapsed_ancestor(&tree, "/docs/notes/2026"), None);
        // Leaf `2025` has no children: its parent group `notes` is active.
        assert_eq!(
            active_tree_group(&tree, "/docs/notes/2025").as_deref(),
            Some("/docs/notes")
        );
        // At root itself: no group is active.
        assert_eq!(active_tree_group(&tree, "/docs"), None);

        // Collapse `notes` while current is `/docs/notes/2026/drafts`: `notes` gets the outline.
        let mut collapsed = ExpandedPaths::default();
        let tree_collapsed = build(&collapsed);
        assert_eq!(
            collapsed_ancestor(&tree_collapsed, "/docs/notes/2026/drafts").as_deref(),
            Some("/docs/notes")
        );
        // Collapse `2026` while `notes` stays open: `2026` gets the outline and `notes`'s line is active.
        collapsed.open("/docs/notes");
        let tree_half = build(&collapsed);
        assert_eq!(
            collapsed_ancestor(&tree_half, "/docs/notes/2026/drafts").as_deref(),
            Some("/docs/notes/2026")
        );
        assert_eq!(
            active_tree_group(&tree_half, "/docs/notes/2026/drafts").as_deref(),
            Some("/docs/notes")
        );

        // Keyboard rules on `tree`:
        // rows: archive(0), notes(1, exp), 2025(2), 2026(3, exp), drafts(4), photos(5)
        assert_eq!(
            tree_key(&tree, Some("/docs/notes"), "/docs/notes", TreeKey::Down),
            TreeKeyOutcome::Move("/docs/notes/2025".into())
        );
        assert_eq!(
            tree_key(&tree, Some("/docs/notes"), "/docs/notes", TreeKey::Up),
            TreeKeyOutcome::Move("/docs/archive".into())
        );
        assert_eq!(
            tree_key(&tree, Some("/docs/notes/2026"), "/docs/notes", TreeKey::Home),
            TreeKeyOutcome::Move("/docs/archive".into())
        );
        assert_eq!(
            tree_key(&tree, Some("/docs/archive"), "/docs/notes", TreeKey::End),
            TreeKeyOutcome::Move("/docs/photos".into())
        );
        // Right on collapsed expands; Right on expanded moves to first child.
        assert_eq!(
            tree_key(&tree, Some("/docs/archive"), "/docs/notes", TreeKey::Right),
            TreeKeyOutcome::Expand("/docs/archive".into())
        );
        assert_eq!(
            tree_key(&tree, Some("/docs/notes"), "/docs/notes", TreeKey::Right),
            TreeKeyOutcome::Move("/docs/notes/2025".into())
        );
        // Left on expanded collapses; Left on collapsed moves to parent; top-level collapsed is no-op.
        assert_eq!(
            tree_key(&tree, Some("/docs/notes/2026"), "/docs/notes", TreeKey::Left),
            TreeKeyOutcome::Collapse("/docs/notes/2026".into())
        );
        assert_eq!(
            tree_key(&tree, Some("/docs/notes/2025"), "/docs/notes", TreeKey::Left),
            TreeKeyOutcome::Move("/docs/notes".into())
        );
        assert_eq!(
            tree_key(&tree, Some("/docs/archive"), "/docs/notes", TreeKey::Left),
            TreeKeyOutcome::None
        );
        // Activate activates the cursor row.
        assert_eq!(
            tree_key(&tree, Some("/docs/photos"), "/docs/notes", TreeKey::Activate),
            TreeKeyOutcome::Activate("/docs/photos".into())
        );
    }
}
