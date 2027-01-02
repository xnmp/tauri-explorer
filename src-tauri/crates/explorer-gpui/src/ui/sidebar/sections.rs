//! What the sidebar lists: its sections and their rows, built from the store,
//! the drives and the settings.

use explorer_platform::files::drives::{CloudProvider, Drive, DriveKind};

use super::SidebarAction;
use crate::domain::{paths, wire};
use crate::ui::app_state::AppState;

/// One rendered row, built from the store and the filesystem.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub path: String,
    /// A glyph from [`crate::ui::icons::glyph_svg`].
    pub glyph: &'static str,
    pub removable: Option<SidebarAction>,
    /// Dim text after the label (a drive's letter).
    pub detail: Option<String>,
    /// Clicking mounts this volume first (it has no path yet).
    pub mount: Option<String>,
    /// The WebView draws the row as a `<button>` (drives, Recycle Bin), so
    /// its text has no tracking; bookmark and Recent rows are `<div>`s
    /// with the body's (`PS-2`).
    pub button: bool,
    /// What the row is to a drag (AUD-2).
    pub drag: RowDrag,
    /// A bookmark folder (#2426), and whether it is open.
    pub fold: Option<bool>,
    /// How many bookmark folders the row is in.
    pub depth: usize,
    /// The saved pane layout it is, by its id (#2656).
    pub layout: Option<String>,
}

/// What a row is to a drag (`FilesSidebarView.svelte`): system folders and
/// user bookmarks are `.bookmark-drop-target`s, a user bookmark also
/// reorders, and a Recent folder drags to be pinned. Every row with a
/// folder drags to a pane (#2401): system folders, mounted drives and the
/// Recycle Bin (`Place`) only there, as does a drive the drop has to mount
/// first (`Unmounted`, by its device id, #2679).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowDrag {
    None,
    Place,
    Unmounted,
    System,
    Bookmark,
    Recent,
    /// A bookmark folder: it takes bookmarks and other such folders. The
    /// drag's `path` is its name.
    Folder,
}

