//! Bookmark folders (#2426): made from the sidebar's menu, named in place,
//! folded by a click, and deleted from their own menu, after a question if
//! they hold any bookmark. What they hold is `model::store`'s. A saved pane
//! layout is renamed the same way (#2656).

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::{row_menu, Row, SidebarAction};
use crate::domain::dialog::Span;
use crate::domain::layout::SidebarStyle;
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::domain::sidebar_mode::SidebarMode;
use crate::domain::window_session::rename_workspace;
use crate::model::store::BookmarkFolder;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::menus::{Dispatch, MenuCommand};
use crate::ui::modal::Card;
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

/// What is being named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Renamed {
    Folder(String),
    /// A saved pane layout, by its id.
    Layout(String),
}

/// The folder or layout being named, and its field.
pub struct Rename {
    what: Renamed,
    pub(super) input: Entity<InputState>,
    _sub: Subscription,
}

impl Rename {
    /// The field, if `row` is what it names.
    pub(super) fn field(&self, row: &Row) -> Option<Entity<InputState>> {
        let here = match &self.what {
            Renamed::Folder(name) => row.fold.is_some() && row.label == *name,
            Renamed::Layout(id) => row.layout.as_ref() == Some(id),
        };
        here.then(|| self.input.clone())
    }
}

/// The sidebar's own menu, which its Bookmarks' menus end with, and in a
/// narrow style every icon's.
#[derive(Debug, Clone, Copy)]
pub struct SidebarMenu {
    /// The style it is drawn in, where it can be changed: not in a file
    /// picker.
    pub mode: Option<SidebarMode>,
    /// Whether a narrow style, without the header that offers it, has system
    /// folders to bring back.
    pub restores: bool,
}

impl SidebarMenu {
    pub fn entries(self) -> Vec<MenuEntry<MenuCommand>> {
        let mut entries = row_menu(SidebarAction::NewBookmarkFolder(None));
        if self.restores {
            entries.extend(row_menu(SidebarAction::RestoreSystemFolders));
        }
        if let Some(current) = self.mode {
            entries.push(MenuEntry::Label("Sidebar Style".into()));
            entries.extend(SidebarMode::ALL.map(|mode| {
                let choose = Dispatch::new(SidebarAction::SetMode(mode));
                let item = MenuItem::new(mode.label(), MenuCommand::Dispatch(choose));
                MenuEntry::Item(item.checked(mode == current))
            }));
        }
        entries
    }

    /// `entries`, then the sidebar's own.
    pub fn after(self, mut entries: Vec<MenuEntry<MenuCommand>>) -> Vec<MenuEntry<MenuCommand>> {
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }
        entries.extend(self.entries());
        entries
    }
}

/// A bookmark folder's menu.
pub fn folder_menu(name: &str, own: SidebarMenu) -> Vec<MenuEntry<MenuCommand>> {
    let mut entries = row_menu(SidebarAction::RenameBookmarkFolder(name.into()));
    entries.extend(row_menu(SidebarAction::DeleteBookmarkFolder(name.into())));
    entries.extend(row_menu(SidebarAction::NewBookmarkFolder(Some(
        name.into(),
    ))));
    own.after(entries)
}

/// The row of what is being named: its field in the name's place.
pub(super) fn rename_row(
    icon: AnyElement,
    input: &Entity<InputState>,
    indent: f32,
    style: &SidebarStyle,
    tk: &Tokens,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    div()
        .id("bookmark-folder-rename")
        .test_support()
        .flex()
        .items_center()
        .gap(tk.px(10.))
        .min_h(tk.px(style.item_min_height))
        .pl(tk.px(indent))
        .pr(tk.px(style.item_pad_x))
        .capture_key_down(cx.listener(|ws, e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                ws.sidebar_rename = None;
                ws.focus_active(window, cx);
                cx.notify();
            }
        }))
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(TextField::new("bookmark-folder-name", Field::NewFolder, input).w_full()),
        )
        .into_any_element()
}

