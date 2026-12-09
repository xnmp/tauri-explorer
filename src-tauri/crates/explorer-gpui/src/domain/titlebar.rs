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
//! On macOS the integrated title bar (`integratedTitleBar`, macOS only in
//! Settings, applied when a window is built) hides the native title and
//! lays the traffic lights over this row, which then stays open for one
//! tab and starts its tabs past the lights. Off, macOS keeps its native
//! title bar above the row.

/// The platform a window's chrome follows. The app takes this build's
/// (`WindowOs::current`); tests pick one, so the macOS and Windows
/// chrome rules run on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowOs {
    Linux,
    Mac,
    Windows,
}

impl WindowOs {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            WindowOs::Mac
        } else if cfg!(target_os = "windows") {
            WindowOs::Windows
        } else {
            WindowOs::Linux
        }
    }

    pub fn is_mac(self) -> bool {
        self == WindowOs::Mac
    }
}

/// `.titlebar.integrated`'s `padding-left`: room for the traffic lights.
pub const TRAFFIC_LIGHT_INSET: f32 = 70.0;

/// Whether a window built now gets the integrated title bar: macOS with
/// the setting on (`titleBarStyle: "overlay"`, `hiddenTitle`). The setting
/// says "requires restart": a window keeps what it was built with.
pub fn integrated_title_bar(os: WindowOs, setting: bool) -> bool {
    os.is_mac() && setting
}

/// Whether the custom minimise / maximise / close controls render
/// (`effectiveWindowControls`): the setting, never on macOS, whose native
/// traffic lights stay (#1756). Every reader of the setting goes through
/// this, not the raw value.
pub fn effective_window_controls(show_window_controls: bool, is_mac: bool) -> bool {
    !is_mac && show_window_controls
}

/// Whether something other than the tabs holds the title row open
/// (`titleRowHeldOpen`): the integrated title bar (the traffic lights sit
/// in the row) or window controls that actually render.
pub fn title_row_held_open(
    integrated_title_bar: bool,
    show_window_controls: bool,
    is_mac: bool,
) -> bool {
    integrated_title_bar || effective_window_controls(show_window_controls, is_mac)
}

/// Whether the strip has content of its own worth a row
/// (`showWindowTabBar`): more than one tab, or a lone tab that is
/// renameable (two or more panes, `canRenameTab`).
pub fn show_window_tab_bar(tab_count: usize, active_tab_renameable: bool) -> bool {
    tab_count > 1 || active_tab_renameable
}

/// Whether the tab strip, and with it the title row, renders
/// (`showTabStrip`; `showTitleBar` adds nothing that `row_held_open` does
/// not already hold). `row_held_open` is required on purpose; the WebView
/// lost this clause once when it was defaultable (`5ca49d760`).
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
    fn the_integrated_title_bar_holds_the_row_and_is_macos_only() {
        assert!(show_tab_strip(
            1,
            false,
            title_row_held_open(true, false, true)
        ));
        assert!(!show_tab_strip(
            1,
            false,
            title_row_held_open(false, true, true)
        ));
        assert!(integrated_title_bar(WindowOs::Mac, true));
        assert!(!integrated_title_bar(WindowOs::Mac, false));
        assert!(!integrated_title_bar(WindowOs::Linux, true));
        assert!(!integrated_title_bar(WindowOs::Windows, true));
    }

    #[test]
    fn a_lone_tab_shows_only_while_drawn_controls_hold_the_row_open() {
        let held = |show, mac| title_row_held_open(false, show, mac);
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
