//! File-list context menu (`ContextMenu.svelte`; spec § 10).
//!
//! [`file_menu_entries`] decides what the menu offers; [`FileMenu`] draws it
//! the way the WebView does (220px minimum, 9/14px rows, 16px radius,
//! plain-text hints, Delete in the critical colour). gpui-component's
//! `PopupMenu` fixes its row height and container radius and opens from the
//! keyboard at its trigger's corner, so the file list draws its own.
//!
//! The sidebar's and the Recycle Bin's menus draw here too (backlog
//! `KIT-5`): the Recycle Bin's rows open the file menu's look
//! (`ContextMenu.svelte` lists the Trash's contributed actions), the
//! sidebar's section headers `SidebarSectionMenu.svelte`'s
//! ([`MenuStyle::Section`]), both opened through a [`MenuHost`] where no
//! pane holds them. Their commands are any action
//! ([`MenuCommand::Dispatch`]), dispatched from the menu's own place in
//! the tree, so the element that hosts the menu handles it.

use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{shortcut_label, CommandId};
use crate::domain::details_columns::Column;
use crate::domain::manual_hidden::HideChoice;
use crate::domain::menu::{self, MenuEntry, MenuItem};
use crate::domain::navigation::ViewMode;
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::domain::thumbnails::ThumbnailSize;
use crate::ui::actions::{self, Run};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::pane::{BinAction, PaneView};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;
use gpui_kit::base::ElementExt as _;
use std::rc::Rc;

/// Copies the selected entries' paths as text.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct CopyPath;

/// Sets the classic List's column count, for every pane
/// (`settingsStore.setListViewColumns`; 0 is Auto).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct SetListColumns(pub usize);

/// Sets the pane's folder's Tiles icon size (`folderViewsStore.set`).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct SetFolderTileSize(pub ThumbnailSize);

/// Adds or removes a folder bookmark.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleBookmark(pub String);

/// Shows or hides one optional Details column, for every pane.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleColumn(pub Column);

/// Shows or hides one plugin Details column (`pluginColumnVisibility`),
/// for every pane.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct TogglePluginColumn(pub String);

/// Opens the Open with… chooser for one file (wire path).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct OpenWith(pub String);

/// Compresses the selection's operation roots into a ZIP beside them.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct CompressSelection;

/// Extracts the selected archive: beside it (`true`) or into a new folder.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ExtractArchive(pub bool);

/// Links the selected entry as "<name> - Link" in the listed folder.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct CreateSymlink;

/// Opens the user's terminal at the pane's folder (`ContextMenu.svelte`).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct OpenInTerminal;

/// Sets one image (wire path) as the desktop wallpaper.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct SetWallpaper(pub String);

/// Hides (`true`) or unhides the selection by hand.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct HideSelection(pub bool);

/// Makes the folder the Miller tree's root and opens it (#2625).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct OpenAsMillerRoot(pub String);

/// What a menu item runs.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuCommand {
    /// Runs `0` on the menu's focused target (the pane/list).
    Action(Dispatch),
    /// Dispatches `0` from the menu itself, through the element that hosts it
    /// (the sidebar, caret picker, Recycle Bin), not to the list's focus.
    Dispatch(Dispatch),
    /// Opens `entries` beside the row; when `action` is `Some`, clicking the
    /// row also runs it on the focused target (List / Tiles submenus).
    Submenu {
        action: Option<Dispatch>,
        entries: Vec<MenuEntry<MenuCommand>>,
    },
}

impl MenuCommand {
    pub fn action(action: impl Action) -> Self {
        MenuCommand::Action(Dispatch::new(action))
    }

    pub fn run(id: CommandId) -> Self {
        Self::action(Run::menu(id))
    }

    pub fn submenu(entries: Vec<MenuEntry<MenuCommand>>) -> Self {
        MenuCommand::Submenu {
            action: None,
            entries,
        }
    }

    pub fn run_with_submenu(id: CommandId, entries: Vec<MenuEntry<MenuCommand>>) -> Self {
        MenuCommand::Submenu {
            action: Some(Dispatch::new(Run::menu(id))),
            entries,
        }
    }

    fn to_action(&self) -> Box<dyn Action> {
        match self {
            MenuCommand::Action(d) | MenuCommand::Dispatch(d) => d.0.boxed_clone(),
            MenuCommand::Submenu {
                action: Some(d), ..
            } => d.0.boxed_clone(),
            MenuCommand::Submenu { action: None, .. } => Box::new(NoAction),
        }
    }
}

/// An action a menu row dispatches ([`MenuCommand::Action`] / [`MenuCommand::Dispatch`]).
pub struct Dispatch(pub Box<dyn Action>);

impl Dispatch {
    pub fn new(action: impl Action) -> Self {
        Dispatch(Box::new(action))
    }
}

impl Clone for Dispatch {
    fn clone(&self) -> Self {
        Dispatch(self.0.boxed_clone())
    }
}

impl PartialEq for Dispatch {
    fn eq(&self, other: &Self) -> bool {
        self.0.partial_eq(other.0.as_ref())
    }
}

impl std::fmt::Debug for Dispatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Dispatch({:?})", self.0)
    }
}

/// Runs a plugin's file-menu action on the list's selection.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct RunPlugin(pub String);

/// Toggles a declarative `entryLineage` provider ("Show <title>", RM-35).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleLineageProvider(pub String);

/// Shows a plugin's file view in the pane, by its manifest id.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ShowFileView(pub String);

/// Which list of an open menu a row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Main,
    Sub,
}

impl Which {
    fn selected(self, menu: &FileMenu) -> Option<usize> {
        match self {
            Which::Main => menu.selected,
            Which::Sub => menu.sub_selected,
        }
    }
}

/// What the menu needs, read from the pane before building.
#[derive(Debug, Clone)]
pub struct MenuModel {
    pub selected: Vec<(String, bool)>,
    pub view: ViewMode,
    pub show_hidden: bool,
    pub bookmarked: bool,
    pub can_paste: bool,
    /// Hide, Unhide or neither, for the selection.
    pub hide: crate::domain::manual_hidden::HideChoice,
    /// Plugin actions for the selection, `(key, label)`: the `AI ›`
    /// submenu's and the ungrouped ones after it.
    pub ai_actions: Vec<(String, String)>,
    pub plugin_actions: Vec<(String, String)>,
    /// The shortcuts that run plugin actions, by the action's key.
    pub plugin_hints: std::collections::HashMap<String, String>,
    /// The classic List's column count; `None` with Folder Peek on, whose
    /// column flow sizes itself (no Columns submenu).
    pub list_columns: Option<usize>,
    /// The size this folder's tiles show at (`folderTileSize`).
    pub tile_size: ThumbnailSize,
    /// In the Recycle Bin: whether every selected item knows where it came
    /// from (Restore is offered); `None` elsewhere.
    pub bin_restorable: Option<bool>,
    /// In the Images view: whether its photos sit under day headings.
    pub grouped_by_day: Option<bool>,
    /// Plugin file views offered in the View section: `(id, title, shown)`.
    pub file_views: Vec<(String, String, bool)>,
    /// Offered `entryLineage` providers for this folder: `(id, title, shown)` (RM-35).
    pub lineage_providers: Vec<(String, String, bool)>,
    /// Platform OS for platform-gated actions such as Open with… (#2199).
    pub os: crate::domain::titlebar::WindowOs,
    /// Folder right-clicked in a Miller column while Folder Peek is on:
    /// offers "Open as Root" even if that folder was part of a file-list
    /// multi-selection (#2625).
    pub miller_folder: Option<String>,
}

impl MenuModel {
    fn file_view_shown(&self) -> bool {
        self.file_views.iter().any(|(_, _, shown)| *shown)
    }

    pub fn of(pane: &PaneView, cx: &App) -> Self {
        let selected = pane.state.selected_entries();
        let state = AppState::get(cx);
        let bookmarked = selected
            .first()
            .is_some_and(|(p, _)| state.store.is_bookmarked(p));
        let entries: Vec<(String, String)> = selected
            .iter()
            .filter_map(|(p, _)| {
                let parent = crate::domain::paths::parent(p)?;
                Some((
                    parent,
                    crate::domain::wire::display(crate::domain::paths::basename(p)),
                ))
            })
            .collect();
        let hide = crate::domain::manual_hidden::hide_choice(
            &state.manual_hidden,
            entries.iter().map(|(f, n)| (f.as_str(), n.as_str())),
        );
        // Plugin actions never apply to the Recycle Bin's virtual rows.
        let in_bin = pane.in_bin();
        let (ai_actions, plugin_actions) = if in_bin {
            (Vec::new(), Vec::new())
        } else {
            use crate::domain::contributions::MenuGroup;
            (
                state.plugins.menu_actions(MenuGroup::Ai, &selected),
                state.plugins.menu_actions(MenuGroup::Plugin, &selected),
            )
        };
        Self {
            selected,
            view: pane.state.drawn_view(),
            grouped_by_day: (pane.state.shows_images()).then(|| pane.state.groups_photos_by_day()),
            file_views: crate::ui::plugins::file_views(cx)
                .into_iter()
                .map(|(id, title)| {
                    let shown = pane.state.shown_file_view() == Some(id.as_str());
                    (id, title, shown)
                })
                .filter(|_| pane.can_have_file_view())
                .collect(),
            show_hidden: pane.state.show_hidden(),
            bookmarked,
            // Another program's files may be on the OS clipboard, which
            // only a read can tell: Paste is always offered, as in the
            // WebView, and reports when there is nothing to paste.
            can_paste: true,
            hide,
            ai_actions,
            plugin_actions,
            plugin_hints: crate::ui::plugins::menu_hints(cx),
            list_columns: (!state.settings.folder_peek).then_some(state.settings.list_view_columns),
            tile_size: pane.wanted_tile_size(cx),
            bin_restorable: in_bin.then(|| {
                pane.bin_selected()
                    .iter()
                    .all(|e| e.original_path.is_some())
            }),
            lineage_providers: if in_bin {
                Vec::new()
            } else {
                pane.state
                    .lineage
                    .offered()
                    .iter()
                    .map(|p| {
                        (
                            p.id.clone(),
                            p.title.clone(),
                            pane.state.lineage.is_shown(&p.id),
                        )
                    })
                    .collect()
            },
            os: state.window_os,
            miller_folder: None,
        }
    }
}

