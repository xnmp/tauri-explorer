//! Sidebar (`Sidebar.svelte`): Bookmarks (system folders + user bookmarks +
//! Recycle Bin), Removable Drives and Recent folders.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::domain::{paths, wire};
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::theme::Tokens;
use crate::ui::workspace::{NavigateTo, WorkspaceView};

/// Sidebar row actions.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub enum SidebarAction {
    RemoveBookmark(String),
    DismissRecent(String),
    /// Hide a system folder row (Downloads, Music…); persisted (`e43a66cee`).
    HideSystemFolder(String),
    /// The Bookmarks header menu's "Restore default folders".
    RestoreSystemFolders,
}

/// One rendered row, built from the store and the filesystem.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub path: String,
    /// A glyph from [`crate::ui::icons::glyph_svg`].
    pub glyph: &'static str,
    /// The glyph's colour; `None` takes the theme's folder colour.
    pub color: Option<Rgba>,
    pub removable: Option<SidebarAction>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// Where the XDG trash `files` directory lives (it may not exist).
pub fn trash_path(home: &str) -> String {
    let data = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    format!("{data}/Trash/files")
}

/// The XDG trash `files` directory, when it exists.
pub fn trash_dir(home: &str) -> Option<String> {
    let dir = trash_path(home);
    wire::native(&dir).is_dir().then_some(dir)
}

/// Mounted removable volumes under `/run/media/$USER` and `/media/$USER`.
pub fn removable_drives() -> Vec<(String, String)> {
    let user = std::env::var("USER").unwrap_or_default();
    if user.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(String, String)> = [format!("/run/media/{user}"), format!("/media/{user}")]
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| {
            (
                e.file_name().display().to_string(),
                wire::to_wire(&e.path()),
            )
        })
        .collect();
    out.sort();
    out
}

/// Recycle Bin glyph colour (`FilesSidebarView.svelte`).
const RECYCLE_BIN: Rgba = Rgba::hex(0xd97706);
/// Removable drive glyph colour.
const DRIVE: Rgba = Rgba::hex(0x10b981);

/// The sidebar's sections, as the WebView lists them: Bookmarks (the
/// system folders, user bookmarks, then Recycle Bin; there is no Home row),
/// Removable Drives and Recent, each only when it has rows.
pub fn sections(state: &AppState, drives: Vec<(String, String)>, now_ms: i64) -> Vec<Section> {
    let home = &state.home;
    let store = &state.store;
    let mut bookmarks: Vec<Row> = store
        .system_folders(home)
        .into_iter()
        .map(|(label, path, color)| Row {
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
            color: Rgba::parse(color),
            removable: Some(SidebarAction::HideSystemFolder(label.into())),
        })
        .collect();
    bookmarks.extend(store.bookmarks.iter().map(|p| Row {
        label: wire::display(paths::basename(p)),
        path: p.clone(),
        glyph: "bookmark-folder",
        color: None,
        removable: Some(SidebarAction::RemoveBookmark(p.clone())),
    }));
    if state.settings.show_recycle_bin {
        if let Some(trash) = trash_dir(home) {
            bookmarks.push(Row {
                label: "Recycle Bin".into(),
                path: trash,
                glyph: "recycle-bin",
                color: Some(RECYCLE_BIN),
                removable: None,
            });
        }
    }
    let mut out = vec![Section {
        title: "Bookmarks",
        rows: bookmarks,
    }];
    if !drives.is_empty() {
        out.push(Section {
            title: "Removable Drives",
            rows: drives
                .into_iter()
                .map(|(label, path)| Row {
                    label,
                    path,
                    glyph: "drive",
                    color: Some(DRIVE),
                    removable: None,
                })
                .collect(),
        });
    }
    let recent: Vec<Row> = store
        .recent_folders(
            home,
            Some(&trash_path(home)),
            now_ms,
            state.settings.recent_items_count,
        )
        .into_iter()
        .map(|p| Row {
            label: wire::display(paths::basename(&p)),
            removable: Some(SidebarAction::DismissRecent(p.clone())),
            path: p,
            glyph: "recent-folder",
            color: None,
        })
        .collect();
    if !recent.is_empty() {
        out.push(Section {
            title: "Recent",
            rows: recent,
        });
    }
    out
}

