//! File-list context menu (`ContextMenu.svelte`; spec § 10).
//!
//! [`file_menu_entries`] decides what the menu offers; [`FileMenu`] draws it
//! the way the WebView does (220px minimum, 9/14px rows, 16px radius,
//! plain-text hints, Delete in the critical colour). gpui-component's
//! `PopupMenu` fixes its row height and container radius and opens from the
//! keyboard at its trigger's corner, so the file list draws its own.

use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{shortcut_label, CommandId};
use crate::domain::details_columns::OptionalColumn;
use crate::domain::manual_hidden::HideChoice;
use crate::domain::menu::{self, MenuEntry, MenuItem};
use crate::domain::navigation::ViewMode;
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::actions::{self, Run};
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::pane::PaneView;
use crate::ui::theme::Tokens;
use gpui_kit::base::ElementExt as _;
use std::rc::Rc;

/// Copies the selected entries' paths as text.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct CopyPath;

/// Adds or removes a folder bookmark.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleBookmark(pub String);

/// Shows or hides one optional Details column, for every pane.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleColumn(pub OptionalColumn);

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

/// Sets the classic List's column count (0 = Auto).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct SetListColumns(pub usize);

/// What a file-menu item runs.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuCommand {
    Run(CommandId),
    CopyPath,
    ToggleBookmark(String),
    ToggleColumn(OptionalColumn),
    OpenWith(String),
    Compress,
    Extract {
        here: bool,
    },
    CreateSymlink,
    SetWallpaper(String),
    Hide(bool),
    /// Opens the user's terminal at the pane's folder.
    OpenTerminal,
    /// A plugin's file-menu action (`ui::plugins`), by contribution key.
    Plugin(String),
    /// Opens a submenu of these entries beside the row (the `AI ›`
    /// submenu, R:comp-18).
    Submenu(Vec<MenuEntry<MenuCommand>>),
    /// Runs a command when chosen and opens these entries beside the row
    /// on hover or Right (`ContextMenu.svelte`'s List row with its Columns
    /// submenu while Folder Peek is off).
    RunWithSubmenu(CommandId, Vec<MenuEntry<MenuCommand>>),
    /// The classic List's column count.
    SetListColumns(usize),
}

/// Runs a plugin's file-menu action on the list's selection.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct RunPlugin(pub String);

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

impl MenuCommand {
    fn action(&self) -> Box<dyn Action> {
        match self {
            MenuCommand::Run(id) => Box::new(Run(*id)),
            MenuCommand::CopyPath => Box::new(CopyPath),
            MenuCommand::ToggleBookmark(p) => Box::new(ToggleBookmark(p.clone())),
            MenuCommand::ToggleColumn(c) => Box::new(ToggleColumn(*c)),
            MenuCommand::OpenWith(p) => Box::new(OpenWith(p.clone())),
            MenuCommand::Compress => Box::new(CompressSelection),
            MenuCommand::Extract { here } => Box::new(ExtractArchive(*here)),
            MenuCommand::CreateSymlink => Box::new(CreateSymlink),
            MenuCommand::SetWallpaper(p) => Box::new(SetWallpaper(p.clone())),
            MenuCommand::Hide(hide) => Box::new(HideSelection(*hide)),
            MenuCommand::OpenTerminal => Box::new(OpenInTerminal),
            MenuCommand::Plugin(key) => Box::new(RunPlugin(key.clone())),
            MenuCommand::Submenu(_) => Box::new(NoAction),
            MenuCommand::RunWithSubmenu(id, _) => Box::new(Run(*id)),
            MenuCommand::SetListColumns(n) => Box::new(SetListColumns(*n)),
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
    /// The `folderPeek` setting: off, List offers its Columns submenu.
    pub folder_peek: bool,
    /// The classic List's column count (0 = Auto).
    pub list_columns: usize,
}

impl MenuModel {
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
        let in_bin = crate::model::trash::is_location(pane.state.path());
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
            view: pane.state.view,
            show_hidden: pane.state.show_hidden(),
            bookmarked,
            // Another program's files may be on the OS clipboard, which
            // only a read can tell: Paste is always offered, as in the
            // WebView, and reports when there is nothing to paste.
            can_paste: true,
            hide,
            ai_actions,
            plugin_actions,
            folder_peek: state.settings.folder_peek,
            list_columns: state.settings.list_view_columns,
        }
    }
}

