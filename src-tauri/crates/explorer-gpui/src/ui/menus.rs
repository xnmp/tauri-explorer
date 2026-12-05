//! File-list context menus (`ContextMenu.svelte` §5 of the parity spec).
//! Shortcut hints come from the live keymap through `action_context`.

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{px, Action, App, Context, FocusHandle, Window};

use crate::domain::commands::CommandId;
use crate::domain::navigation::ViewMode;
use crate::ui::actions::Run;
use crate::ui::app_state::AppState;
use crate::ui::pane::PaneView;

/// Copies the selected entries' paths as text.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct CopyPath;

/// Adds or removes a folder bookmark.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleBookmark(pub String);

/// What the menu needs, read from the pane before building.
#[derive(Debug, Clone)]
pub struct MenuModel {
    pub focus: FocusHandle,
    pub selected: Vec<(String, bool)>,
    pub view: ViewMode,
    pub show_hidden: bool,
    pub bookmarked: bool,
    pub can_paste: bool,
}

impl MenuModel {
    pub fn of(pane: &PaneView, cx: &App) -> Self {
        let selected = pane.state.selected_entries();
        let state = AppState::get(cx);
        let bookmarked = selected
            .first()
            .is_some_and(|(p, _)| state.store.is_bookmarked(p));
        Self {
            focus: pane.focus_handle_ref().clone(),
            selected,
            view: pane.state.view,
            show_hidden: pane.state.show_hidden(),
            bookmarked,
            can_paste: state.clipboard.is_some(),
        }
    }
}

fn run(id: CommandId) -> Box<dyn Action> {
    Box::new(Run(id))
}

pub fn file_menu(
    model: MenuModel,
    menu: PopupMenu,
    _window: &mut Window,
    _cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    // `.context-menu { min-width: 220px }`.
    let menu = menu.action_context(model.focus.clone()).min_w(px(220.));
    match model.selected.as_slice() {
        [] => menu
            .menu_with_disabled("Paste", run(CommandId::Paste), !model.can_paste)
            .separator()
            .menu("New folder", run(CommandId::NewFolder))
            .menu("New file", run(CommandId::NewFile))
            .separator()
            .label("View")
            .menu_with_check(
                "Details",
                model.view == ViewMode::Details,
                run(CommandId::ViewDetails),
            )
            .menu_with_check(
                "List",
                model.view == ViewMode::List,
                run(CommandId::ViewList),
            )
            .menu_with_check(
                "Tiles",
                model.view == ViewMode::Tiles,
                run(CommandId::ViewTiles),
            )
            .separator()
            .menu_with_check(
                "Show hidden files",
                model.show_hidden,
                run(CommandId::ToggleHidden),
            ),
        [(path, is_dir)] => {
            let menu = if *is_dir {
                menu
            } else {
                menu.menu("Open", run(CommandId::OpenSelected)).separator()
            };
            let menu = menu
                .menu("Cut", run(CommandId::Cut))
                .menu("Copy", run(CommandId::Copy))
                .menu("Copy Path", Box::new(CopyPath))
                .separator()
                .menu("Rename", run(CommandId::Rename))
                .menu("Delete", run(CommandId::Delete));
            if *is_dir {
                let label = if model.bookmarked {
                    "Remove Bookmark"
                } else {
                    "Add to Bookmarks"
                };
                menu.separator()
                    .menu(label, Box::new(ToggleBookmark(path.clone())))
            } else {
                menu
            }
        }
        _ => menu
            .menu("Cut", run(CommandId::Cut))
            .menu("Copy", run(CommandId::Copy))
            .separator()
            .menu("Rename", run(CommandId::Rename))
            .menu("Delete", run(CommandId::Delete)),
    }
}