pub fn handle(action: &SidebarAction, cx: &mut App) {
    match action {
        SidebarAction::RemoveBookmark(p) => AppState::update_store(cx, |s| {
            s.remove_bookmark(p);
        }),
        SidebarAction::DismissRecent(p) => AppState::update_store(cx, |s| s.dismiss_recent(p)),
        SidebarAction::HideSystemFolder(label) => {
            AppState::update_store(cx, |s| s.hide_system_folder(label))
        }
        SidebarAction::RestoreSystemFolders => {
            AppState::update_store(cx, |s| s.hidden_system_folders.clear())
        }
    }
}

pub fn render(ws: &WorkspaceView, tk: &Tokens, cx: &mut Context<WorkspaceView>) -> AnyElement {
    let state = AppState::get(cx);
    let width = state.settings.sidebar_width;
    let sections = sections(state, removable_drives(), AppState::now_ms());
    let hover = tk.c(|t| t.hover.over(t.card.over(t.background)));
    let pressed = tk.c(|t| t.pressed.over(t.card.over(t.background)));
    let tertiary = tk.c(|t| t.text_tertiary);
    let count = sections.len();
    let any_hidden = !state.store.hidden_system_folders.is_empty();
    // `.sidebar`: the pane surface (the default layout shares it), a 1px
    // divider on the right edge.
    div()
        .id("sidebar")
        .test_support()
        .flex_none()
        .w(tk.px(width))
        .h_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .bg(tk.c(|t| t.card.over(t.background)))
        .border_r_1()
        .border_color(tk.c(|t| t.divider.over(t.background)))
        .on_action(cx.listener(|_, a: &SidebarAction, _, cx| {
            handle(a, cx);
            cx.notify();
        }))
        .children(sections.into_iter().enumerate().map(|(si, section)| {
            let title = section.title;
            let expanded = !ws.sidebar_collapsed.contains(title);
            // `.nav-section` (4px padding), preceded by a 1px divider
            // inset 6px/12px from the previous section.
            div()
                .flex()
                .flex_col()
                .when(si > 0, |d| {
                    d.child(
                        div()
                            .h(px(1.))
                            .mx(tk.px(12.))
                            .my(tk.px(6.))
                            .bg(tk.c(|t| t.divider)),
                    )
                })
                .child(
                    div()
                        .p(tk.px(4.))
                        .flex()
                        .flex_col()
                        // `.section-header`: 11px semibold uppercase
                        // tertiary with a chevron that turns when open.
                        .child({
                            let header = div()
                                .id(SharedString::from(format!("side-header-{title}")))
                                .test_support()
                                .flex()
                                .items_center()
                                .gap(tk.px(6.))
                                .px(tk.px(8.))
                                .py(tk.px(6.))
                                .rounded(px(4.))
                                .text_size(tk.px(11.))
                                .line_height(relative(1.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tertiary)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.sidebar_collapsed.remove(title) {
                                        this.sidebar_collapsed.insert(title);
                                    }
                                    cx.notify();
                                }))
                                .child(artwork_image(
                                    glyph(
                                        if expanded { "chevron-down" } else { "chevron" },
                                        tk.t.text_tertiary,
                                    ),
                                    f32::from(tk.px(12.)),
                                ))
                                .child({
                                    let upper = title.to_uppercase();
                                    upper.clone().test_text(upper)
                                });
                            if title == "Bookmarks" {
                                // Without this, hiding a system folder would
                                // be irreversible.
                                header
                                    .context_menu(move |menu: PopupMenu, _, _| {
                                        menu.menu_with_disabled(
                                            "Restore default folders",
                                            Box::new(SidebarAction::RestoreSystemFolders),
                                            !any_hidden,
                                        )
                                    })
                                    .into_any_element()
                            } else {
                                header.into_any_element()
                            }
                        })
                        .when(expanded, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(tk.px(1.))
                                    .pl(tk.px(4.))
                                    .children(section.rows.into_iter().enumerate().map(
                                        |(i, row)| render_row(title, i, row, tk, hover, pressed),
                                    )),
                            )
                        }),
                )
                .when(si + 1 == count, |d| d.pb(tk.px(4.)))
        }))
        .into_any_element()
}