/// `ARCHIVE_EXTENSIONS` (`ContextMenu.svelte`): files offered Extract.
const ARCHIVE_EXTENSIONS: [&str; 4] = ["zip", "jar", "war", "ear"];

fn is_archive(path: &str) -> bool {
    let ext = crate::domain::file_types::extension(crate::domain::paths::basename(path));
    ARCHIVE_EXTENSIONS.contains(&ext.as_str())
}

fn is_image(path: &str) -> bool {
    crate::domain::file_types::is_image_name(crate::domain::paths::basename(path))
}

/// The View section's List row: with Folder Peek off, choosing it still
/// switches to List and hovering it opens the Columns submenu (Auto, 1, 2,
/// 3); with it on, a plain choice.
fn list_row(
    model: &MenuModel,
    cmd: &impl Fn(&str, CommandId, &'static str) -> MenuItem<MenuCommand>,
) -> MenuItem<MenuCommand> {
    let checked = model.view == ViewMode::List;
    let Some(current) = model.list_columns else {
        return cmd("List", CommandId::ViewList, "menu-list").checked(checked);
    };
    let columns = std::iter::once(MenuEntry::Label("Columns".into()))
        .chain((0..=3).map(|n| {
            let label = if n == 0 {
                "Auto".to_string()
            } else {
                n.to_string()
            };
            MenuEntry::Item(
                MenuItem::new(label, MenuCommand::action(SetListColumns(n))).checked(current == n),
            )
        }))
        .collect();
    MenuItem::new(
        "List",
        MenuCommand::run_with_submenu(CommandId::ViewList, columns),
    )
    .icon("menu-list")
    .checked(checked)
}

/// The View section's Tiles row: choosing it switches to Tiles; hovering
/// it opens the Icon Size submenu, which sizes this folder's tiles.
fn tiles_row(model: &MenuModel) -> MenuItem<MenuCommand> {
    let sizes = std::iter::once(MenuEntry::Label("Icon Size".into()))
        .chain(ThumbnailSize::ALL.into_iter().map(|size| {
            MenuEntry::Item(
                MenuItem::new(
                    crate::domain::thumbnails::tile_size_label(size),
                    MenuCommand::action(SetFolderTileSize(size)),
                )
                .checked(model.tile_size == size),
            )
        }))
        .collect();
    MenuItem::new(
        "Tiles",
        MenuCommand::run_with_submenu(CommandId::ViewTiles, sizes),
    )
    .icon("menu-tiles")
    .checked(model.view == ViewMode::Tiles && !model.file_view_shown())
}

/// The commands whose rows carry their shortcut (`ContextMenu.svelte`
/// places a `ContextMenuHint` on Open, Cut, Copy, Rename, Delete and the
/// background's Paste only); every other row shows none, bound or not
/// (DV-P3), but plugin actions a command does too.
pub const HINTED: [CommandId; 6] = [
    CommandId::OpenSelected,
    CommandId::Cut,
    CommandId::Copy,
    CommandId::Rename,
    CommandId::Delete,
    CommandId::Paste,
];

/// The menu for the current selection, in `ContextMenu.svelte`'s order.
/// `hint` gives a command's live shortcut in WebView spelling; only the
/// [`HINTED`] rows show it.
pub fn file_menu_entries(
    model: &MenuModel,
    hint: impl Fn(CommandId) -> Option<String>,
) -> Vec<MenuEntry<MenuCommand>> {
    use MenuEntry::{Item, Label, Separator, Tile};
    let cmd = |label: &str, id: CommandId, icon: &'static str| {
        MenuItem::new(label, MenuCommand::run(id))
            .hint(HINTED.contains(&id).then(|| hint(id)).flatten())
            .icon(icon)
    };
    let selected = model.selected.as_slice();
    let view = || {
        let mut out = vec![
            Label("View".into()),
            Item(
                cmd("Details", CommandId::ViewDetails, "menu-details")
                    .checked(model.view == ViewMode::Details),
            ),
            Item(list_row(model, &cmd)),
            Item(tiles_row(model)),
            Item(
                cmd("Images", CommandId::ViewImages, "picture")
                    .checked(model.view == ViewMode::Images && !model.file_view_shown()),
            ),
        ];
        // Days follow a sort by date; without them the photos go by name.
        out.extend(model.grouped_by_day.map(|grouped| {
            let sort = match grouped {
                true => CommandId::SortByName,
                false => CommandId::SortByTaken,
            };
            Item(cmd("Group by Day", sort, "menu-sort").checked(grouped))
        }));
        for (id, title, shown) in &model.file_views {
            out.push(Item(
                MenuItem::new(title.clone(), MenuCommand::action(ShowFileView(id.clone())))
                    .checked(*shown),
            ));
        }
        out.push(Item(
            cmd("Show hidden files", CommandId::ToggleHidden, "menu-eye")
                .checked(model.show_hidden),
        ));
        for (id, title, shown) in &model.lineage_providers {
            out.push(Item(
                MenuItem::new(
                    format!("Show {title}"),
                    MenuCommand::action(ToggleLineageProvider(id.clone())),
                )
                .checked(*shown),
            ));
        }
        out
    };
    // The Recycle Bin (`ContextMenu.svelte` with `inTrash`) lists only the
    // Trash's own actions (`state/trash-location.ts`): for a selection
    // Restore, when every item knows where it came from, and Permanently
    // Delete…; off the rows the View section, then "Open in System File
    // Manager".
    if let Some(restorable) = model.bin_restorable {
        let bin = |label: &str, action: BinAction, icon: &'static str| {
            Item(MenuItem::new(label, MenuCommand::Dispatch(Dispatch::new(action))).icon(icon))
        };
        if selected.is_empty() {
            let mut out = view().to_vec();
            out.extend([
                Separator,
                bin(
                    &crate::domain::trash_label::platform_trash_text("Empty Trash\u{2026}"),
                    BinAction::EmptyTrash,
                    "menu-trash-delete",
                ),
                bin(
                    "Open in System File Manager",
                    BinAction::OpenSystemView,
                    "menu-trash-open-system",
                ),
            ]);
            return menu::tidy(out);
        }
        return restorable
            .then(|| bin("Restore", BinAction::Restore, "menu-trash-restore"))
            .into_iter()
            .chain([bin(
                "Permanently Delete\u{2026}",
                BinAction::DeletePermanently,
                "menu-trash-delete",
            )])
            .collect();
    }
    if selected.is_empty() {
        let mut out = vec![
            Item(cmd("Paste", CommandId::Paste, "menu-paste").disabled(!model.can_paste)),
            Separator,
            Item(cmd("New folder", CommandId::NewFolder, "menu-new-folder")),
            Item(cmd("New file", CommandId::NewFile, "menu-new-file")),
            Item(
                MenuItem::new("Open in Terminal", MenuCommand::action(OpenInTerminal))
                    .icon("menu-terminal"),
            ),
            Separator,
        ];
        out.extend(view());
        return menu::tidy(out);
    }
    let single = match selected {
        [one] => Some(one),
        _ => None,
    };
    let file = single
        .filter(|(_, is_dir)| !is_dir)
        .map(|(p, _)| p.as_str());
    let folder = single
        .filter(|(_, is_dir)| *is_dir)
        .map(|(p, _)| p.as_str());
    let mut out = Vec::new();
    // 4×2 quick-action tile grid: Open, Open with, Cut, Copy /
    // Copy path, Rename, Hide (or Unhide), Delete. Fixed slots keep spatial
    // positions stable across files, folders and multi-selection.
    let open_with = MenuCommand::action(OpenWith(file.unwrap_or_default().to_string()));
    let (hide_label, hide_icon, hide_cmd, hide_disabled) = match model.hide {
        HideChoice::Hide => ("Hide", "menu-hide", HideSelection(true), false),
        HideChoice::Unhide => ("Unhide", "menu-eye", HideSelection(false), false),
        HideChoice::Neither => ("Hide", "menu-hide", HideSelection(true), true),
    };
    out.extend([
        Tile(cmd("Open", CommandId::OpenSelected, "menu-open").disabled(single.is_none())),
        Tile(
            MenuItem::new("Open with", open_with)
                .icon("menu-open-with")
                .unavailable(crate::domain::open_with::unavailable_reason(
                    selected, model.os,
                )),
        ),
        Tile(cmd("Cut", CommandId::Cut, "menu-cut")),
        Tile(cmd("Copy", CommandId::Copy, "menu-copy")),
        Tile(
            MenuItem::new("Copy path", MenuCommand::action(CopyPath))
                .icon("menu-copy-path")
                .disabled(single.is_none()),
        ),
        Tile(cmd("Rename", CommandId::Rename, "menu-rename")),
        Tile(
            MenuItem::new(hide_label, MenuCommand::action(hide_cmd))
                .icon(hide_icon)
                .disabled(hide_disabled),
        ),
        Tile(cmd("Delete", CommandId::Delete, "menu-delete").danger()),
        Separator,
    ]);
    if let Some(path) = file {
        if is_image(path) {
            out.push(Item(
                MenuItem::new(
                    "Set as Desktop Background",
                    MenuCommand::action(SetWallpaper(path.to_string())),
                )
                .icon("menu-wallpaper"),
            ));
        }
    }
    if let Some(path) = &model.miller_folder {
        out.push(Item(
            MenuItem::new(
                "Open as Root",
                MenuCommand::action(OpenAsMillerRoot(path.clone())),
            )
            .icon("menu-open-as-root"),
        ));
    }
    if let Some(path) = folder {
        let (label, icon) = if model.bookmarked {
            ("Remove Bookmark", "menu-bookmark-remove")
        } else {
            ("Add to Bookmarks", "menu-bookmark")
        };
        out.push(Item(
            MenuItem::new(label, MenuCommand::action(ToggleBookmark(path.to_string()))).icon(icon),
        ));
    }
    if file.is_some_and(is_archive) {
        out.extend([
            Item(
                MenuItem::new("Extract Here", MenuCommand::action(ExtractArchive(true)))
                    .icon("menu-extract"),
            ),
            Item(
                MenuItem::new(
                    "Extract to Folder",
                    MenuCommand::action(ExtractArchive(false)),
                )
                .icon("menu-extract"),
            ),
        ]);
    }
    out.push(Item(
        MenuItem::new("Compress to ZIP", MenuCommand::action(CompressSelection))
            .icon("menu-compress"),
    ));
    if single.is_some() {
        out.push(Item(
            MenuItem::new("Create Symlink", MenuCommand::action(CreateSymlink))
                .icon("menu-symlink"),
        ));
    }
    // `ContextMenu.svelte`: plugin actions with `group: "ai"` share one
    // "AI ›" submenu (R:comp-18, #625); the others follow ungrouped.
    let plugin = |(key, label): &(String, String)| {
        Item(
            MenuItem::new(label.clone(), MenuCommand::action(RunPlugin(key.clone())))
                .hint(model.plugin_hints.get(key).cloned())
                .icon("menu-ai"),
        )
    };
    if !model.ai_actions.is_empty() {
        let items = model.ai_actions.iter().map(plugin).collect();
        out.extend([
            Separator,
            Item(MenuItem::new("AI", MenuCommand::submenu(items)).icon("menu-ai")),
        ]);
    }
    if !model.plugin_actions.is_empty() {
        out.push(Separator);
        out.extend(model.plugin_actions.iter().map(plugin));
    }
    menu::tidy(out)
}

