//! The menu of a pane's title (#2630).

use super::*;
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::ui::menus::{Dispatch, MenuCommand, MenuStyle};

/// Copies a folder's path.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub(super) struct CopyFolderPath(String);

impl WorkspaceView {
    /// The menu of pane `id`'s title, which becomes the active pane. A home
    /// screen has no folder to copy.
    pub(in crate::ui) fn open_title_menu(
        &mut self,
        id: PaneId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_pane(id, window, cx);
        if self.pane_at_home(id, cx) {
            return;
        }
        let path = self.panes[&id].read(cx).state.path().to_string();
        let copy = MenuCommand::Dispatch(Dispatch::new(CopyFolderPath(path)));
        let entries = vec![MenuEntry::Item(
            MenuItem::new("Copy path", copy).icon("menu-copy-path"),
        )];
        self.title_menu.update(cx, |host, cx| {
            host.show(entries, MenuStyle::Context, at, false, window, cx)
        });
    }

    pub(super) fn copy_folder_path(
        &mut self,
        a: &CopyFolderPath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(wire::display(&a.0)));
        let kind = crate::domain::toast::ToastKind::Clipboard { cut: false };
        self.show_toast(kind, "Copied path".into(), cx);
    }
}