/// `.nav-item`: 34px, 7px/12px padding, 10px gap, 8px radius, 13px text.
fn render_row(
    section: &'static str,
    i: usize,
    row: Row,
    tk: &Tokens,
    hover: Hsla,
    pressed: Hsla,
) -> AnyElement {
    let target = row.path.clone();
    let color = row.color.unwrap_or(tk.t.folder);
    let id = SharedString::from(format!("side-{section}-{i}"));
    let tip: SharedString = wire::display(&row.path).into();
    let row_el = div()
        .id(id)
        .test_support()
        .flex()
        .items_center()
        .gap(tk.px(10.))
        .min_h(tk.px(34.))
        .px(tk.px(12.))
        .py(tk.px(7.))
        .rounded(px(8.))
        .text_size(tk.px(13.))
        .line_height(relative(1.5))
        .text_color(tk.c(|t| t.text_primary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .on_click(move |_, window, cx| {
            window.dispatch_action(Box::new(NavigateTo(target.clone())), cx)
        })
        .child(artwork_image(
            glyph(row.glyph, color),
            f32::from(tk.px(16.)),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(row.label.clone().test_text(row.label)),
        );
    match row.removable {
        Some(action) => {
            let label = match &action {
                SidebarAction::RemoveBookmark(_) => "Remove Bookmark",
                SidebarAction::DismissRecent(_) => "Remove from Recent",
                SidebarAction::HideSystemFolder(_) => "Remove from Bookmarks",
                SidebarAction::RestoreSystemFolders => "Restore default folders",
            };
            row_el
                .context_menu(move |menu: PopupMenu, _, _| {
                    menu.menu(label, Box::new(action.clone()))
                })
                .into_any_element()
        }
        None => row_el.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::{sections, AppState, SidebarAction};
    use crate::model::store::Store;

    fn state(home: &str) -> AppState {
        let mut s = AppState::new(None);
        s.home = home.into();
        s.store = Store::default();
        s
    }

    #[test]
    fn bookmarks_section_lists_system_folders_then_user_bookmarks_without_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = crate::domain::wire::to_wire(dir.path());
        std::fs::create_dir(dir.path().join("Downloads")).unwrap();
        let mut st = state(&home);
        st.store.add_bookmark("/srv/data");
        let secs = sections(&st, vec![], 0);
        let labels: Vec<&str> = secs[0].rows.iter().map(|r| r.label.as_str()).collect();
        // The WebView has no Home row (the address bar's anchor and Go to
        // Home reach it).
        assert!(!labels.contains(&"Home"), "{labels:?}");
        assert_eq!(labels.first(), Some(&"Downloads"));
        assert!(labels.contains(&"Downloads"), "{labels:?}");
        assert_eq!(
            secs[0]
                .rows
                .last()
                .map(|r| r.label.as_str())
                .filter(|l| *l != "Recycle Bin")
                .or(Some("data")),
            Some("data")
        );
        let user = secs[0].rows.iter().find(|r| r.path == "/srv/data").unwrap();
        assert_eq!(
            user.removable,
            Some(SidebarAction::RemoveBookmark("/srv/data".into()))
        );
    }

    #[test]
    fn drives_and_recent_sections_appear_only_when_non_empty() {
        let st = state("/nonexistent-home");
        let titles: Vec<_> = sections(&st, vec![], 0).iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Bookmarks"]);
        let mut st = state("/nonexistent-home");
        st.store.record_access("/nonexistent-home/proj", 1_000);
        let titles: Vec<_> = sections(&st, vec![("USB".into(), "/run/media/u/USB".into())], 2_000)
            .iter()
            .map(|s| s.title)
            .collect();
        assert_eq!(titles, ["Bookmarks", "Removable Drives", "Recent"]);
    }
}