/// `ContextMenu.svelte`'s List Columns submenu: Auto, 1, 2, 3.
fn list_columns_submenu(current: usize) -> Vec<MenuEntry<MenuCommand>> {
    let mut out = vec![MenuEntry::Label("Columns".into())];
    out.extend((0..=3).map(|n| {
        let label = if n == 0 {
            "Auto".to_string()
        } else {
            n.to_string()
        };
        MenuEntry::Item(MenuItem::new(label, MenuCommand::SetListColumns(n)).checked(current == n))
    }));
    out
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

/// The menu for the current selection, in `ContextMenu.svelte`'s order.
/// `hint` gives a command's live shortcut in WebView spelling.
pub fn file_menu_entries(
    model: &MenuModel,
    hint: impl Fn(CommandId) -> Option<String>,
) -> Vec<MenuEntry<MenuCommand>> {
    use MenuEntry::{Item, Label, Separator};
    let cmd = |label: &str, id: CommandId, icon: &'static str| {
        MenuItem::new(label, MenuCommand::Run(id))
            .hint(hint(id))
            .icon(icon)
    };
    let selected = model.selected.as_slice();
    if selected.is_empty() {
        return menu::tidy(vec![
            Item(cmd("Paste", CommandId::Paste, "menu-paste").disabled(!model.can_paste)),
            Separator,
            Item(cmd("New folder", CommandId::NewFolder, "menu-new-folder")),
            Item(cmd("New file", CommandId::NewFile, "menu-new-file")),
            Item(
                MenuItem::new("Open in Terminal", MenuCommand::OpenTerminal).icon("menu-terminal"),
            ),
            Separator,
            Label("View".into()),
            Item(
                cmd("Details", CommandId::ViewDetails, "menu-details")
                    .checked(model.view == ViewMode::Details),
            ),
            Item(if model.folder_peek {
                cmd("List", CommandId::ViewList, "menu-list").checked(model.view == ViewMode::List)
            } else {
                // Classic List: the row still switches to List, and its
                // Columns submenu opens beside it.
                MenuItem::new(
                    "List",
                    MenuCommand::RunWithSubmenu(
                        CommandId::ViewList,
                        list_columns_submenu(model.list_columns),
                    ),
                )
                .hint(hint(CommandId::ViewList))
                .icon("menu-list")
                .checked(model.view == ViewMode::List)
            }),
            Item(
                cmd("Tiles", CommandId::ViewTiles, "menu-tiles")
                    .checked(model.view == ViewMode::Tiles),
            ),
            Item(
                cmd("Show hidden files", CommandId::ToggleHidden, "menu-eye")
                    .checked(model.show_hidden),
            ),
        ]);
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
    if file.is_some() {
        out.push(Item(cmd("Open", CommandId::OpenSelected, "menu-open")));
    }
    // `openWithUnavailableReason`: one regular file, on Linux.
    let open_with = MenuCommand::OpenWith(file.unwrap_or_default().to_string());
    out.push(Item(
        MenuItem::new("Open with\u{2026}", open_with)
            .icon("menu-open-with")
            .unavailable(crate::domain::open_with::unavailable_reason(
                selected,
                cfg!(target_os = "linux"),
            )),
    ));
    if let Some(path) = file {
        if is_image(path) {
            out.push(Item(
                MenuItem::new(
                    "Set as Desktop Background",
                    MenuCommand::SetWallpaper(path.to_string()),
                )
                .icon("menu-wallpaper"),
            ));
        }
        out.push(Separator);
    }
    out.push(Item(cmd("Cut", CommandId::Cut, "menu-cut")));
    out.push(Item(cmd("Copy", CommandId::Copy, "menu-copy")));
    if single.is_some() {
        out.push(Item(
            MenuItem::new("Copy Path", MenuCommand::CopyPath).icon("menu-copy-path"),
        ));
    }
    out.extend([
        Separator,
        Item(cmd("Rename", CommandId::Rename, "menu-rename")),
        Item(cmd("Delete", CommandId::Delete, "menu-delete").danger()),
    ]);
    // Unhide when every selected entry is hidden, Hide when none is.
    match model.hide {
        HideChoice::Hide => out.push(Item(
            MenuItem::new("Hide", MenuCommand::Hide(true)).icon("menu-hide"),
        )),
        HideChoice::Unhide => out.push(Item(
            MenuItem::new("Unhide", MenuCommand::Hide(false)).icon("menu-eye"),
        )),
        HideChoice::Neither => {}
    }
    if let Some(path) = folder {
        let (label, icon) = if model.bookmarked {
            ("Remove Bookmark", "menu-bookmark-remove")
        } else {
            ("Add to Bookmarks", "menu-bookmark")
        };
        out.extend([
            Separator,
            Item(MenuItem::new(label, MenuCommand::ToggleBookmark(path.to_string())).icon(icon)),
        ]);
    }
    if file.is_some_and(is_archive) {
        out.extend([
            Separator,
            Item(
                MenuItem::new("Extract Here", MenuCommand::Extract { here: true })
                    .icon("menu-extract"),
            ),
            Item(
                MenuItem::new("Extract to Folder", MenuCommand::Extract { here: false })
                    .icon("menu-extract"),
            ),
        ]);
    }
    out.extend([
        Separator,
        Item(MenuItem::new("Compress to ZIP", MenuCommand::Compress).icon("menu-compress")),
    ]);
    if single.is_some() {
        out.push(Item(
            MenuItem::new("Create Symlink", MenuCommand::CreateSymlink).icon("menu-symlink"),
        ));
    }
    // `ContextMenu.svelte`: plugin actions with `group: "ai"` share one
    // "AI ›" submenu (R:comp-18, #625); the others follow ungrouped.
    let plugin = |(key, label): &(String, String)| {
        Item(MenuItem::new(label.clone(), MenuCommand::Plugin(key.clone())).icon("menu-ai"))
    };
    if !model.ai_actions.is_empty() {
        let items = model.ai_actions.iter().map(plugin).collect();
        out.extend([
            Separator,
            Item(
                MenuItem::new("AI", MenuCommand::Submenu(items))
                    .icon("menu-ai")
                    .hint(Some("\u{203a}".into())),
            ),
        ]);
    }
    if !model.plugin_actions.is_empty() {
        out.push(Separator);
        out.extend(model.plugin_actions.iter().map(plugin));
    }
    menu::tidy(out)
}

/// The Details header's column chooser (`DetailsView.svelte`
/// `.column-menu`): one check item per optional column.
pub fn column_menu_entries(
    visibility: &crate::domain::details_columns::ColumnVisibility,
) -> Vec<MenuEntry<MenuCommand>> {
    OptionalColumn::ALL
        .into_iter()
        .map(|column| {
            MenuEntry::Item(
                MenuItem::new(column.label(), MenuCommand::ToggleColumn(column))
                    .checked(visibility.shows(column)),
            )
        })
        .collect()
}

/// How a [`FileMenu`] draws: the file list's menu (`ContextMenu.svelte`,
/// spec § 10) or the Details header's column chooser (`.column-menu`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuStyle {
    Context,
    Columns,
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
    /// The open submenu (its row's index) and its keyboard focus.
    sub_open: bool,
    sub_selected: Option<usize>,
    /// Where the submenu's row was drawn; the submenu opens beside it.
    submenu_anchor: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Where the open submenu was drawn.
    submenu_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

impl EventEmitter<DismissEvent> for FileMenu {}

impl Focusable for FileMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The key context gpui-component binds Up/Down/Enter/Escape in.
const MENU_CONTEXT: &str = "PopupMenu";

impl FileMenu {
    /// The file list's menu. Like `ContextMenu.svelte`, it focuses its
    /// first enabled item however it opened; `ring` says whether that focus
    /// is visible: from the keyboard always, from the pointer as the row's
    /// ring was (WebKit's script focus after a key press, #1729).
    pub fn new(
        entries: Vec<MenuEntry<MenuCommand>>,
        target: FocusHandle,
        ring: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = menu::step(&entries, None, 1);
        Self {
            ring,
            ..Self::styled(entries, MenuStyle::Context, target, false, cx)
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
            sub_open: false,
            sub_selected: None,
            submenu_anchor: Default::default(),
            submenu_bounds: Default::default(),
        }
    }

    fn is_submenu_row(&self, ix: usize) -> bool {
        matches!(
            self.entries.get(ix),
            Some(MenuEntry::Item(MenuItem {
                command: MenuCommand::Submenu(_) | MenuCommand::RunWithSubmenu(..),
                disabled: false,
                ..
            }))
        )
    }

    fn submenu_entries(&self) -> &[MenuEntry<MenuCommand>] {
        self.entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Item(MenuItem {
                    command: MenuCommand::Submenu(entries) | MenuCommand::RunWithSubmenu(_, entries),
                    ..
                }) => Some(entries.as_slice()),
                _ => None,
            })
            .unwrap_or(&[])
    }

    /// The open submenu's element id: the List row's Columns, else AI.
    fn submenu_id(&self) -> &'static str {
        let list = self.entries.iter().any(|e| {
            matches!(
                e,
                MenuEntry::Item(MenuItem {
                    command: MenuCommand::RunWithSubmenu(..),
                    ..
                })
            )
        });
        if list {
            "list-submenu"
        } else {
            "ai-submenu"
        }
    }

    /// The submenu's entries, if one is open.
    pub fn open_submenu_entries(&self) -> Option<&[MenuEntry<MenuCommand>]> {
        self.sub_open.then(|| self.submenu_entries())
    }

    /// Opens the submenu; from the keyboard its first item takes focus.
    fn open_submenu(&mut self, from_keyboard: bool, cx: &mut Context<Self>) {
        self.sub_open = true;
        self.sub_selected = from_keyboard
            .then(|| menu::step(self.submenu_entries(), None, 1))
            .flatten();
        if let Some(row) = (0..self.entries.len()).find(|&i| self.is_submenu_row(i)) {
            self.selected = Some(row);
        }
        cx.notify();
    }

    fn close_submenu(&mut self, cx: &mut Context<Self>) {
        self.sub_open = false;
        self.sub_selected = None;
        cx.notify();
    }

    fn run_in(&mut self, which: Which, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match which {
            Which::Main => self.run(ix, window, cx),
            Which::Sub => {
                let Some(MenuEntry::Item(item)) = self.submenu_entries().get(ix) else {
                    return;
                };
                if item.disabled {
                    return;
                }
                let action = item.command.action();
                self.close(window, cx);
                self.target.dispatch_action(action.as_ref(), window, cx);
            }
        }
    }

    /// The open submenu, beside its row.
    fn submenu_element(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.sub_open {
            return None;
        }
        let anchor = self.submenu_anchor.get()?;
        let m = self.style.metrics();
        let flyout = BoxShadow {
            color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
            offset: point(px(0.), tk.px(8.)),
            blur_radius: tk.px(16.),
            spread_radius: px(0.),
            inset: false,
        };
        let rows: Vec<AnyElement> = self
            .submenu_entries()
            .iter()
            .enumerate()
            .map(|(ix, e)| self.entry_element(Which::Sub, ix, e, tk, cx))
            .collect();
        Some(
            deferred(
                // Beside its row, flipped to the row's left where the
                // right has no room, then kept inside the window
                // (`671c1abdc`: menus and submenus always fit the window).
                anchored()
                    .attach(anchor, Anchor::TopRight)
                    .offset(point(px(0.), -tk.px(m.padding)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id(self.submenu_id())
                            .test_support()
                            .on_prepaint({
                                let bounds = self.submenu_bounds.clone();
                                move |b, _, _| bounds.set(Some(b))
                            })
                            .occlude()
                            .flex()
                            .flex_col()
                            .min_w(tk.px(200.))
                            .max_w(tk.px(360.))
                            .p(tk.px(m.padding))
                            .rounded(tk.px(m.radius))
                            .bg(tk.c(|t| t.acrylic.over(t.background)))
                            .border_1()
                            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                            .shadow(vec![flyout])
                            .font_family(crate::ui::theme::UI_FONT)
                            .text_size(tk.px(m.text))
                            .line_height(relative(m.line_height))
                            .text_color(tk.c(|t| t.text_primary))
                            .children(rows),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn run(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(MenuEntry::Item(item)) = self.entries.get(ix) else {
            return;
        };
        if item.disabled {
            return;
        }
        if let MenuCommand::Submenu(_) = item.command {
            return self.open_submenu(true, cx);
        }
        let action = item.command.action();
        self.close(window, cx);
        self.target.dispatch_action(action.as_ref(), window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.target.focus(window, cx);
        cx.emit(DismissEvent);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.sub_open && self.sub_selected.is_some() {
            self.sub_selected = menu::step(self.submenu_entries(), self.sub_selected, by);
            self.ring = true;
            cx.notify();
            return;
        }
        self.sub_open = false;
        self.selected = menu::step(&self.entries, self.selected, by);
        self.ring = true;
        cx.notify();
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
}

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
            },
        }
    }
}

impl Render for FileMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let m = self.style.metrics();
        let columns = self.style == MenuStyle::Columns;
        let surface = tk.c(|t| t.acrylic.over(t.background));
        let flyout = BoxShadow {
            color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
            offset: point(px(0.), tk.px(8.)),
            blur_radius: tk.px(16.),
            spread_radius: px(0.),
            inset: false,
        };
        div()
            .id(if columns { "column-menu" } else { "popup-menu" })
            .test_support()
            .key_context(MENU_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, w, cx| {
                if let (true, Some(ix)) = (this.sub_open, this.sub_selected) {
                    this.run_in(Which::Sub, ix, w, cx);
                } else if let Some(ix) = this.selected {
                    this.run(ix, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, w, cx| {
                if this.sub_open && this.sub_selected.is_some() {
                    this.close_submenu(cx);
                } else {
                    this.close(w, cx);
                }
            }))
            // gpui-component binds Left/Right in the `PopupMenu` context.
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
                if this.selected.is_some_and(|ix| this.is_submenu_row(ix)) {
                    this.open_submenu(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
                if this.sub_open {
                    this.close_submenu(cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, w, cx| {
                // A press in the open submenu is inside the menu.
                let in_submenu = this.sub_open
                    && this
                        .submenu_bounds
                        .get()
                        .is_some_and(|b| b.contains(&e.position));
                if !in_submenu {
                    this.close(w, cx)
                }
            }))
            .occlude()
            .flex()
            .flex_col()
            .min_w(tk.px(m.min_width))
            .max_w(tk.px(360.))
            .p(tk.px(m.padding))
            .rounded(tk.px(m.radius))
            .bg(surface)
            .border_1()
            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
            .shadow(vec![flyout])
            .font_family(crate::ui::theme::UI_FONT)
            .text_size(tk.px(m.text))
            .line_height(relative(m.line_height))
            .text_color(tk.c(|t| t.text_primary))
            .children(
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(ix, entry)| self.entry_element(Which::Main, ix, entry, &tk, cx)),
            )
            .when_some(self.submenu_element(&tk, cx), |d, sub| d.child(sub))
    }
}

impl FileMenu {
    /// One row of the main list or of the open submenu.
    fn entry_element(
        &self,
        which: Which,
        ix: usize,
        entry: &MenuEntry<MenuCommand>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.style.metrics();
        let columns = self.style == MenuStyle::Columns;
        let hover = tk.c(|t| t.hover.over(t.acrylic.over(t.background)));
        let lit = tk.c(|t| t.pressed.over(t.acrylic.over(t.background)));
        let icon_px = f32::from(tk.px(16.));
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
                    .my(tk.px(4.))
                    .mx(tk.px(m.separator_mx))
                    .bg(tk.c(|t| t.divider))
                    .into_any_element(),
                MenuEntry::Label(label) => {
                    let upper = label.to_uppercase();
                    div()
                        .id(rid.clone())
                        .pt(tk.px(6.))
                        .pb(tk.px(4.))
                        .px(tk.px(14.))
                        .text_size(tk.px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(upper.clone().test_text(upper))
                        .into_any_element()
                }
                MenuEntry::Item(item) => {
                    let selected = which.selected(self) == Some(ix);
                    // The context menu shows focus as a ring and only
                    // when visible; the column chooser lights its row.
                    let ring = selected && self.ring && !columns;
                    let checked = item.checked == Some(true);
                    let (text, glyph_color) = item_colors(item, &tk.t);
                    let label = item.label.clone();
                    div()
                        .id(rid.clone())
                        .test_support()
                        .flex()
                        .items_center()
                        .gap(tk.px(m.gap))
                        .px(tk.px(m.item_px))
                        .py(tk.px(m.item_py))
                        .rounded(tk.px(8.))
                        .text_color(tk.c(|_| text))
                        // `.menu-item.selected`: a checked View choice
                        // rests on the pressed fill.
                        .relative()
                        .when((selected && columns) || (checked && !columns), |d| {
                            d.bg(lit)
                        })
                        // `.menu-item:focus-visible`: a 2px
                        // `--focus-stroke-outer` outline at `-2px`.
                        .when(ring, |d| {
                            d.child(
                                div()
                                    .id("menu-focus-ring")
                                    .test_support()
                                    .absolute()
                                    .inset_0()
                                    .rounded(tk.px(8.))
                                    .border(tk.px(2.))
                                    .border_color(tk.c(|t| t.focus_stroke)),
                            )
                        })
                        .when_some(item.reason.clone(), |d, reason| {
                            d.tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(reason.clone())
                                    .build(w, cx)
                            })
                        })
                        .when(!item.disabled, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(hover))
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
                        // `.column-menu-check`: a 16px accent column
                        // before the label.
                        .when(columns, |d| {
                            d.child(
                                div()
                                    .id(("menu-check", ix))
                                    .test_support()
                                    .w(tk.px(16.))
                                    .flex_none()
                                    .flex()
                                    .justify_center()
                                    .text_size(tk.px(12.))
                                    .text_color(tk.c(|t| t.accent))
                                    .when(checked, |d| d.child("\u{2713}".test_text("\u{2713}"))),
                            )
                        })
                        .when_some(item.icon.filter(|_| !columns), |d, name| {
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
                                    .text_size(tk.px(12.))
                                    .text_color(tk.c(|t| t.text_tertiary))
                                    .child(hint.clone().test_text(hint)),
                            )
                        })
                        .when(checked && !columns, |d| {
                            d.child(div().id(("menu-check", ix)).test_support().child(
                                artwork_image(glyph("check", tk.t.accent), f32::from(tk.px(12.))),
                            ))
                        })
                        .into_any_element()
                }
            };
        div()
            .id((prefix, ix))
            .when(which == Which::Main && self.is_submenu_row(ix), |d| {
                let bounds = self.submenu_anchor.clone();
                d.on_prepaint(move |b, _, _| bounds.set(Some(b)))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && !this.sub_open {
                            this.open_submenu(false, cx);
                        }
                    }))
            })
            .child(row)
            .into_any_element()
    }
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
            show_hidden: false,
            bookmarked: false,
            can_paste: false,
            hide: HideChoice::Hide,
            ai_actions: vec![("ai-rename.suggest".into(), "Suggest rename\u{2026}".into())],
            plugin_actions: Vec::new(),
            folder_peek: true,
            list_columns: 0,
        }
    }

    fn labels(entries: &[MenuEntry<MenuCommand>]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                MenuEntry::Item(i) => i.label.clone(),
                MenuEntry::Separator => "-".into(),
                MenuEntry::Label(l) => format!("[{l}]"),
            })
            .collect()
    }

    fn item(entries: &[MenuEntry<MenuCommand>], label: &str) -> MenuItem<MenuCommand> {
        match entries
            .iter()
            .find(|e| matches!(e, MenuEntry::Item(i) if i.label == label))
        {
            Some(MenuEntry::Item(i)) => i.clone(),
            _ => panic!("{label} in {:?}", labels(entries)),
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
    fn a_file_offers_the_webview_items_in_order_with_unported_ones_disabled() {
        let entries = file_menu_entries(&model(&[("/a/x.txt", false)]), |id| {
            (id == CommandId::Cut).then(|| "Ctrl+X".to_string())
        });
        assert_eq!(
            labels(&entries),
            [
                "Open",
                "Open with\u{2026}",
                "-",
                "Cut",
                "Copy",
                "Copy Path",
                "-",
                "Rename",
                "Delete",
                "Hide",
                "-",
                "Compress to ZIP",
                "Create Symlink",
                "-",
                "AI"
            ]
        );
        assert!(!item(&entries, "AI").disabled);
        assert_eq!(item(&entries, "AI").hint.as_deref(), Some("\u{203a}"));
        assert!(item(&entries, "Delete").danger);
        assert!(!item(&entries, "Rename").danger);
        assert_eq!(item(&entries, "Cut").hint.as_deref(), Some("Ctrl+X"));
        assert_eq!(item(&entries, "Copy Path").hint, None);
        assert_eq!(
            item(&entries, "Open with\u{2026}").command,
            MenuCommand::OpenWith("/a/x.txt".into())
        );
        assert_eq!(
            item(&entries, "Open with\u{2026}").disabled,
            !cfg!(target_os = "linux"),
            "offered for one regular file"
        );
        let MenuCommand::Submenu(ai) = item(&entries, "AI").command else {
            panic!("AI opens a submenu");
        };
        assert_eq!(labels(&ai), ["Suggest rename\u{2026}"]);
        assert_eq!(
            item(&ai, "Suggest rename\u{2026}").command,
            MenuCommand::Plugin("ai-rename.suggest".into())
        );
        assert_eq!(item(&entries, "Hide").command, MenuCommand::Hide(true));
        assert_eq!(
            item(&entries, "Compress to ZIP").command,
            MenuCommand::Compress
        );
        assert_eq!(
            item(&entries, "Create Symlink").command,
            MenuCommand::CreateSymlink
        );
        for ported in [
            "Open",
            "Cut",
            "Copy",
            "Copy Path",
            "Rename",
            "Delete",
            "Hide",
            "Compress to ZIP",
            "Create Symlink",
        ] {
            assert!(!item(&entries, ported).disabled, "{ported} is live");
        }
        // Every item carries its 16px glyph.
        for e in &entries {
            if let MenuEntry::Item(i) = e {
                let name = i.icon.unwrap_or_else(|| panic!("{} has an icon", i.label));
                assert!(
                    crate::ui::icons::glyph_svg(name).is_some(),
                    "{name} is drawable"
                );
            }
        }
    }

    #[test]
    fn images_archives_and_multiple_selections_follow_the_webview_predicates() {
        let image = file_menu_entries(&model(&[("/a/p.PNG", false)]), |_| None);
        assert_eq!(
            item(&image, "Set as Desktop Background").command,
            MenuCommand::SetWallpaper("/a/p.PNG".into())
        );
        let zip = file_menu_entries(&model(&[("/a/b.zip", false)]), |_| None);
        assert_eq!(
            item(&zip, "Extract Here").command,
            MenuCommand::Extract { here: true }
        );
        assert_eq!(
            item(&zip, "Extract to Folder").command,
            MenuCommand::Extract { here: false }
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
        assert_eq!(item(&hidden, "Unhide").command, MenuCommand::Hide(false));
        assert!(!labels(&hidden).contains(&"Hide".to_string()));
        let mixed = file_menu_entries(
            &MenuModel {
                hide: HideChoice::Neither,
                ..model(&[("/a/x", false), ("/a/y", false)])
            },
            |_| None,
        );
        assert!(!labels(&mixed).iter().any(|l| l == "Hide" || l == "Unhide"));
        assert!(
            !labels(&image).contains(&"Extract Here".to_string()),
            "only archives extract"
        );
        let many = file_menu_entries(&model(&[("/a/x", false), ("/a/y", true)]), |_| None);
        assert_eq!(
            labels(&many),
            [
                "Open with\u{2026}",
                "Cut",
                "Copy",
                "-",
                "Rename",
                "Delete",
                "Hide",
                "-",
                "Compress to ZIP",
                "-",
                "AI"
            ],
            "no Open, Copy Path, bookmark or symlink for a multiple selection"
        );
        // `e2e/open-with.spec.ts`: folders and multiple selection show an
        // explained disabled action.
        let folder = file_menu_entries(&model(&[("/a/d", true)]), |_| None);
        for entries in [&many, &folder] {
            let open_with = item(entries, "Open with\u{2026}");
            assert!(open_with.disabled);
            assert!(open_with.reason.is_some(), "{:?}", open_with.reason);
        }
        if cfg!(target_os = "linux") {
            assert_eq!(
                item(&many, "Open with\u{2026}").reason.as_deref(),
                Some("Select one regular file to choose an application")
            );
        }
    }

    #[test]
    fn a_folder_offers_its_bookmark_toggle_and_the_background_offers_views() {
        let folder = file_menu_entries(&model(&[("/a/d", true)]), |_| None);
        assert_eq!(
            labels(&folder).first().map(String::as_str),
            Some("Open with\u{2026}")
        );
        let bookmark = item(&folder, "Add to Bookmarks");
        assert_eq!(bookmark.command, MenuCommand::ToggleBookmark("/a/d".into()));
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
            MenuCommand::OpenTerminal
        );
        assert_eq!(item(&background, "Details").checked, Some(true));
        assert_eq!(item(&background, "Show hidden files").checked, Some(false));
    }

    /// `folder-peek-setting.spec.ts` "List Columns submenu exists only
    /// while Folder Peek is off": on, List is a plain item; off, it still
    /// switches to List and opens Auto/1/2/3 beside it, the current
    /// count checked.
    #[test]
    fn the_list_row_offers_columns_only_while_folder_peek_is_off() {
        let on = file_menu_entries(&model(&[]), |_| None);
        assert_eq!(
            item(&on, "List").command,
            MenuCommand::Run(CommandId::ViewList)
        );
        let off = file_menu_entries(
            &MenuModel {
                folder_peek: false,
                list_columns: 2,
                view: crate::domain::navigation::ViewMode::List,
                ..model(&[])
            },
            |_| None,
        );
        let list = item(&off, "List");
        assert_eq!(list.checked, Some(true));
        let MenuCommand::RunWithSubmenu(run, columns) = &list.command else {
            panic!("{:?}", list.command)
        };
        assert_eq!(*run, CommandId::ViewList);
        assert_eq!(labels(columns), ["[Columns]", "Auto", "1", "2", "3"]);
        let radios: Vec<(MenuCommand, Option<bool>)> = columns
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item(i) => Some((i.command.clone(), i.checked)),
                _ => None,
            })
            .collect();
        assert_eq!(
            radios,
            [
                (MenuCommand::SetListColumns(0), Some(false)),
                (MenuCommand::SetListColumns(1), Some(false)),
                (MenuCommand::SetListColumns(2), Some(true)),
                (MenuCommand::SetListColumns(3), Some(false)),
            ]
        );
    }

    #[test]
    fn the_column_menu_checks_the_shown_columns() {
        use crate::domain::details_columns::{ColumnVisibility, OptionalColumn};
        let visibility = ColumnVisibility::default();
        let entries = super::column_menu_entries(&visibility);
        assert_eq!(entries.len(), OptionalColumn::ALL.len());
        for (e, column) in entries.iter().zip(OptionalColumn::ALL) {
            let MenuEntry::Item(i) = e else { panic!() };
            assert_eq!(i.command, MenuCommand::ToggleColumn(column));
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
