//! Sidebar (`Sidebar.svelte`): Bookmarks (system folders + user bookmarks +
//! Recycle Bin), Removable Drives and Recent folders.

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use explorer_platform::files::drives::{CloudProvider, Drive, DriveKind};

use crate::domain::dialog::webkit_normal_line;
use crate::domain::file_icons::pixel::Picture;
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::domain::sidebar_mode::SidebarMode;
use crate::domain::theme::Rgba;
use crate::domain::{paths, wire};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::keyed;
use crate::ui::layout::FrameText;
use crate::ui::menus::{Dispatch, MenuCommand, MenuHost, MenuStyle};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;
use crate::ui::workspace::{NavigateTo, WorkspaceView};

mod drop;
mod folders;
mod rail;
mod resize;
pub use folders::FolderRename;
use folders::SidebarMenu;
pub use rail::{Card, Cards};
pub use resize::{SidebarDrag, SidebarResize};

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
    /// The Recent header menu: how many recent locations to list (#1661).
    SetRecentCount(usize),
    /// Mount a discovered, unmounted volume by its UDisks identity, then
    /// open it (ADR 0025).
    MountDrive(String),
    /// The Recycle Bin row's menu: ask to delete everything in the Trash
    /// permanently (#2234).
    EmptyTrash,
    /// Bookmark folders (#2426), by name; a new one, in which (#2445).
    NewBookmarkFolder(Option<String>),
    RenameBookmarkFolder(String),
    DeleteBookmarkFolder(String),
    FoldBookmarkFolder(String),
    /// The sidebar's style (#2446).
    SetMode(SidebarMode),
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
}

/// What a row is to a drag (`FilesSidebarView.svelte`): system folders and
/// user bookmarks are `.bookmark-drop-target`s, a user bookmark also
/// reorders, and a Recent folder drags to be pinned. Every row with a
/// folder drags to a pane (#2401): system folders, mounted drives and the
/// Recycle Bin (`Place`) only there, and an unmounted drive (`None`) not at
/// all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowDrag {
    None,
    Place,
    System,
    Bookmark,
    Recent,
    /// A bookmark folder: it takes bookmarks and other such folders. The
    /// drag's `path` is its name.
    Folder,
}

impl RowDrag {
    fn is_target(self) -> bool {
        matches!(self, RowDrag::System | RowDrag::Bookmark)
    }
}

/// A sidebar row being dragged: a user bookmark moves among the bookmarks,
/// found by its path at the drop; a Recent folder pins on Bookmarks; any
/// other row does nothing there. Over a pane it opens in a new one (`workspace::pane_drop`);
/// no drop can move the folder (`nativeCopyPolicy: "link"`).
#[derive(Clone, Debug)]
pub struct BookmarkDrag {
    pub path: String,
    pub row: RowDrag,
    /// The window it was dragged in.
    pub source: WeakEntity<WorkspaceView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// Recycle Bin glyph colour (`FilesSidebarView.svelte`).
const RECYCLE_BIN: Rgba = Rgba::hex(0xd97706);
/// Removable drive glyph colour.
pub(crate) const DRIVE: Rgba = Rgba::hex(0x10b981);
/// Cloud & Remote glyph colour (`FilesSidebarView.svelte`).
const CLOUD: Rgba = Rgba::hex(0x3b82f6);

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
            color: Some(if cloud { CLOUD } else { DRIVE }),
            removable: None,
            detail: d.path.as_ref().and(d.detail.clone()),
            mount: d.path.is_none().then(|| d.device_id.clone()).flatten(),
            button: true,
            drag: if d.path.is_some() {
                RowDrag::Place
            } else {
                RowDrag::None
            },
            fold: None,
            depth: 0,
        })
        .collect()
}

fn bookmark_row(path: &str, depth: usize) -> Row {
    let label = wire::display(paths::basename(path));
    let (glyph, color) = crate::domain::special_folders::bookmark_icon(&label);
    Row {
        label,
        path: path.into(),
        glyph,
        color: color.and_then(Rgba::parse),
        removable: Some(SidebarAction::RemoveBookmark(path.into())),
        detail: None,
        mount: None,
        button: false,
        drag: RowDrag::Bookmark,
        fold: None,
        depth,
    }
}

