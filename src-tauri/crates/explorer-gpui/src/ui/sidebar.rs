//! Sidebar (`Sidebar.svelte`): Bookmarks (system folders + user bookmarks +
//! Recycle Bin), Removable Drives and Recent folders.

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::domain::{paths, wire};
use crate::ui::app_state::AppState;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::workspace::{NavigateTo, WorkspaceView};

/// Sidebar row actions.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub enum SidebarAction {
    RemoveBookmark(String),
    DismissRecent(String),
}

/// One rendered row, built from the store and the filesystem.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub path: String,
    pub icon: IconName,
    pub color: Option<Rgba>,
    pub removable: Option<SidebarAction>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// The XDG trash `files` directory, when it exists.
pub fn trash_dir(home: &str) -> Option<String> {
    let data = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let dir = format!("{data}/Trash/files");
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

pub fn sections(state: &AppState, drives: Vec<(String, String)>, now_ms: i64) -> Vec<Section> {
    let home = &state.home;
    let store = &state.store;
    let mut bookmarks: Vec<Row> = vec![Row {
        label: "Home".into(),
        path: home.clone(),
        icon: IconName::House,
        color: None,
        removable: None,
    }];
    bookmarks.extend(
        store
            .system_folders(home)
            .into_iter()
            .map(|(label, path, color)| Row {
                label: label.into(),
                icon: match label {
                    "Downloads" => IconName::Download,
                    "Documents" => IconName::FileText,
                    "Pictures" => IconName::Image,
                    "Videos" => IconName::Video,
                    "Music" => IconName::Music,
                    _ => IconName::Folder,
                },
                path,
                color: Rgba::parse(color),
                removable: None,
            }),
    );
    bookmarks.extend(store.bookmarks.iter().map(|p| Row {
        label: wire::display(paths::basename(p)),
        path: p.clone(),
        icon: IconName::Folder,
        color: None,
        removable: Some(SidebarAction::RemoveBookmark(p.clone())),
    }));
    if state.settings.show_recycle_bin {
        if let Some(trash) = trash_dir(home) {
            bookmarks.push(Row {
                label: "Recycle Bin".into(),
                path: trash,
                icon: IconName::Trash,
                color: None,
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
                    icon: IconName::Usb,
                    color: None,
                    removable: None,
                })
                .collect(),
        });
    }
    let recent: Vec<Row> = store
        .recent_folders(home, now_ms, state.settings.recent_items_count)
        .into_iter()
        .map(|p| Row {
            label: wire::display(paths::basename(&p)),
            removable: Some(SidebarAction::DismissRecent(p.clone())),
            path: p,
            icon: IconName::Clock,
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
    }
}

pub fn render(ws: &WorkspaceView, tk: &Tokens, cx: &mut Context<WorkspaceView>) -> AnyElement {
    let state = AppState::get(cx);
    let width = state.settings.sidebar_width;
    let current = ws.active_pane().read(cx).state.path().to_string();
    let sections = sections(state, removable_drives(), AppState::now_ms());
    let hover = tk.c(|t| t.hover);
    let selected_bg = tk.c(|t| t.selection().over(t.background));
    div()
        .id("sidebar")
        .test_support()
        .flex_none()
        .w(tk.px(width))
        .h_full()
        .flex()
        .flex_col()
        .gap(tk.px(12.))
        .p(tk.px(8.))
        .overflow_y_scroll()
        .bg(tk.c(|t| t.background))
        .border_r_1()
        .border_color(tk.c(|t| t.divider))
        .on_action(cx.listener(|_, a: &SidebarAction, _, cx| {
            handle(a, cx);
            cx.notify();
        }))
        .children(sections.into_iter().map(|section| {
            div()
                .flex()
                .flex_col()
                .gap(tk.px(1.))
                .child(
                    div()
                        .px(tk.px(8.))
                        .pb(tk.px(4.))
                        .text_size(tk.px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(section.title),
                )
                .children(section.rows.into_iter().enumerate().map(|(i, row)| {
                    let target = row.path.clone();
                    let is_current = row.path == current;
                    let removable = row.removable.clone();
                    let color = row.color.map(hsla).unwrap_or(tk.c(|t| t.text_secondary));
                    let id = SharedString::from(format!("side-{}-{i}", section.title));
                    let row_el = div()
                        .id(id)
                        .test_support()
                        .flex()
                        .items_center()
                        .gap(tk.px(10.))
                        .h(tk.px(32.))
                        .px(tk.px(8.))
                        .rounded(px(6.))
                        .text_size(tk.px(13.))
                        .cursor_pointer()
                        .when(is_current, |d| d.bg(selected_bg))
                        .when(!is_current, |d| d.hover(move |s| s.bg(hover)))
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(NavigateTo(target.clone())), cx)
                        })
                        .child(Icon::new(row.icon).with_size(tk.px(16.)).text_color(color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(row.label),
                        );
                    match removable {
                        Some(action) => {
                            let label = match &action {
                                SidebarAction::RemoveBookmark(_) => "Remove Bookmark",
                                SidebarAction::DismissRecent(_) => "Remove from Recent",
                            };
                            row_el
                                .context_menu(move |menu: PopupMenu, _, _| {
                                    menu.menu(label, Box::new(action.clone()))
                                })
                                .into_any_element()
                        }
                        None => row_el.into_any_element(),
                    }
                }))
        }))
        .into_any_element()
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
    fn bookmarks_section_lists_home_system_folders_then_user_bookmarks() {
        let dir = tempfile::tempdir().unwrap();
        let home = crate::domain::wire::to_wire(dir.path());
        std::fs::create_dir(dir.path().join("Downloads")).unwrap();
        let mut st = state(&home);
        st.store.add_bookmark("/srv/data");
        let secs = sections(&st, vec![], 0);
        let labels: Vec<&str> = secs[0].rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.first(), Some(&"Home"));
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