/// The Details header's column chooser (`DetailsView.svelte`
/// `.column-menu`): one check item per optional column, then one per
/// offered plugin column `(id, label)`; then, under a separator, the
/// plugins' actions `(key, label, enabled)` with an empty check column
/// (#1884).
pub fn column_menu_entries(
    visibility: &crate::domain::details_columns::ColumnVisibility,
    plugin_visibility: &std::collections::BTreeMap<String, bool>,
    plugin_columns: &[(String, String)],
    actions: &[(String, String, bool)],
) -> Vec<MenuEntry<MenuCommand>> {
    let builtin = Column::OPTIONAL.into_iter().map(|column| {
        MenuEntry::Item(
            MenuItem::new(column.label(), MenuCommand::action(ToggleColumn(column)))
                .checked(visibility.shows(column)),
        )
    });
    let plugins = plugin_columns.iter().map(|(id, label)| {
        MenuEntry::Item(
            MenuItem::new(
                label.clone(),
                MenuCommand::action(TogglePluginColumn(id.clone())),
            )
            .checked(crate::domain::details_columns::plugin_column_shown(
                plugin_visibility,
                id,
            )),
        )
    });
    let separator = (!actions.is_empty()).then_some(MenuEntry::Separator);
    let actions = actions.iter().map(|(key, label, enabled)| {
        MenuEntry::Item(
            MenuItem::new(label.clone(), MenuCommand::action(RunPlugin(key.clone())))
                .checked(false)
                .disabled(!enabled),
        )
    });
    builtin
        .chain(plugins)
        .chain(separator)
        .chain(actions)
        .collect()
}

/// How a [`FileMenu`] draws: the file list's menu (`ContextMenu.svelte`,
/// spec § 10) or the Details header's column chooser (`.column-menu`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuStyle {
    Context,
    Columns,
    /// `SidebarSectionMenu.svelte`'s `.section-menu`: the sidebar section
    /// headers' menus (Bookmarks: Restore default folders; Recent: how
    /// many to show, `RecentCountMenu.svelte`).
    Section,
    /// `CaretPicker.svelte`'s `.caret-picker`: a breadcrumb separator's
    /// child folders.
    Caret,
}

/// An open file-list menu. It emits [`DismissEvent`] when it closes, and
/// runs its commands on `target` (the list's focus), as the rows would.
pub struct FileMenu {
    entries: Vec<MenuEntry<MenuCommand>>,
    style: MenuStyle,
    /// The item with keyboard focus.
    selected: Option<usize>,
    /// Whether that item draws the focus ring (`.menu-item:focus-visible`).
    ring: bool,
    focus: FocusHandle,
    target: FocusHandle,
    /// The open submenu's row and the submenu's keyboard focus.
    sub_row: Option<usize>,
    /// The row under the pointer, where the layout draws it as a solid bar.
    hovered: Option<(Which, usize)>,
    sub_selected: Option<usize>,
    /// Where each submenu row was drawn; its submenu opens beside it.
    submenu_anchors: Rc<std::cell::RefCell<std::collections::HashMap<usize, Bounds<Pixels>>>>,
    /// Where the open submenu was drawn.
    submenu_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Where the menu itself was drawn: its submenus' flip reads it.
    menu_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// While it is open no tooltip shows but its own rows'.
    tooltips: crate::ui::tooltip::MenuGuard,
    /// The rows' scroll, where the style caps the menu's height.
    scroll: ScrollHandle,
}

impl EventEmitter<DismissEvent> for FileMenu {}

impl Focusable for FileMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The key context gpui-component binds Up/Down/Enter/Escape in.
pub(crate) const MENU_CONTEXT: &str = "PopupMenu";

impl FileMenu {
    /// The file list's menu. Like `ContextMenu.svelte`, it focuses its
    /// first enabled item however it opened; `ring` says whether that focus
    /// is visible: from the keyboard always, from the pointer as the row's
    /// ring was (WebKit's script focus after a key press, #1729).
    pub fn new(
        entries: Vec<MenuEntry<MenuCommand>>,
        target: FocusHandle,
        ring: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = menu::step(&entries, None, 1);
        Self {
            ring,
            ..Self::styled(entries, MenuStyle::Context, target, false, window, cx)
        }
        .with_selected(selected)
    }

    fn with_selected(mut self, selected: Option<usize>) -> Self {
        self.selected = selected;
        self
    }

    pub fn styled(
        entries: Vec<MenuEntry<MenuCommand>>,
        style: MenuStyle,
        target: FocusHandle,
        from_keyboard: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The keyboard lands on the first row; a pointer leaves none lit.
        let selected = from_keyboard
            .then(|| menu::step(&entries, None, 1))
            .flatten();
        Self {
            entries,
            style,
            selected,
            ring: from_keyboard,
            focus: cx.focus_handle(),
            target,
            sub_row: None,
            hovered: None,
            sub_selected: None,
            submenu_anchors: Default::default(),
            submenu_bounds: Default::default(),
            menu_bounds: Default::default(),
            tooltips: crate::ui::tooltip::MenuGuard::new(window, cx),
            scroll: ScrollHandle::new(),
        }
    }

    /// Row `ix`'s submenu, if it has one and is enabled.
    fn submenu_at(&self, ix: usize) -> Option<&[MenuEntry<MenuCommand>]> {
        match self.entries.get(ix) {
            Some(MenuEntry::Item(MenuItem {
                command: MenuCommand::Submenu { entries, .. },
                disabled: false,
                ..
            })) => Some(entries.as_slice()),
            _ => None,
        }
    }

    fn is_submenu_row(&self, ix: usize) -> bool {
        self.submenu_at(ix).is_some()
    }

    fn submenu_entries(&self) -> &[MenuEntry<MenuCommand>] {
        self.sub_row
            .and_then(|ix| self.submenu_at(ix))
            .unwrap_or(&[])
    }

    /// Opens row `row`'s submenu; from the keyboard its first item takes
    /// focus.
    fn open_submenu(&mut self, row: usize, from_keyboard: bool, cx: &mut Context<Self>) {
        self.sub_row = Some(row);
        self.hovered = self.hovered.filter(|_| !from_keyboard);
        self.sub_selected = from_keyboard
            .then(|| menu::step(self.submenu_entries(), None, 1))
            .flatten();
        self.selected = Some(row);
        cx.notify();
    }

    /// The pointer left the submenu's row and the submenu together
    /// (`.submenu-wrapper` `mouseleave`): it closes, unless the keyboard
    /// is in it.
    fn leave_submenu(&mut self, cx: &mut Context<Self>) {
        if self.sub_row.is_some() && self.sub_selected.is_none() {
            self.close_submenu(cx);
        }
    }

    fn close_submenu(&mut self, cx: &mut Context<Self>) {
        self.sub_row = None;
        self.sub_selected = None;
        // Its rows go without a hover-out.
        self.hovered = self.hovered.filter(|(which, _)| *which != Which::Sub);
        cx.notify();
    }

    fn run_in(&mut self, which: Which, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match which {
            Which::Main => self.run(ix, window, cx),
            Which::Sub => {
                let Some(item) = self.submenu_entries().get(ix).and_then(MenuEntry::item) else {
                    return;
                };
                if item.disabled {
                    return;
                }
                let command = item.command.clone();
                self.fire(&command, window, cx);
            }
        }
    }

    /// Closes the menu and runs `command`: a [`MenuCommand::Dispatch`]
    /// from the menu's own place in the tree (its host handles it), the
    /// others on the list's focus.
    fn fire(&mut self, command: &MenuCommand, window: &mut Window, cx: &mut Context<Self>) {
        let action = command.to_action();
        if let MenuCommand::Dispatch(_) = command {
            let own = self.focus.clone();
            own.dispatch_action(action.as_ref(), window, cx);
            self.close(window, cx);
        } else {
            self.close(window, cx);
            self.target.dispatch_action(action.as_ref(), window, cx);
        }
    }