/// The bookmark folders in `parent`, or the outermost ones, each followed by
/// its own rows while it is open: its bookmarks, then its folders (#2445).
fn folder_rows(store: &crate::model::store::Store, parent: Option<&str>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut waiting: Vec<_> = store.folders_in(parent).map(|f| (f, 0)).collect();
    waiting.reverse();
    while let Some((folder, depth)) = waiting.pop() {
        rows.push(Row {
            label: folder.name.clone(),
            path: String::new(),
            glyph: "bookmark-group",
            color: None,
            removable: None,
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::Folder,
            fold: Some(!folder.collapsed),
            depth,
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
/// Removable Drives and Recent, each only when it has rows.
pub fn sections(state: &AppState, now_ms: i64) -> Vec<Section> {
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
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::System,
            fold: None,
            depth: 0,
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
            color: Some(RECYCLE_BIN),
            removable: None,
            detail: None,
            mount: None,
            button: true,
            drag: RowDrag::Place,
            fold: None,
            depth: 0,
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
            color: None,
            detail: None,
            mount: None,
            button: false,
            drag: RowDrag::Recent,
            fold: None,
            depth: 0,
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
        SidebarAction::DismissRecent(p) => {
            AppState::update_history(
                cx,
                [crate::model::history::Op::Downvote {
                    path: p.clone(),
                    dismiss: true,
                }],
            );
        }
        SidebarAction::HideSystemFolder(label) => {
            AppState::update_store(cx, |s| s.hide_system_folder(label))
        }
        SidebarAction::RestoreSystemFolders => {
            AppState::update_store(cx, |s| s.hidden_system_folders.clear())
        }
        SidebarAction::SetRecentCount(n) => {
            let n = *n;
            AppState::update_settings(cx, |s| s.recent_items_count = n)
        }
        SidebarAction::DeleteBookmarkFolder(name) => {
            AppState::update_store(cx, |s| s.delete_bookmark_folder(name))
        }
        SidebarAction::FoldBookmarkFolder(name) => AppState::update_store(cx, |s| {
            for f in s.bookmark_folders.iter_mut().filter(|f| f.name == *name) {
                f.collapsed = !f.collapsed;
            }
        }),
        SidebarAction::SetMode(mode) => {
            AppState::update_settings(cx, |s| s.set_sidebar_mode(*mode))
        }
        // These need the window: the workspace runs them.
        SidebarAction::MountDrive(_)
        | SidebarAction::EmptyTrash
        | SidebarAction::NewBookmarkFolder(_)
        | SidebarAction::RenameBookmarkFolder(_) => {}
    }
}

/// The Bookmarks header's menu (`FilesSidebarView.svelte`): Restore
/// default folders, disabled while none is hidden.
pub fn bookmarks_menu(any_hidden: bool) -> Vec<MenuEntry<MenuCommand>> {
    vec![MenuEntry::Item(
        MenuItem::new(
            "Restore default folders",
            MenuCommand::Dispatch(Dispatch::new(SidebarAction::RestoreSystemFolders)),
        )
        .disabled(!any_hidden),
    )]
}

/// The Recent header's menu (`RecentCountMenu.svelte`, #1661): the
/// "Show recent items" label, then each choice, the current one checked.
pub fn recent_menu(current: usize) -> Vec<MenuEntry<MenuCommand>> {
    std::iter::once(MenuEntry::Label("Show recent items".into()))
        .chain(
            crate::domain::settings::recent_count_choices(current)
                .into_iter()
                .map(|n| {
                    MenuEntry::Item(
                        MenuItem::new(
                            n.to_string(),
                            MenuCommand::Dispatch(Dispatch::new(SidebarAction::SetRecentCount(n))),
                        )
                        .checked(n == current),
                    )
                }),
        )
        .collect()
}

/// A row's menu: its one removal or mount action. The WebView offers these
/// as the row's hover button (`.remove-bookmark`) and its click; the shell
/// also offers them here, drawn as the file menu is.
pub fn row_menu(action: SidebarAction) -> Vec<MenuEntry<MenuCommand>> {
    let label = match &action {
        SidebarAction::RemoveBookmark(_) => "Remove Bookmark",
        SidebarAction::DismissRecent(_) => "Remove from Recent",
        SidebarAction::HideSystemFolder(_) => "Remove from Bookmarks",
        SidebarAction::RestoreSystemFolders => "Restore default folders",
        SidebarAction::SetRecentCount(_) => "Recent items to show",
        SidebarAction::MountDrive(_) => "Mount",
        SidebarAction::EmptyTrash => "Empty Recycle Bin\u{2026}",
        SidebarAction::NewBookmarkFolder(None) => "New Bookmark Folder",
        SidebarAction::NewBookmarkFolder(Some(_)) => "New Folder Inside",
        SidebarAction::RenameBookmarkFolder(_) => "Rename",
        SidebarAction::DeleteBookmarkFolder(_) => "Delete Folder",
        SidebarAction::FoldBookmarkFolder(_) => "Open or Close",
        SidebarAction::SetMode(mode) => mode.label(),
    };
    vec![MenuEntry::Item(MenuItem::new(
        label,
        MenuCommand::Dispatch(Dispatch::new(action)),
    ))]
}

/// Opens `entries` in the sidebar's menu at the pointer, on a right press.
fn on_menu_press(
    host: &Entity<MenuHost>,
    style: MenuStyle,
    entries: impl Fn() -> Vec<MenuEntry<MenuCommand>> + 'static,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let host = host.clone();
    move |e, window, cx| {
        cx.stop_propagation();
        window.prevent_default();
        let entries = entries();
        host.update(cx, |h, cx| {
            h.show(entries, style, e.position, false, window, cx)
        });
    }
}

pub fn render(
    ws: &WorkspaceView,
    tk: &Tokens,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let menu_host = window.use_keyed_state("sidebar-menu-host", cx, |_, _| MenuHost::default());
    let lt = crate::ui::layout::tokens(window, cx);
    let mode = ws.sidebar_mode(cx);
    let narrow = mode != SidebarMode::Full;
    let state = AppState::get(cx);
    let width = ws.sidebar_resize.width(mode, state.settings.sidebar_width);
    let full_width = state.settings.sidebar_width;
    let sections = sections(state, AppState::now_ms());
    let card = ws.sidebar_card(cx);
    let carded = card.as_ref().map(|card| match card {
        Card::Recent => sections
            .iter()
            .find(|s| s.title == "Recent")
            .map_or_else(Vec::new, |s| s.rows.clone()),
        Card::Folder(name) => {
            let folder = state
                .store
                .bookmark_folders
                .iter()
                .find(|f| f.name == *name);
            let bookmarks = folder.into_iter().flat_map(|f| &f.bookmarks);
            let mut rows: Vec<Row> = bookmarks.map(|p| bookmark_row(p, 0)).collect();
            rows.extend(folder_rows(&state.store, Some(name)));
            rows
        }
        Card::Naming(_) => Vec::new(),
    });
    let sections = match narrow {
        true => rail::condensed(sections),
        false => sections,
    };
    let hover = tk.c(|t| t.hover.over(t.card.over(t.background)));
    let pressed = tk.c(|t| t.pressed.over(t.card.over(t.background)));
    let count = sections.len();
    let any_hidden = !state.store.hidden_system_folders.is_empty();
    let recent_count = state.settings.recent_items_count;
    let own_menu = SidebarMenu {
        mode: ws.picking().is_none().then_some(mode),
        restores: narrow && any_hidden,
    };
    // `.sidebar`: painted by the container below (the layout's sidebar
    // box: Default's pane surface, Floating Islands' structural island),
    // so a rounded island's corners are not squared by this scroller.
    let style = &lt.sidebar_style;
    let look = RowLook {
        mode,
        height: style.item_min_height + 2.,
        recent_count,
        menu: own_menu,
    };
    let heading = style
        .section_color
        .map_or_else(|| tk.c(|t| t.text_tertiary), crate::ui::theme::hsla);
    // The first row of the folder shown, where the layout marks it: a folder
    // both bookmarked and recent is marked once.
    let shown = ws.active_pane().read(cx).state.path().to_string();
    let marked = style.current.and_then(|_| {
        sections.iter().enumerate().find_map(|(s, section)| {
            let open = narrow || !ws.sidebar_collapsed.contains(section.title);
            let row = section
                .rows
                .iter()
                .position(|r| r.mount.is_none() && r.path == shown);
            row.filter(|_| open).map(|r| (s, r))
        })
    });
    let mono = style.mono.then(|| crate::ui::layout::mono_font(&lt, cx));
    let seen = window
        .use_keyed_state("sidebar-drop-seen", cx, |_, _| drop::Seen::default())
        .read(cx)
        .clone();
    let over = seen.over(window);
    let drop_hint_text = over.hint(cx);
    let scroll = window
        .use_keyed_state("sidebar-scroll", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    // `.sidebar-view { overflow-y: auto }`: laid out with the 8px gutter
    // once its sections overflow.
    let guttered = crate::ui::scrollbar::shows(&scroll, true);
    let list = div()
        .id("sidebar")
        .test_support()
        .size_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        // A narrow style has no room beside its icons: the bar lies over them.
        .when(guttered && !narrow, |d| d.pr(tk.px(tk.scrollbar().gutter)))
        .children(sections.into_iter().enumerate().map(|(si, section)| {
            let title = section.title;
            let expanded = narrow || !ws.sidebar_collapsed.contains(title);
            let bookmarks = title == "Bookmarks";
            let hint = drop_hint_text.filter(|_| bookmarks);
            // `.nav-section` (4px padding), preceded by a 1px divider
            // inset 6px/12px from the previous section.
            div()
                .flex()
                .flex_col()
                .when(si > 0 && (narrow || style.dividers), |d| {
                    d.child(
                        div()
                            .h(px(1.))
                            .mx(tk.px(if narrow { 8. } else { 12. }))
                            .my(tk.px(if narrow { 2. } else { 6. }))
                            .bg(tk.c(|t| t.divider)),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("side-section-{title}")))
                        .test_support()
                        .relative()
                        .p(tk.px(4.))
                        .flex()
                        .flex_col()
                        // `.quick-access.drag-over`: 10% accent inside a 2px
                        // dashed accent outline inset 2px, under the rows.
                        .when_some(hint, |d, _| {
                            d.child(
                                div()
                                    .id("bookmarks-drop-outline")
                                    .test_support()
                                    .absolute()
                                    .inset_0()
                                    .rounded(tk.radius(6.))
                                    .bg(tk.c(|t| t.accent.mix_transparent(10.0)))
                                    .border(tk.px(2.))
                                    .border_dashed()
                                    .border_color(tk.c(|t| t.accent)),
                            )
                        })
                        // `.section-header`: 11px semibold uppercase
                        // tertiary with a chevron that turns when open.
                        .children((!narrow).then(|| {
                            let header = div()
                                .id(SharedString::from(format!("side-header-{title}")))
                                .test_support()
                                .relative()
                                .flex()
                                .items_center()
                                .gap(tk.px(6.))
                                .px(tk.px(style.section_pad_x))
                                .pt(tk.px(style.section_pad_top))
                                .pb(tk.px(style.section_pad_bottom))
                                .rounded(tk.radius(style.section_radius))
                                .text_size(tk.text_px(style.section_font_size))
                                // `.section-header { letter-spacing:
                                // var(--letter-spacing-wide) }`.
                                .letter_spacing(tk.tracking(
                                    crate::ui::theme::WIDE_TRACKING_EM,
                                    style.section_font_size,
                                ))
                                .when_some(mono.clone(), |d, f| d.font_family(f))
                                // A `<button>`: UA `line-height: normal`
                                // (PIX-3(k); Inter's, also under the
                                // layout's mono).
                                .line_height(px(webkit_normal_line(
                                    style.section_font_size,
                                    tk.scale,
                                ) * tk.scale))
                                .font_weight(if style.section_bold {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(heading)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child(match &tk.bevel {
                                    Some(b) => bevel::fold_box(expanded, bevel::FOLD, b, tk)
                                        .into_any_element(),
                                    None => crate::ui::motion::chevron(
                                        "side-chevron",
                                        expanded,
                                        tk.px(12.),
                                        1.25,
                                        heading,
                                    )
                                    .into_any_element(),
                                })
                                .child({
                                    let name = if style.section_caps {
                                        title.to_uppercase()
                                    } else {
                                        title.to_string()
                                    };
                                    name.clone().test_text(name)
                                })
                                .children(hint.map(|hint| drop_hint(hint, tk)));
                            let ws = cx.entity().downgrade();
                            let fold: keyed::Press = std::rc::Rc::new(move |_, cx| {
                                ws.update(cx, |this, cx| {
                                    if !this.sidebar_collapsed.remove(title) {
                                        this.sidebar_collapsed.insert(title);
                                    }
                                    cx.notify();
                                })
                                .ok();
                            });
                            // `<button class="section-header">`.
                            let header = keyed::control(
                                header,
                                keyed::Stop {
                                    id: SharedString::from(format!("side-header-{title}")),
                                    radius: tk.px(style.section_radius),
                                    keys: keyed::Keys::Button,
                                    click: true,
                                },
                                fold,
                                tk,
                                window,
                                cx,
                            );
                            if title == "Bookmarks" {
                                // Without this, hiding a system folder would
                                // be irreversible.
                                drop::header_target(header, hover)
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        on_menu_press(&menu_host, MenuStyle::Section, move || {
                                            own_menu.after(bookmarks_menu(any_hidden))
                                        }),
                                    )
                                    .into_any_element()
                            } else if title == "Recent" {
                                // "Recent items to show" (`RecentCountMenu`).
                                header
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        on_menu_press(&menu_host, MenuStyle::Section, move || {
                                            recent_menu(recent_count)
                                        }),
                                    )
                                    .into_any_element()
                            } else {
                                header.into_any_element()
                            }
                        }))
                        .when(expanded, |d| {
                            let last = section.rows.len().saturating_sub(1);
                            d.child(
                                // `.section-content { gap: 1px }` under
                                // `min-height` rows. An authored gap snaps
                                // to the device grid (1.5px to 1 on a 1x
                                // display: 52.0 a row at 150%, not 52.5);
                                // the list's one length, shared out by
                                // flex, steps as WebKit does (PX-H11).
                                div()
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .when(!narrow, |d| {
                                        let rows = section.rows.len() as f32;
                                        let height = rows * (style.item_min_height + 1.) - 1.;
                                        d.min_h(px(tk.scale * height.max(0.))).pl(tk.px(4.))
                                    })
                                    .children(section.rows.into_iter().enumerate().map(
                                        |(i, row)| {
                                            let row = render_row(
                                                title,
                                                i,
                                                row,
                                                marked == Some((si, i)),
                                                look,
                                                tk,
                                                style,
                                                mono.clone(),
                                                hover,
                                                pressed,
                                                &menu_host,
                                                &seen,
                                                over,
                                                ws,
                                                window,
                                                cx,
                                            );
                                            match tk.bevel.as_ref().filter(|_| !narrow) {
                                                Some(b) => bevel::branch(row, i == last, b, tk)
                                                    .into_any_element(),
                                                None => row,
                                            }
                                        },
                                    )),
                            )
                        })
                        .when(bookmarks, |d| {
                            let d = d
                                .on_prepaint(seen.record(None))
                                .on_drag_move::<BookmarkDrag>(cx.listener(
                                    |ws, e: &DragMoveEvent<BookmarkDrag>, window, cx| {
                                        let at = e.event.position;
                                        let cursor = if ws.opens_new_pane(at, window, cx) {
                                            CursorStyle::Arrow
                                        } else {
                                            let row = e.drag(cx).row;
                                            drop::drag_cursor(row, e.bounds.contains(&at))
                                        };
                                        if cx.active_drag_cursor_style() != Some(cursor) {
                                            cx.set_active_drag_cursor_style(cursor, window);
                                        }
                                    },
                                ));
                            drop::drop_target(d, None, cx)
                        }),
                )
                .when(si + 1 == count, |d| d.pb(tk.px(4.)))
        }));
    let body = crate::ui::scrollbar::with_vertical(list, "sidebar-vbar", &scroll, tk);
    // `.sidebar-container`: the sidebar at its width, its edge hairline and
    // the resize handle (`Sidebar.svelte`, `ResizeHandle.svelte`).
    // The menu host sits under the action listener, as its menus dispatch
    // the rows' actions.
    let body = div()
        .size_full()
        .on_mouse_down(
            MouseButton::Right,
            on_menu_press(&menu_host, MenuStyle::Context, move || own_menu.entries()),
        )
        .overflow_hidden()
        .child(body);
    let card = card.zip(carded).and_then(|(card, rows)| {
        let place = ws.card_place(&card, window)?;
        let look = RowLook {
            mode: SidebarMode::Full,
            ..look
        };
        let nowhere = drop::Seen::default();
        let row = |(i, row): (usize, Row)| {
            render_row(
                "Card",
                i,
                row,
                false,
                look,
                tk,
                style,
                mono.clone(),
                hover,
                pressed,
                &menu_host,
                &nowhere,
                drop::Over::default(),
                ws,
                window,
                cx,
            )
        };
        let mut rows: Vec<AnyElement> = rows.into_iter().enumerate().map(row).collect();
        let title = match &card {
            Card::Recent => "Recent".to_string(),
            Card::Folder(name) => name.clone(),
            Card::Naming(_) => "Bookmark Folder".into(),
        };
        if let (Card::Naming(_), Some(rename)) = (&card, &ws.sidebar_rename) {
            let icon = crate::ui::icons::named_image("bookmark-group", tk.t.folder, 16., tk);
            let field = folders::rename_row(icon, &rename.input, 8., style, tk, cx);
            rows.push(field);
        }
        Some(rail::card(
            ws, title, rows, place, &menu_host, tk, window, cx,
        ))
    });
    // The card stands before the menu, whose menus open over it.
    let body = div()
        .size_full()
        .child(body)
        .children(card)
        .child(menu_host);
    let container = div()
        .id("sidebar-container")
        .test_support()
        .relative()
        .flex_none()
        .h_full();
    let container = crate::ui::layout::panel(container, &lt.sidebar, lt.app.color, tk)
        .child(body)
        // The rule beside the file pane (`.sidebar`'s box shadow): Default's
        // lies inside the edge, as the sidebar and the pane are one surface
        // (the theme's ink at 18%, #1879); an outer one lies past it.
        .children(lt.sidebar_rule.map(|rule| {
            div()
                .id("sidebar-edge")
                .test_support()
                .absolute()
                .top_0()
                .bottom_0()
                .map(|d| {
                    if rule.inset {
                        d.right_0()
                    } else {
                        d.right(-px(1.))
                    }
                })
                .w(px(1.))
                // Its own colour, composited by the paint over what it lies
                // on (the sidebar's fill inside the edge, the window body
                // past it): over a wallpaper that is not the body's colour
                // alone (AUD-1b (12)).
                .bg(crate::ui::theme::hsla(rule.color))
        }))
        .children((ws.sidebar_resize).drag_outline(mode, tk.radius(style.item_radius), tk, cx))
        .children((ws.sidebar_resize).handle(mode, ws.picking().is_none(), tk, window, cx));
    // Its width glides between the styles, and follows a drag at once.
    let (stand, scaled) = (mode.stand(), *tk);
    let container = container.with_spring(
        "sidebar-style-width",
        crate::ui::motion::fast_spring(stand),
        move |el, stand| {
            let full = if mode == SidebarMode::Full {
                width
            } else {
                full_width
            };
            el.w(scaled.px(SidebarMode::width_between(stand, full)))
        },
    );
    match &lt.frame {
        Some(frame) => {
            let text = FrameText {
                title: if narrow { "".into() } else { "Places".into() },
                icon: Some(Picture::Drive),
                ..Default::default()
            };
            crate::ui::layout::framed(container, frame, text, tk, cx)
                .flex_none()
                .into_any_element()
        }
        None => container.into_any_element(),
    }
}

/// How the rows of a sidebar are drawn: in which style, how high a narrow
/// one's icon is, and what their menus need.
#[derive(Debug, Clone, Copy)]
pub(super) struct RowLook {
    mode: SidebarMode,
    height: f32,
    recent_count: usize,
    menu: SidebarMenu,
}

/// The sidebar's edge rule: `default.css`'s inset hairline (the ink at 18%
/// over the shared surface).
pub fn sidebar_edge(t: &crate::domain::theme::ThemeTokens) -> Rgba {
    t.text_primary
        .mix_transparent(18.0)
        .over(t.card.over(t.background))
}

/// What pressing `row` does: mounts its drive, folds its bookmark folder or
/// goes to its folder.
pub(super) fn press_row(row: &Row) -> keyed::Press {
    let (path, mount) = (row.path.clone(), row.mount.clone());
    let folder = row.fold.map(|_| row.label.clone());
    std::rc::Rc::new(move |window, cx| match (&mount, &folder) {
        (Some(device), _) => {
            window.dispatch_action(Box::new(SidebarAction::MountDrive(device.clone())), cx)
        }
        (None, Some(name)) => {
            handle(&SidebarAction::FoldBookmarkFolder(name.clone()), cx);
            window.refresh();
        }
        (None, None) => window.dispatch_action(Box::new(NavigateTo(path.clone())), cx),
    })
}

/// `row`'s icon in `color`, `size` across. A bookmarked or recent special
/// folder takes the icon pack's own (`NamedFolderIcon.svelte`, #1499).
pub(super) fn row_picture(row: &Row, color: Rgba, size: f32, tk: &Tokens, cx: &App) -> AnyElement {
    let special = matches!(row.drag, RowDrag::Bookmark | RowDrag::Recent)
        && crate::domain::special_folders::special_folder_kind(&row.label).is_some();
    match special {
        true => crate::ui::icons::entry_icon(tk, &row.label, true, false, false, size, cx),
        false => crate::ui::icons::named_image(row.glyph, color, size, tk),
    }
}

/// `.nav-item`: 34px, 7px/12px padding, 10px gap, 8px radius, 13px text
/// (overridden by `LayoutTokens::sidebar_style` for Compact / Terminal / Soft Cards).
#[allow(clippy::too_many_arguments)]
fn render_row(
    section: &'static str,
    i: usize,
    row: Row,
    current: bool,
    look: RowLook,
    tk: &Tokens,
    style: &crate::domain::layout::SidebarStyle,
    mono: Option<SharedString>,
    hover: Hsla,
    pressed: Hsla,
    menu_host: &Entity<MenuHost>,
    seen: &drop::Seen,
    over: drop::Over,
    ws: &WorkspaceView,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    // The current folder's row is a solid bar where the layout marks it.
    let bar = style.current.filter(|_| current);
    // A tree marks the name alone.
    let named = bar.filter(|_| tk.bevel.is_some());
    let inked = bar
        .filter(|_| named.is_none())
        .map(|(_, ink)| tk.on_accent(ink));
    let tk = inked.as_ref().unwrap_or(tk);
    let target_path = row.path.clone();
    let mount = row.mount.clone();
    let mounting = mount
        .as_ref()
        .is_some_and(|device| AppState::get(cx).mounting.contains(device));
    // One ink for every icon where the layout tints them.
    let color = tk.t.icons.file_tint.filter(|_| style.current.is_some());
    let color = color.or(row.color).unwrap_or(tk.t.folder);
    let id = SharedString::from(format!("side-{section}-{i}"));
    let row_group = SharedString::from(format!("side-row-{section}-{i}"));
    let narrow = look.mode != SidebarMode::Full;
    let card = narrow.then(|| rail::card_of(section, &row)).flatten();
    let tip: SharedString = match &row.mount {
        Some(_) => format!("{} is not mounted. Click to mount it.", row.label).into(),
        None if row.path.is_empty() => row.label.clone().into(),
        None => wire::display(&row.path).into(),
    };
    let icon_el: AnyElement = if style.square_markers && look.mode != SidebarMode::Icons {
        div()
            .id(SharedString::from(format!("side-marker-{section}-{i}")))
            .test_support()
            .flex_none()
            .size(tk.px(8.))
            .bg(crate::ui::theme::hsla(color))
            .into_any_element()
    } else {
        row_picture(&row, color, 16., tk, cx)
    };
    let rename = ws.sidebar_rename.as_ref().filter(|_| !narrow);
    if let Some(input) = rename.and_then(|r| r.field(&row)) {
        return folders::rename_row(icon_el, &input, indent(row.depth, style), style, tk, cx);
    }
    let radius = style.item_radius;
    let folder = row.fold.map(|open| (row.label.clone(), open));
    let carries = match row.drag {
        RowDrag::Folder => row.label.clone(),
        _ => row.path.clone(),
    };
    let dragged = (row.drag, carries, row.label.clone());
    let opens = card.clone().map(|card| (cx.weak_entity(), card));
    let press: keyed::Press = match opens {
        Some((ws, card)) => std::rc::Rc::new(move |window, cx| {
            let card = card.clone();
            ws.update(cx, |ws, cx| ws.toggle_card(card, window, cx))
                .ok();
        }),
        None => press_row(&row),
    };
    let row_el = div()
        .id(id.clone())
        .test_support()
        .relative()
        .group(row_group.clone())
        .rounded(tk.radius(style.item_radius))
        .when(row.button, |d| {
            d.letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        })
        .when_some(mono, |d, f| d.font_family(f))
        .text_color(tk.c(|t| t.text_primary))
        .cursor_pointer()
        .map(|d| match bar {
            Some(_) if named.is_some() && !narrow => d.aria_selected(true),
            Some((fill, _)) => d.bg(crate::ui::theme::hsla(fill)).aria_selected(true),
            None => d.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)),
        });
    let row_el = if narrow {
        let open = card.as_ref().map(|c| ws.sidebar_card.is_open(c));
        let note = match &row.mount {
            Some(_) => Some("Not mounted. Click to mount.".into()),
            None => (!row.path.is_empty()).then(|| wire::display(&row.path).into()),
        };
        rail::narrow_row(row_el, icon_el, &row, color, look, &id, tk)
            .aria_label(row.label.clone())
            // Its open card has its name.
            .when(open != Some(true), |d| {
                d.name_tooltip(row.label.clone(), note)
            })
            .when_some(open, |d, open| {
                d.aria_expanded(open).when(open, |d| d.bg(hover))
            })
    } else {
        row_el
            .gtk_tooltip(tip)
            .flex()
            .items_center()
            .gap(tk.px(if tk.bevel.is_some() { 4. } else { 10. }))
            .min_h(px(style.item_min_height * tk.scale))
            .px(tk.px(style.item_pad_x))
            .when(row.depth > 0, |d| d.pl(tk.px(indent(row.depth, style))))
            .py(tk.px(style.item_pad_y))
            .text_size(tk.text_px(style.item_font_size))
            .line_height(relative(1.5))
            .child(icon_el)
            .child(
                div().flex_1().min_w_0().flex().child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(tk.bevel.is_some(), |d| d.px(tk.px(4.)))
                        .when_some(named, |d, (fill, ink)| {
                            d.bg(crate::ui::theme::hsla(fill))
                                .text_color(crate::ui::theme::hsla(ink))
                        })
                        .child(row.label.clone().test_text(row.label.clone())),
                ),
            )
            .when_some(row.fold, |d, open| {
                let id = SharedString::from(format!("side-fold-{section}-{i}"));
                let ink = tk.c(|t| t.text_tertiary);
                let chevron = crate::ui::motion::chevron(id, open, tk.px(12.), 1.25, ink);
                d.aria_expanded(open)
                    .child(div().flex_none().child(chevron))
            })
            .children(if mounting {
                // `DriveDetail.svelte`: a spinner and "Mounting…" replace the note.
                Some(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(tk.px(4.))
                        .text_size(tk.text_px(11.))
                        .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(crate::ui::spinner::spinner(
                            SharedString::from(format!("side-mount-spinner-{section}-{i}")),
                            crate::ui::spinner::Size::Mount,
                            tk,
                        ))
                        .child("Mounting\u{2026}".test_text("Mounting\u{2026}")),
                )
            } else if row.mount.is_some() {
                // An icon, since the words left no room for the name (#2379).
                let icon = glyph("not-mounted", tk.t.text_tertiary);
                Some(
                    div().flex_none().child(
                        div()
                            .id(SharedString::from(format!("side-unmounted-{section}-{i}")))
                            .test_support()
                            .child(artwork_image(icon, f32::from(tk.px(14.)))),
                    ),
                )
            } else {
                row.detail.map(|detail| {
                    div()
                        .flex_none()
                        .text_size(tk.text_px(11.))
                        // `.drive-detail { letter-spacing: var(--letter-spacing-wide) }`.
                        .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(detail.clone().test_text(detail))
                })
            })
    };
    // `role="button" tabindex="0"`, pressed by its `onkeydown`.
    let stop = keyed::Stop {
        id,
        radius: tk.px(radius),
        keys: keyed::Keys::KeyDown,
        click: true,
    };
    let row_el = keyed::control(row_el, stop, press, tk, window, cx);
    let row_el = drag_row(row_el, i, dragged, radius, hover, seen, over, tk, cx);
    let row_el = match card {
        Some(card) => rail::card_icon(row_el, card, &ws.sidebar_card, cx),
        None => row_el,
    };
    let own = look.menu;
    if section == "Recent" && narrow {
        let count = look.recent_count;
        let press = on_menu_press(menu_host, MenuStyle::Section, move || {
            own.after(recent_menu(count))
        });
        return row_el
            .on_mouse_down(MouseButton::Right, press)
            .into_any_element();
    }
    if let Some((name, _)) = folder {
        return row_el
            .on_mouse_down(
                MouseButton::Right,
                on_menu_press(menu_host, MenuStyle::Context, move || {
                    folders::folder_menu(&name, own)
                }),
            )
            .into_any_element();
    }
    let ends_with_own = narrow || section == "Bookmarks";
    match row.removable {
        Some(action) => row_el
            .when(!narrow, |d| {
                d.child(remove_button(&row_group, action.clone(), tk, cx))
            })
            .on_mouse_down(
                MouseButton::Right,
                on_menu_press(menu_host, MenuStyle::Context, move || {
                    let entries = row_menu(action.clone());
                    match ends_with_own {
                        true => own.after(entries),
                        false => entries,
                    }
                }),
            )
            .into_any_element(),
        // The Recycle Bin row's menu offers to empty it (#2234).
        None if crate::model::trash::is_location(&target_path) => row_el
            .on_mouse_down(
                MouseButton::Right,
                on_menu_press(menu_host, MenuStyle::Context, move || {
                    let entries = row_menu(SidebarAction::EmptyTrash);
                    match narrow {
                        true => own.after(entries),
                        false => entries,
                    }
                }),
            )
            .into_any_element(),
        None => row_el.into_any_element(),
    }
}

/// How far in a row stands that is in `depth` bookmark folders. The deepest
/// stand together: a narrow sidebar still has room for their names.
fn indent(depth: usize, style: &crate::domain::layout::SidebarStyle) -> f32 {
    style.item_pad_x + 14. * depth.min(5) as f32
}

/// `.remove-bookmark`: an 18px cross over the row's right edge, drawn
/// only while the row is hovered (it overlays, so the name never reflows).
/// Its click runs the row menu's removal and nothing else.
fn remove_button(
    row_group: &SharedString,
    action: SidebarAction,
    tk: &Tokens,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let group = SharedString::from(format!("{row_group}-x"));
    let title = match &action {
        SidebarAction::DismissRecent(_) => "Remove from Recent",
        SidebarAction::RemoveBookmark(_) => "Unpin from Bookmarks",
        _ => "Remove from Bookmarks",
    };
    let hover = tk.c(|t| t.hover);
    div()
        .id(group.clone())
        .test_support()
        .absolute()
        .top_0()
        .bottom_0()
        .right(tk.px(8.))
        .flex()
        .items_center()
        .child(
            div()
                .id(SharedString::from(format!("{group}-btn")))
                .gtk_tooltip(title)
                .test_support()
                .size(tk.px(18.))
                .relative()
                .group(group.clone())
                .flex()
                .items_center()
                .justify_center()
                .rounded(tk.radius(4.))
                .bg(tk.c(|t| t.card_secondary))
                .hover(move |s| s.bg(hover))
                .cursor_pointer()
                .invisible()
                .group_hover(row_group.clone(), |s| s.visible())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    handle(&action, cx);
                    cx.notify();
                }))
                .children(crate::ui::icons::hover_swap(
                    group,
                    glyph("remove-x", tk.t.text_tertiary),
                    glyph("remove-x", tk.t.critical),
                    f32::from(tk.px(12.)),
                )),
        )
        .into_any_element()
}

