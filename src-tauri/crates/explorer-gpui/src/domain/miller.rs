//! Miller columns: the ancestor-directory columns a pane shows to the left
//! of its main view (`MillerColumns.svelte`, `settings.svelte.ts`,
//! `explorer.svelte.ts` § Miller columns, #229, #1964).
//!
//! Each pane has a layer count: its own choice, or the Settings count while
//! it has none. A column lists the folders of one ancestor of the browsed
//! folder, nearest last, and marks the folder on the path.

use explorer_core::is_hidden_name;

use crate::domain::panel_resize::ResizeSize;

use crate::domain::paths;

/// `millerLayers` bounds (`settings-numbers.ts`).
pub const MAX_LAYERS: u8 = 3;
/// `MILLER_WIDTH` (`domain/inline-panels.ts`): the panel's width
/// preference, dragged or stepped by its separator's keys.
pub const WIDTH: ResizeSize = ResizeSize {
    min: 120.0,
    max: 600.0,
    default: 200.0,
};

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

fn columns_in(grammar: paths::Grammar, path: &str, layers: u8) -> Vec<ColumnSpec> {
    if layers == 0 || !grammar.is_absolute(path) {
        return Vec::new();
    }
    let mut chain = Vec::new();
    let mut child = path.trim_end_matches('/').to_string();
    while let Some(parent) = grammar.parent(&child) {
        if parent == "/" {
            break;
        }
        chain.push(ColumnSpec {
            name: grammar.basename(&parent).to_string(),
            path: parent.clone(),
            active_child: child,
        });
        if chain.len() == layers as usize {
            break;
        }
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
    entries
        .iter()
        .filter(|e| show_hidden || !is_hidden(&e.name))
        .filter(|e| !manually_hidden(&e.name))
        .filter(|e| !hide_empty || e.path == active_child || is_empty(&e.path) != Some(true))
        .collect()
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
}