/// The bookmark folder `name` and those inside it.
fn folder_tree(name: &str, cx: &App) -> Vec<BookmarkFolder> {
    let tree = AppState::get(cx).store.folder_tree(name);
    tree.into_iter().cloned().collect()
}

impl WorkspaceView {
    /// A new folder, in `parent` if it names one, its name ready to be typed
    /// over.
    pub(crate) fn new_bookmark_folder(
        &mut self,
        parent: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut name = String::new();
        AppState::update_store(cx, |s| {
            name = s.new_bookmark_folder(parent);
            for f in s.bookmark_folders.iter_mut() {
                f.collapsed &= Some(f.name.as_str()) != parent;
            }
        });
        self.sidebar_collapsed.remove("Bookmarks");
        self.rename_bookmark_folder(&name, window, cx);
    }

    pub(crate) fn rename_bookmark_folder(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_naming_card(name, cx);
        self.rename_in_sidebar(Renamed::Folder(name.into()), name, window, cx);
    }

    pub(crate) fn rename_layout(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let layouts = &AppState::get(cx).store.workspaces;
        if let Some(name) = layouts.iter().find(|w| w.id == id).map(|w| w.name.clone()) {
            self.rename_in_sidebar(Renamed::Layout(id.into()), &name, window, cx);
        }
    }

    /// Puts a field with `name` in it in the row of `what`.
    fn rename_in_sidebar(
        &mut self,
        what: Renamed,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.to_string()));
        input.update(cx, |st, cx| {
            st.focus(window, cx);
            st.set_selected_range(0..name.len(), cx);
        });
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| {
            if !matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                return;
            }
            let Some(rename) = ws.sidebar_rename.take() else {
                return;
            };
            let typed = rename.input.read(cx).value().to_string();
            AppState::update_store(cx, |s| match &rename.what {
                Renamed::Folder(name) => s.rename_bookmark_folder(name, &typed),
                Renamed::Layout(id) => {
                    rename_workspace(&mut s.workspaces, id, &typed, AppState::now_ms())
                }
            });
            // Unless something else has the keyboard by now. The field keeps
            // it when its row goes, with the section folded or the sidebar
            // hidden.
            let own = rename.input.read(cx).focus_handle(cx);
            if window.focused(cx).is_none_or(|f| f == own) {
                ws.focus_active(window, cx);
            }
            cx.notify();
        });
        self.sidebar_rename = Some(Rename {
            what,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    /// Deletes the folder `name`, asking first if it holds any bookmark, and
    /// again if that is no longer what was asked about.
    pub(crate) fn delete_bookmark_folder(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = folder_tree(name, cx);
        let delete = SidebarAction::DeleteBookmarkFolder(name.into());
        let bookmarks = asked.iter().map(|f| f.bookmarks.len()).sum::<usize>();
        let counted = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("the {one}")),
            n => Some(format!("the {n} {one}s")),
        };
        let folders = asked.len().saturating_sub(1);
        let held = [counted(folders, "folder"), counted(bookmarks, "bookmark")];
        let held = held.into_iter().flatten().collect::<Vec<_>>().join(" and ");
        if held.is_empty() {
            return super::handle(&delete, cx);
        }
        let body = vec![
            Span::plain("Delete "),
            Span::strong(name),
            Span::plain(format!(
                " and {held} in it? The folders on your disk are not deleted."
            )),
        ];
        let name = name.to_string();
        let ws = cx.weak_entity();
        crate::ui::dialogs::confirm_cancel_first(
            Card::ScmConfirm,
            "Delete Bookmark Folder".into(),
            body,
            "Delete".into(),
            window,
            cx,
            move |window, cx| {
                if folder_tree(&name, cx) == asked {
                    return super::handle(&delete, cx);
                }
                let name = name.clone();
                ws.update(cx, |_, cx| {
                    cx.defer_in(window, move |ws, window, cx| {
                        ws.delete_bookmark_folder(&name, window, cx)
                    })
                })
                .ok();
            },
        );
    }
}