/// The Bookmarks `.drop-hint`: overlaid on the header's right edge, so
/// showing it moves nothing under the pointer (#2019); the header's
/// uppercase and tracking carry over.
fn drop_hint(hint: &str, tk: &Tokens) -> Div {
    let text = hint.to_uppercase();
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(tk.px(8.))
        .flex()
        .items_center()
        .child(
            div()
                .id("bookmarks-drop-hint")
                .test_support()
                .whitespace_nowrap()
                .text_size(tk.text_px(11.))
                .line_height(relative(1.4))
                .font_weight(FontWeight::MEDIUM)
                .text_color(crate::ui::theme::hsla(tk.t.status_text.accent))
                .bg(tk.c(|t| t.accent.mix_transparent(15.0)))
                .px(tk.px(6.))
                .py(tk.px(2.))
                .rounded(tk.radius(4.))
                .child(text.clone().test_text(text)),
        )
}

/// A row's part in drags: drop-target rows take drops and show the
/// `.drop-target` ring under one; a user bookmark drags to reorder (dimmed
/// while it does, the row it would land on drawing the insertion line), a
/// Recent folder drags to be pinned and any other row only to a pane, all
/// carrying the entry ghost.
#[allow(clippy::too_many_arguments)]
fn drag_row<E>(
    el: E,
    i: usize,
    (kind, path, label): (RowDrag, String, String),
    radius: f32,
    hover: Hsla,
    seen: &drop::Seen,
    over: drop::Over,
    tk: &Tokens,
    cx: &mut Context<WorkspaceView>,
) -> E
where
    E: StatefulInteractiveElement + Styled + ParentElement + gpui_kit::prelude::FluentBuilder,
{
    let accent = tk.c(|t| t.accent);
    let mut el = el;
    let spread = tk.px(2.);
    let ring = move |s: StyleRefinement| {
        s.bg(hover).shadow(vec![BoxShadow {
            color: accent,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: spread,
            inset: true,
        }])
    };
    if kind == RowDrag::Folder {
        el = drop::folder_target(el, label.clone(), ring);
    }
    if kind.is_target() {
        el = drop::ringed(el.on_prepaint(seen.record(Some(i))), &path, ring);
        el = drop::drop_target(el, Some((kind, path.clone())), cx);
    }
    if kind == RowDrag::None {
        return el;
    }
    let (dragging, lands_here) = if kind == RowDrag::Bookmark {
        over.reorder(i, &path, cx)
    } else {
        (false, false)
    };
    let drag = BookmarkDrag {
        path,
        row: kind,
        source: cx.weak_entity(),
    };
    el.when(dragging, |d| d.opacity(0.5))
        // `.user-bookmark.drop-target`: `box-shadow: 0 -2px 0 0 accent`,
        // the 2px band above the rounded row, clipped out of a rounded box.
        .when(lands_here, |d| {
            d.bg(hover).child(
                div()
                    .absolute()
                    .top(-tk.px(2.))
                    .left_0()
                    .right_0()
                    .h(tk.px(2.))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("bookmark-insert-line")
                            .test_support()
                            .h(tk.px(2. * radius + 4.))
                            .rounded(tk.radius(radius))
                            .bg(accent),
                    ),
            )
        })
        .on_drag(drag, move |_, pointer, _, cx| {
            cx.new(|_| crate::ui::pane::drag_ghost::DragGhost::folder(&label, pointer))
        })
}