impl RowDrag {
    pub(super) fn is_target(self) -> bool {
        matches!(self, RowDrag::System | RowDrag::Bookmark)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// The sidebar's drive rows, from the platform's drive list
/// (`files::drives`, L:546): "Removable Drives" holds removable and
/// unknown volumes, "Cloud & Remote" every cloud mount on every platform
/// (`sidebarCloudDrives`: the Windows Google Drive letter, #1894, and the
/// Linux/macOS GVfs or rclone mount, #2056), each with its provider's mark.
fn drive_rows(drives: &[Drive], cloud: bool) -> Vec<Row> {
    drives
        .iter()
        .filter(|d| {
            if cloud {
                d.kind == DriveKind::Cloud
            } else {
                matches!(d.kind, DriveKind::Removable | DriveKind::Unknown)
            }
        })
        .filter(|d| d.path.is_some() || d.device_id.is_some())
        .map(|d| Row {
            label: d.name.clone(),
            path: d.path.clone().unwrap_or_default(),
            glyph: match (cloud, &d.provider) {
                (false, _) => "drive",
                (true, Some(CloudProvider::GoogleDrive)) => "google-drive",
                (true, Some(CloudProvider::Wsl)) => "tux",
                (true, None) => "cloud",
            },
            removable: None,
            detail: d.path.as_ref().and(d.detail.clone()),
            mount: d.path.is_none().then(|| d.device_id.clone()).flatten(),
            button: true,
            drag: match d.path {
                Some(_) => RowDrag::Place,
                None => RowDrag::Unmounted,
            },
            fold: None,
            depth: 0,
            layout: None,
        })
        .collect()
}

pub(super) fn bookmark_row(path: &str, depth: usize) -> Row {
    let label = wire::display(paths::basename(path));
    Row {
        glyph: crate::domain::special_folders::bookmark_icon(&label),
        label,
        path: path.into(),
        removable: Some(SidebarAction::RemoveBookmark(path.into())),
        detail: None,
        mount: None,
        button: false,
        drag: RowDrag::Bookmark,
        fold: None,
        depth,
        layout: None,
    }
}

/// The bookmark folders in `parent`, or the outermost ones, each followed by
/// its own rows while it is open: its bookmarks, then its folders (#2445).
pub(super) fn folder_rows(store: &crate::model::store::Store, parent: Option<&str>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut waiting: Vec<_> = store.folders_in(parent).map(|f| (f, 0)).collect();
    waiting.reverse();
    while let Some((folder, depth)) = waiting.pop() {
        rows.push(Row {
            label: folder.name.clone(),
            path: String::new(),
            glyph: "bookmark-group",
            removable: None,
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::Folder,
            fold: Some(!folder.collapsed),
            depth,
            layout: None,
        });
        if !folder.collapsed {
            rows.extend(folder.bookmarks.iter().map(|p| bookmark_row(p, depth + 1)));
            let at = waiting.len();
            waiting.extend(store.folders_in(Some(&folder.name)).map(|f| (f, depth + 1)));
            waiting[at..].reverse();
        }
    }
    rows
}

/// The sidebar's sections, as the WebView lists them: Bookmarks (the
/// system folders, user bookmarks, then Recycle Bin; there is no Home row),
/// Removable Drives and Recent, each only when it has rows; then the saved
/// pane layouts, if there are any (#2656).
pub fn sections(state: &AppState, now_ms: i64) -> Vec<Section> {
    let home = &state.home;
    let store = &state.store;
    let mut bookmarks: Vec<Row> = store
        .system_folders(home)
        .into_iter()
        .map(|(label, path)| Row {
            label: label.into(),
            glyph: match label {
                "Downloads" => "download",
                "Documents" => "document",
                "Pictures" => "picture",
                "Videos" => "video",
                "Music" => "music",
                _ => "bookmark-folder",
            },
            path,
            removable: Some(SidebarAction::HideSystemFolder(label.into())),
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::System,
            fold: None,
            depth: 0,
            layout: None,
        })
        .collect();
    bookmarks.extend(store.bookmarks.iter().map(|p| bookmark_row(p, 0)));
    bookmarks.extend(folder_rows(store, None));
    if state.settings.show_recycle_bin {
        // The in-app Recycle Bin location, listed through the platform
        // (L:863), never the raw `Trash/files` folder.
        bookmarks.push(Row {
            label: "Recycle Bin".into(),
            path: crate::model::trash::LOCATION.into(),
            glyph: "recycle-bin",
            removable: None,
            detail: None,
            mount: None,
            button: true,
            drag: RowDrag::Place,
            fold: None,
            depth: 0,
            layout: None,
        });
    }
    let mut out = vec![Section {
        title: "Bookmarks",
        rows: bookmarks,
    }];
    for (title, cloud) in [("Removable Drives", false), ("Cloud & Remote", true)] {
        let rows = drive_rows(&state.drives, cloud);
        if !rows.is_empty() {
            out.push(Section { title, rows });
        }
    }
    let recent: Vec<Row> = store
        .recent_folders(
            home,
            Some(crate::model::trash::LOCATION),
            now_ms,
            state.settings.recent_items_count,
        )
        .into_iter()
        .map(|p| Row {
            label: wire::display(paths::basename(&p)),
            removable: Some(SidebarAction::DismissRecent(p.clone())),
            path: p,
            glyph: "recent-folder",
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::Recent,
            fold: None,
            depth: 0,
            layout: None,
        })
        .collect();
    if !recent.is_empty() {
        out.push(Section {
            title: "Recent",
            rows: recent,
        });
    }
    let layouts: Vec<Row> = (store.workspaces.iter())
        .map(|w| Row {
            label: w.name.clone(),
            path: String::new(),
            glyph: "layout",
            removable: None,
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::None,
            fold: None,
            depth: 0,
            layout: Some(w.id.clone()),
        })
        .collect();
    if !layouts.is_empty() {
        out.push(Section {
            title: "Layouts",
            rows: layouts,
        });
    }
    out
}
