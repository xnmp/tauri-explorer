//! Title bar and tab strip visibility (`src/lib/domain/titlebar.ts`).
//!
//! The title row hosts the tab strip, a drag region and, off macOS, the
//! window controls. Once the controls hold the row open, hiding a lone tab
//! saves no space and costs the label of the open folder (#504), so the
//! strip then shows even for one tab.

/// Whether this shell draws its own window controls (`effectiveWindowControls`
/// with the setting on): everywhere but macOS, whose native traffic lights
/// stay (#1756).
pub fn draws_window_controls(is_mac: bool) -> bool {
    !is_mac
}

/// Whether the tab strip renders (`showTabStrip`): more than one tab, or the
/// row is held open by drawn window controls. `row_held_open` is required on
/// purpose; the WebView lost this clause once when it was defaultable.
pub fn show_tab_strip(tab_count: usize, row_held_open: bool) -> bool {
    tab_count > 1 || row_held_open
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
    fn a_lone_tab_shows_when_the_controls_hold_the_row_open() {
        assert!(show_tab_strip(1, draws_window_controls(false)));
        assert!(!show_tab_strip(1, draws_window_controls(true)));
    }

    #[test]
    fn several_tabs_always_show() {
        assert!(show_tab_strip(2, false));
        assert!(show_tab_strip(usize::MAX, true));
    }

    #[test]
    fn no_tabs_and_no_controls_hide_the_strip() {
        assert!(!show_tab_strip(0, false));
    }
}