#[cfg(test)]
mod tests {
    use super::{bookmarks_menu, recent_menu, row_menu};
    use super::{sections, AppState, Drive, DriveKind, SidebarAction};
    use crate::domain::menu::MenuEntry;
    use crate::domain::theme::Rgba;
    use crate::ui::menus::{Dispatch, MenuCommand};

    /// What a menu lists: labels, with each item's check and disabled state.
    fn listed(entries: Vec<MenuEntry<MenuCommand>>) -> Vec<(String, Option<bool>, bool)> {
        entries
            .into_iter()
            .map(|e| match e {
                MenuEntry::Item(i) | MenuEntry::Tile(i) => (i.label, i.checked, i.disabled),
                MenuEntry::Label(l) => (format!("label:{l}"), None, false),
                MenuEntry::Separator => ("---".into(), None, false),
            })
            .collect()
    }

    fn commands(entries: Vec<MenuEntry<MenuCommand>>) -> Vec<MenuCommand> {
        entries
            .into_iter()
            .filter_map(|e| match e {
                MenuEntry::Item(i) => Some(i.command),
                _ => None,
            })
            .collect()
    }

    /// `SidebarSectionMenu.svelte`'s two menus: Restore default folders,
    /// disabled while nothing is hidden; the Recent count, its label first
    /// and the current count checked; each item dispatching its action.
    #[test]
    fn the_section_menus_list_their_webview_items() {
        assert_eq!(
            listed(bookmarks_menu(false)),
            [("Restore default folders".into(), None, true)]
        );
        assert_eq!(
            listed(bookmarks_menu(true)),
            [("Restore default folders".into(), None, false)]
        );
        assert_eq!(
            commands(bookmarks_menu(true)),
            [MenuCommand::Dispatch(Dispatch::new(
                SidebarAction::RestoreSystemFolders
            ))]
        );
        let recent = listed(recent_menu(10));
        assert_eq!(recent[0].0, "label:Show recent items");
        let checked: Vec<_> = recent.iter().filter(|r| r.1 == Some(true)).collect();
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].0, "10");
        assert!(recent[1..].iter().all(|r| r.1.is_some()), "{recent:?}");
        assert!(
            commands(recent_menu(10)).contains(&MenuCommand::Dispatch(Dispatch::new(
                SidebarAction::SetRecentCount(10)
            )))
        );
    }

    #[test]
    fn a_rows_menu_offers_its_one_action() {
        let remove = SidebarAction::RemoveBookmark("/home/u/p".into());
        assert_eq!(
            listed(row_menu(remove.clone())),
            [("Remove Bookmark".into(), None, false)]
        );
        assert_eq!(
            commands(row_menu(remove.clone())),
            [MenuCommand::Dispatch(Dispatch::new(remove))]
        );
        assert_eq!(
            listed(row_menu(SidebarAction::DismissRecent("/x".into())))[0].0,
            "Remove from Recent"
        );
        assert_ne!(
            commands(row_menu(SidebarAction::DismissRecent("/x".into()))),
            commands(row_menu(SidebarAction::DismissRecent("/y".into()))),
            "the command carries its row"
        );
    }

    use crate::model::store::Store;

    fn state(home: &str) -> AppState {
        let mut s = AppState::new(None);
        s.home = home.into();
        s.store = Store::default();
        s
    }

    /// The parity report: the WebView's sidebar lists the machine's mounted
    /// Google Drive under Cloud & Remote (#2056 reverted the Linux omission
    /// of #731); GPUI left it out off Windows.
    #[test]
    fn cloud_and_remote_lists_google_drive_on_every_platform_with_its_mark() {
        use explorer_platform::files::drives::CloudProvider;
        let mut st = state("/home/me");
        st.drives = vec![
            Drive {
                name: "Google Drive".into(),
                path: Some("/run/user/1000/gvfs/google-drive:host=gdrive".into()),
                device_id: None,
                kind: DriveKind::Cloud,
                detail: Some("gdrive".into()),
                provider: Some(CloudProvider::GoogleDrive),
            },
            Drive {
                name: "remote".into(),
                path: Some("/home/me/remote".into()),
                device_id: None,
                kind: DriveKind::Cloud,
                detail: None,
                provider: None,
            },
        ];
        let secs = sections(&st, 0);
        let cloud = secs
            .iter()
            .find(|s| s.title == "Cloud & Remote")
            .expect("the section");
        let rows: Vec<(&str, &str, Option<&str>)> = cloud
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.glyph, r.detail.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Google Drive", "google-drive", Some("gdrive")),
                ("remote", "cloud", None)
            ]
        );
        assert!(crate::ui::icons::glyph_svg("google-drive").is_some());
        assert!(crate::ui::icons::glyph_svg("tux").is_some());
    }

    /// #2286: `getBookmarkIconColor` and `isCodeFolder`, by the folder's
    /// name in any case.
    #[test]
    fn code_and_work_bookmarks_have_their_own_icon_and_colour() {
        let mut st = state("/home/me");
        for name in ["Repos", "work", "workshop"] {
            st.store.add_bookmark(&format!("/data/{name}"));
        }
        let icon = |label: &str| {
            let secs = sections(&st, 0);
            let row = secs[0].rows.iter().find(|r| r.label == label).unwrap();
            assert!(crate::ui::icons::glyph_svg(row.glyph).is_some());
            (row.glyph, row.color)
        };
        assert_eq!(icon("Repos"), ("bookmark-code", Rgba::parse("#f97316")));
        assert_eq!(icon("work"), ("bookmark-folder", Rgba::parse("#0ea5e9")));
        assert_eq!(icon("workshop"), ("bookmark-folder", None));
    }

    #[test]
    fn every_glyph_is_centred_in_its_slot_and_fills_it_alike() {
        for name in [
            "download",
            "document",
            "picture",
            "video",
            "music",
            "recycle-bin",
            "bookmark-folder",
            "drive",
            "cloud",
            "recent",
        ] {
            let svg = crate::ui::icons::glyph_svg(name).expect(name);
            let svg = svg.replace("currentColor", "#000000");
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect(name);
            assert_eq!(tree.size().width(), 16., "{name}'s grid");
            let ink = tree.root().abs_stroke_bounding_box();
            let centre = (ink.x() + ink.width() / 2., ink.y() + ink.height() / 2.);
            assert!(
                (centre.0 - 8.).abs() <= 0.5 && (centre.1 - 8.).abs() <= 0.5,
                "{name} is centred on {centre:?}"
            );
            let side = ink.width().max(ink.height());
            assert!((12. ..=14.).contains(&side), "{name} is {side} across");
        }
    }

    #[test]
    fn bookmarks_section_lists_system_folders_then_user_bookmarks_without_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = crate::domain::wire::to_wire(dir.path());
        std::fs::create_dir(dir.path().join("Downloads")).unwrap();
        let mut st = state(&home);
        st.store.add_bookmark("/srv/data");
        let secs = sections(&st, 0);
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

    fn drive(name: &str, path: Option<&str>, kind: DriveKind) -> Drive {
        Drive {
            name: name.into(),
            path: path.map(Into::into),
            device_id: path.is_none().then(|| format!("/org/udisks/{name}")),
            kind,
            detail: None,
            provider: None,
        }
    }

    #[test]
    fn drives_and_recent_sections_appear_only_when_non_empty() {
        let st = state("/nonexistent-home");
        let titles: Vec<_> = sections(&st, 0).iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Bookmarks"]);
        let mut st = state("/nonexistent-home");
        st.store.record_access("/nonexistent-home/proj", 1_000);
        st.drives = vec![drive("USB", Some("/run/media/u/USB"), DriveKind::Removable)];
        let titles: Vec<_> = sections(&st, 2_000).iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Bookmarks", "Removable Drives", "Recent"]);
    }

    /// `7f11b38d6` (#616): the Recycle Bin is a Bookmarks row, opening the
    /// in-app location, unless the setting hides it.
    #[test]
    fn the_recycle_bin_row_follows_its_setting() {
        let bin = |st: &AppState| {
            sections(st, 0)[0]
                .rows
                .iter()
                .filter(|r| r.label == "Recycle Bin")
                .map(|r| r.path.clone())
                .collect::<Vec<_>>()
        };
        let mut st = state("/nonexistent-home");
        assert_eq!(bin(&st), [crate::model::trash::LOCATION]);
        st.settings.show_recycle_bin = false;
        assert!(bin(&st).is_empty());
    }

    /// The sidebar shows the platform's drive list as the WebView groups
    /// it: removable and unknown volumes (mounted or not), then cloud
    /// mounts; fixed and network drives stay out (L:546, A:071).
    #[test]
    fn drive_rows_follow_the_platform_list_and_offer_to_mount_unmounted_volumes() {
        let mut st = state("/nonexistent-home");
        st.drives = vec![
            drive("Root", Some("/"), DriveKind::Fixed),
            drive("Backup", Some("/mnt/backup"), DriveKind::Removable),
            drive("Stick", None, DriveKind::Removable),
            drive("NAS", Some("/net/nas"), DriveKind::Network),
            drive("Remote", Some("/mnt/rclone"), DriveKind::Cloud),
        ];
        let secs = sections(&st, 0);
        let removable = &secs[1];
        assert_eq!(removable.title, "Removable Drives");
        let labels: Vec<_> = removable.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Backup", "Stick"]);
        assert_eq!(removable.rows[0].path, "/mnt/backup");
        assert_eq!(removable.rows[0].mount, None);
        assert_eq!(
            removable.rows[1].mount.as_deref(),
            Some("/org/udisks/Stick")
        );
        assert_eq!(secs[2].title, "Cloud & Remote");
        assert_eq!(secs[2].rows[0].path, "/mnt/rclone");
    }
}
