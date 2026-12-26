//! Bookmark folders (#2426): made from the sidebar's menu, named in place,
//! folded by a click, and deleted from their own menu, after a question if
//! they hold any bookmark. What they hold is `model::store`'s.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::{row_menu, Row, SidebarAction};
use crate::domain::dialog::Span;
use crate::domain::layout::SidebarStyle;
use crate::domain::menu::MenuEntry;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::menus::MenuCommand;
use crate::ui::modal::Card;
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

/// The folder being named, and its field.
pub struct FolderRename {
    name: String,
    pub(super) input: Entity<InputState>,
    _sub: Subscription,
}

impl FolderRename {
    /// The field, if `row` is the folder it names.
    pub(super) fn field(&self, row: &Row) -> Option<Entity<InputState>> {
        (row.fold.is_some() && row.label == self.name).then(|| self.input.clone())
    }
}

/// The sidebar's own menu, which its Bookmarks' menus end with.
pub fn sidebar_menu() -> Vec<MenuEntry<MenuCommand>> {
    row_menu(SidebarAction::NewBookmarkFolder)
}

/// `entries`, then the sidebar's own.
pub fn with_sidebar_menu(mut entries: Vec<MenuEntry<MenuCommand>>) -> Vec<MenuEntry<MenuCommand>> {
    entries.push(MenuEntry::Separator);
    entries.extend(sidebar_menu());
    entries
}

/// A bookmark folder's menu.
pub fn folder_menu(name: &str) -> Vec<MenuEntry<MenuCommand>> {
    let mut entries = row_menu(SidebarAction::RenameBookmarkFolder(name.into()));
    entries.extend(row_menu(SidebarAction::DeleteBookmarkFolder(name.into())));
    with_sidebar_menu(entries)
}

/// The row of the folder being named: its field in the name's place.
pub(super) fn rename_row(
    icon: AnyElement,
    input: &Entity<InputState>,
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
        .px(tk.px(style.item_pad_x))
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

impl WorkspaceView {
    /// A new folder, its name ready to be typed over.
    pub(crate) fn new_bookmark_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut name = String::new();
        AppState::update_store(cx, |s| name = s.new_bookmark_folder());
        self.sidebar_collapsed.remove("Bookmarks");
        self.rename_bookmark_folder(&name, window, cx);
    }

    pub(crate) fn rename_bookmark_folder(
        &mut self,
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
            AppState::update_store(cx, |s| s.rename_bookmark_folder(&rename.name, &typed));
            // Unless something else has the keyboard by now. The field keeps
            // it when its row goes, with the section folded or the sidebar
            // hidden.
            let own = rename.input.read(cx).focus_handle(cx);
            if window.focused(cx).is_none_or(|f| f == own) {
                ws.focus_active(window, cx);
            }
            cx.notify();
        });
        self.sidebar_rename = Some(FolderRename {
            name: name.into(),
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
        let store = &AppState::get(cx).store;
        let Some(folder) = store.bookmark_folders.iter().find(|f| f.name == name) else {
            return;
        };
        let asked = folder.clone();
        let delete = SidebarAction::DeleteBookmarkFolder(name.into());
        let held = match folder.bookmarks.len() {
            0 => return super::handle(&delete, cx),
            1 => "the bookmark".to_string(),
            n => format!("the {n} bookmarks"),
        };
        let body = vec![
            Span::plain("Delete "),
            Span::strong(name),
            Span::plain(format!(
                " and {held} in it? The folders on your disk are not deleted."
            )),
        ];
        let ws = cx.weak_entity();
        crate::ui::dialogs::confirm_cancel_first(
            Card::ScmConfirm,
            "Delete Bookmark Folder".into(),
            body,
            "Delete".into(),
            window,
            cx,
            move |window, cx| {
                if AppState::get(cx).store.bookmark_folders.contains(&asked) {
                    return super::handle(&delete, cx);
                }
                let name = asked.name.clone();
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