    /// The open submenu, beside its row.
    fn submenu_element(
        &self,
        window: Size<Pixels>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = self.sub_row?;
        let anchor = self.submenu_anchors.borrow().get(&row).copied()?;
        // `submenuFlip`: one decision for the menu from its box, the window
        // and the zoom's CSS allowances, not from the submenu's own size.
        let flip = self
            .menu_bounds
            .get()
            .map(|b| {
                menu::submenu_flip(
                    (
                        f32::from(b.left()),
                        f32::from(b.top()),
                        f32::from(b.size.width),
                        f32::from(b.size.height),
                    ),
                    (f32::from(window.width), f32::from(window.height)),
                    tk.scale,
                )
            })
            .unwrap_or_default();
        // `.submenu` sits `top: -6px` beside its row; `.flip-left` puts it
        // `right: 100%`, `.flip-up` `bottom: -6px`.
        let (corner, own, dy) = match (flip.left, flip.up) {
            (false, false) => (Anchor::TopRight, Anchor::TopLeft, -1.),
            (true, false) => (Anchor::TopLeft, Anchor::TopRight, -1.),
            (false, true) => (Anchor::BottomRight, Anchor::BottomLeft, 1.),
            (true, true) => (Anchor::BottomLeft, Anchor::BottomRight, 1.),
        };
        // `ai-submenu`, `list-submenu`, `tiles-submenu`.
        let id = match self.entries.get(row) {
            Some(MenuEntry::Item(item)) => format!("{}-submenu", item.label.to_lowercase()),
            _ => "submenu".into(),
        };
        // `.submenu { min-width: 120px }`, `.ai-submenu { min-width: 180px }`
        // (the WebView's Columns submenu is 144px wide at 120%).
        let min_width = if id == "ai-submenu" { 180. } else { 120. };
        let m = self.style.metrics();
        let rows = self.rows(Which::Sub, self.submenu_entries(), tk, cx);
        Some(
            deferred(
                anchored()
                    .attach(anchor, corner)
                    .anchor(own)
                    .offset(point(px(0.), tk.px(m.padding) * dy))
                    .snap_to_window_with_margin(px(8.))
                    .child(crate::ui::motion::reveal(
                        menu_card(SharedString::from(id), self.style, tk, cx)
                            .on_prepaint({
                                let bounds = self.submenu_bounds.clone();
                                move |b, _, _| bounds.set(Some(b))
                            })
                            .on_hover(cx.listener(move |this, hovered: &bool, w, cx| {
                                let onto_row = this
                                    .submenu_anchors
                                    .borrow()
                                    .get(&row)
                                    .is_some_and(|b| b.contains(&w.mouse_position()));
                                if !*hovered && !onto_row {
                                    this.leave_submenu(cx);
                                }
                            }))
                            .min_w(tk.px(min_width))
                            .max_w(tk.px(360.))
                            .text_size(tk.text_px(m.text))
                            .line_height(relative(m.line_height))
                            .children(rows),
                        ("context-submenu-reveal", row),
                        tk.px(1.),
                        crate::ui::motion::MENU_REVEAL,
                    )),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn run(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.entries.get(ix).and_then(MenuEntry::item) else {
            return;
        };
        if item.disabled {
            return;
        }
        if let MenuCommand::Submenu { action: None, .. } = item.command {
            return self.open_submenu(ix, true, cx);
        }
        let command = item.command.clone();
        self.fire(&command, window, cx);
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.target.focus(window, cx);
        cx.emit(DismissEvent);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.hovered = None;
        if self.sub_row.is_some() && self.sub_selected.is_some() {
            self.sub_selected = menu::step(self.submenu_entries(), self.sub_selected, by);
            self.ring = true;
            cx.notify();
            return;
        }
        self.sub_row = None;
        self.selected = menu::step(&self.entries, self.selected, by);
        if let Some(ix) = self.selected {
            self.scroll.scroll_to_item(ix);
        }
        self.ring = true;
        cx.notify();
    }

    fn step_horizontal(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(next) = menu::step_horizontal(&self.entries, self.selected, by) {
            self.hovered = None;
            self.selected = Some(next);
            self.ring = true;
            cx.notify();
        }
    }
}

/// The geometry a [`MenuStyle`] draws with (CSS pixels).
struct Metrics {
    min_width: f32,
    padding: f32,
    radius: f32,
    item_px: f32,
    item_py: f32,
    gap: f32,
    text: f32,
    line_height: f32,
    separator_mx: f32,
    /// A row's radius.
    item_radius: f32,
    /// The check column before the label (`.column-menu-check`,
    /// `.check`), or none (the context menu's check sits at the end).
    check_lead: Option<f32>,
    /// A section label: padding (top, x, bottom), type size, upper case.
    label: (f32, f32, f32, f32, bool),
    /// A row's leading glyph.
    icon: f32,
    /// The card's widest and tallest (it scrolls past that), if capped.
    max_width: Option<f32>,
    max_height: Option<f32>,
}

/// `.menu-divider { margin: 4px 8px }`'s vertical margin.
const SEPARATOR_MY: f32 = 4.;
/// `.menu-section-label` is a `<div>` on the body's 1.5 line.
const LABEL_LINE: f32 = 1.5;
/// Context-menu quick-action 4×2 tile geometry (CSS pixels).
const GRID_MENU_MIN_WIDTH: f32 = 276.;
const TILE_HEIGHT: f32 = 54.;
const TILE_GAP: f32 = 2.;
const TILE_ICON: f32 = 17.;
const TILE_TEXT: f32 = 11.;
/// Concentric with `.context-menu`'s 16px card radius minus 6px padding.
const TILE_RADIUS: f32 = 10.;

impl MenuStyle {
    fn metrics(self) -> Metrics {
        match self {
            // `.context-menu` / `.menu-item`.
            MenuStyle::Context => Metrics {
                min_width: 220.,
                padding: 6.,
                radius: 16.,
                item_px: 14.,
                item_py: 9.,
                gap: 12.,
                text: 13.,
                // A `<button>`'s `line-height: normal` (Inter: 1.21), so
                // the 16px glyph sets the row: 34px with its 9px padding.
                line_height: 1.2,
                separator_mx: 8.,
                item_radius: 8.,
                check_lead: None,
                // `.menu-section-label { padding: 6px 14px 4px; 10px;
                // uppercase }`.
                label: (6., 14., 4., 10., true),
                icon: 16.,
                max_width: Some(360.),
                max_height: None,
            },
            // `.column-menu` / `.column-menu-item`: body text.
            MenuStyle::Columns => Metrics {
                min_width: 160.,
                padding: 4.,
                radius: 12.,
                item_px: 10.,
                item_py: 6.,
                gap: 8.,
                text: 14.,
                line_height: 1.2,
                separator_mx: 6.,
                item_radius: 8.,
                check_lead: Some(16.),
                label: (6., 14., 4., 10., true),
                icon: 16.,
                max_width: Some(360.),
                max_height: None,
            },
            // `.section-menu { min-width: 180px; padding: 4px;
            // border-radius: var(--radius-md) }`, `.section-menu-item
            // { gap: 6px; padding: 6px 10px; border-radius:
            // var(--radius-sm); font-size: 13px }`, `.check { width: 12px }`,
            // `.menu-label { padding: 4px 10px 2px; font-size: 11px }`.
            MenuStyle::Section => Metrics {
                min_width: 180.,
                padding: 4.,
                radius: 12.,
                item_px: 10.,
                item_py: 6.,
                gap: 6.,
                text: 13.,
                // A `<button>`'s `line-height: normal` (Inter: 1.21).
                line_height: 1.21,
                separator_mx: 6.,
                item_radius: 8.,
                check_lead: Some(12.),
                label: (4., 10., 2., 11., false),
                icon: 16.,
                max_width: Some(360.),
                max_height: None,
            },
            // `.caret-picker { min-width: 180px; max-height: 300px;
            // padding: 4px; border-radius: var(--radius-md) }` (no
            // max-width), `.caret-picker-item { gap: 8px; padding: 5px 8px;
            // border-radius: 4px; font-size: 12px }`, a 14px folder.
            MenuStyle::Caret => Metrics {
                min_width: 180.,
                padding: 4.,
                radius: 12.,
                item_px: 8.,
                item_py: 5.,
                gap: 8.,
                text: 12.,
                // A `<button>`'s `line-height: normal` (Inter: 1.21).
                line_height: 1.21,
                separator_mx: 6.,
                item_radius: 4.,
                check_lead: None,
                label: (4., 10., 2., 11., false),
                icon: 14.,
                max_width: None,
                max_height: Some(300.),
            },
        }
    }
}

/// `--shadow-flyout` (the bundled light and dark themes' flat values):
/// the caret picker and the history popup.
pub fn flyout_shadow(tk: &Tokens) -> Vec<BoxShadow> {
    let layer = |y: f32, blur: f32, alpha: f32| BoxShadow {
        color: hsla(0., 0., 0., alpha),
        offset: point(px(0.), tk.px(y)),
        blur_radius: tk.px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    if tk.t.dark {
        vec![layer(8., 24., 0.5), layer(2., 8., 0.3)]
    } else {
        vec![layer(8., 24., 0.12), layer(2., 8., 0.06)]
    }
}

/// A menu card's paint: fill, edge and shadow.
pub struct MenuChrome {
    pub fill: Hsla,
    pub stroke: Hsla,
    pub shadow: Vec<BoxShadow>,
    /// A row under the pointer.
    pub hover: Hsla,
}

impl MenuStyle {
    /// The card's paint in the theme: the flyout tint for the file menu
    /// and the column chooser; `.section-menu`'s `--background-card`
    /// inside a 1px `--divider` with `0 4px 16px rgba(0, 0, 0, .25)`, its
    /// rows hovering to `--subtle-fill-secondary`.
    pub fn chrome(self, tk: &Tokens) -> MenuChrome {
        if let Some(b) = &tk.bevel {
            return MenuChrome {
                fill: crate::ui::theme::hsla(b.face),
                stroke: transparent_black(),
                shadow: bevel::edge(bevel::Edge::Raised, b, tk),
                hover: tk.c(|t| t.accent),
            };
        }
        match self {
            MenuStyle::Context | MenuStyle::Columns => MenuChrome {
                fill: tk.c(|t| t.acrylic.over(t.background)),
                stroke: tk.c(|t| t.surface_stroke.over(t.background)),
                shadow: vec![BoxShadow {
                    color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
                    offset: point(px(0.), tk.px(8.)),
                    blur_radius: tk.px(16.),
                    spread_radius: px(0.),
                    inset: false,
                }],
                hover: tk.c(|t| t.hover.over(t.acrylic.over(t.background))),
            },
            MenuStyle::Section => MenuChrome {
                fill: tk.c(|t| t.card.over(t.background)),
                stroke: tk.c(|t| t.divider.over(t.card.over(t.background))),
                shadow: vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.25),
                    offset: point(px(0.), tk.px(4.)),
                    blur_radius: tk.px(16.),
                    spread_radius: px(0.),
                    inset: false,
                }],
                hover: tk.c(|t| t.hover.over(t.card.over(t.background))),
            },
            // `.caret-picker`: `--background-solid` inside a 1px
            // `--surface-stroke`, `--shadow-flyout`; rows hover to
            // `--subtle-fill-secondary`.
            MenuStyle::Caret => MenuChrome {
                fill: tk.c(|t| t.background),
                stroke: tk.c(|t| t.surface_stroke.over(t.background)),
                shadow: flyout_shadow(tk),
                hover: tk.c(|t| t.hover.over(t.background)),
            },
        }
    }

    /// How far inside the window edges the menu is kept: the file menu's
    /// `fixedMenuPosition(..., 12)`, `SidebarSectionMenu`'s default 8.
    pub fn window_margin(self) -> f32 {
        match self {
            MenuStyle::Section => 8.,
            // `CaretPicker.svelte` places itself under the caret unclamped;
            // here it is only kept inside the window.
            MenuStyle::Caret => 0.,
            _ => 12.,
        }
    }
}

impl Render for FileMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let m = self.style.metrics();
        let columns = self.style == MenuStyle::Columns;
        let context = self.style == MenuStyle::Context;
        let chrome = self.style.chrome(&tk);
        let menu = div()
            .id(if columns { "column-menu" } else { "popup-menu" })
            .test_support()
            .on_prepaint({
                let bounds = self.menu_bounds.clone();
                move |b, _, _| bounds.set(Some(b))
            })
            .key_context(MENU_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, w, cx| {
                if let (true, Some(ix)) = (this.sub_row.is_some(), this.sub_selected) {
                    this.run_in(Which::Sub, ix, w, cx);
                } else if let Some(ix) = this.selected {
                    this.run(ix, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, w, cx| {
                if this.sub_row.is_some() && this.sub_selected.is_some() {
                    this.close_submenu(cx);
                } else {
                    this.close(w, cx);
                }
            }))
            // gpui-component binds Left/Right in the `PopupMenu` context.
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
                if let Some(ix) = this.selected.filter(|&ix| this.is_submenu_row(ix)) {
                    this.open_submenu(ix, true, cx);
                } else if this.sub_row.is_none() {
                    this.step_horizontal(1, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
                if this.sub_row.is_some() {
                    this.close_submenu(cx);
                } else {
                    this.step_horizontal(-1, cx);
                }
            }))
            .on_mouse_down_out(crate::ui::modal::outside_press(cx.listener(
                move |this, e: &MouseDownEvent, w, cx| {
                    // A press in the open submenu is inside the menu.
                    let in_submenu = this.sub_row.is_some()
                        && this
                            .submenu_bounds
                            .get()
                            .is_some_and(|b| b.contains(&e.position));
                    if in_submenu {
                        return;
                    }
                    this.close(w, cx);
                    // `ContextMenu.svelte`'s backdrop `contextmenu` closes
                    // the menu and hands the press to what is under it once
                    // the menu is gone (`requestAnimationFrame`, then
                    // `elementFromPoint`); the other menus' backdrops only
                    // close. A frame's callbacks run before it is drawn and
                    // a press is hit-tested against the last drawn frame, so
                    // the press waits for the frame after the one that drops
                    // the menu and its backdrop.
                    if e.button == MouseButton::Right && context {
                        let press = PlatformInput::MouseDown(e.clone());
                        w.on_next_frame(move |w, _| {
                            w.on_next_frame(move |w, cx| {
                                w.dispatch_event(press, cx);
                            });
                        });
                    }
                },
            )))
            .occlude()
            .flex()
            .flex_col()
            // An empty menu draws no card (`{#if dirs.length > 0}`).
            .when(!self.entries.is_empty(), |d| {
                let min_width = if context && self.entries.iter().any(MenuEntry::is_tile) {
                    GRID_MENU_MIN_WIDTH
                } else {
                    m.min_width
                };
                d.min_w(tk.px(min_width))
                    .p(tk.px(m.padding))
                    .rounded(tk.radius(m.radius))
                    .bg(chrome.fill)
                    .border_1()
                    .border_color(chrome.stroke)
                    .shadow(chrome.shadow)
            })
            .when_some(m.max_width, |d, w| d.max_w(tk.px(w)))
            .when_some(m.max_height, |d, h| {
                d.max_h(tk.px(h))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
            })
            .font_family(crate::ui::theme::ui_font_family(cx))
            .text_size(tk.text_px(m.text))
            .line_height(relative(m.line_height))
            .text_color(tk.c(|t| t.text_primary))
            .children(self.rows(Which::Main, &self.entries, &tk, cx))
            .when_some(
                self.submenu_element(window.viewport_size(), &tk, cx),
                |d, sub| d.child(sub),
            );
        // `ContextMenu.svelte`'s `menuReveal` (AUD-7); the other menus
        // appear at once.
        let menu = if context {
            let key = ("context-menu-reveal", cx.entity_id().as_u64() as usize);
            crate::ui::motion::reveal(menu, key, tk.px(1.), crate::ui::motion::MENU_REVEAL)
        } else {
            menu.into_any_element()
        };
        div().child(backdrop()).child(menu)
    }
}

