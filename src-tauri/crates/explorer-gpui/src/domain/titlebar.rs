//! Title bar and tab strip visibility (`src/lib/domain/titlebar.ts`).
//!
//! The title row hosts the tab strip, a drag region and, off macOS, the
//! window controls. It renders while the tab strip has something to show:
//! more than one tab, or a row held open by drawn window controls. Once the controls hold the row open,
//! hiding a lone tab saves no space and costs the label of the open folder
//! (#504), so the strip then shows even for one tab. With the controls off
//! (`showWindowControls`, which users on tiling compositors turn off) a
//! lone tab hides the whole row, however many panes it has: the WebView
//! keeps it for a split lone tab (renameable, `showWindowTabBar`), which
//! the maintainer asked not to (2026-12-20).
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

/// Whether the tab strip, and with it the title row, renders
/// (`showTabStrip`; `showTitleBar` adds nothing that `row_held_open` does
/// not already hold): more than one tab, or a row held open. `row_held_open`
/// is required on purpose; the WebView lost this clause once when it was
/// defaultable (`5ca49d760`).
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
/// make them differ, nor on Windows does a separator style or case
/// (`directoryKey`: git spells the root with `/`, the pane with `\`).
/// `drive_name` names the root of a drive that has a name of its own.
pub fn git_tab_label(
    cwd: &str,
    repo_root: &str,
    drive_name: &dyn Fn(&str) -> Option<String>,
) -> GitTabLabel {
    let title = |p: &str| {
        let name = drive_name(p).unwrap_or_else(|| crate::domain::paths::tab_title(p));
        crate::domain::wire::display(&name)
    };
    if crate::domain::paths::directory_key(cwd) == crate::domain::paths::directory_key(repo_root) {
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

/// Between pane folder names in a split tab's plain-text title
/// (`PANE_TITLE_SEPARATOR`).
pub const PANE_TITLE_SEPARATOR: &str = " | ";

/// The longest tab name kept. The WebView keeps any length; this only
/// bounds what a paste can put in the session file.
pub const MAX_TAB_NAME_CHARS: usize = 256;

/// One pane of a split tab's title (`splitTabDisplay`, #1935): its folder
/// name, whether it is the tab's focused pane, and its cell in the unit
/// square `[x, y, w, h]` for the layout icon.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitPaneTitle {
    pub name: String,
    pub focused: bool,
    pub rect: [f32; 4],
}

/// How a multi-pane tab labels itself: each pane's folder (the active tab
/// dims all but the focused one's), or the name it was renamed to.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitTabLabel {
    pub panes: Vec<SplitPaneTitle>,
    pub custom: Option<String>,
}

impl SplitTabLabel {
    /// The plain-text title (`multiPaneTitle`): the custom name, else every
    /// pane's folder joined with " | ".
    pub fn title(&self) -> String {
        match &self.custom {
            Some(name) => name.clone(),
            None => self
                .panes
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(PANE_TITLE_SEPARATOR),
        }
    }
}

/// `canRenameTab`: only a tab with two or more panes can be renamed.
pub fn can_rename_tab(pane_count: usize) -> bool {
    pane_count > 1
}

/// `renameTab`'s name: trimmed; an empty one renames nothing.
pub fn tab_name(input: &str) -> Option<String> {
    let trimmed = input.trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(MAX_TAB_NAME_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_title_joins_the_pane_folders_unless_renamed() {
        let pane = |name: &str, focused| SplitPaneTitle {
            name: name.into(),
            focused,
            rect: [0., 0., 0.5, 1.],
        };
        let mut label = SplitTabLabel {
            panes: vec![pane("user", false), pane("home", true)],
            custom: None,
        };
        assert_eq!(label.title(), "user | home");
        label.custom = Some("My Workspace".into());
        assert_eq!(label.title(), "My Workspace");
    }

    #[test]
    fn only_split_tabs_rename_and_blank_names_rename_nothing() {
        assert!(!can_rename_tab(1));
        assert!(can_rename_tab(2));
        assert_eq!(tab_name("  My Workspace \n"), Some("My Workspace".into()));
        assert_eq!(tab_name("   "), None);
        assert_eq!(tab_name(""), None);
        let long = "x".repeat(10_000);
        assert_eq!(
            tab_name(&long).map(|n| n.chars().count()),
            Some(MAX_TAB_NAME_CHARS)
        );
    }

    #[test]
    fn a_folder_inside_a_repository_shows_the_repo_then_the_folder() {
        assert_eq!(
            git_tab_label("/home/u/proj/src/ui", "/home/u/proj", &|_| None),
            GitTabLabel {
                repo: Some("proj".into()),
                name: "ui".into()
            }
        );
        assert_eq!(
            git_tab_label("/home/u/proj/", "/home/u/proj", &|_| None),
            GitTabLabel {
                repo: None,
                name: "proj".into()
            },
            "at the root the repo is the name"
        );
        assert_eq!(git_tab_label("/", "/", &|_| None).repo, None);
        // The root as git spells it still equals the pane's own spelling.
        assert_eq!(
            git_tab_label("C:\\Dev\\proj", "c:/Dev/proj", &|_| None).repo,
            None
        );
        let drive_name = |p: &str| (p == "/m/e").then(|| "TOURO".to_string());
        let on_drive = git_tab_label("/m/e/src", "/m/e", &drive_name);
        assert_eq!(on_drive.repo.as_deref(), Some("TOURO"), "#2595");
    }

    #[test]
    fn the_integrated_title_bar_holds_the_row_and_is_macos_only() {
        assert!(show_tab_strip(1, title_row_held_open(true, false, true)));
        assert!(!show_tab_strip(1, title_row_held_open(false, true, true)));
        assert!(integrated_title_bar(WindowOs::Mac, true));
        assert!(!integrated_title_bar(WindowOs::Mac, false));
        assert!(!integrated_title_bar(WindowOs::Linux, true));
        assert!(!integrated_title_bar(WindowOs::Windows, true));
    }

    #[test]
    fn a_lone_tab_shows_only_while_drawn_controls_hold_the_row_open() {
        let held = |show, mac| title_row_held_open(false, show, mac);
        assert!(show_tab_strip(1, held(true, false)));
        assert!(
            !show_tab_strip(1, held(false, false)),
            "controls turned off: a lone tab hides the row"
        );
        assert!(
            !show_tab_strip(1, held(true, true)),
            "macOS never draws the controls, whatever the setting"
        );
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
