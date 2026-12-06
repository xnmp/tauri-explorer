//! Title bar and tab strip visibility (`src/lib/domain/titlebar.ts`).
//!
//! The title row hosts the tab strip, a drag region and, off macOS, the
//! window controls. It renders while the tab strip has something to show:
//! more than one tab, a renameable (multi-pane) lone tab, or a row held
//! open by drawn window controls. Once the controls hold the row open,
//! hiding a lone tab saves no space and costs the label of the open folder
//! (#504), so the strip then shows even for one tab. With the controls off
//! (`showWindowControls`, which users on tiling compositors turn off) a
//! lone single-pane tab hides the whole row.
//!
//! This shell has no integrated macOS title bar (it keeps the native one),
//! so `integratedTitleBar` is always off here.

/// Whether the custom minimise / maximise / close controls render
/// (`effectiveWindowControls`): the setting, never on macOS, whose native
/// traffic lights stay (#1756). Every reader of the setting goes through
/// this, not the raw value.
pub fn effective_window_controls(show_window_controls: bool, is_mac: bool) -> bool {
    !is_mac && show_window_controls
}

/// Whether something other than the tabs holds the title row open
/// (`titleRowHeldOpen`): window controls that actually render.
pub fn title_row_held_open(show_window_controls: bool, is_mac: bool) -> bool {
    effective_window_controls(show_window_controls, is_mac)
}

/// Whether the strip has content of its own worth a row
/// (`showWindowTabBar`): more than one tab, or a lone tab that is
/// renameable (two or more panes, `canRenameTab`).
pub fn show_window_tab_bar(tab_count: usize, active_tab_renameable: bool) -> bool {
    tab_count > 1 || active_tab_renameable
}

/// Whether the tab strip, and with it the title row, renders
/// (`showTabStrip`; `showTitleBar` adds only the integrated title bar,
/// which this shell does not have). `row_held_open` is required on
/// purpose; the WebView lost this clause once when it was defaultable.
pub fn show_tab_strip(tab_count: usize, active_tab_renameable: bool, row_held_open: bool) -> bool {
    show_window_tab_bar(tab_count, active_tab_renameable) || row_held_open
}

/// How a tab whose folder lives in a Git repository labels itself
/// (`gitTabDisplay`, #471): the repository root's name, then the current
/// folder. At the root, `repo` is `None` and the name is the root's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTabLabel {
    pub repo: Option<String>,
    pub name: String,
}

/// `cwd` and `repo_root` are wire paths; a trailing separator does not
/// make them differ (`directoryKey`).
pub fn git_tab_label(cwd: &str, repo_root: &str) -> GitTabLabel {
    let key = |p: &str| {
        let trimmed = p.trim_end_matches('/');
        if trimmed.is_empty() {
            "/".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let title = |p: &str| crate::domain::wire::display(&crate::domain::paths::tab_title(p));
    if key(cwd) == key(repo_root) {
        GitTabLabel {
            repo: None,
            name: title(repo_root),
        }
    } else {
        GitTabLabel {
            repo: Some(title(repo_root)),
            name: title(cwd),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_inside_a_repository_shows_the_repo_then_the_folder() {
        assert_eq!(
            git_tab_label("/home/u/proj/src/ui", "/home/u/proj"),
            GitTabLabel {
                repo: Some("proj".into()),
                name: "ui".into()
            }
        );
        assert_eq!(
            git_tab_label("/home/u/proj/", "/home/u/proj"),
            GitTabLabel {
                repo: None,
                name: "proj".into()
            },
            "at the root the repo is the name"
        );
        assert_eq!(git_tab_label("/", "/").repo, None);
    }

    #[test]
    fn a_lone_tab_shows_only_while_drawn_controls_hold_the_row_open() {
        let held = |show, mac| title_row_held_open(show, mac);
        assert!(show_tab_strip(1, false, held(true, false)));
        assert!(
            !show_tab_strip(1, false, held(false, false)),
            "controls turned off: a lone single-pane tab hides the row"
        );
        assert!(
            !show_tab_strip(1, false, held(true, true)),
            "macOS never draws the controls, whatever the setting"
        );
    }

    #[test]
    fn a_renameable_lone_tab_keeps_the_row() {
        assert!(show_tab_strip(1, true, false));
    }

    #[test]
    fn several_tabs_always_show() {
        assert!(show_tab_strip(2, false, false));
        assert!(show_tab_strip(usize::MAX, false, true));
    }

    #[test]
    fn no_tabs_and_no_controls_hide_the_strip() {
        assert!(!show_tab_strip(0, false, false));
    }
}