/// The menus' window-wide backdrop (`.context-menu-backdrop`, `position:
/// fixed; inset: 0` under the card, KIT-C1-R4): while a menu is open
/// nothing under it is hovered, lit or pressed. A press on it is the
/// menu's press outside.
fn backdrop() -> impl IntoElement {
    canvas(
        |_, window, _| {
            let window_box = Bounds::new(Point::default(), window.viewport_size());
            window.insert_hitbox(window_box, HitboxBehavior::BlockMouse);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

impl FileMenu {
    /// The rows of the main list or of the open submenu. The context menu's
    /// rows are fixed (`ContextMenu.svelte`: 34px `.menu-item`s, 9px
    /// `.menu-divider`s, 25px `.menu-section-label`s; headless WebKit), so
    /// they sit at WebKit's fractional pitch (`ui::frac_rows`): rounding
    /// each row's padding stepped them 48 and 13 device px at 140% where
    /// WebKit steps 47.6 and 12.6 (PIX-4(l)).
    fn rows(
        &self,
        which: Which,
        entries: &[MenuEntry<MenuCommand>],
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < entries.len() {
            if entries[i].is_tile() {
                let start = i;
                while i < entries.len() && entries[i].is_tile() {
                    i += 1;
                }
                out.push(self.tile_grid(which, entries, start..i, tk, cx));
                continue;
            }
            let start = i;
            while i < entries.len() && !entries[i].is_tile() {
                i += 1;
            }
            if self.style != MenuStyle::Context {
                for (offset, entry) in entries[start..i].iter().enumerate() {
                    out.push(self.entry_element(which, start + offset, entry, None, tk, cx));
                }
            } else {
                let m = self.style.metrics();
                let (pt, _, pb, size, _) = m.label;
                let heights: Vec<f32> = entries[start..i]
                    .iter()
                    .map(|e| match e {
                        MenuEntry::Separator => 1. + 2. * SEPARATOR_MY,
                        MenuEntry::Label(_) => pt + pb + size * LABEL_LINE,
                        MenuEntry::Item(_) | MenuEntry::Tile(_) => 2. * m.item_py + m.icon,
                    })
                    .collect();
                let rows = crate::domain::row_window::Rows::new(&heights);
                out.push(
                    crate::ui::frac_rows::column(&rows, 0..(i - start), tk, |local, h| {
                        let ix = start + local;
                        self.entry_element(which, ix, &entries[ix], Some(h), tk, cx)
                    })
                    .into_any_element(),
                );
            }
        }
        out
    }

    /// A 4-column grid of compact borderless icon-above-label tiles
    /// (`MenuEntry::Tile` run `range`).
    fn tile_grid(
        &self,
        which: Which,
        entries: &[MenuEntry<MenuCommand>],
        range: std::ops::Range<usize>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let start = range.start;
        let indices: Vec<usize> = range.collect();
        let grid_rows = indices
            .chunks(menu::GRID_COLUMNS)
            .enumerate()
            .map(|(r, chunk)| {
                let mut cells: Vec<AnyElement> = chunk
                    .iter()
                    .filter_map(|&ix| {
                        let item = entries[ix].item()?;
                        Some(self.tile_element(which, ix, item, tk, cx))
                    })
                    .collect();
                for _ in chunk.len()..menu::GRID_COLUMNS {
                    cells.push(div().flex_1().min_w_0().into_any_element());
                }
                div()
                    .id(("menu-grid-row", start + r))
                    .test_support()
                    .flex()
                    .flex_row()
                    .gap(tk.px(TILE_GAP))
                    .children(cells)
            });
        div()
            .id(("menu-grid", start))
            .test_support()
            .flex()
            .flex_col()
            .gap(tk.px(TILE_GAP))
            .pt(tk.px(2.))
            .pb(tk.px(3.))
            .children(grid_rows)
            .into_any_element()
    }

    /// One borderless icon-above-label tile inside [`tile_grid`].
    fn tile_element(
        &self,
        which: Which,
        ix: usize,
        item: &MenuItem<MenuCommand>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = self.style == MenuStyle::Columns;
        let hover = if item.danger && tk.bevel.is_none() {
            tk.c(|t| {
                t.critical
                    .mix_transparent(if t.dark { 14. } else { 9. })
                    .over(t.acrylic.over(t.background))
            })
        } else {
            self.style.chrome(tk).hover
        };
        let selected = which.selected(self) == Some(ix);
        let ring = selected && self.ring && !columns;
        let pointed = self.hovered == Some((which, ix));
        let keyed = self.hovered.is_none() && selected && (ring || columns);
        let bar = tk.bevel.is_some() && !item.disabled && (pointed || keyed);
        let (label_color, icon_color) = if bar {
            (tk.t.text_on_accent, tk.t.text_on_accent)
        } else if item.disabled {
            (tk.t.text_tertiary, tk.t.text_tertiary)
        } else if item.danger {
            (tk.t.critical, tk.t.critical)
        } else {
            (tk.t.text_secondary, tk.t.text_primary)
        };
        let ring = ring && !bar;
        let icon_px = f32::from(tk.px(TILE_ICON));
        let prefix: SharedString = match which {
            Which::Main => "menu-row".into(),
            Which::Sub => "submenu-row".into(),
        };
        let rid: ElementId = match which {
            Which::Main => ix.into(),
            Which::Sub => ("submenu-item", ix).into(),
        };
        let label = item.label.clone();
        let tooltip = item.reason.clone().or_else(|| {
            (!item.disabled)
                .then(|| item.hint.as_ref().map(|h| format!("{} ({h})", item.label)))
                .flatten()
        });
        let tile = div()
            .id(rid)
            .test_support()
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .h(tk.px(TILE_HEIGHT))
            .px(tk.px(3.))
            .gap(tk.px(5.))
            .rounded(tk.radius(TILE_RADIUS))
            .when(item.disabled, |d| d.opacity(0.42))
            .when(ring, |d| {
                d.child(
                    div()
                        .id("menu-focus-ring")
                        .test_support()
                        .absolute()
                        .inset_0()
                        .rounded(tk.radius(TILE_RADIUS))
                        .border(tk.px(2.))
                        .border_color(tk.c(|t| t.focus_stroke)),
                )
            })
            .when_some(tooltip, |d, tip| d.menu_tooltip(tip, &self.tooltips))
            .when(!item.disabled, |d| {
                d.cursor_pointer()
                    .when(tk.bevel.is_none(), |d| d.hover(move |s| s.bg(hover)))
                    .when(bar, |d| d.bg(hover))
                    .when(tk.bevel.is_some(), |d| {
                        d.on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            let row = Some((which, ix));
                            if *over {
                                this.hovered = row;
                            } else if this.hovered == row {
                                this.hovered = None;
                            }
                            cx.notify();
                        }))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.run_in(which, ix, w, cx);
                    }))
            })
            .when_some(item.icon, |d, name| {
                d.child(
                    div()
                        .id(("menu-icon", ix))
                        .test_support()
                        .flex_none()
                        .child(artwork_image(glyph(name, icon_color), icon_px)),
                )
            })
            .child(
                div()
                    .max_w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_center()
                    .text_size(tk.text_px(TILE_TEXT))
                    .line_height(relative(1.1))
                    .text_color(tk.c(|_| label_color))
                    .child(label.clone().test_text(label)),
            );
        div()
            .id((prefix, ix))
            .test_support()
            .flex_1()
            .min_w_0()
            .when(which == Which::Main && self.sub_row.is_some(), |d| {
                d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.leave_submenu(cx);
                    }
                }))
            })
            .child(tile)
            .into_any_element()
    }

    /// One row of the main list or of the open submenu, `height` tall if
    /// the rows are fixed.
    fn entry_element(
        &self,
        which: Which,
        ix: usize,
        entry: &MenuEntry<MenuCommand>,
        height: Option<DefiniteLength>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.style.metrics();
        let columns = self.style == MenuStyle::Columns;
        let context = self.style == MenuStyle::Context;
        let hover = self.style.chrome(tk).hover;
        let lit = tk.c(|t| t.pressed.over(t.acrylic.over(t.background)));
        let icon_px = f32::from(tk.px(m.icon));
        let prefix: SharedString = match which {
            Which::Main => "menu-row".into(),
            Which::Sub => "submenu-row".into(),
        };
        let rid: ElementId = match which {
            Which::Main => ix.into(),
            Which::Sub => ("submenu-item", ix).into(),
        };
        let row =
            match entry {
                MenuEntry::Separator => div()
                    .id(rid.clone())
                    .h(px(1.))
                    .my(tk.px(SEPARATOR_MY))
                    .mx(tk.px(m.separator_mx))
                    .bg(tk.c(|t| t.divider))
                    .into_any_element(),
                MenuEntry::Label(label) => {
                    let (pt, px_, pb, size, upper_case) = m.label;
                    let upper = if upper_case {
                        label.to_uppercase()
                    } else {
                        label.clone()
                    };
                    div()
                        .id(rid.clone())
                        .pt(tk.px(pt))
                        .pb(tk.px(pb))
                        .px(tk.px(px_))
                        .text_size(tk.text_px(size))
                        // `.menu-section-label { letter-spacing: 0.06em }`
                        // (`ContextMenu.svelte`); other menus' labels keep
                        // the body's.
                        .when(context, |d| d.letter_spacing(tk.tracking(0.06, size)))
                        // A `<div>`: the body's line, filling its fixed row.
                        .when(height.is_some(), |d| {
                            d.h_full().line_height(relative(LABEL_LINE))
                        })
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(upper.clone().test_text(upper))
                        .into_any_element()
                }
                MenuEntry::Item(item) | MenuEntry::Tile(item) => {
                    let selected = which.selected(self) == Some(ix);
                    // The context menu shows focus as a ring and only
                    // when visible; the column chooser lights its row.
                    let ring = selected && self.ring && !columns;
                    let checked = item.checked == Some(true);
                    let (text, glyph_color) = item_colors(item, &tk.t);
                    // `.caret-picker-item svg`: the folder in `--icon-folder`.
                    let glyph_color = match self.style {
                        MenuStyle::Caret => tk.t.folder,
                        _ => glyph_color,
                    };
                    let label = item.label.clone();
                    // A solid accent bar, under the pointer or the keyboard,
                    // takes its own ink (a hover style cannot: text takes
                    // its colour at layout).
                    let pointed = self.hovered == Some((which, ix));
                    let keyed = self.hovered.is_none() && selected && (ring || columns);
                    let bar = tk.bevel.is_some() && !item.disabled && (pointed || keyed);
                    let on_bar = tk.t.text_on_accent;
                    let (text, glyph_color, faint) = if bar {
                        (on_bar, on_bar, on_bar)
                    } else {
                        (text, glyph_color, tk.t.text_tertiary)
                    };
                    let ring = ring && !bar;
                    div()
                        .id(rid.clone())
                        .test_support()
                        // Every menu item is a `<button>`: no tracking.
                        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                        .flex()
                        .items_center()
                        .gap(tk.px(m.gap))
                        .px(tk.px(m.item_px))
                        .py(tk.px(m.item_py))
                        .when(height.is_some(), |d| d.h_full())
                        .rounded(tk.radius(m.item_radius))
                        .text_color(tk.c(|_| text))
                        // `.menu-item.selected`: a checked View choice
                        // rests on the pressed fill.
                        .relative()
                        .when((selected && columns) || (checked && context), |d| d.bg(lit))
                        // `.menu-item:focus-visible`: a 2px
                        // `--focus-stroke-outer` outline at `-2px`.
                        .when(ring, |d| {
                            d.child(
                                div()
                                    .id("menu-focus-ring")
                                    .test_support()
                                    .absolute()
                                    .inset_0()
                                    .rounded(tk.radius(m.item_radius))
                                    .border(tk.px(2.))
                                    .border_color(tk.c(|t| t.focus_stroke)),
                            )
                        })
                        .when_some(item.reason.clone(), |d, reason| {
                            d.menu_tooltip(reason.clone(), &self.tooltips)
                        })
                        .when(!item.disabled, |d| {
                            d.cursor_pointer()
                                .when(tk.bevel.is_none(), |d| d.hover(move |s| s.bg(hover)))
                                .when(bar, |d| d.bg(hover))
                                .when(tk.bevel.is_some(), |d| {
                                    d.on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                        let row = Some((which, ix));
                                        if *over {
                                            this.hovered = row;
                                        } else if this.hovered == row {
                                            this.hovered = None;
                                        }
                                        cx.notify();
                                    }))
                                })
                                // The column chooser lights the row under
                                // the pointer; a context-menu hover moves
                                // no focus (a `<button>`'s `:hover`).
                                .when(columns, |d| {
                                    d.on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if this.selected != Some(ix) {
                                            this.selected = Some(ix);
                                            cx.notify();
                                        }
                                    }))
                                })
                                .on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        this.run_in(which, ix, w, cx)
                                    }),
                                )
                        })
                        // `.column-menu-check` (16px) and `.check` (12px):
                        // an accent column before the label of a row that
                        // can be checked (Restore default folders has none).
                        .when_some(
                            m.check_lead.filter(|_| item.checked.is_some()),
                            |d, width| {
                                d.child(
                                    div()
                                        .id(("menu-check", ix))
                                        .test_support()
                                        .w(tk.px(width))
                                        .flex_none()
                                        .flex()
                                        .justify_center()
                                        .text_size(tk.text_px(12.))
                                        .text_color(tk.c(|t| t.accent))
                                        .when(checked && columns, |d| {
                                            d.child("\u{2713}".test_text("\u{2713}"))
                                        })
                                        // `RecentCountMenu.svelte`'s 12px check
                                        // in `--accent-text`.
                                        .when(checked && !columns, |d| {
                                            d.items_center().child(artwork_image(
                                                glyph("check", tk.t.status_text.accent),
                                                f32::from(tk.px(12.)),
                                            ))
                                        }),
                                )
                            },
                        )
                        .when_some(item.icon.filter(|_| m.check_lead.is_none()), |d, name| {
                            d.child(
                                div()
                                    .id(("menu-icon", ix))
                                    .test_support()
                                    .flex_none()
                                    .child(artwork_image(glyph(name, glyph_color), icon_px)),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .child(label.clone().test_text(label)),
                        )
                        .when_some(item.hint.clone(), |d, hint| {
                            d.child(
                                div()
                                    .text_size(tk.text_px(12.))
                                    .text_color(crate::ui::theme::hsla(faint))
                                    .child(hint.clone().test_text(hint)),
                            )
                        })
                        // `.menu-item svg` (`--text-secondary`) outranks
                        // `.check-icon`'s accent.
                        .when(checked && m.check_lead.is_none(), |d| {
                            d.child(div().id(("menu-check", ix)).test_support().child(
                                artwork_image(glyph("check", glyph_color), f32::from(tk.px(12.))),
                            ))
                        })
                        // `.submenu-arrow`: an 8px chevron in
                        // `--text-tertiary`, after the check (NV2-P1:
                        // `ContextMenu.svelte` renders the check, then the
                        // arrow; the label's `flex: 1` takes the free space,
                        // so the two sit one 12px gap apart).
                        .when(opens_submenu(item), |d| {
                            d.child(
                                div()
                                    .id(("menu-submenu-arrow", ix))
                                    .test_support()
                                    .flex_none()
                                    .child(artwork_image(
                                        glyph(
                                            "submenu-arrow",
                                            faint.over(tk.t.acrylic.over(tk.t.background)),
                                        ),
                                        f32::from(tk.px(8.)),
                                    )),
                            )
                        })
                        .into_any_element()
                }
            };
        div()
            .id((prefix, ix))
            .test_support()
            .when_some(height, |d, h| d.flex_none().h(h))
            .when(which == Which::Main && self.is_submenu_row(ix), |d| {
                let anchors = self.submenu_anchors.clone();
                d.on_prepaint(move |b, _, _| {
                    anchors.borrow_mut().insert(ix, b);
                })
                .on_hover(cx.listener(move |this, hovered: &bool, w, cx| {
                    if *hovered && this.sub_row != Some(ix) {
                        this.open_submenu(ix, false, cx);
                    } else if !*hovered && this.sub_row == Some(ix) {
                        let into_submenu = this
                            .submenu_bounds
                            .get()
                            .is_some_and(|b| b.contains(&w.mouse_position()));
                        if !into_submenu {
                            this.leave_submenu(cx);
                        }
                    }
                }))
            })
            // Leaving a submenu's row for another row closes it
            // (`.submenu-wrapper` `mouseleave`), unless the keyboard is in it.
            .when(
                which == Which::Main && !self.is_submenu_row(ix) && self.sub_row.is_some(),
                |d| {
                    d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.leave_submenu(cx);
                        }
                    }))
                },
            )
            .child(row)
            .into_any_element()
    }
}

/// Shared popup menu card container (fill, 1px stroke, shadow, font, occlude).
pub(crate) fn menu_card(
    id: impl Into<ElementId>,
    style: MenuStyle,
    tk: &Tokens,
    cx: &App,
) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    let m = style.metrics();
    let chrome = style.chrome(tk);
    div()
        .id(id)
        .test_support()
        .occlude()
        .flex()
        .flex_col()
        .p(tk.px(m.padding))
        .rounded(tk.radius(m.radius))
        .bg(chrome.fill)
        .border_1()
        .border_color(chrome.stroke)
        .shadow(chrome.shadow)
        .font_family(crate::ui::theme::ui_font_family(cx))
        .text_color(tk.c(|t| t.text_primary))
}

/// Whether `item` opens a submenu (and so draws `.submenu-arrow`).
fn opens_submenu(item: &MenuItem<MenuCommand>) -> bool {
    matches!(item.command, MenuCommand::Submenu { .. })
}

/// An item's text and glyph colours (`.menu-item`, `.menu-item svg`,
/// `.menu-item.danger`): glyphs sit in `--text-secondary` beside primary
/// text, Delete is critical throughout, and a disabled row is tertiary.
pub fn item_colors<C>(item: &MenuItem<C>, t: &ThemeTokens) -> (Rgba, Rgba) {
    if item.disabled {
        (t.text_tertiary, t.text_tertiary)
    } else if item.danger {
        (t.critical, t.critical)
    } else {
        (t.text_primary, t.text_secondary)
    }
}

/// A command's live shortcut in WebView spelling ("Ctrl+X"), for hints
/// (`getCommandShortcut`).
pub fn hint(cx: &App) -> impl Fn(CommandId) -> Option<String> + '_ {
    move |id| actions::shortcut(cx, id).map(|keys| shortcut_label(&keys))
}

/// Holds an open [`FileMenu`] for a surface no pane owns (the sidebar):
/// drawn where the host is rendered, so the menu's
/// [`MenuCommand::Dispatch`] actions bubble through the host's ancestors.
/// It closes on a choice, Escape or a press outside, and focus goes back
/// where it was when it opened.
#[derive(Default)]
pub struct MenuHost {
    open: Option<(Entity<FileMenu>, Point<Pixels>, Subscription)>,
    /// Focus to return to when nothing was focused on open.
    fallback: Option<FocusHandle>,
}

impl MenuHost {
    /// Opens `entries` at `at` (window coordinates), replacing any menu
    /// this host shows. `from_keyboard` lights the first item.
    pub fn show(
        &mut self,
        entries: Vec<MenuEntry<MenuCommand>>,
        style: MenuStyle,
        at: Point<Pixels>,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A caret picker over a folder without subfolders still opens, as
        // the WebView's does: no card, but its backdrop takes the next
        // press and its separator shows it open (`CaretPicker.svelte`).
        if entries.is_empty() && style != MenuStyle::Caret {
            return;
        }
        // Back to where focus was, not to a menu this host replaces.
        let target = match (&self.open, window.focused(cx)) {
            (Some((menu, _, _)), _) => menu.read(cx).target.clone(),
            (None, Some(focused)) => focused,
            (None, None) => self
                .fallback
                .get_or_insert_with(|| cx.focus_handle())
                .clone(),
        };
        let menu = cx.new(|cx| FileMenu::styled(entries, style, target, from_keyboard, window, cx));
        let sub = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.open = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.open = Some((menu, at, sub));
        cx.notify();
    }

    /// The open menu, if any.
    pub fn menu(&self) -> Option<&Entity<FileMenu>> {
        self.open.as_ref().map(|(m, _, _)| m)
    }
}

impl Render for MenuHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        div().children(self.open.as_ref().map(|(menu, at, _)| {
            let margin = tk.px(menu.read(cx).style.window_margin());
            deferred(
                gpui_kit::base::Positioner::corner(Anchor::TopLeft, *at)
                    .margin(margin)
                    .child(menu.clone()),
            )
            .with_priority(1)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{file_menu_entries, MenuCommand, MenuModel};
    use crate::domain::commands::CommandId;
    use crate::domain::manual_hidden::HideChoice;
    use crate::domain::menu::{MenuEntry, MenuItem};
    use crate::domain::navigation::ViewMode;

    fn model(selected: &[(&str, bool)]) -> MenuModel {
        MenuModel {
            selected: selected.iter().map(|(p, d)| (p.to_string(), *d)).collect(),
            view: ViewMode::Details,
            grouped_by_day: None,
            show_hidden: false,
            bookmarked: false,
            can_paste: false,
            hide: HideChoice::Hide,
            ai_actions: vec![("ai-rename.suggest".into(), "Suggest rename\u{2026}".into())],
            plugin_actions: Vec::new(),
            plugin_hints: Default::default(),
            list_columns: Some(0),
            tile_size: crate::domain::thumbnails::ThumbnailSize::Small,
            bin_restorable: None,
            file_views: Vec::new(),
            lineage_providers: Vec::new(),
            os: crate::domain::titlebar::WindowOs::current(),
            miller_folder: None,
        }
    }

    /// #2467: only the Images view offers it, and it goes back and forth
    /// between days and names.
    #[test]
    fn group_by_day_is_the_images_views_own() {
        let menu = |grouped_by_day| {
            let model = MenuModel {
                grouped_by_day,
                ..model(&[])
            };
            file_menu_entries(&model, |_| None)
        };
        assert!(!labels(&menu(None)).contains(&"Group by Day".to_string()));
        for (grouped, sort) in [
            (true, CommandId::SortByName),
            (false, CommandId::SortByTaken),
        ] {
            let menu = menu(Some(grouped));
            let day = item(&menu, "Group by Day");
            assert_eq!(day.checked, Some(grouped));
            assert_eq!(day.command, MenuCommand::run(sort));
        }
    }

    /// #2625: "Open as Root" appears only for a folder right-clicked in a
    /// Miller column (even when part of a file-list multi-selection), never
    /// from the file list.
    #[test]
    fn open_as_root_is_offered_only_for_miller_folders() {
        let list_folder = file_menu_entries(&model(&[("/a/notes", true)]), |_| None);
        assert!(!labels(&list_folder).contains(&"Open as Root".to_string()));

        let miller_folder = file_menu_entries(
            &MenuModel {
                miller_folder: Some("/a/notes".into()),
                ..model(&[("/a/notes", true)])
            },
            |_| None,
        );
        let row = item(&miller_folder, "Open as Root");
        assert_eq!(
            row.command,
            MenuCommand::action(super::OpenAsMillerRoot("/a/notes".into()))
        );

        let multi_with_miller = file_menu_entries(
            &MenuModel {
                miller_folder: Some("/a/notes".into()),
                ..model(&[("/a/notes", true), ("/a/other.txt", false)])
            },
            |_| None,
        );
        assert_eq!(
            item(&multi_with_miller, "Open as Root").command,
            MenuCommand::action(super::OpenAsMillerRoot("/a/notes".into()))
        );
    }

    /// `ContextMenu.svelte` in the Trash (`state/trash-location.ts`): for a
    /// selection only the Trash's actions, Restore when every selected item
    /// knows where it came from and Permanently Delete… always; off the
    /// rows (PX6-N9) the View section the file list's background menu has,
    /// a rule, then "Open in System File Manager"; never Paste, New, Open in
    /// Terminal or the AI actions.
    #[test]
    fn the_bins_menu_offers_its_own_actions_and_the_view_section() {
        use super::{BinAction, Dispatch};
        let bin = |selected: &[(&str, bool)], restorable| MenuModel {
            bin_restorable: Some(restorable),
            ..model(selected)
        };
        let dispatch = |a| MenuCommand::Dispatch(Dispatch::new(a));
        let one = file_menu_entries(&bin(&[("trash://1", false)], true), |_| None);
        assert_eq!(labels(&one), ["Restore", "Permanently Delete\u{2026}"]);
        assert_eq!(item(&one, "Restore").command, dispatch(BinAction::Restore));
        assert_eq!(
            item(&one, "Permanently Delete\u{2026}").command,
            dispatch(BinAction::DeletePermanently)
        );
        let unknown = file_menu_entries(&bin(&[("trash://1", false)], false), |_| None);
        assert_eq!(labels(&unknown), ["Permanently Delete\u{2026}"]);
        let off = file_menu_entries(&bin(&[], true), |_| None);
        let empty = crate::domain::trash_label::platform_trash_text("Empty Trash\u{2026}");
        assert_eq!(
            labels(&off),
            [
                "[View]",
                "Details",
                "List",
                "Tiles",
                "Images",
                "Show hidden files",
                "-",
                empty.as_str(),
                "Open in System File Manager"
            ]
        );
        assert_eq!(item(&off, &empty).command, dispatch(BinAction::EmptyTrash));
        assert_eq!(
            item(&off, "Open in System File Manager").command,
            dispatch(BinAction::OpenSystemView)
        );
    }

    fn labels(entries: &[MenuEntry<MenuCommand>]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                MenuEntry::Item(i) | MenuEntry::Tile(i) => i.label.clone(),
                MenuEntry::Separator => "-".into(),
                MenuEntry::Label(l) => format!("[{l}]"),
            })
            .collect()
    }

    fn item(entries: &[MenuEntry<MenuCommand>], label: &str) -> MenuItem<MenuCommand> {
        match entries
            .iter()
            .find_map(|e| e.item().filter(|i| i.label == label))
        {
            Some(i) => i.clone(),
            None => panic!("{label} in {:?}", labels(entries)),
        }
    }

    /// `ContextMenu.svelte`'s order for one file: Open, Open with…, then
    /// the clipboard, Rename / Delete / Hide, and Compress / Create
    /// Symlink, then the `AI ›` submenu of plugin actions.
    #[test]
    fn without_ai_actions_there_is_no_ai_row_and_plugin_actions_follow_ungrouped() {
        let mut m = model(&[("/a/x.txt", false)]);
        m.ai_actions.clear();
        m.plugin_actions = vec![(
            "plugin.demo.greet-menu".into(),
            "Demo: Greet Selection".into(),
        )];
        let entries = file_menu_entries(&m, |_| None);
        let l = labels(&entries);
        assert!(!l.contains(&"AI".to_string()));
        assert_eq!(&l[l.len() - 2..], ["-", "Demo: Greet Selection"]);
    }

    #[test]
    fn a_plugin_action_shows_the_shortcut_of_its_command() {
        let mut m = model(&[("/a/x.png", false)]);
        m.plugin_actions = ["one", "two"].map(|k| (k.into(), k.into())).to_vec();
        m.plugin_hints = [("two".to_string(), "Ctrl+E".to_string())].into();
        let entries = file_menu_entries(&m, |_| None);
        assert_eq!(item(&entries, "one").hint, None);
        assert_eq!(item(&entries, "two").hint.as_deref(), Some("Ctrl+E"));
    }

    /// DV-P3: the background menu hints only Paste, though New folder, New
    /// file and Show hidden files are bound; a file's menu hints Open,
    /// Cut, Copy, Rename and Delete.
    #[test]
    fn only_the_webviews_hinted_rows_show_a_shortcut() {
        let every = |id: CommandId| Some(format!("{id:?}"));
        let mut background = model(&[]);
        background.can_paste = true;
        let entries = file_menu_entries(&background, every);
        let hinted: Vec<String> = entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item(i) if i.hint.is_some() => Some(i.label.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(hinted, ["Paste"]);
        let entries = file_menu_entries(&model(&[("/a/x.txt", false)]), every);
        let hinted: Vec<String> = entries
            .iter()
            .filter_map(|e| {
                e.item()
                    .filter(|i| i.hint.is_some())
                    .map(|i| i.label.clone())
            })
            .collect();
        assert_eq!(hinted, ["Open", "Cut", "Copy", "Rename", "Delete"]);
    }

    #[test]
    fn a_file_offers_the_4x2_tile_grid_above_contextual_rows() {
        let entries = file_menu_entries(&model(&[("/a/x.txt", false)]), |id| {
            (id == CommandId::Cut).then(|| "Ctrl+X".to_string())
        });
        assert_eq!(
            labels(&entries),
            [
                "Open",
                "Open with",
                "Cut",
                "Copy",
                "Copy path",
                "Rename",
                "Hide",
                "Delete",
                "-",
                "Compress to ZIP",
                "Create Symlink",
                "-",
                "AI"
            ]
        );
        assert!(entries[..8].iter().all(MenuEntry::is_tile));
        assert!(entries[8..].iter().all(|e| !e.is_tile()));
        assert!(!item(&entries, "AI").disabled);
        assert!(super::opens_submenu(&item(&entries, "AI")));
        assert_eq!(item(&entries, "AI").hint, None, "its arrow is no hint");
        assert!(item(&entries, "Delete").danger);
        assert!(!item(&entries, "Rename").danger);
        assert_eq!(item(&entries, "Cut").hint.as_deref(), Some("Ctrl+X"));
        assert_eq!(item(&entries, "Copy path").hint, None);
        assert_eq!(
            item(&entries, "Open with").command,
            MenuCommand::action(super::OpenWith("/a/x.txt".into()))
        );
        assert_eq!(
            item(&entries, "Open with").disabled,
            !cfg!(any(target_os = "linux", windows)),
            "offered for one regular file"
        );
        let MenuCommand::Submenu { entries: ai, .. } = item(&entries, "AI").command else {
            panic!("AI opens a submenu");
        };
        assert_eq!(labels(&ai), ["Suggest rename\u{2026}"]);
        assert_eq!(
            item(&ai, "Suggest rename\u{2026}").command,
            MenuCommand::action(super::RunPlugin("ai-rename.suggest".into()))
        );
        assert_eq!(
            item(&entries, "Hide").command,
            MenuCommand::action(super::HideSelection(true))
        );
        assert_eq!(
            item(&entries, "Compress to ZIP").command,
            MenuCommand::action(super::CompressSelection)
        );
        assert_eq!(
            item(&entries, "Create Symlink").command,
            MenuCommand::action(super::CreateSymlink)
        );
        for ported in [
            "Open",
            "Cut",
            "Copy",
            "Copy path",
            "Rename",
            "Delete",
            "Hide",
            "Compress to ZIP",
            "Create Symlink",
        ] {
            assert!(!item(&entries, ported).disabled, "{ported} is live");
        }
        // Every item and tile carries a drawable glyph.
        for e in &entries {
            if let Some(i) = e.item() {
                let name = i.icon.unwrap_or_else(|| panic!("{} has an icon", i.label));
                assert!(
                    crate::ui::icons::glyph_svg(name).is_some(),
                    "{name} is drawable"
                );
            }
        }
    }

    #[test]
    fn images_archives_and_multiple_selections_keep_fixed_grid_slots() {
        let image = file_menu_entries(&model(&[("/a/p.PNG", false)]), |_| None);
        assert_eq!(
            item(&image, "Set as Desktop Background").command,
            MenuCommand::action(super::SetWallpaper("/a/p.PNG".into()))
        );
        let zip = file_menu_entries(&model(&[("/a/b.zip", false)]), |_| None);
        assert_eq!(
            item(&zip, "Extract Here").command,
            MenuCommand::action(super::ExtractArchive(true))
        );
        assert_eq!(
            item(&zip, "Extract to Folder").command,
            MenuCommand::action(super::ExtractArchive(false))
        );
        let text = file_menu_entries(&model(&[("/a/x.txt", false)]), |_| None);
        assert!(
            !labels(&text).contains(&"Set as Desktop Background".to_string()),
            "only images"
        );
        let hidden = file_menu_entries(
            &MenuModel {
                hide: HideChoice::Unhide,
                ..model(&[("/a/x.txt", false)])
            },
            |_| None,
        );
        assert_eq!(
            item(&hidden, "Unhide").command,
            MenuCommand::action(super::HideSelection(false))
        );
        assert!(!labels(&hidden).contains(&"Hide".to_string()));
        let mixed = file_menu_entries(
            &MenuModel {
                hide: HideChoice::Neither,
                ..model(&[("/a/x", false), ("/a/y", false)])
            },
            |_| None,
        );
        assert!(
            item(&mixed, "Hide").disabled,
            "mixed hidden state keeps slot 6 anchored but disabled"
        );
        assert!(
            !labels(&image).contains(&"Extract Here".to_string()),
            "only archives extract"
        );
        let many = file_menu_entries(&model(&[("/a/x", false), ("/a/y", true)]), |_| None);
        assert_eq!(
            labels(&many),
            [
                "Open",
                "Open with",
                "Cut",
                "Copy",
                "Copy path",
                "Rename",
                "Hide",
                "Delete",
                "-",
                "Compress to ZIP",
                "-",
                "AI"
            ],
            "multi-select keeps the 4×2 grid anchored with Open, Open with and Copy path disabled"
        );
        assert!(item(&many, "Open").disabled);
        assert!(item(&many, "Copy path").disabled);
        assert!(!item(&many, "Cut").disabled);
        // `e2e/open-with.spec.ts`: folders and multiple selection show an
        // explained disabled action.
        let folder = file_menu_entries(&model(&[("/a/d", true)]), |_| None);
        assert!(!item(&folder, "Open").disabled, "single folder can Open");
        for entries in [&many, &folder] {
            let open_with = item(entries, "Open with");
            assert!(open_with.disabled);
            assert!(open_with.reason.is_some(), "{:?}", open_with.reason);
        }
        if cfg!(target_os = "linux") {
            assert_eq!(
                item(&many, "Open with").reason.as_deref(),
                Some("Select one regular file to choose an application")
            );
        }
    }

    #[test]
    fn a_folder_offers_its_bookmark_toggle_and_the_background_offers_views() {
        let folder = file_menu_entries(&model(&[("/a/d", true)]), |_| None);
        assert_eq!(labels(&folder).first().map(String::as_str), Some("Open"));
        assert!(!item(&folder, "Open").disabled);
        assert!(item(&folder, "Open with").disabled);
        let bookmark = item(&folder, "Add to Bookmarks");
        assert_eq!(
            bookmark.command,
            MenuCommand::action(super::ToggleBookmark("/a/d".into()))
        );
        assert_eq!(bookmark.icon, Some("menu-bookmark"));
        let background = file_menu_entries(&model(&[]), |_| None);
        assert_eq!(
            labels(&background),
            [
                "Paste",
                "-",
                "New folder",
                "New file",
                "Open in Terminal",
                "-",
                "[View]",
                "Details",
                "List",
                "Tiles",
                "Images",
                "Show hidden files"
            ]
        );
        assert!(
            matches!(&background[0], MenuEntry::Item(i) if i.disabled),
            "nothing to paste"
        );
        assert!(!item(&background, "Open in Terminal").disabled);
        assert_eq!(
            item(&background, "Open in Terminal").command,
            MenuCommand::action(super::OpenInTerminal)
        );
        assert_eq!(item(&background, "Details").checked, Some(true));
        assert_eq!(item(&background, "Show hidden files").checked, Some(false));
    }

    #[test]
    fn the_column_menu_checks_the_shown_columns() {
        use crate::domain::details_columns::{Column, ColumnVisibility};
        let visibility = ColumnVisibility::default();
        let entries = super::column_menu_entries(&visibility, &Default::default(), &[], &[]);
        assert_eq!(entries.len(), Column::OPTIONAL.len());
        for (e, column) in entries.iter().zip(Column::OPTIONAL) {
            let MenuEntry::Item(i) = e else { panic!() };
            assert_eq!(i.command, MenuCommand::action(super::ToggleColumn(column)));
            assert_eq!(i.checked, Some(visibility.shows(column)));
        }
    }

    #[test]
    fn glyphs_are_secondary_and_danger_and_disabled_rows_recolour_in_both_themes() {
        use crate::domain::theme::{DARK, LIGHT};
        for t in [LIGHT, DARK] {
            let live = MenuItem::new("Cut", 0u8);
            assert_eq!(
                super::item_colors(&live, &t),
                (t.text_primary, t.text_secondary)
            );
            let danger = MenuItem::new("Delete", 0u8).danger();
            assert_eq!(super::item_colors(&danger, &t), (t.critical, t.critical));
            let off = MenuItem::new("Hide", 0u8).disabled(true);
            assert_eq!(
                super::item_colors(&off, &t),
                (t.text_tertiary, t.text_tertiary)
            );
        }
    }
}
