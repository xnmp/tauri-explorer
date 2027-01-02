//! One explorer pane: loads and watches its directory off the UI thread and
//! renders the Details, List and Tiles views over [`PaneState`].

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use crate::domain::contributions::{Cells, Kind};
use crate::domain::word_boundary::WordEdit;
use crate::ui::tooltip::TooltipExt as _;
use edit_field::{EditField, FieldLook};
use explorer_core::{CoreError, OsVfs, ScanOptions, SortDirection, SortField, Vfs};
use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::input::{self, InputEvent};
use gpui_kit::component::menu::ShowContextMenu;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::bookmark_drop::Source;
use crate::domain::clipboard::{self, Op as ClipOp, PasteSource};
use crate::domain::commands::{CommandId, Origin};
use crate::domain::details_columns::{width_from_key, COLUMN_MAX_WIDTH, PLUGIN_COLUMN_MIN};
pub use crate::domain::details_columns::{Column, COLUMN_COUNT};
use crate::domain::focus_ring::RowFocusRing;
use crate::domain::folder_peek::{self, PeekCapability, PeekRow};
use crate::domain::format::{compact_relative_time, format_size};
use crate::domain::git::Presentation;
use crate::domain::meta_sort::{MetaField, SortValue};
use crate::domain::miller_tree::Move;
use crate::domain::naming::{self, RenameCheck};
use crate::domain::navigation::{self, NavKey, NavLayout, NavModifiers, NavOutcome, ViewMode};
use crate::domain::refresh::Cadence;
use crate::domain::selection::ClickModifiers;
use crate::domain::sort_prefs::SortKey;
use crate::domain::wire::{self, native};
use crate::domain::{auto_enter, diagnostics, file_types, image_resolution, paths};
use crate::model::mutations::{self, TransferOutcome};
use crate::model::pane::{
    vanished_fallback, EntryVisibility, InlineEdit, ListingView, LoadError, LoadRequest, PaneState,
};
use crate::model::trash::{self, TrashEntry};
use crate::model::workspace::PaneId;
use crate::ui::actions::{Run, FILE_LIST};
use crate::ui::app_state::AppState;
use crate::ui::icons::entry_icon;
use crate::ui::menus::{
    self, CompressSelection, CopyPath, CreateSymlink, ExtractArchive, FileMenu, HideSelection,
    MenuModel, OpenInTerminal, SetWallpaper, ToggleBookmark, ToggleColumn,
};
use crate::ui::scm::ScmPanel;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::watch_slot::{Landing, WatchSlot};
use gpui_kit::base::TestTextExt as _;
use inline_panel::{Panel, ScmResize};
use spring::Zone;

mod bin;
mod clipboard_card;
mod columns;
mod distinct_text;
pub mod drag_ghost;
mod edit_field;
mod file_view;
mod folder_tile;
mod git;
mod inline_panel;
mod list;
mod luggage;
mod marquee;
mod miller;
mod miller_entry;
mod miller_tree;
mod open;
mod peek;
mod photos;
mod plugin_sort;
mod spring;
mod thumbnail;
mod tile_anchor;
mod tiles;
mod virtual_folder;
pub(crate) use luggage::Luggage;

pub use bin::BinAction;
pub(crate) use bin::TrashDrag;
pub(crate) use clipboard_card::CLIPBOARD_ROOM;
pub(crate) use marquee::rect;

pub const LIST_COLUMN: f32 = 260.0;
pub const LIST_GAP: f32 = 16.0;

/// Why a listing loads: it decides the vanished-folder fallback and whether
/// the load covers pending watcher events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadOrigin {
    /// A new location the user chose; a missing one shows its error.
    Navigate,
    /// Back or Forward.
    History,
    /// F5, or a refresh after this shell changed the folder.
    Reload,
    /// The watcher cadence's rescan.
    Watcher,
}

/// What a load says once it lands.
enum OnLanding {
    /// An auto-enter descent's toast.
    Entered(String),
    /// F5: whether anything changed (`pane-refresh.ts`).
    Refreshed,
    /// "Show image" (`job-reveal.ts`): says so when the file is gone.
    Revealed(String),
}

/// F5's toast duration (`pane-refresh.ts`).
const REFRESHED_TOAST: Duration = Duration::from_millis(1500);
/// `routeJobReveal`'s notice for an output that is not there.
pub const REVEAL_MISSING: &str = "The image was moved or deleted";

impl LoadOrigin {
    fn reason(self) -> &'static str {
        match self {
            LoadOrigin::Navigate => "navigate",
            LoadOrigin::History => "history",
            LoadOrigin::Reload => "refresh",
            LoadOrigin::Watcher => "watcher",
        }
    }
}

use explorer_platform::load_diagnostics::LoadWatch;

type ListedExtensions = (
    std::sync::Arc<explorer_core::dir_arena::DirArena>,
    Rc<std::collections::HashSet<String>>,
);

/// A plugin's Details column, as the registry offers it.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginColumn {
    /// The column's id: its settings, width and cell key.
    pub key: String,
    pub label: String,
    pub width: f32,
    pub cells: Cells,
}

/// Details grid inset: `.column-headers` and `.file-item` pad 16px each
/// side, and rows add their 3px selection border on the left.
pub const DETAILS_INSET: f32 = 16.0;
/// `.file-item { padding: 4px 16px 4px 18px; border: 1px solid transparent }`
/// (#2261): keeps row content at the same x as the old 3px bar + 16px inset.
pub const DETAILS_INSET_LEFT: f32 = 18.0;
pub const ROW_BORDER: f32 = 1.0;

/// The navigation bar's buttons that take the keyboard: Back, Forward, Up
/// and Refresh (`NavigationBar.svelte`'s `.nav-btn`s).
pub const NAV_BUTTONS: usize = 4;

/// Tab or Shift+Tab with the list itself focused: the keyboard moves on
/// from where the page has the rows, after the Details separators.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct TabFromList {
    pub back: bool,
}

/// Binds Tab and Shift+Tab on the list. A separator or an editor in the
/// pane lets them through to the window's own Tab order.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", TabFromList { back: false }, Some(FILE_LIST)),
        KeyBinding::new("shift-tab", TabFromList { back: true }, Some(FILE_LIST)),
    ]);
}

/// Whether a focused pane's cursor row shows the keyboard focus ring
/// (`:focus-visible`, `row-focus-ring.ts`, #1729, #1351): the window-wide
/// [`RowFocusRing`] state, fed by the workspace's capture listeners (any
/// key, any pointer press), the panes (keyboard cursor moves, view
/// switches) and the workspace's focus hand-backs.
///
/// One state per window, keyed by its history client (the window id), as
/// each WebView window keeps its own `:focus-visible` modality: a key press
/// in one window never shows the ring in another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusRing(pub std::collections::HashMap<mutations::ClientId, RowFocusRing>);

impl Global for FocusRing {}

impl FocusRing {
    pub fn get(client: mutations::ClientId, cx: &App) -> RowFocusRing {
        cx.try_global::<FocusRing>()
            .and_then(|r| r.0.get(&client).copied())
            .unwrap_or_default()
    }

    pub fn shown(client: mutations::ClientId, cx: &App) -> bool {
        Self::get(client, cx).shown()
    }

    /// Whether `handle` matches `:focus-visible`: it holds focus and the
    /// window's last key press came after its last pointer press. The one
    /// rule for every keyboard ring outside the rows (navigation buttons,
    /// separators).
    pub fn focus_visible(handle: &FocusHandle, window: &Window, cx: &App) -> bool {
        let client = window.window_handle().window_id().as_u64();
        handle.is_focused(window) && Self::get(client, cx).keyboard_modality()
    }

    /// Applies `event` to `client`'s window; redraws only when what the
    /// ring shows changes.
    pub fn apply(
        client: mutations::ClientId,
        event: impl FnOnce(RowFocusRing) -> RowFocusRing,
        cx: &mut App,
    ) {
        let before = Self::get(client, cx);
        let after = event(before);
        if after != before {
            cx.default_global::<FocusRing>().0.insert(client, after);
            if after.shown() != before.shown()
                || after.keyboard_modality() != before.keyboard_modality()
            {
                cx.refresh_windows();
            }
        }
    }

    /// The window closed: its state goes.
    pub fn forget(client: mutations::ClientId, cx: &mut App) {
        if let Some(r) = cx.try_global::<FocusRing>() {
            if r.0.contains_key(&client) {
                cx.global_mut::<FocusRing>().0.remove(&client);
            }
        }
    }
}

/// Who took the current press (`PaneView::press_claimed`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Press {
    #[default]
    Free,
    /// A row, status row, card or panel.
    Claimed,
    /// A row's additive (Ctrl/Cmd) press: claimed, and it takes no focus.
    Additive,
}

#[derive(Debug, Clone)]
pub enum PaneEvent {
    /// The pane took focus (click, keyboard).
    Activated,
    /// A Ctrl/Cmd press toggled a row here without taking the focus: the
    /// active pane keeps it (trace-31), or takes it back if nothing held it.
    AdditivePress,
    /// Location changed; the workspace updates titles.
    Navigated(String),
    /// A folder (wire path, as listed) loaded into the pane: the workspace
    /// records it as a recent visit, as the WebView's `navigateTo` does once
    /// its navigation succeeds. A failed load records nothing.
    Visited(String),
    /// A user-visible outcome for the toast layer.
    Toast(ToastKind, String),
    /// What a plugin's file view asks of the host: its package, and effects.
    PluginEffects(
        String,
        Vec<explorer_platform::installed_plugins::ui_protocol::UiEffect>,
    ),
    /// The pane's choice of file view changed, which the session keeps.
    FileViewChosen,
    /// Inline rename refused: Tiles shows no names to edit (#2226). The
    /// workspace shows the notice with its "Show names" action.
    TileNamesHidden,
    /// Paste/move into the other pane (Ctrl+Shift+F5 / F6).
    TransferToOther(Vec<PathBuf>, mutations::TransferMode),
    /// The home screen has given way to a folder.
    LeftHome,
    /// History leads back to the home screen the pane started on.
    BackHome,
    /// The pane's commit graph has new palette targets (#1236).
    GraphTargetsChanged,
    /// Show a working-tree diff from the SCM panel in the preview.
    OpenDiff(crate::model::git::DiffTarget),
    /// The SCM panel's diff is gone (its file discarded): close it.
    CloseDiff,
    /// The SCM panel re-read repository `root`.
    ScmLoaded(String),
    /// Show the selected file in the large preview.
    Preview,
    /// A file picker's file was opened (double click, Enter, Quick Open):
    /// the picker answers or takes its name instead of launching it.
    Choose(String),
    /// In a file picker, the user selected this row (wire path, is folder)
    /// by click, arrow or type-ahead (`onUserSelect`).
    Selected(String, bool),
}

pub use crate::domain::toast::ToastKind;

/// Payload while dragging a Details column edge.
#[derive(Clone)]
pub struct ColumnResize(pub usize);

/// What a resize drags: nothing to draw.
pub(crate) struct EmptyDrag;
impl Render for EmptyDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// In-app drag of entries (moves into folders/panes; promoted to an OS file
/// drag when the pointer leaves the window). `client` is the history client
/// (window) it started in: a drop in another window is a cross-window drag,
/// undoable from both (`62370dd2b`). `source` is the gesture's pane and
/// listing, which must keep listing the dragged entries
/// (`use-pointer-drag.svelte.ts` `sourceGone`). `folder`: the pressed
/// entry, which the drag is judged by (`dragState.current.kind`), is a
/// folder.
#[derive(Clone, Debug)]
pub struct EntryDrag {
    /// Filled when the drag starts ([`Self::begin`]): every drawn row holds
    /// a payload, and gathering a large selection for each cost seconds a
    /// frame.
    paths: OnceCell<Vec<PathBuf>>,
    pub folder: bool,
    pub client: mutations::ClientId,
    pub source: DragSource,
}

/// Where an entry drag started: the pane and which of its listings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DragSource {
    pub pane: EntityId,
    /// A Miller column entry (`MillerColumns.svelte`'s `isListed`: any
    /// shown column), not a row of the pane's list.
    pub miller: bool,
}

impl EntryDrag {
    pub fn new(folder: bool, client: mutations::ClientId, source: DragSource) -> Self {
        Self {
            paths: OnceCell::new(),
            folder,
            client,
            source,
        }
    }

    /// The drag starts, carrying `paths`.
    pub(crate) fn begin(&self, paths: Vec<PathBuf>, cx: &mut App) {
        self.paths.get_or_init(|| paths);
        crate::ui::mutations::drag_started(self, cx);
    }

    /// What the drag carries; empty until it starts.
    pub fn paths(&self) -> &[PathBuf] {
        self.paths.get().map_or(&[], Vec::as_slice)
    }

    /// The folder it carries, if that is all: what a pane's edge opens in a
    /// new pane (`ui::workspace::pane_drop`).
    pub(crate) fn lone_folder(&self) -> Option<&Path> {
        match self.paths() {
            [folder] if self.folder => Some(folder),
            _ => None,
        }
    }

    /// What the drag carries, as a folder drop decides by it.
    pub(crate) fn kind(&self) -> Source {
        if self.folder {
            Source::Folders
        } else {
            Source::Files
        }
    }
}

/// Where a drop on a folder lands: the pane that runs the transfer (its
/// listing refreshes, its toast reports it) and the folder.
pub(crate) type FolderDest = (Entity<PaneView>, String);

/// Makes `el` take this app's entries, Recycle Bin entries and OS files
/// into the folder `dest` names for the drag's kind and paths at the drop
/// (`None`: nothing is transferred, and the drag ends). Entries move (copy
/// with the copy modifier) through [`PaneView::drop_entries`], bin entries
/// are restored, OS files copied ([`PaneView::drop_external`]).
pub(crate) fn folder_drop<E: InteractiveElement>(
    el: E,
    skip_resident: bool,
    dest: impl Fn(Source, &[PathBuf], &Window, &mut App) -> Option<FolderDest> + 'static,
) -> E {
    let dest = Rc::new(dest);
    let (bin, os) = (dest.clone(), dest.clone());
    el.on_drop(
        move |d: &EntryDrag, w, cx| match dest(d.kind(), d.paths(), w, cx) {
            Some((pane, to)) => pane.update(cx, |p, cx| {
                p.drop_entries(d, native(&to), drop_mode(w), skip_resident, w, cx)
            }),
            None => crate::ui::mutations::drag_ended(cx),
        },
    )
    .on_drop(move |d: &bin::TrashDrag, w, cx| {
        if let Some((pane, to)) = bin(Source::Trash, &[], w, cx) {
            pane.update(cx, |p, cx| p.restore_dropped(d, to, w, cx));
        }
    })
    .on_drop(move |p: &ExternalPaths, w, cx| {
        let paths = p.paths().to_vec();
        let kind = crate::ui::mutations::os_drag_kind(&paths, cx);
        match os(kind, &paths, w, cx) {
            Some((pane, to)) => pane.update(cx, |p, cx| p.drop_external(paths, native(&to), w, cx)),
            None => {
                crate::ui::mutations::claim_app_drag(&paths, cx);
            }
        }
    })
}

pub struct PaneView {
    pub id: PaneId,
    pub state: PaneState,
    /// The history client (window) this pane lives in; set by its
    /// workspace. Drags carry it so a drop elsewhere knows its origin.
    pub(crate) client: mutations::ClientId,
    focus: FocusHandle,
    rows_scroll: UniformListScrollHandle,
    /// The Details header's measured height: the rows' scrollbar starts
    /// below it.
    details_header_h: Rc<Cell<Pixels>>,
    flow_scroll: ScrollHandle,
    /// The viewport size the last render saw, and the folder in which a
    /// keyboard reveal still owns the scroll position: while it does, a
    /// resize (a dock opening, the window shrinking) reveals the cursor
    /// again; manual wheel or pointer input, a view change and leaving the
    /// folder release it (`L:trace-virtual-viewport`).
    seen_viewport: Size<Pixels>,
    /// [`AppState::provenance_revision`] as this pane's lineage has it.
    provenance_seen: u64,
    /// The window's display scale as of the last frame (device px per
    /// logical px), for bitmaps drawn at the display's density.
    device_scale: f32,
    reveal_owner: Option<String>,
    /// The zoom (`Tokens::scale`) and the scrollbar gutter in design
    /// pixels, as of the last render.
    zoom: f32,
    gutter: f32,
    /// Design px the lists scroll past their end, clear of the clipboard icon.
    clipboard_room: f32,
    /// The pointer is on the clipboard icon or its card, which shows then.
    clipboard_open: bool,
    /// Its tab's active pane (set each frame by the workspace).
    pub(crate) active: bool,
    /// Active layout tokens captured at the start of `PaneView::render`.
    layout: Option<Rc<crate::domain::layout::LayoutTokens>>,
    /// The workspace draws this pane's Miller columns in its left island
    /// (set each frame by the workspace).
    pub(crate) miller_hoisted: bool,
    /// Cutout layout inline-panel coordination: when true, `PaneView` wraps its
    /// own file list in a cutout opening beside inline Miller/SCM openings and
    /// reads notch bounds measured by the workspace's overlaid notch chrome.
    pub(crate) cutout_inline: bool,
    pub(crate) cutout_has_top: bool,
    pub(crate) cutout_has_bottom: bool,
    pub(crate) cutout_tl: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) cutout_tr: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) cutout_br: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The SCM panel's separator (`ScmPanel.svelte`).
    scm_resize: inline_panel::PanelResize,
    /// In-flight declarative `entryLineage` query for the current folder (#1431).
    lineage_task: Option<Task<()>>,
    /// The Miller entry showing the keyboard focus ring, this frame.
    miller_ring: Option<String>,
    column_widths: [f32; COLUMN_COUNT],
    /// The plugin columns offered this frame, after the built-ins in
    /// slot order, and the widths the user gave them, by key.
    plugin_columns: Vec<PluginColumn>,
    /// How long the drawn files play that only packages know of, by path.
    plugin_lengths: std::collections::HashMap<String, f64>,
    /// [`Self::listed_extensions`] of the listing it was read from.
    extensions: RefCell<Option<ListedExtensions>>,
    plugin_widths: std::collections::HashMap<String, f32>,
    /// Each column separator's Tab stop (`.column-resize-handle`
    /// `tabindex=0`), where the arrows, Home and End resize it.
    column_focus: Vec<FocusHandle>,
    /// The list's place in the window's Tab order: after the separators,
    /// where the page has its rows (`file-rows`' fallback tab stop). GPUI
    /// orders a container ahead of its children, so the pane's own handle
    /// cannot be that stop; this one is painted last and hands its focus
    /// to the list.
    list_stop: FocusHandle,
    /// The pane's own Tab stop, ahead of its bar
    /// (`<section class="explorer-pane" tabindex="0">`): focus there
    /// activates the pane and keeps no key context of the list's. The
    /// workspace draws it.
    section_stop: FocusHandle,
    /// The navigation bar's buttons' Tab stops (Back, Forward, Up,
    /// Refresh), owned here because the page's bar is part of its pane:
    /// focus arriving on one activates this pane. The workspace draws them.
    nav_focus: [FocusHandle; NAV_BUTTONS],
    /// The list stop's focus listener, registered on the first frame (it
    /// needs the window).
    list_stop_listener: Option<Subscription>,
    /// The focus regions watched for focus arriving (`focus_regions`).
    focus_watch: Vec<(FocusHandle, Subscription)>,
    /// The separator drawing its keyboard ring (`:focus-visible`), set each
    /// frame.
    separator_ring: Option<usize>,
    /// The Go back pill's Tab stop (`.go-up-button` is a `<button>`,
    /// KIT-B-R5): in the pane's order where the rows would be, before the
    /// list's own stop.
    go_back_focus: FocusHandle,
    /// Set while the Enter that pressed the Go back pill is still held
    /// (`swallow_held_enter`).
    held_enter: Option<(Subscription, Subscription)>,
    /// Horizontal scroll of the Details grid when it is wider than the pane.
    details_hscroll: ScrollHandle,
    resize_origin: Option<(usize, f32, f32)>,
    /// The column resize handle the pointer currently rests on, and its
    /// `--resize-hover-delay` timer (#2260).
    column_hover: Option<usize>,
    column_hover_delay: crate::ui::layout::DelayedHover,
    edit_input: Option<(EditField, Subscription)>,
    /// Where this frame's layout of the open edit's row put its editor
    /// ([`PaneView::editor_anchor`]), taken as the editor is placed.
    edit_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The scroll a Tiles rename box last asked for, design px
    /// ([`PaneView::reveal_tile_box`]).
    tile_reveal_asked: Cell<Option<f32>>,
    /// The list's scroller as drawn (its viewport inside every clip
    /// around it: below the Details header, inside the pane), recorded by
    /// [`PaneView::scroller_probe`]: the open editor is clipped there, as
    /// the WebView's is, not by its name cell. And the clip it was last
    /// painted in.
    edit_clip: Rc<Cell<Option<Bounds<Pixels>>>>,
    edit_painted_clip: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// AI Rename's suggestion for the open rename editor (#215): the
    /// editor it belongs to and the name. Tab or a click takes it.
    rename_hint: Option<(EntityId, String)>,
    /// Where the editor's box was last placed.
    editor_bounds: Cell<Option<Bounds<Pixels>>>,
    /// The draft the box was first drawn holding, and where: a box that
    /// puts itself right a frame after the text changed shows its first
    /// place to the user (tests compare it with where it settles).
    editor_first_drawn: RefCell<Option<FirstDrawn>>,
    pending_select: Vec<String>,
    /// The row drawing the keyboard focus ring this frame: the cursor's,
    /// while this pane has focus and the ring shows ([`FocusRing`]).
    ring_row: Option<usize>,
    load_task: Option<Task<()>>,
    /// Slow-load watchdog for the in-flight `load_task` (#1022).
    slow_load: Option<(Task<()>, Rc<RefCell<LoadWatch>>)>,
    /// While another folder is read, the old one stays drawn; after
    /// `LOADING_DELAY` the loading message replaces it (`.1`, set by the
    /// wake-up `.0`), as `FileList.svelte`'s `showLoadingSpinner`.
    loading_reveal: (Option<Task<()>>, bool),
    /// The status state drawn last (its fade id and path) and when it
    /// first showed: a tab drawn again after a hidden spell keeps its
    /// state whole, as the WebView's retained tabs do, instead of fading
    /// it in again.
    status_shown: Cell<Option<(&'static str, String, std::time::Instant)>>,
    /// An auto-enter descent being read before its navigation commits
    /// (`domain::auto_enter`); any later move replaces or drops it.
    descent: Option<Task<()>>,
    /// A new tab's home screen, shown until the pane opens a folder (#2488):
    /// meanwhile it lists nothing, so no command can reach a hidden entry.
    pub(super) home: Option<crate::ui::workspace::Home>,
    /// What the load with this ticket says once it lands; a later load
    /// never says it.
    on_landing: Option<(u64, OnLanding)>,
    /// Watcher refresh cadence for the folder it names.
    cadence: (String, Cadence),
    /// The scheduled watcher rescan.
    refresh_timer: Option<Task<()>>,
    /// The editor whose rename or create is running off the UI thread
    /// (each editor is its own `InputState` entity).
    committing: Option<EntityId>,
    /// The folder watched and its watch, registered before the folder is
    /// read ([`Self::watch_folder`]).
    watch: Option<(String, WatchSlot)>,
    /// Badges, the repository watch and the SCM panel.
    git: git::PaneGit,
    /// A row, status row, card or panel took the current press, so the
    /// list background must not (no marquee, no clearing).
    press_claimed: Press,
    /// Marquee selection: the drag and the painted entries it hit-tests.
    marquee: marquee::PaneMarquee,
    /// The plugin file view's session with its backend (ADR 0035).
    files: file_view::PaneFileView,
    photos: photos::PhotosView,
    /// The open file menu and where it is anchored.
    file_menu: Option<(Entity<FileMenu>, Point<Pixels>, Subscription)>,
    /// The keyboard cursor's row as last painted, for Shift+F10.
    cursor_row: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The list's bounds as this frame lays it out, in window pixels
    /// (`render_body`). Layout math is in design pixels: read its size
    /// through `design_viewport`.
    list_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The keyboard is on the list itself, not on a row: a press off the
    /// rows focuses the WebView's `.file-list` (`tabindex="-1"`; its
    /// `clearSelection` keeps the cursor), and a row takes the keyboard
    /// back on a press or an arrow key. Shift+F10 opens at whichever has it.
    keys_on_list: bool,
    /// The repository of the listed folder and its place there, keyed by
    /// that folder.
    repo_scope: Option<(String, crate::model::git::RepoScope)>,
    /// The Recycle Bin's items by ID, while the pane shows `trash://`.
    bin: std::sync::Arc<std::collections::HashMap<String, TrashEntry>>,
    /// The trash revision the bin last listed (`AppState::trash_revision`).
    bin_revision: u64,
    /// Folder Peek scans, watches and pointer state.
    peek: peek::PanePeek,
    /// What a Tiles panel change keeps in view.
    tile_anchor: tile_anchor::TileAnchor,
    /// Spring-loaded peeks during a drag (#1242).
    spring: spring::PaneSpring,
    /// Miller columns: ancestor listings, their watches and the width drag.
    miller: miller::PaneMiller,
    /// Watches on the folders whose tile previews are drawn.
    preview_watches: thumbnail::PreviewWatches,
    /// False for a restored inactive tab's pane until its tab is first shown.
    loaded: bool,
    /// The removable drive this pane sits on, remembered while its path
    /// stays under it, and whether that drive is gone
    /// (`domain::removable_drive`, `ExplorerPane.svelte`'s drive effect).
    removable_root: Option<String>,
    drive_gone: bool,
    _app_state: Subscription,
}

/// `.drive-gone-state`'s `.error-message`.
const DRIVE_GONE_MESSAGE: &str =
    "This drive was removed or ejected. Reconnect it, or navigate elsewhere.";

impl EventEmitter<PaneEvent> for PaneView {}

impl Focusable for PaneView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The rename box's look (`.rename-input`), for whichever element draws it.
/// `.rename-input`'s padding (across, down) and edge, design px.
const RENAME_PAD: (f32, f32) = (6., naming::RENAME_PAD_Y);
const RENAME_EDGE: f32 = naming::RENAME_EDGE;

/// The rename box's edge and padding, across and down, as drawn.
fn rename_inset(tk: &Tokens) -> Point<Pixels> {
    point(
        tk.px(RENAME_EDGE) + tk.px(RENAME_PAD.0),
        tk.px(RENAME_EDGE) + tk.px(RENAME_PAD.1),
    )
}

struct BoxLook {
    pad: (Pixels, Pixels),
    edge_width: Pixels,
    edge: Hsla,
    radius: Pixels,
    fill: Hsla,
    shadows: Vec<BoxShadow>,
    text: (Pixels, Hsla),
}

impl BoxLook {
    fn apply<E: Styled>(self, d: E) -> E {
        d.px(self.pad.0)
            .py(self.pad.1)
            .border(self.edge_width)
            .border_color(self.edge)
            .rounded(self.radius)
            .bg(self.fill)
            .shadow(self.shadows)
            .text_size(self.text.0)
            .text_color(self.text.1)
    }
}

/// A draft and where the rename box first drew it.
type FirstDrawn = (SharedString, Bounds<Pixels>);

/// `.new-folder-input`'s `margin-left: -7px` in Details and List: its 1px
/// border and 6px padding (`InlineNewFolder.svelte:269-272`).
const NEW_FOLDER_LEAD: f32 = 7.0;
/// The classic List's create row at least: `.new-folder-input { height:
/// 24px }` in `.list-inline-new-folder`'s 4px padding and 1px borders.
const CLASSIC_CREATE_ROW: f32 = 34.0;

/// Where the inline field is drawn ([`PaneView::place_editor`]).
#[derive(Debug, Clone, Copy)]
enum EditPlacement {
    /// Filling its place in the create row.
    InFlow,
    /// A Details or List rename: growing from the name's place.
    Row,
    /// A Tiles rename: centred over the name's block.
    Tile,
}

/// A validated inline-edit commit, run by the platform
/// (`files::entry_execution`) under a history reservation, so a rename
/// can be undone.
enum EditCommit {
    Rename(String, String),
    CreateDir(String, String),
    CreateFile(String, String),
}

impl EditCommit {
    fn plan(self) -> Result<explorer_platform::files::entry_plan::EntryPlan, String> {
        use explorer_platform::files::entry_plan::EntryPlan;
        match self {
            EditCommit::Rename(path, name) => {
                let name = wire::edited_name(crate::domain::paths::basename(&path), &name);
                EntryPlan::rename(path, name)
            }
            EditCommit::CreateDir(dir, name) => {
                EntryPlan::create_directory(dir, wire::edited_name("", &name))
            }
            EditCommit::CreateFile(dir, name) => {
                EntryPlan::create_empty_file(dir, wire::edited_name("", &name))
            }
        }
        .map_err(|e| e.to_string())
    }
}

/// `restrict_scroll_to_axis` for a `uniform_list`, which GPUI implements
/// for it but only exposes on stateful divs: the list scrolls only for the
/// axis of the gesture.
fn axis_locked(mut list: UniformList) -> UniformList {
    list.style().restrict_scroll_to_axis = Some(true);
    list
}

/// An in-app drop moves; the copy modifier held at the drop (Ctrl, Alt on
/// macOS: `isCopyModifier`) copies (A:143). GPUI sets `window.modifiers()`
/// from the mouse-up that ends the drag, so a modifier released while the
/// window was unfocused cannot flip it. Drops from other apps always copy
/// (see the `ExternalPaths` drop).
fn drop_mode(window: &Window) -> mutations::TransferMode {
    let m = window.modifiers();
    let copy = if cfg!(target_os = "macos") {
        m.alt
    } else {
        m.control
    };
    if copy {
        mutations::TransferMode::Copy
    } else {
        mutations::TransferMode::Move
    }
}

/// Whether the modifiers held make a drop put links there (#2505): Alt, and on
/// macOS, where Option copies, Command and Option.
pub(crate) fn drop_links(window: &Window) -> bool {
    let m = window.modifiers();
    m.alt && m.platform == cfg!(target_os = "macos") && !m.control
}

/// `recordActioned` (`ContextMenu.svelte`): a file action from the menu
/// marks its folder as worked in, for the Recent ranking.
fn record_actioned(selected: &[String], cx: &mut App) {
    if let Some(first) = selected.first() {
        AppState::update_history(
            cx,
            [crate::model::history::Op::FileAction {
                file: first.clone(),
            }],
        );
    }
}

/// `dir`'s one subfolder when it is the only entry the pane would show
/// there (`resolveAutoEnterTarget` reads each level with `fetchDirectory`);
/// a folder that cannot be read ends the descent. Blocking.
fn lone_subfolder(dir: &str, visibility: &EntryVisibility) -> Option<String> {
    let (arena, _) = OsVfs.scan_dir(dir, &ScanOptions::default()).ok()?;
    crate::model::pane::listing_read(arena.len());
    auto_enter::only_subfolder(
        arena
            .filter_indices(visibility.show_hidden, "")
            .into_iter()
            .map(|i| arena.row_unchecked(i))
            .filter(|row| visibility.shows_name(dir, &wire::display(&row.name_wire())))
            .map(|row| (row.path_wire(), row.is_dir())),
    )
}

fn load_error(e: CoreError) -> LoadError {
    match e {
        CoreError::NotFound(_) => LoadError::NotFound,
        other => LoadError::Other(other.to_string()),
    }
}

impl PaneView {
    pub fn new(id: PaneId, state: PaneState, cx: &mut Context<Self>) -> Self {
        let mut view = Self::build(id, state, true, cx);
        let request = view.state.reload();
        view.start_load(request, cx);
        view
    }

    /// A restored inactive tab's pane: keeps its saved path and view without
    /// hitting disk or registering watches until [`Self::ensure_loaded`] runs
    /// on first activation (`pane-session-lifecycle.spec.ts`).
    pub fn new_deferred(id: PaneId, state: PaneState, cx: &mut Context<Self>) -> Self {
        Self::build(id, state, false, cx)
    }

    fn build(id: PaneId, state: PaneState, loaded: bool, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            id,
            state,
            client: 0,
            focus: cx.focus_handle(),
            rows_scroll: UniformListScrollHandle::new(),
            details_header_h: Rc::new(Cell::new(px(0.))),
            flow_scroll: ScrollHandle::new(),
            seen_viewport: size(px(800.), px(600.)),
            device_scale: 1.0,
            reveal_owner: None,
            zoom: Tokens::get(cx).scale,
            gutter: Tokens::get(cx).scrollbar().gutter,
            clipboard_room: 0.,
            clipboard_open: false,
            active: false,
            layout: None,
            miller_hoisted: false,
            cutout_inline: false,
            cutout_has_top: false,
            cutout_has_bottom: false,
            cutout_tl: std::rc::Rc::default(),
            cutout_tr: std::rc::Rc::default(),
            cutout_br: std::rc::Rc::default(),
            scm_resize: inline_panel::PanelResize::new(cx),
            lineage_task: None,
            miller_ring: None,
            column_widths: Column::ALL.map(Column::default_width),
            plugin_columns: Vec::new(),
            plugin_lengths: Default::default(),
            extensions: RefCell::default(),
            plugin_widths: Default::default(),
            column_focus: (0..COLUMN_COUNT)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            list_stop: cx.focus_handle().tab_stop(true),
            section_stop: cx.focus_handle().tab_stop(true),
            nav_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            list_stop_listener: None,
            focus_watch: Vec::new(),
            separator_ring: None,
            go_back_focus: cx.focus_handle().tab_stop(true),
            held_enter: None,
            details_hscroll: ScrollHandle::new(),
            resize_origin: None,
            column_hover: None,
            column_hover_delay: crate::ui::layout::DelayedHover::default(),
            edit_input: None,
            edit_anchor: Rc::default(),
            tile_reveal_asked: Cell::default(),
            edit_clip: Rc::default(),
            edit_painted_clip: Rc::default(),
            rename_hint: None,
            editor_bounds: Default::default(),
            editor_first_drawn: Default::default(),
            pending_select: Vec::new(),
            descent: None,
            home: None,
            on_landing: None,
            ring_row: None,
            load_task: None,
            slow_load: None,
            loading_reveal: (None, false),
            status_shown: Cell::new(None),
            cadence: (String::new(), Cadence::default()),
            refresh_timer: None,
            committing: None,
            watch: None,
            git: git::PaneGit::default(),
            press_claimed: Press::Free,
            marquee: marquee::PaneMarquee::default(),
            files: file_view::PaneFileView::default(),
            photos: photos::PhotosView::default(),
            file_menu: None,
            cursor_row: Rc::default(),
            list_bounds: Rc::default(),
            keys_on_list: false,
            repo_scope: None,
            bin: Default::default(),
            bin_revision: 0,
            peek: peek::PanePeek::default(),
            tile_anchor: tile_anchor::TileAnchor::default(),
            spring: spring::PaneSpring::default(),
            miller: miller::PaneMiller::new(AppState::dir_change_seq(cx), cx),
            preview_watches: Default::default(),
            loaded,
            removable_root: None,
            drive_gone: false,
            provenance_seen: AppState::get(cx).provenance_revision,
            _app_state: cx.observe_global::<AppState>(Self::on_app_state),
        };
        cx.on_release(|this, cx| this.end_file_view(cx)).detach();
        view.state.set_capability(view.wanted_capability(cx));
        view.state.row_metrics = AppState::get(cx).settings.row_metrics();
        view.state.tile_layout = view.wanted_tile_layout(cx);
        view
    }

    /// The Tiles geometry for the listed folder: its Icon Size override
    /// (`folder-views.json`, `folderTileSize`), else the global size, with
    /// names hidden only when the folder contains media (#2262).
    pub(crate) fn wanted_tile_layout(&self, cx: &App) -> crate::domain::thumbnails::TileLayout {
        let settings = &AppState::get(cx).settings;
        if self.state.shows_images() {
            return crate::domain::thumbnails::image_layout(self.wanted_tile_size(cx));
        }
        let show_names = crate::domain::thumbnails::shows_tile_names(settings.tile_names, || {
            self.state.has_media_entries()
        });
        crate::domain::thumbnails::tile_layout_with(
            self.wanted_tile_size(cx),
            settings.compact,
            show_names,
        )
    }

    /// The size the listed folder's tiles show at (`folderTileSize`): the
    /// folder drawn, so the old folder keeps its size until the next one's
    /// listing lands (USER-5b).
    pub fn wanted_tile_size(&self, cx: &App) -> crate::domain::thumbnails::ThumbnailSize {
        let state = AppState::get(cx);
        let listed = self.state.listing().map(|l| l.path_wire());
        state.folder_views.tile_size(
            listed.unwrap_or(self.state.path()),
            state.settings.thumbnail_size(),
        )
    }

    /// Loads a deferred pane on first activation; a no-op once loaded.
    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        if self.loaded {
            return;
        }
        self.begin(cx);
        let request = self.state.reload();
        self.start_load(request, cx);
    }

    /// Readies a deferred pane for its first folder.
    fn begin(&mut self, cx: &mut Context<Self>) {
        self.home = None;
        self.loaded = true;
        self.state.set_capability(self.wanted_capability(cx));
        self.state.row_metrics = AppState::get(cx).settings.row_metrics();
        self.state.tile_layout = self.wanted_tile_layout(cx);
    }

    /// The home screen gives way to a folder.
    fn leave_home(&mut self, cx: &mut Context<Self>) {
        if self.home.is_some() {
            self.begin(cx);
            cx.emit(PaneEvent::LeftHome);
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The repository containing the listed folder, once resolved for it.
    pub fn repo_root(&self) -> Option<&str> {
        self.repo_scope().map(|scope| scope.root.as_str())
    }

    fn repo_scope(&self) -> Option<&crate::model::git::RepoScope> {
        self.repo_scope
            .as_ref()
            .filter(|(dir, _)| Some(dir.as_str()) == self.state.listing().map(|l| l.path_wire()))
            .map(|(_, scope)| scope)
    }

    pub fn focus_handle_ref(&self) -> &FocusHandle {
        &self.focus
    }

    /// Focuses the pane's commit graph when it shows one, else its list.
    /// Whether keyboard focus is in this pane (its list, an editor in it,
    /// or its graph).
    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.section_stop.is_focused(window)
            || (self.home.as_ref()).is_some_and(|h| h.holds_focus(window, cx))
            || self.nav_focus.iter().any(|h| h.is_focused(window))
            || self
                .graph()
                .is_some_and(|g| g.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match (self.graph(), &self.home) {
            (Some(graph), _) => graph.read(cx).focus_target(cx).focus(window, cx),
            (None, Some(home)) => home.focus(window, cx),
            (None, None) => self.focus.focus(window, cx),
        }
    }

    // ── Sorting ─────────────────────────────────────────────────────────────

    /// A header click or a palette "Sort by …": the same field again flips
    /// the direction (A:050), and the folder remembers it (RM-21).
    pub fn sort_by(&mut self, field: SortField, cx: &mut Context<Self>) {
        if self.state.shows_images() {
            return self.sort_photos(SortKey::Field(field), cx);
        }
        self.state.click_sort(field);
        self.remember_sort(cx);
    }

    /// [`Self::sort_by`] for Length, Resolution or Date opened.
    pub fn sort_by_meta(&mut self, field: MetaField, cx: &mut Context<Self>) {
        self.state.click_meta_sort(field);
        self.remember_sort(cx);
    }

    /// "Sort Images by Date Taken": shows the photos so sorted, or, shown
    /// so already, the other way round.
    fn sort_by_taken(&mut self, cx: &mut Context<Self>) {
        let shown = self.state.shows_images();
        self.set_view(ViewMode::Images, cx);
        if shown || self.state.photo_sort().key != SortKey::Taken {
            self.sort_photos(SortKey::Taken, cx);
        }
    }

    /// `saveSortPref`: the folder's sort outlives navigation and restarts.
    fn remember_sort(&mut self, cx: &mut Context<Self>) {
        let (path, pref) = (self.state.path().to_string(), self.state.sort_pref());
        // Written off the UI thread, once per effect cycle: a header click
        // must not wait on the disk.
        AppState::update_store_soon(cx, |s| s.sort_prefs.set(&path, pref));
    }

    // ── Loading & watching ─────────────────────────────────────────────────

    fn start_load(&mut self, request: LoadRequest, cx: &mut Context<Self>) {
        self.load(request, LoadOrigin::Navigate, cx);
    }

    fn supersede_slow_load(&mut self, cx: &mut Context<Self>) {
        if let Some((_timer, watch)) = self.slow_load.take() {
            let mut w = watch.borrow_mut();
            if w.recorded_pending && !w.settled {
                w.settled = true;
                let now = cx.background_executor().now();
                let record = w.snapshot(now, self.loading_reveal.1, "superseded", None);
                drop(w);
                AppState::record_slow_load(cx, record);
            }
        }
    }

    fn load(&mut self, request: LoadRequest, origin: LoadOrigin, cx: &mut Context<Self>) {
        self.loaded = true;
        self.supersede_slow_load(cx);
        // Preview watches the platform refused are asked for again.
        self.preview_watches.listing_reloaded();
        // A band belongs to the folder it was drawn over.
        if matches!(origin, LoadOrigin::Navigate | LoadOrigin::History) {
            self.cancel_marquee(cx);
        }
        if let Some(pref) = AppState::get(cx).store.photo_sort_prefs.get(&request.path) {
            self.state.restore_photo_sort(&request.path, pref);
        }
        let capability = self.wanted_capability(cx);
        self.state.set_capability(capability);
        if let Some(entries) = crate::domain::virtual_folder::demo_listing(&request.path) {
            self.lineage_task = None;
            self.load_virtual(request.ticket, &request.path, entries, cx);
            return;
        }
        if trash::is_location(&request.path) {
            self.lineage_task = None;
            self.load_bin(request.ticket, cx);
            return;
        }
        let LoadRequest { ticket, path } = request;
        self.refresh_lineage(&path, cx);
        // The folder's remembered sort orders the listing as it lands
        // (`getSortPref` on each load), so another pane's or window's
        // choice is adopted at the next read (RM-21); a folder without one
        // keeps the pane's sort (DV2-R1).
        if path == self.state.path() {
            let saved = AppState::get(cx).store.sort_prefs.get(&path);
            self.state.adopt_sort(saved);
            let view = AppState::get(cx).folder_views.view(&path);
            self.state.adopt_folder_view(view);
        }
        // A folder seen before draws its last listing now (Back, Forward, a
        // recent folder: USER-6), and the read below reconciles it.
        if path == self.state.path() && self.state.show_cached() {
            self.rows_scroll.scroll_to_item(0, ScrollStrategy::Top);
            // Up selects the folder it came from as soon as it is drawn;
            // the read still resolves one the cached listing lacks.
            let listed: Vec<String> = self
                .pending_select
                .iter()
                .filter(|p| self.state.position_of(p).is_some())
                .cloned()
                .collect();
            if !listed.is_empty() {
                self.state.selection.select_paths(listed);
                self.reveal_cursor();
            }
            self.sync_file_view(cx);
            self.sync_peek(cx);
        }
        // Until the read lands, another folder's listing stays drawn (a
        // pane's first folder draws nothing) and the loading message
        // replaces it after `LOADING_DELAY`; a listing drawn from the cache
        // stays unless the read is stuck. A reload keeps its listing.
        let delay = match self.state.listing() {
            Some(l) if l.path_wire() != path => Some(folder_peek::LOADING_DELAY),
            Some(_) if self.state.drawn_from_cache() => Some(folder_peek::STUCK_LOAD),
            Some(_) => None,
            None => Some(folder_peek::LOADING_DELAY),
        };
        let reveal = delay.map(|delay| {
            let timer = cx.background_executor().timer(delay);
            cx.spawn(async move |this, cx| {
                timer.await;
                this.update(cx, |this, cx| {
                    this.loading_reveal.1 = true;
                    cx.notify();
                })
                .ok();
            })
        });
        self.loading_reveal = (reveal, false);
        // Badges load alongside the listing (every reload, watcher-driven ones
        // included, re-reads them).
        self.refresh_git(cx);
        // The read takes its place in the folder cache's order, so a peek
        // or column read of this folder started earlier cannot land after
        // it.
        let cached = self.state.folders.begin(&path);
        if self.cadence.0 != path {
            self.cadence = (path.clone(), Cadence::default());
        }
        if origin != LoadOrigin::Watcher {
            // This load sees every change made before it starts.
            self.cadence.1.covered();
            self.refresh_timer = None;
        }
        // Watched before it is read, as the WebView awaits `observe_directory`
        // before scanning (`resolve_observed_directory_for_pane`): a change
        // between the read and the listing landing is heard, held while
        // the load runs and rescanned after it (`serve_held_changes`). The
        // registration runs on the blocking pool (a hung mount holds it),
        // and the read starts once it lands.
        let registered = self.watch_folder(&path, cx);
        let fall_back = origin != LoadOrigin::Navigate;
        let scan_path = path.clone();
        let latency = AppState::get(cx).listing_latency;
        let executor = cx.background_executor().clone();
        // The disk work runs on the blocking pool (a hung mount must not hold
        // one of GPUI's fixed threads); the test latency runs after it.
        let disk = move |view: ListingView| {
            // The tab labels a folder inside a repository by its root
            // (`repoRootCache`); each load re-resolves it, so a watcher
            // reload after `git init` or a removed `.git` updates the tab. Not
            // on a remote mount, where finding it takes longer than the listing
            // and starts reading the repository ahead.
            let remote = explorer_platform::files::is_remote_mount(&native(&scan_path));
            let scope = (!remote)
                .then(|| crate::model::git::scope(&scan_path))
                .flatten();
            // A navigation's request and outcome are logged (L:497); the
            // watcher's and refresh's re-reads are not navigation.
            let started = std::time::Instant::now();
            if !fall_back {
                log::info!("{}", diagnostics::navigation_requested(&scan_path));
            }
            let listing = crate::model::pane::read_listing(&scan_path)
                .map(|arena| view.prepare(std::sync::Arc::new(arena)))
                .map_err(load_error);
            if !fall_back {
                let elapsed = started.elapsed();
                match &listing {
                    Ok(l) => log::info!(
                        "{}",
                        diagnostics::navigation_completed(&scan_path, l.arena().len(), elapsed)
                    ),
                    Err(e) => log::warn!(
                        "{}",
                        diagnostics::navigation_failed(&scan_path, &format!("{e:?}"), elapsed)
                    ),
                }
            }
            // A refresh or history step to a folder that is gone moves to
            // its nearest existing ancestor (A:153); a typed path does not.
            let ancestor = match &listing {
                Err(_) if fall_back => vanished_fallback(&scan_path),
                _ => None,
            };
            (listing, scope, ancestor)
        };
        let initial_phase = if registered.is_some() {
            "watch-ready"
        } else {
            "native"
        };
        let watch = Rc::new(RefCell::new(LoadWatch::start(
            ticket,
            path.clone(),
            origin.reason(),
            initial_phase,
            executor.now(),
        )));
        let threshold = Duration::from_millis(
            explorer_platform::load_diagnostics::report::SLOW_LOAD_THRESHOLD_MS,
        );
        let watch_for_timer = watch.clone();
        let watchdog = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(threshold).await;
            this.update(cx, |this, cx| {
                let now = cx.background_executor().now();
                let record = watch_for_timer
                    .borrow_mut()
                    .record_pending(now, this.loading_reveal.1);
                if let Some(record) = record {
                    AppState::record_slow_load(cx, record);
                }
            })
            .ok();
        });
        self.slow_load = Some((watchdog, watch.clone()));
        self.load_task = Some(cx.spawn(async move |this, cx| {
            if let Some(registered) = registered {
                registered.await;
                watch.borrow_mut().enter("native", executor.now());
            }
            let Ok(disk) = this.update(cx, |this, cx| {
                let view = this.state.listing_view();
                AppState::spawn_blocking(cx, move || disk(view))
            }) else {
                return;
            };
            let (result, scope, ancestor) = disk.await;
            if !latency.is_zero() {
                executor.timer(latency).await;
            }
            this.update(cx, |this, cx| {
                let now = cx.background_executor().now();
                let outcome = if result.is_ok() { "ok" } else { "error" };
                let entries = result.as_ref().ok().map(|l| l.arena().len() as u64);
                let record =
                    watch
                        .borrow_mut()
                        .finish(now, this.loading_reveal.1, outcome, entries);
                if let Some(record) = record {
                    AppState::record_slow_load(cx, record);
                }
                if this
                    .slow_load
                    .as_ref()
                    .is_some_and(|(_, current)| Rc::ptr_eq(current, &watch))
                {
                    this.slow_load = None;
                }
                if let Some(delay) = this.cadence.1.finish(ticket, now) {
                    this.schedule_refresh(delay, cx);
                }
                let published = result
                    .as_ref()
                    .map(|l| std::sync::Arc::clone(l.arena()))
                    .map_err(|e| match e {
                        LoadError::NotFound => "Folder not found".to_string(),
                        LoadError::Other(m) => m.clone(),
                    });
                this.state.folders.apply(&cached, published);
                this.trim_folders();
                if let Some(request) = ancestor.and_then(|a| this.state.fall_back(ticket, &a)) {
                    explorer_platform::recent_actions::record("nav:parent-fallback");
                    FocusRing::apply(this.client, RowFocusRing::row_refocused, cx);
                    cx.emit(PaneEvent::Navigated(request.path.clone()));
                    let landing = this.on_landing.take_if(|(t, _)| *t == ticket);
                    this.load(request, LoadOrigin::Navigate, cx);
                    if let Some((_, OnLanding::Revealed(_))) = landing {
                        cx.emit(PaneEvent::Toast(ToastKind::Info, REVEAL_MISSING.into()));
                    }
                    return;
                }
                // Shown already: a reload, or drawn from the folder cache.
                let shown =
                    this.state.listing().map(|l| l.path_wire().to_string()) == Some(path.clone());
                let confirmed = shown && !this.state.drawn_from_cache();
                let unchanged = match (this.state.listing(), &result) {
                    (Some(old), Ok(new)) => shown && old.arena() == new.arena(),
                    _ => false,
                };
                let read = result.is_ok();
                let cursor = this.state.selection.cursor().map(str::to_string);
                if this.state.apply_prepared(ticket, result) {
                    if shown && this.state.selection.cursor() != cursor.as_deref() {
                        this.reveal_cursor();
                    }
                    this.loading_reveal = (None, false);
                    if let Some((_, landing)) = this.on_landing.take_if(|(t, _)| *t == ticket) {
                        this.say_landed(landing, read, unchanged, cx);
                    }
                    if origin == LoadOrigin::Watcher {
                        this.state.refresh_unwatched_peeks();
                    }
                    this.follow_graph(scope.as_ref().map(|s| s.root.as_str()), cx);
                    this.repo_scope = scope.map(|s| (path.clone(), s));
                    this.read_git_ahead(cx);
                    this.sync_file_view(cx);
                    if shown && !(unchanged && origin == LoadOrigin::Watcher) {
                        this.send_file_event(file_view::REFRESH, cx);
                    }
                    this.sync_peek(cx);
                    this.resolve_pending_select();
                    this.serve_held_changes(cx);
                    if !shown {
                        this.rows_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    // A visit counts once its folder's read lands.
                    if !confirmed {
                        if let Some(listed) =
                            this.state.listing().map(|l| l.path_wire().to_string())
                        {
                            cx.emit(PaneEvent::Visited(listed));
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// Watches `path` unless it is watched already, letting the previous
    /// folder's watch go now. Resolves once the new watch registered or was
    /// refused; one refused or still registering is asked for again at the
    /// next load.
    fn watch_folder(
        &mut self,
        path: &str,
        cx: &mut Context<Self>,
    ) -> Option<impl std::future::Future<Output = ()> + 'static> {
        if (self.watch.as_ref()).is_some_and(|(watched, slot)| watched == path && slot.listening())
        {
            return None;
        }
        self.watch = None;
        let pending = AppState::get(cx).watcher.registration(&native(path));
        let registration = AppState::spawn_registration(cx, pending);
        let heard = path.to_string();
        let slot = WatchSlot::listen(
            registration,
            Duration::ZERO,
            Landing::Quiet,
            cx,
            move |this, cx| this.watch_event(&heard, cx),
        );
        let registered = slot.landed();
        self.watch = Some((path.to_string(), slot));
        Some(registered)
    }

    /// Changes heard while a load ran wait for it (`schedule_refresh`), so a
    /// rescan never supersedes the read in flight; once it lands they are
    /// rescanned.
    fn serve_held_changes(&mut self, cx: &mut Context<Self>) {
        if self.refresh_timer.is_some() || !self.cadence.1.ready() {
            return;
        }
        let now = cx.background_executor().now();
        if let Some(delay) = self.cadence.1.request(now) {
            self.schedule_refresh(delay, cx);
        }
    }

    /// A change in `dir`, as the watcher saw it. The cadence decides when the
    /// rescan runs (`domain::refresh`); an event for a folder the pane has
    /// since left is dropped.
    fn watch_event(&mut self, dir: &str, cx: &mut Context<Self>) {
        if dir != self.state.path() || self.cadence.0 != dir {
            return;
        }
        let now = cx.background_executor().now();
        if let Some(delay) = self.cadence.1.request(now) {
            self.schedule_refresh(delay, cx);
        }
    }

    fn schedule_refresh(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(delay);
        self.refresh_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this.refresh_timer = None;
                if this.cadence.1.ready() && !this.state.is_loading() {
                    let request = this.state.reload();
                    let now = cx.background_executor().now();
                    this.cadence.1.start(request.ticket, now);
                    this.load(request, LoadOrigin::Watcher, cx);
                }
            })
            .ok();
        }));
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // A home screen has no folder to read.
        if self.home.is_none() {
            self.reload_folder(cx);
        }
    }

    /// [`Self::refresh`], with the read's ticket.
    fn reload_folder(&mut self, cx: &mut Context<Self>) -> u64 {
        // Open peeks are re-read with the folder (F5, a mutation), and a
        // peek's or column's watch still registering is asked for again with
        // the pane's (a hung mount replaced at that path, DV2-R2).
        self.state.mark_peeks_stale();
        self.peek.watches.retain(|_, slot| slot.listening());
        let request = self.state.reload();
        let ticket = request.ticket;
        self.load(request, LoadOrigin::Reload, cx);
        ticket
    }

    /// Says what the load `landing` waited for did: `read` when the folder
    /// was listed, `unchanged` when that listing equals the one shown.
    fn say_landed(&self, landing: OnLanding, read: bool, unchanged: bool, cx: &mut Context<Self>) {
        match landing {
            OnLanding::Entered(text) => cx.emit(PaneEvent::Toast(ToastKind::Info, text)),
            // A failed read shows its error in the pane.
            OnLanding::Refreshed if read => {
                let text = if unchanged {
                    "Already up to date"
                } else {
                    "Refreshed"
                };
                let client = self.client;
                cx.defer(move |cx| {
                    crate::ui::mutations::toast_for(
                        client,
                        ToastKind::Info,
                        text.into(),
                        REFRESHED_TOAST,
                        cx,
                    )
                });
            }
            OnLanding::Refreshed => {}
            // Listed but not drawn (hidden, filtered, in a closed group) is
            // not gone.
            OnLanding::Revealed(path) => {
                if !self.state.lists(&path) {
                    cx.emit(PaneEvent::Toast(ToastKind::Info, REVEAL_MISSING.into()));
                }
            }
        }
    }

    /// Goes to `path`, or, with Auto-Enter Single Subfolder on, past the
    /// chain of lone subfolders under it (`navigateTo`): the descent is read
    /// first, so the view moves once and Back undoes the whole jump.
    pub fn navigate(&mut self, path: &str, cx: &mut Context<Self>) {
        self.navigate_as(path, Move::Jump, cx);
    }

    /// [`Self::navigate`] the way `how` says: from the Miller tree and the
    /// file list the tree keeps its root (#2625).
    pub(super) fn navigate_as(&mut self, path: &str, how: Move, cx: &mut Context<Self>) {
        let wanted =
            AppState::get(cx).settings.auto_enter_single_subdir && !trash::is_location(path);
        if !wanted {
            self.commit_navigation(path, how, cx);
            return;
        }
        let visibility = self.state.entry_visibility();
        let start = path.to_string();
        let read = AppState::spawn_blocking(cx, move || {
            auto_enter::descend(&start, |dir| lone_subfolder(dir, &visibility))
        });
        // A later navigation replaces this task, dropping the descent.
        self.descent = Some(cx.spawn(async move |this, cx| {
            let descent = read.await;
            this.update(cx, |this, cx| {
                let ticket = this.commit_navigation(&descent.path, how, cx);
                this.on_landing = auto_enter::entered_toast(&descent)
                    .map(|text| (ticket, OnLanding::Entered(text)));
            })
            .ok();
        }));
    }

    /// Goes to exactly `path`: breadcrumbs and the anchor, which jump to an
    /// ancestor only to look at it (`autoEnterSingleSubdir: false`).
    pub fn navigate_exact(&mut self, path: &str, cx: &mut Context<Self>) {
        self.commit_navigation(path, Move::Jump, cx);
    }

    fn commit_navigation(&mut self, path: &str, how: Move, cx: &mut Context<Self>) -> u64 {
        self.leave_home(cx);
        self.descent = None;
        self.on_landing = None;
        // The kind of navigation, never its path (#1688).
        explorer_platform::recent_actions::record("nav:navigate");
        FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
        self.cancel_edit();
        let request = self.state.go(path, how);
        let ticket = request.ticket;
        cx.emit(PaneEvent::Navigated(path.to_string()));
        self.start_load(request, cx);
        ticket
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        if self.state.leads_home(None) {
            return cx.emit(PaneEvent::BackHome);
        }
        self.descent = None;
        self.cancel_edit();
        if let Some(r) = self.state.back() {
            explorer_platform::recent_actions::record("nav:history");
            FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
            cx.emit(PaneEvent::Navigated(r.path.clone()));
            self.load(r, LoadOrigin::History, cx);
        }
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        self.descent = None;
        self.cancel_edit();
        if let Some(r) = self.state.forward() {
            self.leave_home(cx);
            explorer_platform::recent_actions::record("nav:history");
            FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
            cx.emit(PaneEvent::Navigated(r.path.clone()));
            self.load(r, LoadOrigin::History, cx);
        }
    }

    /// A history popup row: straight to that slot, as Back or Forward
    /// would (no auto-enter; a vanished folder falls back to its parent).
    pub fn go_to_history(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.state.leads_home(Some(index)) {
            return cx.emit(PaneEvent::BackHome);
        }
        self.descent = None;
        self.cancel_edit();
        if let Some(r) = self.state.go_to_history(index) {
            explorer_platform::recent_actions::record("nav:history");
            FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
            cx.emit(PaneEvent::Navigated(r.path.clone()));
            self.load(r, LoadOrigin::History, cx);
        }
    }

    pub fn up(&mut self, cx: &mut Context<Self>) {
        self.descent = None;
        let from = self.state.path().to_string();
        self.cancel_edit();
        if let Some(r) = self.state.up() {
            explorer_platform::recent_actions::record("nav:navigate");
            FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
            // Going up selects the folder we came from.
            self.pending_select = vec![from];
            cx.emit(PaneEvent::Navigated(r.path.clone()));
            self.start_load(r, cx);
        }
    }

    // ── Commands routed from the workspace ────────────────────────────────

    pub fn run(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        use CommandId::*;
        if self.in_bin() && self.run_in_bin(id, window, cx) {
            return;
        }
        match id {
            GoBack => self.back(cx),
            GoForward => self.forward(cx),
            GoUp => self.up(cx),
            Refresh => {
                // F5 alone registers every watch the pane holds anew, so one
                // whose path now leads elsewhere (a retargeted symlink, a
                // mount, WATCH-1) follows it; mutations keep the cheap reload.
                self.peek.watches.clear();
                self.watch = None;
                let ticket = self.reload_folder(cx);
                self.on_landing = Some((ticket, OnLanding::Refreshed));
            }
            OpenSelected => self.open_selected(cx),
            SelectAll => self.state.select_all(),
            ClearSelection => self.escape(cx),
            PeekFolder => {
                if let Some(target) = self.state.peek_command_target() {
                    self.toggle_peek(&target, cx);
                }
            }
            CollapseAllPeeks => self.collapse_all_peeks(cx),
            Rename => self.begin_rename(window, cx),
            NewFolder => self.begin_create(true, window, cx),
            NewFile => self.begin_create(false, window, cx),
            Copy | Cut => self.copy_to_clipboard(id == Cut, cx),
            Paste => self.paste(window, cx),
            PasteAsTextFile => self.paste_as_text_file(cx),
            PasteImage => self.paste_image(window, cx),
            Delete => self.request_delete(false, window, cx),
            PermanentDelete => self.request_delete(true, window, cx),
            CopyToOtherPane | MoveToOtherPane => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    let mode = if id == CopyToOtherPane {
                        mutations::TransferMode::Copy
                    } else {
                        mutations::TransferMode::Move
                    };
                    cx.emit(PaneEvent::TransferToOther(paths, mode));
                }
            }
            ViewDetails => self.set_view(ViewMode::Details, cx),
            ViewList => self.set_view(ViewMode::List, cx),
            ViewTiles => self.set_view(ViewMode::Tiles, cx),
            ViewImages | SortByTaken if !self.state.has_images() => {
                let none = "There are no images in this folder.".into();
                cx.emit(PaneEvent::Toast(ToastKind::Info, none));
            }
            ViewImages => self.set_view(ViewMode::Images, cx),
            SetDefaultViewMode => {
                let view = self.state.view;
                let files = self.state.shown_file_view().unwrap_or_default().to_string();
                AppState::update_settings(cx, |s| {
                    s.set_view_mode(view);
                    s.default_file_view = files;
                });
            }
            ToggleLineage => self.toggle_lineage(cx),
            SelectWithEdits => {
                self.state.select_with_edits();
                self.sync_peek(cx);
            }
            SortByName => self.sort_by(SortField::Name, cx),
            SortByModified => self.sort_by(SortField::Modified, cx),
            SortBySize => self.sort_by(SortField::Size, cx),
            SortByType => self.sort_by(SortField::Type, cx),
            SortByLength => self.sort_by_meta(MetaField::Length, cx),
            SortByTaken => self.sort_by_taken(cx),
            GoHome => {
                let home = AppState::get(cx).home.clone();
                self.navigate(&home, cx);
            }
            ToggleMillerColumns | MillerLayers0 | MillerLayers1 | MillerLayers2 | MillerLayers3 => {
                self.run_miller(id, cx)
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn set_view(&mut self, view: ViewMode, cx: &mut Context<Self>) {
        self.choose_file_view(None, cx);
        self.release_reveal();
        if view != self.state.view {
            // The switch unmounts the focused row and the WebView re-seats
            // focus on the cursor entry by script (dev #2145).
            FocusRing::apply(self.client, RowFocusRing::focus_returned, cx);
        }
        if self.state.view == ViewMode::Details && view != ViewMode::Details {
            // Leaving Details retires a column drag, and its widths are the
            // mounted view's own (`useColumnResize` state,
            // `details-resize-contract.spec` "unmounting Details").
            self.resize_origin = None;
            self.column_widths = Column::ALL.map(Column::default_width);
            self.plugin_widths.clear();
        }
        // This pane's only: the default for new panes changes in Settings
        // or by "Set Current View Mode as Default" (`setViewMode`,
        // `explorer.svelte.ts`).
        let changed = view != self.state.view;
        self.state.set_view(view);
        if let Some(folder) = self.state.folder_with_view().filter(|_| changed) {
            let folder = folder.to_string();
            AppState::update_folder_views(cx, |views| views.set_view(&folder, view));
        }
        self.sync_peek(cx);
        self.reveal_cursor();
    }

    /// `view.toggleLineage`: every lineage offered here on, unless all are
    /// on already; then all off.
    fn toggle_lineage(&mut self, cx: &mut Context<Self>) {
        if self.state.toggle_all_lineage() {
            let dir = self.state.path().to_string();
            self.refresh_lineage(&dir, cx);
        }
        cx.notify();
    }

    /// Shows or hides the lineage `id`, offered by a plugin. It groups rows
    /// of the pane's own views, so a plugin's file view gives way to it.
    pub fn toggle_plugin_lineage(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.state.lineage.offered().iter().any(|p| p.id == id) {
            let none = "There is nothing to show in this folder.".into();
            return cx.emit(PaneEvent::Toast(ToastKind::Info, none));
        }
        let shown = self.state.lineage.is_shown(id);
        let covered = self.state.file_view.is_some();
        self.choose_file_view(None, cx);
        if !(covered && shown) {
            self.toggle_lineage_provider(id, cx);
        }
    }

    fn toggle_lineage_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.toggle_lineage_provider(id) {
            let dir = self.state.path().to_string();
            self.refresh_lineage(&dir, cx);
        }
        cx.notify();
    }

    /// The size this pane was last drawn at.
    pub(super) fn seen_viewport(&self) -> Size<Pixels> {
        self.seen_viewport
    }

    /// Selects the previous/next file from `path` (fullscreen preview
    /// stepping) and scrolls it into view.
    pub fn select_sibling_file(&mut self, path: &str, delta: i32, cx: &mut Context<Self>) {
        if self.state.select_sibling_file(path, delta).is_some() {
            self.reveal_cursor();
            cx.notify();
        }
    }

    pub fn set_show_hidden(&mut self, show: bool, cx: &mut Context<Self>) {
        self.state.set_show_hidden(show);
        cx.notify();
    }

    pub fn set_filter(&mut self, filter: &str, cx: &mut Context<Self>) {
        self.state.set_filter(filter);
        if filter.trim().is_empty() {
            self.state.peek.drop_filter_scan();
        }
        self.pump_peeks(cx);
        self.reveal_cursor();
        cx.notify();
    }

    /// The selection's operation roots (a peeked child inside a selected
    /// folder goes with the folder).
    fn selected_paths(&self) -> Vec<PathBuf> {
        self.state
            .operation_roots()
            .iter()
            .map(|p| native(p))
            .collect()
    }

    /// What a drag of the row for `path` carries: the selection when the
    /// row is in it, else the row alone.
    fn dragged_paths(&self, path: &str) -> Vec<PathBuf> {
        if self.state.selection.is_selected(path) {
            self.selected_paths()
        } else {
            vec![native(path)]
        }
    }

    /// A keyboard move revealed the cursor: it keeps it revealed through
    /// resizes until manual input takes the scroll over.
    fn reveal_cursor_by_keyboard(&mut self) {
        self.reveal_owner = Some(self.state.path().to_string());
        self.reveal_cursor();
    }

    /// Manual scrolling or pointer input takes the scroll position over.
    pub(super) fn release_reveal(&mut self) {
        self.reveal_owner = None;
    }

    fn reveal_cursor(&mut self) {
        // While a new entry is being named, its row is the one to show.
        if self.is_creating() {
            return self.reveal_create_slot();
        }
        if self.state.shows_file_view() {
            return self.reveal_file_tile();
        }
        if let Some(c) = self.state.cursor() {
            let row = self
                .state
                .tree()
                .and_then(|t| t.rows.entry_rows.get(c).copied())
                .unwrap_or(c);
            match self.state.drawn_view() {
                ViewMode::Details => self
                    .rows_scroll
                    .scroll_to_item(row, ScrollStrategy::Nearest),
                _ if self.state.shows_images() => self.reveal_photo(),
                ViewMode::Tiles | ViewMode::Images => self.reveal_tile(c),
                ViewMode::List => match self.peek.classic_columns {
                    Some(columns) => self
                        .rows_scroll
                        .scroll_to_item(c / columns.max(1), ScrollStrategy::Nearest),
                    None => self.reveal_list_entry(c),
                },
            }
        }
    }

    // ── Clipboard & transfers ──────────────────────────────────────────────

    /// Copy or Cut through the OS clipboard (`model::clipboard`), so other
    /// programs can paste the files; the toast follows the worker's answer.
    fn copy_to_clipboard(&mut self, cut: bool, cx: &mut Context<Self>) {
        let paths = self.state.operation_roots();
        if paths.is_empty() {
            return;
        }
        let op = if cut { ClipOp::Cut } else { ClipOp::Copy };
        let content = clipboard::Content { paths, op };
        let label = content.label();
        let publish = crate::ui::clipboard::publish(content.paths, op, cx);
        cx.spawn(async move |this, cx| {
            let result = publish.await;
            this.update(cx, |_, cx| {
                for notice in clipboard::publish_notices(op, &label, &result) {
                    cx.emit(PaneEvent::Toast(
                        match notice {
                            // `toastStore.clipboard`: accent, caution for Cut.
                            clipboard::Notice::Info(_) => ToastKind::Clipboard { cut },
                            clipboard::Notice::Error(_) => ToastKind::Error,
                        },
                        match notice {
                            clipboard::Notice::Info(m) | clipboard::Notice::Error(m) => m,
                        },
                    ));
                }
            })
            .ok();
        })
        .detach();
    }

    /// The files on the clipboard, while this pane's folder is one to paste
    /// them into (#2470), the active pane or not: room that came with the
    /// focus would move the list under the click that gave it.
    pub(crate) fn clipboard_offer<'a>(&self, cx: &'a App) -> Option<&'a clipboard::Offer> {
        (AppState::get(cx).clipboard_offer.as_ref()).filter(|offer| {
            let listing = self.graph().is_none() && self.state.picking().is_none();
            listing && self.home.is_none() && offer.shows_in(self.state.path())
        })
    }

    /// Paste (`explorer-clipboard.svelte.ts`): the worker's snapshot picks
    /// the app's own Copy or Cut, or another program's files (pasted as a
    /// Copy), or else the clipboard image. A Cut moves only after this
    /// paste wins its lease, so one Cut is pasted once across all windows
    /// (#871); a complete move consumes it, an unfinished one returns it.
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.state.path().to_string();
        if dest.contains("://") {
            return;
        }
        let os = AppState::get(cx).os_clipboard.clone();
        let read = os.snapshot();
        let pane = cx.entity().downgrade();
        let client = self.client;
        let toast = {
            let pane = pane.clone();
            move |cx: &mut App, kind: ToastKind, message: String| {
                pane.update(cx, |_, cx| cx.emit(PaneEvent::Toast(kind, message)))
                    .ok();
            }
        };
        window
            .spawn(cx, async move |cx| {
                let (snapshot, read_error) = match read.await {
                    Ok(s) => (Some(s), None),
                    Err(e) => (None, Some(e)),
                };
                if let Some(s) = &snapshot {
                    cx.update(|_, cx| crate::ui::clipboard::apply(s, cx)).ok();
                }
                let source =
                    clipboard::select_paste_source(snapshot.as_ref(), read_error.is_some());
                let transfer = |paths: Vec<String>, mode, cx: &mut gpui_kit::AsyncWindowContext| {
                    let sources = paths.iter().map(|p| native(p)).collect();
                    let dest = native(&dest);
                    cx.update(|window, cx| {
                        crate::ui::mutations::run_transfer(
                            pane.clone(),
                            sources,
                            mode,
                            dest,
                            None,
                            window,
                            cx,
                        )
                    })
                    .ok()
                };
                match source {
                    PasteSource::Internal {
                        paths,
                        op: ClipOp::Copy,
                        ..
                    }
                    | PasteSource::External { paths } => {
                        let mode = mutations::TransferMode::Copy;
                        let outcome = match transfer(paths.clone(), mode, cx) {
                            Some(task) => task.await,
                            None => None,
                        };
                        if outcome.is_some_and(|o| o.created.len() == paths.len()) {
                            cx.update(|_, cx| {
                                crate::ui::clipboard::update_offer(cx, |offer| {
                                    offer.pasted_into(&paths, &dest)
                                })
                            })
                            .ok();
                        }
                    }
                    PasteSource::Internal {
                        paths,
                        op: ClipOp::Cut,
                        revision,
                    } => {
                        let claimed = os.claim_cut(revision).await;
                        if claimed != Ok(true) {
                            if let Ok(task) = cx.update(|_, cx| crate::ui::clipboard::reconcile(cx))
                            {
                                task.await;
                            }
                            // A worker error is not "someone else pasted it".
                            let (kind, message) = match claimed {
                                Err(e) => (ToastKind::Error, clipboard::claim_failed(&e)),
                                _ => (ToastKind::Info, clipboard::CUT_ALREADY_PASTED.into()),
                            };
                            cx.update(|_, cx| toast(cx, kind, message)).ok();
                            return;
                        }
                        // Items an earlier, partial paste of this Cut already
                        // moved are no longer at their old path: skip them.
                        // On the blocking pool: a hung mount must not hold
                        // one of GPUI's fixed threads.
                        let Ok(check) = cx.update(|_, cx| {
                            AppState::spawn_blocking(cx, move || {
                                paths
                                    .into_iter()
                                    .filter(|p| std::fs::symlink_metadata(native(p)).is_ok())
                                    .collect::<Vec<String>>()
                            })
                        }) else {
                            return;
                        };
                        let remaining = check.await;
                        let attempted = remaining.len();
                        let outcome = match transfer(remaining, mutations::TransferMode::Move, cx) {
                            Some(task) => task.await,
                            None => None,
                        };
                        let complete = outcome.is_some_and(|o| {
                            clipboard::cut_complete(
                                attempted,
                                o.moved_sources.len(),
                                o.failures.len() + usize::from(o.error.is_some()),
                                o.cancelled,
                            )
                        });
                        let settled = if complete {
                            os.compare_and_clear(revision).await
                        } else {
                            os.release_cut(revision).await.map(|_| false)
                        };
                        if complete || settled.is_err() {
                            if let Ok(task) = cx.update(|_, cx| crate::ui::clipboard::reconcile(cx))
                            {
                                task.await;
                            }
                        }
                    }
                    PasteSource::None => {
                        // Fall back to a copied image, saved into the folder.
                        let image = crate::ui::clipboard::paste_image(
                            os.clone(),
                            dest.clone(),
                            true,
                            client,
                            pane.clone(),
                            cx,
                        )
                        .await;
                        if image != crate::ui::clipboard::ImagePaste::Absent {
                            return;
                        }
                        // Only now is a failed read worth reporting (#401).
                        let message = match read_error {
                            Some(e) => format!("Reading the system clipboard failed: {e}"),
                            None => "Nothing in clipboard".into(),
                        };
                        cx.update(|_, cx| toast(cx, ToastKind::Error, message)).ok();
                    }
                }
            })
            .detach();
    }

    /// Paste Clipboard as Text File (`edit.pasteAsTextFile`, #296): reads the
    /// clipboard's plain text and writes `pasted-YYYY-MM-DDTHH-MM-SS.txt`
    /// into the current folder through the platform mutation layer.
    fn paste_as_text_file(&mut self, cx: &mut Context<Self>) {
        let dest = self.state.path().to_string();
        if dest.contains("://") {
            return;
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let ts = chrono::DateTime::from_timestamp_millis(AppState::clock_ms(cx) as i64)
            .unwrap_or_else(chrono::Utc::now)
            .format("%Y-%m-%dT%H-%M-%S");
        let path = wire::to_wire(&wire::native(&dest).join(format!("pasted-{ts}.txt")));
        let Ok(plan) = explorer_platform::files::entry_plan::EntryPlan::write_text(path, text)
        else {
            return;
        };
        let work =
            crate::ui::mutations::tracked(AppState::get(cx).mutations.entry(self.client, plan), cx);
        cx.spawn(async move |_, cx| {
            let outcome = work.await;
            cx.update(|cx| {
                AppState::dirs_changed(cx, outcome.affected);
            });
        })
        .detach();
    }

    /// Paste Image (Ctrl+Shift+V, `pasteImage`): the clipboard image only,
    /// without probing for files first.
    fn paste_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.state.path().to_string();
        if dest.contains("://") {
            return;
        }
        let os = AppState::get(cx).os_clipboard.clone();
        let pane = cx.entity().downgrade();
        let client = self.client;
        window
            .spawn(cx, async move |cx| {
                crate::ui::clipboard::paste_image(os, dest, false, client, pane, cx).await;
            })
            .detach();
    }

    /// Copies or moves `sources` into `dest`, asking per conflict.
    pub fn transfer(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: mutations::TransferMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.transfer_from(sources, dest, mode, None, window, cx);
    }

    /// Files dropped from the OS into `dest`. GPUI reports neither the
    /// negotiated drop action nor the keyboard state of a drag that started
    /// in another app (on Wayland the window never sees its Ctrl), so the
    /// copy intent cannot be read: copy, which never loses the original.
    ///
    /// A drag of this app's rows that left its window arrives here too
    /// (GPUI hands it to the OS). Recognised by its paths, it is shared
    /// with the window it came from (either can undo it) but still copies:
    /// a path match proves nothing about where the drag came from (a drag
    /// of ours that ended on the desktop leaves no trace), and the WebView
    /// grants no move by path set either (#1283). An item already in
    /// `dest` or containing it is left out.
    pub(crate) fn drop_external(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A picker takes no drop from other apps (its WebView session
        // mounts no native drop handler).
        if self.state.picking().is_some() {
            return crate::ui::mutations::drag_ended(cx);
        }
        let claimed = crate::ui::mutations::claim_app_drag(&sources, cx);
        let origin = claimed.and_then(|origin| self.foreign_origin(origin));
        // Our own drag dropped back into its folder (out of the window and
        // in again) changes nothing, as an in-window drop there does.
        let sources = mutations::drop_sources(&sources, &dest, claimed.is_some());
        if !sources.is_empty() {
            let mode = mutations::TransferMode::Copy;
            self.transfer_from(sources, dest, mode, origin, window, cx);
        }
    }

    /// This app's entries dropped on a breadcrumb of this pane's bar
    /// (`dropIntoDirectory(.., "breadcrumb")`, 4ae846196, A:115): a move with
    /// the copy modifier too; a folder is never moved into itself
    /// or below itself.
    pub(crate) fn drop_on_breadcrumb(
        &mut self,
        drag: &EntryDrag,
        dest: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_entries(
            drag,
            native(dest),
            mutations::TransferMode::Move,
            false,
            window,
            cx,
        );
    }

    /// Transfers a drop's entries into `dest`: never a folder into itself
    /// or below itself, and with `skip_resident` none already in `dest`
    /// (a drop on the listed folder, a window tab or a bookmark row, which
    /// never duplicates an entry there). With the link modifier held it leaves
    /// links to them there instead.
    fn drop_entries(
        &mut self,
        drag: &EntryDrag,
        dest: PathBuf,
        mode: mutations::TransferMode,
        skip_resident: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::ui::mutations::drag_ended(cx);
        let sources = mutations::drop_sources(drag.paths(), &dest, skip_resident);
        if drop_links(window) {
            return crate::ui::file_actions::link_into(&sources, &dest, window, cx);
        }
        if !sources.is_empty() {
            let origin = self.foreign_origin(drag.client);
            self.transfer_from(sources, dest, mode, origin, window, cx);
        }
    }

    /// The drag's origin window when it is not this pane's: a cross-window
    /// drop.
    fn foreign_origin(&self, origin: mutations::ClientId) -> Option<mutations::ClientId> {
        (origin != self.client).then_some(origin)
    }

    /// [`Self::transfer`] for a drop dragged from window `origin`: its
    /// history entry is shared with every window (`62370dd2b`), and the
    /// origin window hears the outcome too.
    pub fn transfer_from(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: mutations::TransferMode,
        origin: Option<mutations::ClientId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The Recycle Bin is no folder: nothing is transferred into it (a
        // drop on its background, `trash://`).
        if trash::is_location(&wire::to_wire(&dest)) {
            return;
        }
        // The runner is a spawned task, so its callback into this pane
        // (finish_transfer) runs after this update has returned.
        let pane = cx.entity().downgrade();
        crate::ui::mutations::run_transfer(pane, sources, mode, dest, origin, window, cx).detach();
    }

    /// Called by the transfer runner when it finishes.
    pub fn finish_transfer(
        &mut self,
        outcome: &TransferOutcome,
        dest: &Path,
        mode: mutations::TransferMode,
        cx: &mut Context<Self>,
    ) {
        if dest == native(self.state.path()) {
            self.pending_select = outcome.created.clone();
            self.refresh(cx);
        } else if !outcome.moved_sources.is_empty() {
            self.refresh(cx);
        }
        if !outcome.moved_sources.is_empty() {
            // Moved folders leave the history (A:034).
            AppState::request_prune(cx);
        }
        // The jobs panel keeps what failed until it is dismissed.
        if let (None, Some(message)) = (
            outcome.first_error(),
            crate::ui::mutations::transfer_message(outcome.created.len(), mode, dest),
        ) {
            cx.emit(PaneEvent::Toast(ToastKind::Info, message));
        }
        if !outcome.warnings.is_empty() {
            cx.emit(PaneEvent::Toast(
                ToastKind::Info,
                outcome.warnings.join("\n"),
            ));
        }
    }

    /// Selects those of `paths` this pane shows, back on the disk.
    pub(crate) fn select_restored(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let shown = |path: &&String| {
            crate::domain::paths::parent(path)
                .is_some_and(|dir| dir == self.state.path() || self.state.is_expanded(&dir))
        };
        let restored: Vec<String> = paths.iter().filter(shown).cloned().collect();
        if !restored.is_empty() {
            self.pending_select = restored;
            self.refresh(cx);
        }
    }

    fn request_delete(&mut self, permanent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.state.operation_roots();
        let entries: Vec<(String, bool)> = self
            .state
            .selected_entries()
            .into_iter()
            .filter(|(p, _)| roots.contains(p))
            .collect();
        if entries.is_empty() {
            return;
        }
        let confirm = permanent || AppState::get(cx).settings.confirm_delete;
        if confirm {
            crate::ui::dialogs::confirm_delete(
                cx.entity().downgrade(),
                entries,
                permanent,
                window,
                cx,
            );
        } else {
            self.delete(entries, permanent, window, cx);
        }
    }

    /// Deletes `entries` through the platform (`model::trash::delete`), one
    /// file mutation at a time with transfers. Items whose volume has no
    /// usable trash are left in place and offered for a confirmed permanent
    /// delete (L:1508, L:1550).
    pub fn delete(
        &mut self,
        entries: Vec<(String, bool)>,
        permanent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wire_paths: Vec<String> = entries.iter().map(|(p, _)| p.clone()).collect();
        let label = trash::selection_label(&wire_paths);
        let session = crate::ui::mutations::session(window, cx);
        let work = AppState::get(cx)
            .mutations
            .delete(session.client, wire_paths, permanent);
        let job =
            crate::ui::jobs::start(crate::model::jobs::JobKind::Delete, label.clone(), None, cx);
        let work = crate::ui::mutations::in_turn(work, cx);
        let app = cx.to_async();
        let parents: Vec<String> = entries
            .iter()
            .filter_map(|(p, _)| crate::domain::paths::parent(p))
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let forward = work.await;
            // App-level, so it happens even if this pane or window closed.
            app.update(|cx| {
                let result = forward.result.as_ref().map(|_| ());
                let result = result.map_err(|e| e.clone().into());
                crate::ui::jobs::finish(job, result, false, cx);
                crate::ui::mutations::publish(forward.affected.clone(), cx);
                // Deleted folders leave the history (A:034).
                AppState::request_prune(cx);
                AppState::trash_changed(cx);
                AppState::dirs_changed(cx, parents);
                if let Ok(outcome) = &forward.result {
                    crate::ui::opened::forgotten(outcome.succeeded.clone(), cx);
                }
            });
            let result = forward.result;
            let warning = forward.warning;
            this.update_in(cx, |this, window, cx| {
                if let Some(warning) = warning {
                    cx.emit(PaneEvent::Toast(ToastKind::Info, warning));
                }
                let report = match &result {
                    Ok(outcome) => trash::delete_report(outcome, permanent, &label),
                    Err(e) => bin::failed(format!("Delete failed: {e}")),
                };
                let trash_unavailable = report.trash_unavailable.clone();
                bin::emit_report(report, cx);
                this.refresh(cx);
                let refused: Vec<(String, bool)> = entries
                    .into_iter()
                    .filter(|(p, _)| trash_unavailable.contains(p))
                    .collect();
                if !refused.is_empty() {
                    crate::ui::dialogs::confirm_delete(
                        cx.entity().downgrade(),
                        refused,
                        true,
                        window,
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    // ── Inline rename / create ────────────────────────────────────────────

    fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self
            .state
            .selection
            .ordered(&self.state.rows())
            .into_iter()
            .next();
        let Some(path) = first else { return };
        self.rename(path, true, window, cx);
    }

    /// Opens a rename of `path` whose box does not take the keyboard, as
    /// the WebView spec's `startRename` on a hidden tab's store does
    /// (DV-RPP-1). No shell gesture leaves a rename unfocused; this seam
    /// lets a test check that such a rename blocks nothing.
    pub fn start_unfocused_rename(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename(path.to_string(), false, window, cx);
    }

    fn rename(&mut self, path: String, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Inline rename edits a tile's visible name: with names hidden
        // (#2226) there is none, so say why instead. The Images view hides
        // its photos' names alone.
        let pos = self.state.position_of(&path);
        let named = self.state.tile_layout.show_names
            || self.state.shows_images() && pos.is_some_and(|p| !self.state.is_photo(p));
        if self.state.drawn_view() == ViewMode::Tiles && !named {
            cx.emit(PaneEvent::TileNamesHidden);
            return;
        }
        let Some(row) = pos.and_then(|p| self.state.row(p)) else {
            return;
        };
        // The editor edits display text; `wire::edited_name` maps the edit
        // back to the name's own bytes.
        let (name, is_dir) = (wire::display(&row.name_wire()), row.is_dir());
        let range = naming::rename_selection(&name, is_dir);
        let suggest_for = (!is_dir).then(|| (path.clone(), name.clone()));
        self.state.edit = Some(InlineEdit::Rename {
            path,
            original: name.clone(),
            is_dir,
            error: None,
        });
        self.open_editor(name, range, focus, window, cx);
        self.reveal_cursor();
        if let Some((path, name)) = suggest_for {
            self.fetch_rename_hint(path, name, window, cx);
        }
    }

    /// Asks the default text profile for one name as the rename starts
    /// (`renameSuggestionStore.fetch`), when AI Rename and its inline
    /// setting are on. Failures are silent; a reply for an editor that has
    /// closed, or that equals the current name, is dropped.
    fn fetch_rename_hint(
        &mut self,
        path: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename_hint = None;
        let state = AppState::get(cx);
        let plugin_on = state.plugins.registry.owner("ai-rename").is_some();
        if !plugin_on || state.store.ai_rename_inline == Some(false) {
            return;
        }
        let Some(editor) = self.editor_id() else {
            return;
        };
        let service = state.ai.clone();
        let session = crate::ui::mutations::session(window, cx);
        let caller = crate::model::ai::window_caller(session.client);
        // The window's AI lifetime: it trips when the window closes, not
        // only when its views are released.
        let owner = match AppState::get(cx).ai_owners.get(&session.client) {
            Some(window) => window.check(),
            None => {
                let alive = session.owner.clone();
                std::sync::Arc::new(move || !alive.active())
            }
        };
        let hint_wanted = crate::domain::ai_suggest::can_send_hint(&name, false);
        let head_path = path.clone();
        let head = AppState::spawn_blocking(cx, move || {
            hint_wanted
                .then(|| crate::ui::ai::suggest::read_head(&head_path))
                .flatten()
        });
        cx.spawn(async move |this, cx| {
            let Ok(described) = service.describe(owner.clone()).await else {
                return;
            };
            if !described.available {
                return;
            }
            let hint = head
                .await
                .as_deref()
                .and_then(crate::domain::ai_suggest::content_hint);
            let request = explorer_platform::ai_rename::text_prompt(&name, hint.as_deref(), 1);
            let reply = service
                .generate(
                    caller,
                    owner,
                    crate::model::ai::TextRequest {
                        request_id: format!("rename-hint-{editor}"),
                        instructions: request.instructions,
                        input: request.input,
                        max_output_tokens: crate::domain::ai_suggest::MAX_OUTPUT_TOKENS,
                        expected_revision: Some(described.revision),
                    },
                )
                .await;
            let Ok(text) = reply else {
                return;
            };
            let Some(suggestion) = explorer_platform::ai_rename::clean_suggestions(&text, &name, 1)
                .into_iter()
                .next()
                .filter(|s| *s != name)
            else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.editor_id() == Some(editor) {
                    this.rename_hint = Some((editor, suggestion));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The suggestion to show under the editor: none once the field holds
    /// it.
    pub fn rename_hint(&self, cx: &App) -> Option<String> {
        let (editor, name) = self.rename_hint.as_ref()?;
        (self.editor_id() == Some(*editor) && self.draft(cx) != *name).then(|| name.clone())
    }

    /// Fills the editor with the suggestion; focus stays in the field and
    /// nothing is committed.
    fn accept_rename_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(name) = self.rename_hint(cx) else {
            return false;
        };
        if let Some((field, _)) = &self.edit_input {
            field.set_value(name.clone().into(), window, cx);
            field.focus(window, cx);
        }
        cx.notify();
        true
    }

    fn begin_create(&mut self, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let base = if is_dir { "New folder" } else { "New File" };
        let state = &self.state;
        let taken = |candidate: &str| {
            (0..state.len()).any(|i| {
                state.row(i).is_some_and(|r| {
                    r.is_dir() == is_dir && r.name_wire().eq_ignore_ascii_case(candidate)
                })
            })
        };
        let name = naming::next_new_name(base, taken);
        let len = name.len();
        self.state.edit = Some(InlineEdit::Create {
            is_dir,
            error: None,
        });
        self.open_editor(name, 0..len, true, window, cx);
        // The create row is what the keyboard reveals now, through resizes
        // too, until manual input takes the scroll over.
        self.reveal_cursor_by_keyboard();
    }

    /// The create row is the first slot: scroll back to it, sideways in
    /// List's column flow ("creation reveals slot zero").
    fn reveal_create_slot(&mut self) {
        if self.state.drawn_view() == ViewMode::List && self.peek.classic_columns.is_none() {
            self.reveal_flow_slot(0, 0);
        } else {
            self.rows_scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.peek.tiles_scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    /// A word key in the focused rename or create box.
    fn word_command(
        &mut self,
        command: WordEdit,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((field, _)) = &self.edit_input else {
            return;
        };
        if field.focus_handle(cx).is_focused(window) {
            field.word_edit(command, extend, window, cx);
            cx.stop_propagation();
        }
    }

    fn open_editor(
        &mut self,
        value: String,
        select: std::ops::Range<usize>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Tiles renames in a box that wraps (`textarea`); every other edit
        // is one line.
        let wrap = self.state.drawn_view() == ViewMode::Tiles
            && matches!(self.state.edit, Some(InlineEdit::Rename { .. }));
        let field = EditField::new(wrap, value.into(), select, window, cx);
        if focus {
            field.focus(window, cx);
        }
        let sub = field.subscribe(window, cx, |this, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.commit_edit(window, cx),
            // A name is one line: Shift+Enter or a pasted break in the
            // wrapping box joins it (the WebView's Enter, any modifier,
            // commits).
            InputEvent::Change => {
                if let Some((field, _)) = &this.edit_input {
                    let value = field.value(cx);
                    if value.contains(['\n', '\r']) {
                        let joined: String = value
                            .chars()
                            .filter(|c| !matches!(c, '\n' | '\r'))
                            .collect();
                        field.set_value(joined.into(), window, cx);
                    }
                }
                // The box is sized to the draft as the pane draws it.
                cx.notify();
            }
            // Blur commits a changed, non-empty draft; otherwise cancels.
            // Switching to another app also blurs (Wayland) — the edit
            // stays open for when the user comes back.
            // GPUI also reports a blur when a frame leaves the box undrawn
            // though it keeps the focus: not the user's blur.
            InputEvent::Blur if window.is_window_active() && !this.edit_focused(window, cx) => {
                this.commit_edit_on_blur(window, cx)
            }
            _ => {}
        });
        self.edit_input = Some((field, sub));
        cx.notify();
    }

    /// The draft's width at the box's 13px in the UI font, in design px
    /// (`autoSizeRename`'s `measureText`).
    fn measure_draft(&self, window: &Window, cx: &App) -> f32 {
        // A name may hold a line break (Linux allows one); the shaper takes
        // one line.
        let draft = self.draft(cx).replace(['\n', '\r'], " ");
        let text: SharedString = if draft.is_empty() {
            " ".into()
        } else {
            draft.into()
        };
        let run = TextRun {
            len: text.len(),
            font: font(crate::ui::theme::ui_font_family(cx)),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text, px(13.), &[run], None);
        f32::from(line.width)
    }

    /// A rename kept across a switch to or from Tiles changes its field
    /// (a wrapping box there, one line elsewhere), keeping the draft, the
    /// selection and the keyboard.
    fn sync_edit_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wrap = self.state.drawn_view() == ViewMode::Tiles
            && matches!(self.state.edit, Some(InlineEdit::Rename { .. }));
        let Some((field, _)) = &self.edit_input else {
            return;
        };
        if field.wraps() == wrap {
            return;
        }
        let (value, select) = (field.value(cx), field.selected_range(cx));
        let focused = field.focus_handle(cx).is_focused(window);
        self.edit_input = None;
        self.open_editor(value.to_string(), select, focused, window, cx);
    }

    fn cancel_edit(&mut self) {
        self.state.edit = None;
        self.edit_input = None;
        self.rename_hint = None;
    }

    /// The inline rename/create box has the keyboard: an exclusive field
    /// (#1960), which keeps every window command for itself.
    pub fn edit_focused(&self, window: &Window, cx: &App) -> bool {
        self.edit_input
            .as_ref()
            .is_some_and(|(field, _)| field.focus_handle(cx).is_focused(window))
    }

    /// Where the open editor's box is drawn: a Tiles rename over its
    /// tile's name (the Images view's folders have theirs in a row), any other rename in its row, a new entry's name in its
    /// row.
    fn edit_placement(&self) -> Option<EditPlacement> {
        Some(match self.state.edit.as_ref()? {
            InlineEdit::Rename { .. }
                if self.state.drawn_view() == ViewMode::Tiles && !self.state.shows_images() =>
            {
                EditPlacement::Tile
            }
            InlineEdit::Rename { .. } => EditPlacement::Row,
            InlineEdit::Create { .. } => EditPlacement::InFlow,
        })
    }

    /// The open editor's place in its row, holding the space the row gives
    /// it; [`Self::place_editor`] draws the editor there.
    fn editor_anchor(&self, tk: &Tokens) -> AnyElement {
        let at = self.edit_anchor.clone();
        let anchor = div()
            .id("rename-anchor")
            .test_support()
            .on_prepaint(move |b, _, _| at.set(Some(b)));
        match self.edit_placement() {
            Some(EditPlacement::Tile) => anchor
                .w_full()
                .h(tk.px(crate::domain::thumbnails::TILE_NAME_BLOCK)),
            Some(EditPlacement::Row) => anchor
                .flex_1()
                .min_w_0()
                .h(tk.px(naming::RENAME_LINE) + rename_inset(tk).y * 2.),
            // `.details-inline-new-folder .new-folder-input` and the List
            // variants: pulled left by its border and padding (7px) so the
            // typed text starts where a row's name does; Tiles' box is the
            // tile's width.
            Some(EditPlacement::InFlow) | None => anchor
                .flex_1()
                .when(self.state.drawn_view() != ViewMode::Tiles, |d| {
                    d.ml(-tk.px(NEW_FOLDER_LEAD))
                })
                // Its border and padding, however long the error beside it.
                .min_w(tk.px(NEW_FOLDER_LEAD) * 2.)
                .h(edit_field::framed_height(tk)),
        }
        .into_any_element()
    }

    /// The open editor, drawn over the list (it rises over the neighbouring
    /// columns and tiles) from the place its row left this frame. Its row
    /// may be outside the drawn window (a virtual list scrolled away,
    /// #1960): the editor is then drawn clipped away, so it keeps the
    /// keyboard, the typed text and the field's own Enter and Escape.
    fn editor_layer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.edit_input.as_ref()?;
        let pane = cx.entity();
        let painted = self.edit_painted_clip.clone();
        Some(
            canvas(
                move |_, window, cx| {
                    let (mut editor, at, clip) =
                        pane.update(cx, |pane, cx| pane.place_editor(window, cx))?;
                    let mask = Some(ContentMask { bounds: clip });
                    window.with_content_mask(mask, |window| {
                        editor.prepaint_as_root(at.origin, at.size.into(), window, cx);
                    });
                    Some((editor, mask))
                },
                move |_, placed, window, cx| {
                    let Some((mut editor, mask)) = placed else {
                        return;
                    };
                    window.with_content_mask(mask, |window| {
                        painted.set(Some(window.content_mask().bounds));
                        editor.paint(window, cx);
                    });
                },
            )
            .absolute()
            .size_0(),
        )
    }

    /// Identifies the open editor: a commit result applies only to the
    /// editor that started it, never to one opened since.
    fn editor_id(&self) -> Option<EntityId> {
        self.edit_input.as_ref().map(|(field, _)| field.entity_id())
    }

    /// The model can end an edit on its own (a vanished folder moves the
    /// pane away). Drop the editor with it, and give the keyboard back to
    /// the list if the editor had it: an unrendered focus handle swallows
    /// keys.
    fn drop_orphaned_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.edit.is_some() {
            return;
        }
        let Some((field, _)) = self.edit_input.take() else {
            return;
        };
        if field.focus_handle(cx).contains_focused(window, cx) {
            self.focus(window, cx);
        }
    }

    pub fn cancel_edit_and_refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_edit();
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Tab from the list steps from its stop (painted after the separators),
    /// so it goes on past the pane and Shift+Tab goes back to the last
    /// separator, as from the page's rows.
    fn tab_from_list(&mut self, a: &TabFromList, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return cx.propagate();
        }
        self.list_stop.focus(window, cx);
        if a.back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        // No other stop: the keyboard stays on the list, and since focus
        // did not move, nothing is revealed. Restored before the frame, so
        // the list stop's listener never sees it.
        if self.list_stop.is_focused(window) {
            self.focus.focus(window, cx);
        }
    }

    /// Registers the focus listeners once a window is at hand.
    fn listen_for_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.list_stop_listener.is_none() {
            // Only Tab reaches the list's stop (it has no area to press).
            // The list takes the keys and shows the cursor, as the page's
            // grid stop does (`handleFocusIn`: `scrollToSelected`,
            // DV-LCF-1). Other focus hand-backs (a press, a tab switch, a
            // closed dialog) leave the scroll where it is: the page focuses
            // rows and panes there with `preventScroll`
            // (`L:trace-virtual-viewport`).
            self.list_stop_listener = Some(cx.on_focus(&self.list_stop, window, |this, w, cx| {
                // Tab lands on the cursor row, the list's roving stop: a
                // keyboard focus, so the ring shows (PS-47).
                FocusRing::apply(this.client, RowFocusRing::tabbed_in, cx);
                this.focus.focus(w, cx);
                this.reveal_cursor_by_keyboard();
                cx.notify();
            }));
        }
        // Focus arriving anywhere in the pane makes it the active one
        // (`ExplorerPane.svelte`'s `onfocusincapture`: `setActivePane`).
        // The regions come and go with the panel and the graph, so the
        // watch follows them every frame.
        let regions = self.focus_regions(cx);
        self.focus_watch.retain(|(h, _)| regions.contains(h));
        for region in regions {
            if !self.focus_watch.iter().any(|(h, _)| *h == region) {
                let sub = cx.on_focus_in(&region, window, |_, _, cx| cx.emit(PaneEvent::Activated));
                self.focus_watch.push((region, sub));
            }
        }
    }

    /// Every focus subtree the pane owns: its list (with its separators,
    /// list stop and editors), its section stop and its bar's buttons
    /// (drawn by the workspace),
    /// its SCM panel and its commit graph (drawn beside or in place of the
    /// list, outside its key context).
    fn focus_regions(&self, cx: &App) -> Vec<FocusHandle> {
        let mut regions = vec![self.focus.clone(), self.section_stop.clone()];
        regions.extend(self.nav_focus.iter().cloned());
        regions.extend(self.miller.focus_handles());
        regions.extend(self.scm_panel(cx).map(|p| p.read(cx).focus_handle(cx)));
        regions.extend(self.scm_panel(cx).map(|_| self.scm_resize_focus()));
        regions.extend(self.graph().map(|g| g.read(cx).focus_handle(cx)));
        regions
    }

    /// The pane's own Tab stop (`section.explorer-pane`), ahead of its bar.
    pub fn section_stop(&self) -> &FocusHandle {
        &self.section_stop
    }

    /// The Tab stop of the navigation bar's button `i` (see [`NAV_BUTTONS`]).
    pub fn nav_focus(&self, i: usize) -> &FocusHandle {
        &self.nav_focus[i]
    }

    /// Gives the keyboard to column `i`'s separator (its Tab stop), where
    /// the arrows, Home and End resize the column.
    pub fn focus_column_separator(&self, i: usize, window: &mut Window, cx: &mut App) {
        if let Some(h) = self.column_focus.get(i) {
            h.focus(window, cx);
        }
    }

    /// Retires a column drag (the window lost focus: `blur`).
    pub fn cancel_column_resize(&mut self) {
        self.resize_origin = None;
    }

    /// Column slot `i`'s width in design pixels: a built-in's, or past
    /// them a plugin column's.
    pub fn column_width(&self, i: usize) -> f32 {
        match self.column_widths.get(i) {
            Some(w) => *w,
            None => self.plugin_columns.get(i - COLUMN_COUNT).map_or(0.0, |c| {
                self.plugin_widths.get(&c.key).copied().unwrap_or(c.width)
            }),
        }
    }

    fn set_column_width(&mut self, i: usize, width: f32) {
        match self.column_widths.get_mut(i) {
            Some(w) => *w = width,
            None => {
                if let Some(c) = self.plugin_columns.get(i - COLUMN_COUNT) {
                    self.plugin_widths.insert(c.key.clone(), width);
                }
            }
        }
    }

    fn column_at(&self, i: usize) -> Column {
        Column::ALL
            .get(i)
            .copied()
            .unwrap_or_else(|| Column::Plugin(i - COLUMN_COUNT))
    }

    /// The plugin columns the registry offers for this folder: every
    /// registered one, unless the folder is virtual or the Trash (the AI
    /// columns' `applies`: real files and folders only).
    fn offered_plugin_columns(&self, cx: &App) -> Vec<PluginColumn> {
        let barred = self.state.path().contains("://") || self.in_bin();
        let columns = AppState::get(cx).plugins.registry.columns();
        let by_type = columns.iter().any(|c| match &c.kind {
            Kind::Column { cells, .. } => *cells != Cells::Agent,
            _ => false,
        });
        let listed = match by_type {
            true => self.listed_extensions(),
            false => Default::default(),
        };
        columns
            .into_iter()
            .filter_map(|c| match &c.kind {
                Kind::Column { width, cells } => {
                    // Its files are listed, or for the AI columns any real
                    // folder. A backend reads real files only.
                    let offered = match cells {
                        Cells::Agent => !barred,
                        Cells::Fixed(_) => listed.iter().any(|e| cells.takes(e)),
                        Cells::Backend(_) => !barred && listed.iter().any(|e| cells.takes(e)),
                    };
                    offered.then(|| PluginColumn {
                        key: c.key.clone(),
                        label: c.label.clone(),
                        width: width.clamp(PLUGIN_COLUMN_MIN, COLUMN_MAX_WIDTH),
                        cells: cells.clone(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// The extensions of the files listed, read once per listing: a render
    /// asks for them.
    fn listed_extensions(&self) -> Rc<std::collections::HashSet<String>> {
        let Some(arena) = self.state.listing().map(|l| l.arena()) else {
            return Default::default();
        };
        if let Some((of, known)) = &*self.extensions.borrow() {
            if std::sync::Arc::ptr_eq(of, arena) {
                return known.clone();
            }
        }
        let mut found = std::collections::HashSet::new();
        for row in (0..arena.len() as u32).filter_map(|i| arena.row(i)) {
            let name = wire::display(&row.name_wire());
            if let Some((_, ext)) = name.rsplit_once('.').filter(|_| !row.is_dir()) {
                if !found.contains(ext) {
                    found.insert(ext.to_string());
                }
            }
        }
        let found = Rc::new(found);
        *self.extensions.borrow_mut() = Some((arena.clone(), found.clone()));
        found
    }

    /// The plugin columns offered here (the column menu lists them).
    pub fn plugin_columns(&self) -> &[PluginColumn] {
        &self.plugin_columns
    }

    /// Records the list's scroller as drawn: placed in the scroller (or a
    /// clipping box exactly its viewport), it reads the clip its children
    /// are drawn in, every clip around it included. Each view puts one in.
    pub(super) fn scroller_probe(&self) -> impl IntoElement {
        let clip = self.edit_clip.clone();
        canvas(
            move |_, window, _| clip.set(Some(window.content_mask().bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    /// The clip the floating rename box was last painted in, if one was
    /// painted (window coordinates).
    pub fn rename_box_clip(&self) -> Option<Bounds<Pixels>> {
        self.edit_painted_clip.get()
    }

    /// The rename box's inner bounds on the first frame that drew its
    /// current draft, with that draft, and on the last frame.
    pub fn rename_box_first_drawn(&self) -> Option<(String, Bounds<Pixels>, Bounds<Pixels>)> {
        let last = self.editor_bounds.get()?;
        self.editor_first_drawn
            .borrow()
            .as_ref()
            .map(|(t, b)| (t.to_string(), *b, last))
    }

    /// Where the open editor's first character was last drawn.
    pub fn edit_text_start(&self, cx: &App) -> Option<Bounds<Pixels>> {
        self.edit_input
            .as_ref()
            .and_then(|(field, _)| field.text_start(cx))
    }

    /// Where the open editor laid out its draft's bytes `range` (one drawn
    /// line), in window px.
    pub fn edit_range_bounds(
        &self,
        range: std::ops::Range<usize>,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        self.edit_input
            .as_ref()
            .and_then(|(field, _)| field.range_bounds(range, cx))
    }

    /// The open editor's selection (a caret when empty), in draft bytes.
    pub fn edit_selection(&self, cx: &App) -> Option<std::ops::Range<usize>> {
        self.edit_input
            .as_ref()
            .map(|(field, _)| field.selected_range(cx))
    }

    /// The open inline editor's text as last drawn, one string per line
    /// (a Tiles box wraps), if one is open.
    pub fn edit_lines(&self, cx: &App) -> Option<Vec<String>> {
        self.edit_input
            .as_ref()
            .map(|(field, _)| field.drawn_lines(cx))
    }

    /// The open inline editor's text, if one is open.
    pub fn edit_draft(&self, cx: &App) -> Option<String> {
        self.edit_input
            .as_ref()
            .map(|(field, _)| field.value(cx).to_string())
    }

    fn draft(&self, cx: &App) -> String {
        self.edit_input
            .as_ref()
            .map(|(field, _)| field.value(cx).to_string())
            .unwrap_or_default()
    }

    /// The inline rename/create field, shared by all three views, with the
    /// bounds it takes and the clip it is drawn in. Runs once the list is
    /// laid out, so all three are this frame's. Input's Enter and Escape
    /// actions propagate after the input handles them; they stop here so the
    /// list's OpenSelected / ClearSelection bindings never see them (bindings
    /// dispatch before key listeners). Enter commits via the input's
    /// PressEnter event.
    ///
    /// A create row's field fills its place (`InFlow`). A rename floats
    /// (A:181, `EntryName.svelte`): an opaque box as wide as the draft,
    /// clipped by the list's scroller (the WebView lifts the name cell's
    /// overflow while renaming), the row keeping its own layout.
    fn place_editor(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, Bounds<Pixels>, Bounds<Pixels>)> {
        let (field, _) = self.edit_input.as_ref()?;
        let placement = self.edit_placement()?;
        let tk = Tokens::get(cx);
        let error = self
            .state
            .edit
            .as_ref()
            .is_some_and(|e| e.error().is_some());
        let list = self.list_bounds.get();
        let anchor = self.edit_anchor.take();
        let clip = anchor
            .and_then(|_| self.edit_clip.get())
            .unwrap_or(Bounds::new(list.origin, Size::default()));
        let place = anchor.unwrap_or(list);
        let inset = rename_inset(&tk);
        let tiles = matches!(placement, EditPlacement::Tile);
        let width = tk.px(naming::rename_box_width(
            self.measure_draft(window, cx),
            tiles,
        ));
        let (at, field_look) = match placement {
            EditPlacement::InFlow => (
                Bounds::new(
                    place.origin,
                    size(place.size.width, edit_field::framed_height(&tk)),
                ),
                FieldLook::Framed {
                    invalid: error,
                    centred: self.state.drawn_view() == ViewMode::Tiles,
                },
            ),
            // `.rename-row`: in the name's place, pulled left by its border
            // and padding so the text does not move, growing rightward over
            // the next columns.
            EditPlacement::Row => {
                let line = tk.px(naming::RENAME_LINE);
                (
                    Bounds::new(
                        place.origin - point(tk.px(naming::RENAME_BOX_LEAD), px(0.)),
                        size(width, line + inset.y * 2.),
                    ),
                    FieldLook::Plain {
                        line,
                        text: tk.text_px(13.),
                    },
                )
            }
            // `.tile-rename`: centred over the name, which keeps its place
            // (the tile keeps its height), 2px up, nudged inside the pane;
            // it wraps and grows in height past 200px: `height: scrollHeight
            // + 2` (PX2-N1), or what the rows need to end inside the drawn
            // bottom edge.
            EditPlacement::Tile => {
                // 13px type on an 18.2px line at the zoom, unrounded
                // (PX2-N2): `tk.px` set 18px type on a 25px line at 140%,
                // where WebKit sets 18.2 on 25.48.
                let line = px(naming::RENAME_TILE_LINE * tk.scale);
                let text = px(13. * tk.scale);
                let wrap = tk.px(naming::RENAME_TILE_WRAP);
                field.set_line_pitch(line, cx);
                field.prewrap(text, wrap, cx);
                let left = naming::tile_rename_left(
                    (f32::from(place.left()), f32::from(place.right())),
                    f32::from(width),
                    (f32::from(list.left()), f32::from(list.right())),
                );
                let height = naming::tile_rename_box_px(
                    field.rows(cx),
                    tk.scale,
                    f32::from(inset.y + tk.px(RENAME_EDGE)),
                );
                (
                    Bounds::new(
                        place.origin + point(px(left), -tk.px(2.)),
                        size(width, px(height)),
                    ),
                    FieldLook::Wrapped {
                        line,
                        text,
                        wrap,
                        inner: width - inset.x * 2.,
                    },
                )
            }
        };
        self.editor_bounds.set(Some(at));
        let draft = field.value(cx);
        let mut first = self.editor_first_drawn.borrow_mut();
        if first.as_ref().is_none_or(|(t, _)| *t != draft) {
            *first = Some((draft, at));
        }
        drop(first);
        if tiles && anchor.is_some() {
            self.reveal_tile_box(at, clip, &tk, window);
        }
        // The box's edge and padding around the editor, for a rename's
        // floating box; the create row's input draws its own frame.
        let text = (!matches!(placement, EditPlacement::InFlow))
            .then(|| Bounds::from_corners(at.origin + inset, at.bottom_right() - inset));
        let field_box = div()
            .id("rename-editor")
            .test_support()
            // A press inside the box is the field's (it places the caret),
            // never its row's: it neither selects, drags nor, by moving the
            // focus to the list, commits the edit (`rename-per-pane.spec`).
            // The box's edge and padding are the `<input>`'s / `<textarea>`'s
            // own in the WebView, so a press there places the caret too
            // (TXT-R2): the editor inside sees only its content area.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if let (Some(text), Some((field, _))) = (text, this.edit_input.as_ref()) {
                        field.press_frame(e, text, window, cx);
                    }
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_action(
                cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                    this.cancel_edit_and_refocus(window, cx);
                }),
            )
            .on_action(|_: &gpui_kit::component::input::Enter, _, _| {})
            // Tab (not Shift+Tab) takes AI Rename's suggestion; otherwise it
            // is the window's Tab (`tab_keys::FIELD`).
            .key_context(
                format!(
                    "{} {}",
                    crate::ui::tab_keys::FIELD,
                    crate::ui::actions::RENAME_FIELD
                )
                .as_str(),
            )
            .on_action(
                cx.listener(|this, a: &crate::ui::tab_keys::FieldTab, window, cx| {
                    if a.back || !this.accept_rename_hint(window, cx) {
                        cx.propagate();
                    }
                }),
            )
            // An exclusive field (#1960, `resolveWindowKey`'s
            // `exclusiveField`): while the box has focus every window
            // shortcut is the field's, so Ctrl+T / Ctrl+W / Ctrl+Tab never
            // abandon the typed name in a hidden or closed tab.
            .on_action(|_: &crate::ui::actions::Run, _, _| {})
            .child(field.element(field_look));
        let hint = anchor.and(self.rename_hint(cx)).map(|name| {
            let label = format!("\u{2726} {name}");
            deferred(
                anchored()
                    .position(point(at.left(), at.bottom() + px(2.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("rename-suggestion")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .px(tk.px(8.))
                            .py(tk.px(3.))
                            .rounded(tk.radius(6.))
                            .bg(tk.c(|t| t.acrylic.over(t.background)))
                            .border_1()
                            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .cursor_pointer()
                            .gtk_tooltip("Press Tab to accept")
                            // A press must not blur (and so commit) the
                            // field first.
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.accept_rename_hint(window, cx);
                            }))
                            .child(label.clone().test_text(label))
                            .child(div().text_color(tk.c(|t| t.text_tertiary)).child("Tab")),
                    ),
            )
            .with_priority(2)
        });
        // `.rename-input`: 2px 6px inside a 1px edge, ringed again by
        // `box-shadow: 0 0 0 1px` (critical on an error), opaque, and lifted
        // by its drop shadow (larger for Tiles).
        let edge = if error {
            tk.c(|t| t.critical)
        } else {
            tk.c(|t| t.accent)
        };
        let (alpha, y, blur) = if tiles {
            (0.25, 8., 24.)
        } else {
            (0.18, 4., 12.)
        };
        let look = BoxLook {
            pad: (tk.px(RENAME_PAD.0), tk.px(RENAME_PAD.1)),
            edge_width: tk.px(RENAME_EDGE),
            edge,
            radius: tk.px(naming::RENAME_RADIUS),
            fill: tk.c(|t| {
                let crate::domain::theme::Rgba(r, g, b, _) = t.background;
                crate::domain::theme::Rgba(r, g, b, 255)
            }),
            shadows: vec![
                // `box-shadow: 0 0 0 1px`, zoomed and not snapped: 1.4px
                // at 140%, which with the 1px edge reads as WebKit's 3px
                // ring (PX2-N1); `tk.px` rounded it to 1.
                BoxShadow {
                    color: edge,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(tk.scale),
                    inset: false,
                },
                BoxShadow {
                    color: gpui_kit::hsla(0., 0., 0., alpha),
                    offset: point(px(0.), tk.px(y)),
                    blur_radius: tk.px(blur),
                    spread_radius: px(0.),
                    inset: false,
                },
            ],
            text: (tk.text_px(13.), tk.c(|t| t.text_primary)),
        };
        let editor = div()
            .size_full()
            .child(if text.is_some() {
                look.apply(field_box.size_full()).into_any_element()
            } else {
                field_box.size_full().into_any_element()
            })
            .children(hint)
            .into_any_element();
        Some((editor, at, clip))
    }

    /// Scrolls a Tiles rename box placed at `at` into `clip`, the list's
    /// view (PV-a2 review round 3): it floats below its name and grows as
    /// the draft wraps, so on a bottom row it would pass the scroller's
    /// edge, where it is clipped and a press falls through to the tiles.
    /// The WebView's box sits in the scroller, whose overflow can be
    /// scrolled to; here the list scrolls by what it passes, its top first
    /// when it is taller than the list. A scroll already asked for (the
    /// list clamped it, or the user has since scrolled on) is not asked
    /// again.
    fn reveal_tile_box(
        &self,
        at: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        tk: &Tokens,
        window: &mut Window,
    ) {
        let at = at.dilate(tk.px(1.));
        let by = if at.top() < clip.top() || at.size.height > clip.size.height {
            at.top() - clip.top()
        } else {
            (at.bottom() - clip.bottom()).max(px(0.))
        };
        if by.abs() <= px(0.5) {
            self.tile_reveal_asked.set(None);
            return;
        }
        let wanted = self.tiles_scroll_top(self.state.tree().is_none())
            + f32::from(by) / self.zoom.max(0.01);
        let asked = self.tile_reveal_asked.replace(Some(wanted));
        if asked.is_none_or(|asked| (asked - wanted).abs() > 0.5) {
            self.set_tiles_scroll_top(wanted);
            crate::ui::redraw_after_frame(window);
        }
    }

    fn commit_edit_on_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        let changed = match &self.state.edit {
            Some(InlineEdit::Rename { original, .. }) => {
                draft.trim() != original && !draft.trim().is_empty()
            }
            Some(InlineEdit::Create { .. }) => !draft.trim().is_empty(),
            None => return,
        };
        if changed {
            self.commit_edit(window, cx);
        } else {
            self.cancel_edit();
            cx.notify();
        }
    }

    /// Renames `path` (a wire path in any folder) to `name` through the
    /// platform's entry plan, as an inline rename commits: one history
    /// entry, the clipboard and opened files follow the new name, and every
    /// view of the folder re-reads it. Resolves to the new wire path or the
    /// reason it failed (AI Rename's choice).
    pub fn rename_path(
        &mut self,
        path: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        let original = wire::display(crate::domain::paths::basename(&path));
        let name = match naming::check_rename(&original, &name) {
            RenameCheck::Commit(name) => name,
            RenameCheck::Unchanged => return Task::ready(Ok(path)),
            RenameCheck::Invalid(message) => return Task::ready(Err(message)),
        };
        let plan = match EditCommit::Rename(path.clone(), name).plan() {
            Ok(plan) => plan,
            Err(message) => return Task::ready(Err(message)),
        };
        let session = crate::ui::mutations::session(window, cx);
        let work = AppState::get(cx).mutations.entry(session.client, plan);
        let task = crate::ui::mutations::tracked(work, cx);
        let app = cx.to_async();
        cx.spawn_in(window, async move |this, cx| {
            let forward = task.await;
            let affected = forward.affected;
            let outcome = forward
                .result
                .map(|receipt| wire::to_wire(&native(&receipt.path)));
            app.update(|cx| {
                crate::ui::mutations::publish(affected, cx);
                if let Ok(new) = &outcome {
                    AppState::request_prune(cx);
                    crate::ui::clipboard::rekey(path.clone(), new.clone(), cx);
                    crate::ui::opened::moved(&path, new, cx);
                }
            });
            this.update(cx, |this, cx| {
                if let Some(warning) = forward.warning {
                    cx.emit(PaneEvent::Toast(ToastKind::Info, warning));
                }
                this.refresh(cx);
            })
            .ok();
            outcome
        })
    }

    /// Validates the draft here and runs the rename or create on the
    /// background executor: even a one-entry `rename(2)` can block for
    /// seconds on a stalled network mount (A:098). The editor stays open
    /// until the result lands; a second Enter in the same editor meanwhile
    /// is ignored. A new editor opened meanwhile commits independently.
    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor_id() else {
            return;
        };
        if self.committing == Some(editor) {
            return;
        }
        let Some(edit) = self.state.edit.clone() else {
            return;
        };
        let draft = self.draft(cx);
        let dir = self.state.path().to_string();
        let op: Result<Option<EditCommit>, String> = match &edit {
            InlineEdit::Rename { path, original, .. } => {
                match naming::check_rename(original, &draft) {
                    RenameCheck::Unchanged => Ok(None),
                    RenameCheck::Invalid(msg) => Err(msg),
                    RenameCheck::Commit(name) => Ok(Some(EditCommit::Rename(path.clone(), name))),
                }
            }
            InlineEdit::Create { is_dir, .. } => {
                let name = draft.trim().to_string();
                if name.is_empty() {
                    Ok(None)
                } else if *is_dir {
                    Ok(Some(EditCommit::CreateDir(dir, name)))
                } else {
                    Ok(Some(EditCommit::CreateFile(dir, name)))
                }
            }
        };
        match op {
            Ok(Some(op)) => {
                let task = match op.plan() {
                    Ok(plan) => {
                        let session = crate::ui::mutations::session(window, cx);
                        let work = AppState::get(cx).mutations.entry(session.client, plan);
                        Some(crate::ui::mutations::tracked(work, cx))
                    }
                    Err(message) => {
                        self.fail_edit(message, window, cx);
                        None
                    }
                };
                let Some(task) = task else {
                    cx.notify();
                    return;
                };
                let listed_dir = self.state.path().to_string();
                self.committing = Some(editor);
                let app = cx.to_async();
                cx.spawn_in(window, async move |this, cx| {
                    let forward = task.await;
                    let warning = forward.warning;
                    let affected = forward.affected;
                    let outcome = forward.result.map(|receipt| native(&receipt.path));
                    // App-level, so it happens even if this pane closed.
                    app.update(|cx| {
                        crate::ui::mutations::publish(affected, cx);
                        if let (Ok(new), InlineEdit::Rename { path: old, .. }) = (&outcome, &edit) {
                            let new = wire::to_wire(new);
                            // A renamed folder leaves the history (A:034).
                            AppState::request_prune(cx);
                            // A copied or cut entry follows its new name.
                            crate::ui::clipboard::rekey(old.clone(), new.clone(), cx);
                            crate::ui::opened::moved(old, &new, cx);
                        }
                    });
                    this.update_in(cx, |this, window, cx| {
                        if let Some(warning) = warning {
                            cx.emit(PaneEvent::Toast(ToastKind::Info, warning));
                        }
                        if this.committing == Some(editor) {
                            this.committing = None;
                        }
                        // Navigation or Escape may have closed this editor
                        // while the disk worked, or another may be open: the
                        // result then only refreshes, or reports a failure.
                        let current = this.editor_id() == Some(editor);
                        let here = this.state.path() == listed_dir;
                        match outcome {
                            Ok(path) if current => this.finish_edit(Some(path), window, cx),
                            Ok(_) if here => this.refresh(cx),
                            Ok(_) => {}
                            Err(message) if current => this.fail_edit(message, window, cx),
                            Err(message) => {
                                let verb = match edit {
                                    InlineEdit::Rename { .. } => "Rename",
                                    InlineEdit::Create { .. } => "Create",
                                };
                                cx.emit(PaneEvent::Toast(
                                    ToastKind::Error,
                                    format!("{verb} failed: {message}"),
                                ));
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
            Ok(None) => self.finish_edit(None, window, cx),
            Err(message) => self.fail_edit(message, window, cx),
        }
        cx.notify();
    }

    /// Navigates to `path`'s parent directory (if not already there) and
    /// selects `path` once listed (`jobRevealController.show`).
    pub fn reveal_entry(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(parent) = crate::domain::paths::parent(&path) else {
            return;
        };
        self.pending_select = vec![path.clone()];
        self.state.revealed_path = Some(path.clone());
        let ticket = if self.home.is_none() && self.state.path() == parent {
            self.state.selection.select_only(path.clone());
            self.reload_folder(cx)
        } else {
            self.commit_navigation(&parent, Move::Jump, cx)
        };
        self.on_landing = Some((ticket, OnLanding::Revealed(path)));
        cx.notify();
    }

    fn finish_edit(
        &mut self,
        created: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_edit();
        if let Some(path) = created {
            // The list takes focus back on the new or renamed row.
            FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
            let path = wire::to_wire(&path);
            AppState::dirs_changed(cx, crate::domain::paths::parent(&path));
            self.state.selection.select_only(path.clone());
            self.pending_select = vec![path];
            self.refresh(cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn fail_edit(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.state.edit {
            edit.set_error(Some(message));
        }
        if let Some((field, _)) = &self.edit_input {
            field.focus(window, cx);
        }
        cx.notify();
    }

    // ── Pointer ───────────────────────────────────────────────────────────

    /// `path` is the row the pointer was over when the frame was painted.
    /// Resolving it now, rather than trusting the painted index, keeps a
    /// click on the entry the user saw even if a refresh has since
    /// reordered or removed rows.
    fn row_mouse_down(
        &mut self,
        path: &str,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // `clickSelectionEffect` (trace-31): a Ctrl/Cmd press without Shift
        // toggles the row in this pane only; whether this pane takes the
        // focus is the workspace's call (`PaneEvent::AdditivePress`).
        let additive = e.button == MouseButton::Left
            && (e.modifiers.control || e.modifiers.platform)
            && !e.modifiers.shift
            && !self.single_select();
        self.press_claimed = if additive {
            Press::Additive
        } else {
            Press::Claimed
        };
        // A right press on the row that already has focus moves no focus,
        // so the ring stays as it was (and the menu's first item follows
        // it); any other press is a pointer focus (#1351).
        let focused_cursor =
            self.focus.is_focused(window) && self.state.selection.cursor() == Some(path);
        if e.button != MouseButton::Right || !focused_cursor {
            FocusRing::apply(self.client, RowFocusRing::pointer_press, cx);
        }
        if additive {
            cx.emit(PaneEvent::AdditivePress);
        } else {
            self.focus.focus(window, cx);
            cx.emit(PaneEvent::Activated);
        }
        self.keys_on_list = false;
        if self.state.shows_file_view() {
            return self.file_tile_press(path, e, cx);
        }
        let Some(pos) = self.state.position_of(path) else {
            return cx.notify();
        };
        if e.button == MouseButton::Left && e.click_count == 1 {
            self.prefetch_folder(pos, cx);
        }
        let path = path.to_string();
        match e.button {
            MouseButton::Right => {
                if !self.state.selection.is_selected(&path) {
                    self.state.selection.select_only(path);
                }
            }
            _ => {
                // A one-file picker selects the row alone (`singleSelect`).
                let mods = if self.single_select() {
                    ClickModifiers::default()
                } else {
                    ClickModifiers {
                        toggle: e.modifiers.control || e.modifiers.platform,
                        range: e.modifiers.shift,
                    }
                };
                // Caret-less peek gives a folder row's clicks to its peek
                // (#1248): a double-click is two toggles and never
                // navigates; the notice says Open does (#1298).
                let capability = self.state.capability();
                let place = self.state.place(pos);
                let eligible = place
                    .as_ref()
                    .is_some_and(|p| folder_peek::can_peek_at(capability, p.depth));
                let carets = self.carets_shown(cx);
                let is_dir = place.as_ref().is_some_and(|p| p.is_dir);
                let owns = folder_peek::row_click_owns_peek(carets, is_dir, eligible);
                if e.click_count >= 2 && !mods.toggle && !mods.range {
                    if owns {
                        self.toggle_peek(&path, cx);
                        self.caretless_notice(cx);
                    } else if !self.previews_on_double_click(&path, is_dir, cx) {
                        self.open_position(pos, cx);
                    }
                    cx.notify();
                    return;
                }
                // Pressing an already-selected entry keeps the selection so it can be dragged.
                let selection = &self.state.selection;
                let draggable = selection.count() > 1 && selection.is_selected(&path);
                if !draggable || mods.toggle || mods.range {
                    (self.state).change_selection(|sel, rows| sel.click(rows, pos, mods));
                }
                self.user_selected(&path, cx);
                // A plain click toggles a caret-less folder's peek on release
                // (`row_click`), so a press that starts a drag never does.
            }
        }
        cx.notify();
    }

    /// A one-file picker's list (`singleSelect`): no Ctrl, Shift or band
    /// selection.
    pub(super) fn single_select(&self) -> bool {
        self.state.picking().is_some_and(|r| r.single_select())
    }

    /// Tells a file picker the user selected `path` (`onUserSelect`).
    fn user_selected(&self, path: &str, cx: &mut Context<Self>) {
        if self.state.picking().is_some() {
            let is_dir = self.state.place_of(path).is_some_and(|p| p.is_dir);
            cx.emit(PaneEvent::Selected(path.to_string(), is_dir));
        }
    }

    /// A completed left click (GPUI drops it when the press became a drag):
    /// a caret-less folder row toggles its peek (`shouldToggleOnRowClick`).
    fn row_click(&mut self, path: &str, e: &ClickEvent, cx: &mut Context<Self>) {
        let ClickEvent::Mouse(click) = e else {
            return;
        };
        if click.up.button != MouseButton::Left || click.up.click_count != 1 {
            return;
        }
        if self.state.shows_file_view() {
            return self.file_tile_click(path, cx);
        }
        let Some(pos) = self.state.position_of(path) else {
            return;
        };
        let m = click.down.modifiers;
        let any_modifier = m.control || m.platform || m.shift || m.alt;
        let place = self.state.place(pos);
        let eligible = place
            .as_ref()
            .is_some_and(|p| folder_peek::can_peek_at(self.state.capability(), p.depth));
        let is_dir = place.as_ref().is_some_and(|p| p.is_dir);
        if folder_peek::should_toggle_on_row_click(
            self.carets_shown(cx),
            is_dir,
            eligible,
            any_modifier,
            false,
        ) {
            self.toggle_peek(path, cx);
        }
    }

    /// Opens the file menu for the current selection at `at` (window
    /// coordinates). From the keyboard the first item is lit.
    fn open_file_menu(
        &mut self,
        at: Point<Pixels>,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_menu_on(at, from_keyboard, None, window, cx);
    }

    /// The file menu, on a Miller folder that could be the tree's `root`.
    fn open_file_menu_on(
        &mut self,
        at: Point<Pixels>,
        from_keyboard: bool,
        root: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A file picker's list has no file menu (`disableContextMenu`).
        if self.state.picking().is_some() || self.open_loose_menu(at, window, cx) {
            return;
        }
        let mut entries = menus::file_menu_entries(&MenuModel::of(self, cx), menus::hint(cx));
        // Under the tiles.
        let under = |e: &_| matches!(e, crate::domain::menu::MenuEntry::Separator);
        let tiles = entries.iter().position(under).map_or(0, |end| end + 1);
        entries.splice(tiles..tiles, root.map(miller_tree::open_as_root_item));
        let target = self.focus.clone();
        let ring = from_keyboard || FocusRing::shown(self.client, cx);
        let menu = cx.new(|cx| FileMenu::new(entries, target, ring, window, cx));
        self.show_menu(menu, at, window, cx);
    }

    /// Shows `menu` at `at` (window coordinates), replacing any open one.
    fn show_menu(
        &mut self,
        menu: Entity<FileMenu>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sub = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.file_menu = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.file_menu = Some((menu, at, sub));
        cx.notify();
    }

    /// Shift+F10: the menu opens at WebKit's keyboard anchor for the
    /// focused row (`EventHandler::sendContextMenuEventForKey`: the focused
    /// element's box, its left and 1px above its bottom), the row's own box
    /// being the WebView's `.entry-item` (KIT-C1-R2, KIT-B-R3); with the
    /// keyboard on the list rather than a row (after a press off the rows),
    /// the same anchor for the list's box. With the cursor row out of view,
    /// at the list's top-left.
    fn open_file_menu_from_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tk = Tokens::in_window(window, cx);
        let at = match self.cursor_row.get() {
            _ if self.keys_on_list => {
                let list = self.list_bounds.get();
                point(list.left(), list.bottom() - px(1.))
            }
            // The measured box is inside the entry's 1px border (#2261).
            Some(row) => point(
                row.left() - tk.px(ROW_BORDER),
                row.bottom() + tk.px(ROW_BORDER) - px(1.),
            ),
            None => {
                let list = self.list_bounds.get();
                point(
                    list.left() + tk.px(DETAILS_INSET),
                    list.top() + tk.px(DETAILS_INSET),
                )
            }
        };
        self.open_file_menu(at, true, window, cx);
    }

    fn background_mouse_down(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let press = std::mem::take(&mut self.press_claimed);
        if press == Press::Free {
            FocusRing::apply(self.client, RowFocusRing::pointer_press, cx);
        }
        if press != Press::Additive {
            self.focus.focus(window, cx);
            cx.emit(PaneEvent::Activated);
        }
        if press != Press::Free {
            return;
        }
        self.keys_on_list = true;
        // A left press on the background starts a marquee; the band (empty
        // for a plain click) decides the selection on release.
        if e.button == MouseButton::Left && self.begin_marquee(e) {
            return cx.notify();
        }
        if self.on_details_header(e.position) {
            return;
        }
        self.state.selection.clear();
        cx.notify();
    }

    /// A press on the Details header belongs to its columns, not the list.
    fn on_details_header(&self, at: Point<Pixels>) -> bool {
        self.state.drawn_view() == ViewMode::Details
            && self.marquee.header.get().is_some_and(|h| h.contains(&at))
    }

    /// Marks the current press as taken by a child (a status row, a card,
    /// a panel), so the background neither starts a marquee nor clears.
    fn claim_press<E: InteractiveElement>(&self, el: E, cx: &mut Context<Self>) -> E {
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, _| this.press_claimed = Press::Claimed),
        )
    }

    // ── Keyboard ──────────────────────────────────────────────────────────

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys bubbling up from a child (the inline rename/create editor)
        // belong to that child: no type-ahead, no list navigation.
        if !self.focus.is_focused(window) {
            return;
        }
        let ks = &e.keystroke;
        let mods = NavModifiers {
            ctrl: ks.modifiers.control || ks.modifiers.platform,
            shift: ks.modifiers.shift && !self.single_select(),
            alt: ks.modifiers.alt,
        };
        let key = match ks.key.as_str() {
            "up" => Some(NavKey::Up),
            "down" => Some(NavKey::Down),
            "left" => Some(NavKey::Left),
            "right" => Some(NavKey::Right),
            "home" => Some(NavKey::Home),
            "end" => Some(NavKey::End),
            "pageup" => Some(NavKey::PageUp),
            "pagedown" => Some(NavKey::PageDown),
            _ => None,
        };
        if let Some(key) = key {
            if self.handle_nav(key, mods, cx) {
                self.keys_on_list = false;
                FocusRing::apply(self.client, RowFocusRing::keyboard_move, cx);
                // Ctrl+arrows move the cursor alone (`selection: "preserve"`).
                if let (false, Some(cursor)) = (mods.ctrl, self.state.selection.cursor()) {
                    self.user_selected(cursor, cx);
                }
                cx.stop_propagation();
            }
            return;
        }
        // Opens or closes a file view's tile, as a second click on it does.
        if ks.key == "enter" && mods.ctrl && self.state.shows_file_view() {
            self.flip_file_tile(cx);
            return cx.stop_propagation();
        }
        if mods.ctrl || mods.alt {
            return;
        }
        if ks.key == "space" && mods.ctrl {
            return;
        }
        if let Some(ch) = ks.key_char.as_deref().and_then(|s| {
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) if !c.is_control() => Some(c),
                _ => None,
            }
        }) {
            if self
                .state
                .type_ahead(ch, cx.background_executor().now())
                .is_some()
            {
                FocusRing::apply(self.client, RowFocusRing::keyboard_move, cx);
                self.reveal_cursor_by_keyboard();
                if let Some(cursor) = self.state.selection.cursor() {
                    self.user_selected(cursor, cx);
                }
                cx.notify();
            }
            cx.stop_propagation();
        }
    }

    fn handle_nav(&mut self, key: NavKey, mods: NavModifiers, cx: &mut Context<Self>) -> bool {
        if self.state.shows_file_view() {
            return self.file_view_nav(key, mods, cx);
        }
        if self.state.shows_images() {
            return self.photo_nav(key, mods, cx);
        }
        let count = self.state.len();
        let cursor = if self.state.selection.cursor().is_some() || !self.state.selection.is_empty()
        {
            self.state.cursor()
        } else {
            None
        };
        let outcome = match self.state.drawn_view() {
            ViewMode::List if self.peek.classic_columns.is_some() => navigation::resolve_nav(
                key,
                mods,
                NavLayout {
                    view: ViewMode::List,
                    columns: self.classic_list_columns(cx),
                    count,
                    cursor,
                    yazi: AppState::get(cx).settings.yazi_navigation,
                    cursor_is_dir: cursor
                        .and_then(|c| self.state.row(c))
                        .is_some_and(|r| r.is_dir()),
                },
            ),
            ViewMode::List if self.list_model().is_some() => {
                let model = self.list_model().expect("checked");
                match self.list_flow_nav(&model, key, mods, cursor) {
                    None => None,
                    Some(None) => return true,
                    Some(outcome) => outcome,
                }
            }
            ViewMode::List => {
                let rows = self.flow_rows();
                let page = (self.list_bounds.get().size.width.to_f64() as f32
                    / Tokens::get(cx).px(LIST_COLUMN + LIST_GAP).to_f64() as f32)
                    .floor()
                    .max(1.0) as usize;
                navigation::resolve_column_flow_move(key, mods, count, rows, page, cursor)
                    .map(NavOutcome::Focus)
            }
            ViewMode::Tiles if self.tile_model().is_some() => {
                let model = self.tile_model().expect("checked");
                self.tile_panel_nav(&model, key, mods, cursor)
            }
            view => {
                let columns = if view == ViewMode::Tiles {
                    self.tile_columns()
                } else {
                    1
                };
                let cursor_is_dir = cursor
                    .and_then(|c| self.state.row(c))
                    .is_some_and(|r| r.is_dir());
                navigation::resolve_nav(
                    key,
                    mods,
                    NavLayout {
                        view,
                        columns,
                        count,
                        cursor,
                        // Read live, so the Settings toggle applies to open panes.
                        yazi: AppState::get(cx).settings.yazi_navigation,
                        cursor_is_dir,
                    },
                )
            }
        };
        match outcome {
            None => false,
            Some(NavOutcome::Parent) => {
                self.up(cx);
                true
            }
            Some(NavOutcome::Open(pos)) => {
                self.open_position(pos, cx);
                true
            }
            Some(NavOutcome::Focus(m)) => {
                (self.state).change_selection(|sel, rows| sel.move_to(rows, m.index, m.change));
                self.state.cursor_pos = Some(m.index);
                self.reveal_cursor_by_keyboard();
                cx.notify();
                true
            }
        }
    }

    // ── Layout metrics ────────────────────────────────────────────────────

    /// `--layout-row-height` of the layout this pane last rendered with
    /// (Default's 32px before the first frame).
    pub(super) fn layout_row_height(&self) -> f32 {
        self.layout
            .as_ref()
            .map_or(crate::domain::row_thumbnails::DETAILS_ROW, |lt| {
                lt.row_height
            })
    }

    /// The list's size as this frame lays it out, in design pixels (zoom
    /// divided out), the unit every layout model here works in.
    fn design_viewport(&self) -> (f32, f32) {
        let size = self.list_bounds.get().size;
        let zoom = self.zoom.max(0.01);
        (
            size.width.to_f64() as f32 / zoom,
            size.height.to_f64() as f32 / zoom,
        )
    }

    /// The list's height above the clipboard icon, in design pixels.
    fn clear_height(&self) -> f32 {
        self.design_viewport().1 - self.clipboard_room
    }

    /// The Tiles grid's columns: from the pane's width, as the WebView's
    /// `autoFillColumns` (`domain::tile_grid`).
    fn tile_columns(&self) -> usize {
        crate::domain::tile_grid::columns(self.design_viewport().0, &self.state.tile_layout)
    }

    /// The column flow's content height in design pixels: the scroller's
    /// `contentRect` (`use-list-columns`), less its 6px padding and the 8px
    /// horizontal bar `overflow-x: scroll` always takes (PIX-2(l)). The flow
    /// has no end below to scroll past, so its columns stop above the
    /// clipboard icon where there is height for both.
    fn flow_height(&self) -> f32 {
        use crate::domain::list_flow::{is_short, PADDING_Y};
        let whole = self.design_viewport().1 - 2.0 * PADDING_Y - self.gutter;
        let clear = whole - self.clipboard_room;
        if is_short(clear, self.state.row_metrics.list_slot) {
            whole
        } else {
            clear
        }
    }

    /// Rows per List column, from the flow's content height.
    fn flow_rows(&self) -> usize {
        crate::domain::list_flow::rows_for_height(
            self.flow_height(),
            self.state.row_metrics.list_slot,
        )
    }

    /// Whether the column flow is shorter than its 4-row floor, so it also
    /// scrolls vertically (DV-PR1-1, `.list-scroller.short`).
    fn flow_short(&self) -> bool {
        crate::domain::list_flow::is_short(self.flow_height(), self.state.row_metrics.list_slot)
    }

    /// Scrolls the column flow to show slot (`col`, `row`): sideways to its
    /// column and, in a short pane, down to its row.
    fn reveal_flow_slot(&mut self, col: usize, row: usize) {
        let (width, height) = self.design_viewport();
        let zoom = self.zoom.max(0.01);
        let offset = self.flow_scroll.offset();
        let current = -(offset.x.to_f64() as f32) / zoom;
        let target_x = crate::domain::list_flow::column_reveal_left(col, width, current);
        let target_y = if self.flow_short() {
            let current_y = -(offset.y.to_f64() as f32) / zoom;
            crate::domain::list_flow::short_reveal_top(
                row,
                height,
                current_y,
                self.state.row_metrics.list_slot,
            )
        } else {
            0.0
        };
        self.flow_scroll.set_offset(point(
            px(-target_x.max(0.0) * zoom),
            px(-target_y.max(0.0) * zoom),
        ));
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    /// How the row for `path` is ghosted as painted (every view draws its
    /// icon and name from this).
    pub fn ghost(&self, path: &str, cx: &App) -> Option<Ghost> {
        let pos = (0..self.state.len()).find(|&i| self.state.path_at(i) == path)?;
        Some(self.entry_texts(pos, 0, cx)?.ghost())
    }

    /// The colour every view paints the name of `path` in when it is not
    /// selected (`.entry-name`, `.git-tinted`): its Git tone with Git
    /// status on, dimmed when ignored, hidden or empty, else the text colour.
    pub fn name_tint(&self, path: &str, cx: &App) -> Option<crate::domain::theme::Rgba> {
        let pos = (0..self.state.len()).find(|&i| self.state.path_at(i) == path)?;
        Some(name_rgba(
            &self.entry_texts(pos, 0, cx)?,
            false,
            None,
            &Tokens::get(cx).t,
        ))
    }

    fn entry_texts(&self, pos: usize, now_ms: i64, cx: &App) -> Option<RowTexts> {
        let row = self.state.row(pos)?;
        // Badges are loaded per folder: the listed folder's own, and each
        // open peek folder's (`useEntryGitStatus` keys a peek row by its
        // parent), whichever repository holds it.
        let own = self.state.tree().is_none_or(|t| t.depth(pos) == 0);
        let git = if own {
            self.git_presentation(&row.name_wire(), cx)
        } else {
            // The peek folder that lists the row, as the tree knows it (the
            // key its load used): never a re-split of the row's own path,
            // whose separator is the platform's (`\\` on Windows).
            self.state
                .place(pos)
                .and_then(|place| self.peek_git_presentation(&place.parent, &row.name_wire(), cx))
        };
        let name = self.state.display_name(&row);
        let lineage_labels = self.state.lineage_labels();
        let path_wire = row.path_wire();
        let prompt = lineage_labels
            .as_ref()
            .and_then(|labels| labels.prompt(&path_wire).map(str::to_owned));
        let lineage_child = self
            .state
            .tree()
            .and_then(|t| t.entry_row(pos))
            .is_some_and(|r| {
                matches!(
                    r,
                    PeekRow::Entry {
                        lineage_child: true,
                        ..
                    }
                )
            });
        let label = lineage_labels
            .as_ref()
            .filter(|_| lineage_child)
            .and_then(|labels| labels.label(&path_wire).map(str::to_owned));
        let is_dir = row.is_dir();
        let modified = row.mtime_secs();
        // A Recycle Bin row's Type column shows where it came from
        // (`FileItem.svelte`: `entry.trash.originalFolder ?? "Unknown"`).
        let trashed = self.bin_entry(&row.path_wire()).map(|e| {
            trash::original_folder(e.original_path.as_deref())
                .map_or_else(|| "Unknown".to_string(), |f| wire::display(&f))
        });
        Some(RowTexts {
            path: row.path_wire(),
            diff_at: self.state.diff_point(pos),
            date: modified
                .map(|s| compact_relative_time(now_ms - s * 1000))
                .unwrap_or_default(),
            date_title: modified
                .map(explorer_core::format_local_iso)
                .unwrap_or_default(),
            // A plugin's file icon names its files' type (#1523).
            kind: trashed.unwrap_or_else(|| {
                AppState::get(cx)
                    .plugins
                    .registry
                    .file_icon(&name, is_dir)
                    .and_then(|icon| icon.type_name.clone())
                    .unwrap_or_else(|| file_types::type_label(&name, is_dir))
            }),
            size: if is_dir {
                EMPTY_CELL.into()
            } else {
                format_size(row.size())
            },
            // Dotfiles, and entries hidden by hand while shown anyway.
            hidden: explorer_core::is_hidden_name(name.as_bytes())
                || paths::parent(&row.path_wire())
                    .is_some_and(|folder| self.state.is_manually_hidden(&folder, &name)),
            // Listings carry no emptiness (#129): views ask for it lazily
            // ([`Self::ask_empty`]) and read the answer here.
            empty_dir: is_dir
                && (row.is_empty() == Some(true)
                    || self.empty_key(pos, cx).is_some_and(|key| {
                        crate::ui::resolutions::known_empty(&key, cx) == Some(true)
                    })),
            cut: AppState::get(cx).clipboard.is_cut(&row.path_wire()),
            is_dir,
            is_git: row.is_git_repo(),
            is_symlink: row.is_symlink(),
            symlink_target: row.symlink_target().map(wire::display),
            icon_name: crate::domain::symlink::icon_name(
                &name,
                is_dir,
                row.symlink_target().map(wire::display).as_deref(),
            )
            .to_string(),
            name,
            label,
            git,
            prompt,
        })
    }

    /// Queries the declarative `entryLineage` provider port for `dir` off the UI
    /// thread and applies the result when it lands (#1431).
    pub(crate) fn refresh_lineage(&mut self, dir: &str, cx: &mut Context<Self>) {
        let port = AppState::get(cx).entry_lineage.clone();
        self.state.lineage.set_directory(dir);
        let dir = dir.to_string();
        let task = cx.spawn(async move |this, cx| {
            let (providers, loaded) = cx
                .background_executor()
                .spawn({
                    let port = port.clone();
                    let dir = dir.clone();
                    async move {
                        let providers = port.providers();
                        let active = providers.first().cloned();
                        let loaded = active.and_then(|provider| {
                            port.query(&provider.package_id, &dir)
                                .ok()
                                .map(|lineage| (provider.id, lineage))
                        });
                        (providers, loaded)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.state.set_lineage_providers(providers);
                if let Some((provider_id, lineage)) = loaded {
                    this.state.apply_lineage(&dir, &provider_id, lineage);
                }
                cx.notify();
            });
        });
        self.lineage_task = Some(task);
    }

    /// The emptiness key of the folder at `pos` (`None` for a file).
    fn empty_key(&self, pos: usize, cx: &App) -> Option<crate::ui::resolutions::EmptyKey> {
        // A trashed folder is not read for its contents.
        if self.in_bin() {
            return None;
        }
        let row = self.state.row(pos)?;
        row.is_dir().then(|| {
            crate::ui::resolutions::empty_key(
                row.path_wire(),
                self.state.show_hidden(),
                (row.mtime_secs(), row.mtime_subsec_nanos()),
                cx,
            )
        })
    }

    /// Asks whether the folder at `pos` is empty, so it can be ghosted
    /// (`emptyFolderResolver.request`); this view repaints when it is known.
    pub(super) fn ask_empty(&self, pos: usize, cx: &mut Context<Self>) {
        if let Some(key) = self.empty_key(pos, cx) {
            crate::ui::resolutions::empty_folder(&key, cx.entity_id(), cx);
        }
    }

    /// The Resolution cell's text for the row at `pos`: the image's header
    /// size once read (`ImageResolutionCell.svelte`), else `None` (the dash).
    fn resolution_of(
        &self,
        pos: usize,
        texts: &RowTexts,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if texts.is_dir || !image_resolution::supported(&texts.name) {
            return None;
        }
        let row = self.state.row(pos)?;
        let key = image_resolution::Key {
            path: texts.path.clone(),
            version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
        };
        match crate::ui::resolutions::resolution(&key, cx.entity_id(), cx) {
            image_resolution::Lookup::Ready(value) => Some(image_resolution::format(value)),
            image_resolution::Lookup::Pending => None,
        }
    }

    /// Orders a folder sorted by a [`MetaField`] with the values known
    /// now, asking for every row's (not only the drawn ones': the order
    /// needs them all). Each answer that lands redraws, and so reorders.
    fn refresh_meta_order(&mut self, cx: &mut Context<Self>) {
        let Some((field, _)) = self.state.meta_sort() else {
            return;
        };
        let Some(listing) = self.state.listing() else {
            return;
        };
        let arena = listing.arena();
        // (name, content-versioned key) of each listed file.
        let rows: Vec<(String, image_resolution::Key)> = listing
            .visible_order()
            .iter()
            .filter_map(|&i| arena.row(i))
            .filter(|row| !row.is_dir())
            .map(|row| {
                let key = image_resolution::Key {
                    path: row.path_wire(),
                    version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
                };
                (wire::display(&row.name_wire()), key)
            })
            .collect();
        let viewer = cx.entity_id();
        let mut values = self.plugin_sort_values(field, cx);
        for (name, key) in rows {
            let value = match field {
                MetaField::Length if crate::domain::media_length::eligible(&name) => {
                    match crate::ui::resolutions::media_length(&key, viewer, cx) {
                        image_resolution::Lookup::Ready(seconds) => seconds,
                        image_resolution::Lookup::Pending => None,
                    }
                }
                MetaField::Length | MetaField::Plugin(_) => None,
                MetaField::Resolution if image_resolution::supported(&name) => {
                    match crate::ui::resolutions::resolution(&key, viewer, cx) {
                        image_resolution::Lookup::Ready(size) => image_resolution::pixels(size),
                        image_resolution::Lookup::Pending => None,
                    }
                }
                MetaField::Resolution => None,
                MetaField::Opened => {
                    crate::ui::opened::last_opened(&key.path, viewer, cx).map(|ms| ms as f64)
                }
            };
            if let Some(value) = value {
                values.insert(key.path, SortValue::Number(value));
            }
        }
        self.state
            .set_meta_values(|row| values.get(&row.path_wire()).cloned());
    }

    /// The Length cell's text: a video's playback length once probed
    /// (`formatMediaDuration`), else empty.
    fn length_of(&self, pos: usize, texts: &RowTexts, cx: &mut Context<Self>) -> String {
        if texts.is_dir {
            return String::new();
        }
        if !crate::domain::media_length::eligible(&texts.name) {
            let own = self.plugin_lengths.get(&texts.path).copied();
            return crate::domain::media_length::format(own);
        }
        let Some(row) = self.state.row(pos) else {
            return String::new();
        };
        let key = image_resolution::Key {
            path: texts.path.clone(),
            version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
        };
        match crate::ui::resolutions::media_length(&key, cx.entity_id(), cx) {
            image_resolution::Lookup::Ready(seconds) => {
                crate::domain::media_length::format(seconds)
            }
            image_resolution::Lookup::Pending => String::new(),
        }
    }

    /// The Date opened cell's (text, title) for a file opened before
    /// (`.opened-cell`); folders and never-opened files are blank.
    fn opened_of(
        &self,
        texts: &RowTexts,
        now_ms: i64,
        cx: &mut Context<Self>,
    ) -> Option<(String, String)> {
        if texts.is_dir {
            return None;
        }
        let at = crate::ui::opened::last_opened(&texts.path, cx.entity_id(), cx)?;
        Some((
            compact_relative_time(now_ms - at),
            explorer_core::format_local_iso(at.div_euclid(1000)),
        ))
    }

    /// The icon-to-name gap: `.list-entry { gap: 8px }` in List, Details'
    /// `.name-cell` 10px.
    fn row_icon_gap(&self) -> f32 {
        if self.state.drawn_view() == ViewMode::List {
            crate::domain::row_thumbnails::LIST_ICON_GAP
        } else {
            crate::domain::row_thumbnails::DETAILS_ICON_GAP
        }
    }

    fn name_cell_with(
        &self,
        pos: usize,
        texts: &RowTexts,
        editing: bool,
        tk: &Tokens,
        deco: NameDeco,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = self.state.row_metrics;
        // With row thumbnails (#1465) the box is 48px: an image's thumbnail
        // once it lands, else the entry's icon filling the box.
        let picture = self.row_thumbnail(pos, texts, tk, cx).unwrap_or_else(|| {
            entry_icon(
                tk,
                &texts.icon_name,
                texts.is_dir,
                texts.is_git,
                texts.is_symlink,
                metrics.icon_glyph,
                cx,
            )
            .into_any_element()
        });
        let NameDeco {
            indent,
            slot,
            caret,
            bold,
            trailing,
            selected,
            sel_ink,
            chip_at_end,
        } = deco;
        // List's `.list-icon` is 16px with an 8px gap (`.list-entry`);
        // thumbnails keep their box. Details' `.icon` is 22px, gap 10.
        let list = self.state.drawn_view() == ViewMode::List;
        let icon_box = if list && !metrics.thumbnails {
            crate::domain::row_thumbnails::LIST_ICON_BOX
        } else {
            metrics.icon_box
        };
        let gap = self.row_icon_gap();
        let mut cell = div()
            .flex()
            .items_center()
            .gap(tk.px(gap))
            // `.name-cell` is the whole Name column in Details (a grid
            // cell), `.list-item` its List cell (`width: 100%`), so a
            // growing name has spare width to take.
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .pl(tk.px(indent))
            // `.peek-caret-slot`: 22px with -10px margin, so the name
            // starts 12px further right than without carets.
            .when_some(caret, |d, caret| {
                d.child(
                    div()
                        .flex_none()
                        .w(tk.px(slot.0))
                        .mr(tk.px(slot.1))
                        .flex()
                        .items_center()
                        .children(caret),
                )
            })
            .child(
                // `.icon`: a 22px box with the 16px glyph centred.
                ghost_icon(
                    &texts.path,
                    texts.ghost(),
                    self.state.selection.is_selected(&texts.path),
                )
                .test_support()
                .flex_none()
                .size(tk.px(icon_box))
                .flex()
                .items_center()
                .justify_center()
                .child(picture),
            );
        if editing {
            let error = self
                .state
                .edit
                .as_ref()
                .and_then(|e| e.error())
                .map(str::to_string);
            cell = cell.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.editor_anchor(tk))
                    .children(error.map(|e| {
                        div()
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.critical))
                            .child(e)
                    })),
            );
            return cell.into_any_element();
        }
        // The name takes the cell's spare width, so the Git chip sits at
        // the cell's right end (Details with its 8px margin, #1852), unless
        // a peek button follows the name: Details' `.name-text { flex: 1 }`
        // but `.name-cell:has(.peek-open) .name-text`, List's
        // `.list-item > [data-drag-name] { flex: 1 }` but
        // `.list-entry:has(.peek-open) > [data-drag-name]` (PIX-2(k)).
        let name_grows = trailing.is_none();
        let name = div()
            .min_w_0()
            .when(name_grows, |d| d.flex_1())
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_color(name_color(texts, selected, sel_ink, tk))
            .when(bold, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child({
                let (shown, diff_at) = texts.shown_name();
                distinct_text::name(shown, diff_at)
            });
        cell = cell
            .child(match texts.label_tooltip() {
                Some(title) => name
                    // By row: one file can be listed under several parents.
                    .id(("name", pos))
                    .gtk_tooltip(title)
                    .test_support()
                    .into_any_element(),
                None => name.into_any_element(),
            })
            .children(git_chip(texts, selected, sel_ink, tk).map(|chip| {
                div()
                    .flex_none()
                    .when(chip_at_end, |d| d.mr(tk.px(8.)))
                    .child(chip)
            }))
            .children(trailing);
        if texts.is_symlink {
            cell = cell.child(link_badge(texts, tk));
        }
        // `.clipboard-badge` (DV-P2): Details only (`FileItem.svelte` is
        // DetailsView's row; List and Tiles mark the entry without it).
        if chip_at_end {
            let clipboard = &AppState::get(cx).clipboard;
            let cut = clipboard.is_cut(&texts.path);
            if cut || clipboard.is_copied(&texts.path) {
                cell = cell.child(clipboard_badge(&texts.path, cut, tk));
            }
        }
        cell.into_any_element()
    }

    /// Where a drop on the row at `pos` lands: a folder takes drops; a file
    /// inside a peek drops into the peek's folder (#1323); a file of the
    /// listed folder leaves the drop to the pane background (None).
    fn row_drop_target(&self, pos: usize, path: &str, is_dir: bool) -> Option<String> {
        // Nothing drops into a trashed folder.
        if self.in_bin() {
            return None;
        }
        if is_dir {
            return Some(path.to_string());
        }
        self.state
            .place(pos)
            .filter(|p| p.depth > 0)
            .map(|p| p.parent)
    }

    /// The dragged entry's picture as this view draws it (`[data-drag-icon]`):
    /// Tiles' icon square, or a row's icon box with its glyph, and the
    /// thumbnail shown there.
    fn drag_picture(
        &self,
        pos: usize,
        texts: &RowTexts,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> drag_ghost::GhostPicture {
        let in_square = self.state.drawn_view() == ViewMode::Tiles
            && (!self.state.shows_images() || self.state.is_photo(pos));
        let (box_size, glyph, thumb) = if in_square {
            let layout = self.state.tile_layout;
            let thumb = crate::domain::thumbnails::wants_thumbnail(&texts.name, texts.is_dir)
                .then_some(layout.tile);
            (layout.icon(), layout.icon(), thumb)
        } else {
            let m = self.state.row_metrics;
            let thumb = (m.thumbnails
                && crate::domain::row_thumbnails::wants_thumbnail(&texts.name, texts.is_dir))
            .then_some(crate::domain::row_thumbnails::ROW_THUMBNAIL_TILE);
            (m.icon_box, m.icon_glyph, thumb)
        };
        drag_ghost::GhostPicture {
            name: texts.icon_name.clone(),
            is_dir: texts.is_dir,
            is_git: texts.is_git,
            is_symlink: texts.is_symlink,
            box_size,
            glyph,
            thumb: thumb.and_then(|size| self.thumb_key(pos, texts, size)),
            // A Tiles folder's preview is its `[data-drag-icon]`.
            folder: (self.state.drawn_view() == ViewMode::Tiles)
                .then(|| self.folder_preview_of(pos, texts, tk, cx))
                .flatten(),
        }
    }

    /// The row the cursor is on: the occurrence it reached, when its path is
    /// listed under several lineage parents (#1431).
    fn cursor_pos(&self) -> Option<usize> {
        self.state
            .selection
            .cursor()
            .and_then(|_| self.state.cursor())
    }

    /// The tokens an entry's content draws with: on a selected row that the
    /// layout fills with the accent (Terminal), the row's own ink. The rename
    /// box is a field of its own, so an entry being renamed keeps the theme's.
    fn entry_tokens(&self, tk: &Tokens, selected: bool, editing: bool) -> Tokens {
        let details = self.state.drawn_view() == ViewMode::Details;
        let ink = self.layout.as_ref().and_then(|lt| {
            if details {
                lt.row_style.details_selected.fg
            } else {
                lt.row_style.other_selected.fg
            }
        });
        match ink.filter(|_| selected && !editing) {
            Some(ink) => tk.on_accent(ink),
            None => *tk,
        }
    }

    /// The cursor's place in the listing, for the foot of the pane's frame
    /// where the layout frames it.
    pub(super) fn cursor_place(&self) -> Option<SharedString> {
        // The commit graph takes the listing's place in the frame.
        self.cursor_pos()
            .filter(|_| self.graph().is_none())
            .map(|at| format!("{} of {}", at + 1, self.state.len()).into())
    }

    fn row_shell(
        &self,
        pos: usize,
        texts: &RowTexts,
        selected: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let path = self.state.path_at(pos);
        let name = texts.name.clone();
        let picture = self.drag_picture(pos, texts, tk, cx);
        let is_dir = self.state.row(pos).is_some_and(|r| r.is_dir());
        let (left, right, hovered, clicked) =
            (path.clone(), path.clone(), path.clone(), path.clone());
        let mut el = div()
            .id(SharedString::from(format!("entry-{path}")))
            .test_support()
            .relative()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                // Caret-less folder rows show Open while hovered (#1316),
                // but not under a marquee's pointer (#1169).
                if this.marquee_active() {
                    return;
                }
                let was = this.peek.hovered.clone();
                if *over {
                    this.peek.hovered = Some(hovered.clone());
                } else if this.peek.hovered.as_deref() == Some(hovered.as_str()) {
                    this.peek.hovered = None;
                }
                if was != this.peek.hovered {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    this.row_mouse_down(&left, e, w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    this.row_mouse_down(&right, e, w, cx)
                }),
            )
            .on_click(
                cx.listener(move |this, e: &ClickEvent, _, cx| this.row_click(&clicked, e, cx)),
            );
        el = if self.in_bin() {
            // A Recycle Bin drag carries the items, which restore by ID
            // where they land (#1554, L:1554): never a move by path.
            let (pane, dragged) = (cx.entity().downgrade(), path.clone());
            el.on_drag(bin::TrashDrag::default(), move |d, pointer, _, cx| {
                let entries = pane.upgrade().map(|p| p.read(cx).bin_dragged(&dragged));
                d.begin(entries.unwrap_or_default());
                let picture = Some(picture.clone());
                cx.new(|_| drag_ghost::DragGhost::new(d.entries().len(), &name, picture, pointer))
            })
        } else {
            el.on_drag(
                EntryDrag::new(
                    is_dir,
                    self.client,
                    DragSource {
                        pane: cx.entity_id(),
                        miller: false,
                    },
                ),
                {
                    let (name, picture) = (name.clone(), picture.clone());
                    let (pane, dragged) = (cx.entity().downgrade(), path.clone());
                    move |d: &EntryDrag, pointer, _, cx| {
                        let paths = pane.upgrade().map(|p| p.read(cx).dragged_paths(&dragged));
                        d.begin(paths.unwrap_or_default(), cx);
                        let picture = Some(picture.clone());
                        cx.new(|_| {
                            drag_ghost::DragGhost::new(d.paths().len(), &name, picture, pointer)
                        })
                    }
                },
            )
            .external_drag_payload::<EntryDrag>(move |d, w, cx| {
                let viewer = d.source.pane;
                let payload =
                    drag_ghost::os_payload(d.paths(), &name, Some(&picture), viewer, w, cx);
                Some(payload)
            })
        };
        if let Some(target) = self.row_drop_target(pos, &path, is_dir) {
            // The Images view's tiles light their own shape.
            let tint = if self.state.shows_images() {
                0.
            } else {
                DROP_TINT
            };
            el = self.drop_into_tinted(el, target, tint, cx);
        }
        // During a marquee drag entries take no hover highlight (#1169).
        let marquee = self.marquee_active();
        let hover = tk.c(|t| t.hover);
        // `.file-item.selected` (#2261): soft accent fill (`--selected-fill`,
        // raised to `--selected-focus-fill` under the keyboard cursor),
        // uniform 1px border (overridden by `LayoutTokens::row_style`).
        let ring = self.ring_row == Some(pos);
        let row_radius = self.layout.as_ref().map_or(8.0, |lt| lt.row_style.radius);
        let row_rule = self
            .layout
            .as_ref()
            .filter(|_| self.state.drawn_view() != ViewMode::Tiles)
            .and_then(|lt| lt.row_style.rule);
        let sel_style = self.layout.as_ref().map(|lt| {
            if self.state.drawn_view() == ViewMode::Details {
                &lt.row_style.details_selected
            } else {
                &lt.row_style.other_selected
            }
        });
        let sel_bg = if ring {
            sel_style
                .and_then(|s| s.focus_bg)
                .map(hsla)
                .unwrap_or_else(|| tk.c(|t| t.selection_focus()))
        } else {
            sel_style
                .and_then(|s| s.bg)
                .map(hsla)
                .unwrap_or_else(|| tk.c(|t| t.selection()))
        };
        let sel_ring = sel_style.and_then(|s| s.ring).map(hsla);
        // The Images view's tiles show both on the picture.
        el = if self.state.shows_images() {
            el
        } else if selected {
            el.bg(sel_bg)
                .border_1()
                .border_color(sel_ring.unwrap_or_else(transparent_black))
                .rounded(tk.radius(row_radius))
        } else {
            el.border_1()
                .border_color(transparent_black())
                .rounded(tk.radius(row_radius))
                .when(!marquee, |el| el.hover(move |s| s.bg(hover)))
                .when_some(row_rule, |el, c| {
                    el.shadow(vec![BoxShadow {
                        color: hsla(c),
                        offset: point(px(0.), px(-1.)),
                        blur_radius: px(0.),
                        spread_radius: px(0.),
                        inset: true,
                    }])
                })
        };
        // They cover their boxes, so they draw their marks themselves.
        if !self.state.shows_images() {
            let copied = (AppState::get(cx).clipboard)
                .is_copied(&path)
                .then(|| self.copied_mark(&path, row_radius, tk));
            el = (el.children(copied)).children(self.focus_mark(pos, &path, selected, tk));
        }
        // Where this entry was painted, for marquee hit testing.
        let hits = self.marquee.hits.clone();
        let hit_path = path.clone();
        el = el.on_prepaint(move |bounds, window, _| {
            Self::record_hit(&hits, hit_path, bounds, window)
        });
        if self.cursor_pos() == Some(pos) {
            let slot = self.cursor_row.clone();
            el = el.on_prepaint(move |bounds, _, _| slot.set(Some(bounds)));
        }
        el
    }

    /// The ring on the entry under the keyboard cursor.
    fn focus_mark(
        &self,
        pos: usize,
        path: &str,
        selected: bool,
        tk: &Tokens,
    ) -> Option<AnyElement> {
        (self.ring_row == Some(pos)).then(|| self.focus_ring(path, selected, tk))
    }

    /// A copied entry's mark (`.in-clipboard:where(:not(.cut))`): in
    /// Details a faint blue wash under a 20% blue border
    /// (`FileItem.svelte`), in List and Tiles a 1px dashed accent outline
    /// inside the box (`ListView`/`ListColumnsView`/`TileSurface`).
    fn copied_mark(&self, path: &str, radius: f32, tk: &Tokens) -> AnyElement {
        let mark = div()
            .id(SharedString::from(format!("copied-{path}")))
            .test_support()
            .absolute()
            .inset_0()
            .border(px(1.))
            .rounded(tk.radius(radius));
        match self.state.drawn_view() {
            ViewMode::Details => mark
                .bg(Hsla::from(rgba(0x0078d40a)))
                .border_color(Hsla::from(rgba(0x0078d433))),
            _ => mark.border_dashed().border_color(tk.c(|t| t.accent)),
        }
        .into_any_element()
    }

    /// The keyboard focus ring (`.entry-item:focus-visible`, #2261): a 1px
    /// `--entry-focus-edge` outline at `-1px`, covering the entry's uniform
    /// 1px border and following its corners. Terminal's selected rows
    /// inset it inside the accent bar (`outline-offset: -3px`); open
    /// tile tabs leave their panel side open.
    fn focus_ring(&self, path: &str, selected: bool, tk: &Tokens) -> AnyElement {
        let sel_style = self.layout.as_ref().map(|lt| {
            if self.state.drawn_view() == ViewMode::Details {
                &lt.row_style.details_selected
            } else {
                &lt.row_style.other_selected
            }
        });
        let (edge_color, inset) = selected
            .then(|| sel_style.and_then(|s| s.focus_edge))
            .flatten()
            .unwrap_or((tk.t.entry_focus_edge(), 0.0));
        let row_radius = self.layout.as_ref().map_or(8.0, |lt| lt.row_style.radius);
        let tile_radius = if row_radius == 8.0 { 12.0 } else { row_radius };
        let offset = px(-1.0) + tk.px(inset);
        let tab = (self.state.drawn_view() == ViewMode::Tiles)
            .then(|| self.tile_model_sides().and_then(|s| s.get(path).copied()))
            .flatten();
        div()
            .id("focus-ring")
            .test_support()
            .absolute()
            .top(offset)
            .bottom(offset)
            .left(offset)
            .right(offset)
            .border_1()
            .border_color(hsla(edge_color))
            .when(tk.bevel.is_some(), |d| d.border_dashed())
            .rounded(tk.radius(if self.state.shows_images() {
                crate::domain::folder_tile::RADIUS
            } else if self.state.drawn_view() == ViewMode::Tiles {
                tile_radius
            } else {
                row_radius
            }))
            .map(|d| match tab {
                Some(crate::domain::tile_panels::BandSide::Above) => {
                    d.rounded_t(px(0.)).border_t_0()
                }
                Some(_) => d.rounded_b(px(0.)).border_b_0(),
                None => d,
            })
            .into_any_element()
    }

    /// Details rows: the peek tree's rows (entries and status rows) when
    /// one is projected, else the flat listing.
    fn details_row_count(&self) -> usize {
        match self.state.tree() {
            Some(tree) => tree.rows.rows.len(),
            None => self.state.len(),
        }
    }

    /// What view row `ix` shows: an entry (position, depth, expanded) or a
    /// status row.
    fn view_row(&self, ix: usize) -> Option<ViewRow<'_>> {
        match self.state.tree() {
            Some(tree) => Some(match tree.rows.rows.get(ix)? {
                PeekRow::Entry {
                    entry,
                    depth,
                    expanded,
                    is_dir,
                    ..
                } => ViewRow::Entry {
                    pos: *entry,
                    depth: *depth,
                    expanded: *expanded,
                    is_dir: *is_dir,
                },
                note => ViewRow::Note(note),
            }),
            None => {
                let is_dir = self.state.row(ix)?.is_dir();
                Some(ViewRow::Entry {
                    pos: ix,
                    depth: 0,
                    expanded: false,
                    is_dir,
                })
            }
        }
    }

    /// A row's peek decorations for `indent` per depth: carets (or the
    /// caret-less Open action on hover) while the pane can peek.
    #[allow(clippy::too_many_arguments)]
    fn peek_deco(
        &self,
        path: &str,
        depth: usize,
        expanded: bool,
        is_dir: bool,
        geometry: peek::CaretGeometry,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> NameDeco {
        let capability = self.state.capability();
        if capability == PeekCapability::None {
            return NameDeco::default();
        }
        let tree_row = self
            .state
            .tree()
            .and_then(|t| t.position_of(path).and_then(|pos| t.entry_row(pos)));
        let (toggle_key, can_peek) = match tree_row {
            Some(PeekRow::Entry { key, can_peek, .. }) => (key.as_str(), *can_peek),
            _ => (path, is_dir && folder_peek::can_peek_at(capability, depth)),
        };
        let carets = self.carets_shown(cx);
        let editing =
            matches!(&self.state.edit, Some(InlineEdit::Rename { path: p, .. }) if p == path);
        NameDeco {
            indent: depth as f32 * geometry.indent,
            slot: geometry.slot,
            caret: carets
                .then(|| can_peek.then(|| self.caret(toggle_key, expanded, geometry, tk, cx))),
            bold: expanded,
            trailing: (!carets && can_peek && !editing)
                .then(|| {
                    if crate::domain::entry_lineage::row_shows_peek_toggle(carets, is_dir, can_peek)
                    {
                        Some(self.caret(toggle_key, expanded, geometry, tk, cx))
                    } else if self.peek.hovered.as_deref() == Some(path) {
                        Some(self.open_action(path, geometry.open_margin, tk, cx))
                    } else {
                        None
                    }
                })
                .flatten(),
            selected: false,
            sel_ink: None,
            chip_at_end: false,
        }
    }

    fn render_details_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tk = Tokens::in_window(window, cx);
        let now_ms = AppState::now_ms();
        let creating = self.is_creating();
        let widths: Vec<f32> = (0..COLUMN_COUNT + self.plugin_columns.len())
            .map(|i| self.column_width(i))
            .collect();
        let shown = self.shown_columns(cx);
        let plugin_cells = self.plugin_cells(&range, &shown, window, cx);
        let peek = self.state.capability() != PeekCapability::None;
        let carets = self.carets_shown(cx);
        let row_h = self.state.row_metrics.details_row;
        let shows = |column| shown.iter().any(|&(_, c)| c == column);
        let (shows_resolution, shows_length, shows_opened) = (
            shows(Column::Resolution),
            shows(Column::Length),
            shows(Column::Opened),
        );
        self.ask_lengths(&range, shows_length, cx);
        range
            .map(|ix| {
                if creating && ix == 0 {
                    return self.render_create_row(&tk, cx);
                }
                let vix = if creating { ix - 1 } else { ix };
                let (pos, depth, expanded, is_dir) = match self.view_row(vix) {
                    Some(ViewRow::Entry {
                        pos,
                        depth,
                        expanded,
                        is_dir,
                        ..
                    }) => (pos, depth, expanded, is_dir),
                    Some(ViewRow::Note(note)) => {
                        return self
                            .peek_note(note, Some(vix), &tk, cx)
                            .unwrap_or_else(|| div().into_any_element())
                    }
                    None => return div().into_any_element(),
                };
                self.ask_empty(pos, cx);
                let Some(texts) = self.entry_texts(pos, now_ms, cx) else {
                    return div().into_any_element();
                };
                let selected = self.state.selection.is_selected(&texts.path);
                let editing = matches!(&self.state.edit, Some(InlineEdit::Rename { path, .. }) if *path == texts.path);
                let tk = self.entry_tokens(&tk, selected, editing);
                let mut deco = self.peek_deco(
                    &texts.path,
                    depth,
                    expanded,
                    is_dir,
                    peek::CaretGeometry::DETAILS,
                    &tk,
                    cx,
                );
                let row_style = self.layout.as_ref().map(|lt| &lt.row_style);
                let sel_ink = selected
                    .then(|| row_style.and_then(|rs| rs.details_selected.fg))
                    .flatten();
                let cell_fg = sel_ink
                    .map(hsla)
                    .or_else(|| selected.then(|| tk.c(|t| t.selected_muted())));
                let row_inset = row_style.map_or(0.0, |rs| rs.inset);
                let name_size = row_style.map_or(13.0, |rs| rs.details_font_size);
                let cell_size = row_style.map_or(11.0, |rs| rs.cell_font_size);
                let cell_mono = row_style.is_some_and(|rs| rs.cell_mono);
                let mono = self
                    .layout
                    .as_ref()
                    .filter(|_| cell_mono)
                    .map(|lt| crate::ui::layout::mono_font(lt, cx));
                deco.selected = selected;
                deco.sel_ink = sel_ink;
                deco.chip_at_end = true;
                let name = self.name_cell_with(pos, &texts, editing, &tk, deco, cx);
                let guides = if peek {
                    self.guides(vix, carets, if carets { 30.0 } else { 26.0 }, folder_peek::DETAILS_INDENT, row_h, &tk)
                } else {
                    Vec::new()
                };
                let row = self
                    .row_shell(pos, &texts, selected, &tk, cx)
                    // `.file-item`: the whole list width, the list's pitched
                    // `row_h` (32px, 26px Terminal, 22px Compact, 58px with row
                    // thumbnails).
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(tk.px(DETAILS_INSET_LEFT))
                    .pr(tk.px(DETAILS_INSET))
                    .children(guides)
                    .child(
                        // `.name-details`: 13px regular (12px Compact), Inter.
                        div()
                            .w(tk.px(widths[0]))
                            .flex_none()
                            .overflow_hidden()
                            .text_size(tk.text_px(name_size))
                            .child(name),
                    );
                let lazy = LazyCells {
                    resolution: shows_resolution
                        .then(|| self.resolution_of(pos, &texts, cx))
                        .flatten(),
                    length: if shows_length {
                        self.length_of(pos, &texts, cx)
                    } else {
                        String::new()
                    },
                    opened: shows_opened
                        .then(|| self.opened_of(&texts, now_ms, cx))
                        .flatten(),
                };
                let plugin_values = plugin_cells.get(&texts.path);
                let row = shown.iter().skip(1).fold(row, |row, &(i, col)| {
                    let Column::Plugin(k) = col else {
                        return row.child(detail_cell(
                            col,
                            &texts,
                            &lazy,
                            widths[i],
                            cell_size,
                            mono.as_ref(),
                            cell_fg,
                            &tk,
                        ));
                    };
                    let value = plugin_values
                        .and_then(|v| v.get(&k))
                        .cloned()
                        .flatten();
                    row.child(plugin_cell(
                        &self.plugin_columns[k].key,
                        &texts.path,
                        value,
                        widths[i],
                        cell_size,
                        cell_fg,
                        &tk,
                    ))
                });
                if row_inset > 0.0 {
                    // The inset gutter resolves like the row it frames under
                    // a drag (`spring-rows.ts`' Details row wrapper).
                    let target = self.gutter_drop_target(pos, cx);
                    let wrapper = div().size_full().px(tk.px(row_inset)).child(row);
                    self.spring_zone(wrapper, texts.path.clone(), Zone::Gutter(target), cx)
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect()
    }

    /// Makes `el` a drop target that moves (or with the copy modifier,
    /// copies) dragged entries into `target`.
    fn drop_into<E: InteractiveElement + StatefulInteractiveElement + Styled + ParentElement>(
        &self,
        el: E,
        target: String,
        cx: &mut Context<Self>,
    ) -> E {
        self.drop_into_tinted(el, target, DROP_TINT, cx)
    }

    /// [`Self::drop_into`], lit by `percent` of the accent.
    fn drop_into_tinted<
        E: InteractiveElement + StatefulInteractiveElement + Styled + ParentElement,
    >(
        &self,
        el: E,
        target: String,
        percent: f32,
        cx: &mut Context<Self>,
    ) -> E {
        // While a drag runs, a point on a drop target is in the folder it
        // drops into (lesson 1242: identity, not geometry).
        let el = self.spring_zone(el, target.clone(), Zone::Target, cx);
        let tint = move |s: StyleRefinement, cx: &App| {
            s.bg(Tokens::get(cx).c(|t| t.accent.mix_transparent(percent)))
        };
        // A folder dragged over its own row cannot drop into itself.
        let native = crate::domain::wire::native(&target);
        let el = el
            .drag_over::<EntryDrag>(move |s, drag, _, cx| {
                if drag.paths().contains(&native) {
                    s
                } else {
                    tint(s, cx)
                }
            })
            .drag_over::<bin::TrashDrag>(move |s, _, _, cx| tint(s, cx))
            .drag_over::<ExternalPaths>(move |s, _, _, cx| tint(s, cx));
        let pane = cx.weak_entity();
        folder_drop(el, false, move |_, _, _, _| {
            Some((pane.upgrade()?, target.clone()))
        })
    }

    /// A new folder or file is being named in the list (`isCreatingFolder`).
    pub(super) fn is_creating(&self) -> bool {
        matches!(self.state.edit, Some(InlineEdit::Create { .. }))
    }

    /// The create row's icon at `size` and the error its last submit met.
    pub(super) fn create_parts(
        &self,
        size: f32,
        tk: &Tokens,
        cx: &App,
    ) -> (AnyElement, Option<String>) {
        let is_dir = matches!(
            self.state.edit,
            Some(InlineEdit::Create { is_dir: true, .. })
        );
        let icon = entry_icon(
            tk,
            if is_dir { "folder" } else { "file" },
            is_dir,
            false,
            false,
            size,
            cx,
        )
        .into_any_element();
        let error = self
            .state
            .edit
            .as_ref()
            .and_then(|e| e.error())
            .map(str::to_string);
        (icon, error)
    }

    pub(super) fn create_error(error: String, tk: &Tokens) -> Div {
        div()
            .text_size(tk.text_px(11.))
            .text_color(tk.c(|t| t.critical))
            .whitespace_nowrap()
            .child(error)
    }

    /// The create row's box (`.inline-new-folder`): a real row's box,
    /// uniform 1px border included, tinted with the accent (15%).
    fn create_shell(&self, tk: &Tokens) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let radius = self.layout.as_ref().map_or(8.0, |lt| lt.row_style.radius);
        div()
            .id("create-row")
            .test_support()
            .relative()
            .w_full()
            .flex()
            .items_center()
            .border_1()
            .border_color(transparent_black())
            .rounded(tk.radius(radius))
            .bg(tk.c(|t| t.accent.mix_transparent(15.0)))
    }

    /// The create row's name cell, laid out as a real row's
    /// (`name_cell_with`, #2054): the caret gutter while carets show, the
    /// same icon box (48px with row thumbnails), and the editor where the
    /// name starts. In the List flow the error overlays the slot below.
    fn create_cell(
        &self,
        geometry: peek::CaretGeometry,
        error_below: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Div {
        let metrics = self.state.row_metrics;
        let (icon, error) = self.create_parts(metrics.icon_glyph, tk, cx);
        let carets = self.state.capability() != PeekCapability::None && self.carets_shown(cx);
        let error = error.map(|e| Self::create_error(e, tk));
        let (inline, below) = if error_below {
            (None, error)
        } else {
            (error, None)
        };
        div()
            .flex()
            .items_center()
            .gap(tk.px(self.row_icon_gap()))
            .w_full()
            .min_w_0()
            .when(carets, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(tk.px(geometry.slot.0))
                        .mr(tk.px(geometry.slot.1)),
                )
            })
            .child(
                div()
                    .id("create-icon")
                    .test_support()
                    .flex_none()
                    .size(tk.px(metrics.icon_box))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.editor_anchor(tk))
                    .children(inline),
            )
            .children(below.map(|e| {
                e.absolute()
                    .top_full()
                    .left(tk.px(8.))
                    .bg(tk.c(|t| t.control_fill.over(t.background)))
            }))
    }

    /// Details' create row (`variant="details"`): `.file-item`'s height and
    /// insets, the editor inside the Name column.
    fn render_create_row(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let name_size = self
            .layout
            .as_ref()
            .map_or(13.0, |lt| lt.row_style.details_font_size);
        let cell = self.create_cell(peek::CaretGeometry::DETAILS, false, tk, cx);
        self.create_shell(tk)
            .h_full()
            .pl(tk.px(DETAILS_INSET_LEFT))
            .pr(tk.px(DETAILS_INSET))
            .child(
                div()
                    .w(tk.px(self.column_width(0)))
                    .flex_none()
                    .overflow_hidden()
                    .text_size(tk.text_px(name_size))
                    .child(cell),
            )
            .into_any_element()
    }

    /// `InlineNewFolder variant="list"`: List's create row in the first
    /// slot, `.list-entry`'s box (26px centred in the 30px slot), the error
    /// overlaid below in the column flow instead of widening the slot. In
    /// the classic grid it is `.list-inline-new-folder`'s `padding: 4px
    /// 8px; height: auto` box at its slot's top, round its 24px field or
    /// thumbnail (34px, 58 with thumbnails; PIX-4(m)).
    pub(super) fn render_list_create_row(
        &self,
        flow: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = self.state.row_metrics;
        let cell = self.create_cell(peek::CaretGeometry::LIST, flow, tk, cx);
        self.create_shell(tk)
            .map(|d| {
                if flow {
                    d.h(tk.px(metrics.list_entry))
                        .my(tk.px((metrics.list_slot - metrics.list_entry) / 2.0))
                } else {
                    d.h(tk.px(metrics.list_classic_entry.max(CLASSIC_CREATE_ROW)))
                }
            })
            .pl(tk.px(10.))
            .pr(tk.px(8.))
            .text_size(tk.text_px(13.))
            .child(cell)
            .into_any_element()
    }

    fn render_header(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sort = self.state.sort();
        let meta = self.state.meta_sort();
        // `.column-headers`: 6px/(16px + --layout-row-inset) padding on the
        // layout's header fill over a hairline; overridden for Compact / Terminal.
        let header = self.marquee.header.clone();
        let header_h = self.details_header_h.clone();
        let ch = self.layout.as_ref().map(|lt| &lt.column_header);
        let row_inset = self.layout.as_ref().map_or(0.0, |lt| lt.row_style.inset);
        let min_h = ch.map_or(0.0, |c| c.min_height);
        let pad_y = ch.map_or(6.0, |c| c.pad_y);
        let btn_pad_y = ch.map_or(4.0, |c| c.button_pad_y);
        let btn_radius = ch.map_or(3.0, |c| c.button_radius);
        let btn_bold = ch.is_none_or(|c| c.bold);
        let caps = ch.is_none_or(|c| c.caps);
        let hdr_mono = self
            .layout
            .as_ref()
            .filter(|lt| lt.column_header.mono)
            .map(|lt| crate::ui::layout::mono_font(lt, cx));
        let hdr_bg = ch
            .and_then(|c| c.fill)
            .map(hsla)
            .unwrap_or_else(|| tk.c(|t| t.background));
        let hdr_rule = ch
            .and_then(|c| c.rule)
            .map(hsla)
            .unwrap_or_else(|| tk.c(|t| t.divider.over(t.background)));
        div()
            .id("details-header")
            .test_support()
            .on_prepaint(move |bounds, window, _| {
                header.set(Some(bounds));
                // The rows' scrollbar starts below it.
                if header_h.replace(bounds.size.height) != bounds.size.height {
                    crate::ui::redraw_after_frame(window);
                }
            })
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .when(min_h > 0.0, |d| d.min_h(tk.px(min_h)))
            .py(tk.px(pad_y))
            .px(tk.px(DETAILS_INSET + row_inset))
            .bg(hdr_bg)
            .border_b_1()
            .border_color(hdr_rule)
            .when_some(tk.bevel, |d, b| {
                d.border_b_0().shadow(crate::ui::bevel::edge(
                    crate::ui::bevel::Edge::Raised,
                    &b,
                    tk,
                ))
            })
            // A right-click anywhere on the header opens the column menu,
            // not the folder's menu.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    this.focus.focus(w, cx);
                    cx.emit(PaneEvent::Activated);
                    this.open_column_menu(e.position, w, cx);
                }),
            )
            .children(self.shown_columns(cx).into_iter().map(|(i, col)| {
                let (active, direction) = match meta {
                    Some((field, direction)) => (self.meta_sort_of(col) == Some(field), direction),
                    None => (col.sort_field() == Some(sort.field), sort.direction),
                };
                let primary = tk.c(|t| t.text_primary);
                let hover = tk.c(|t| t.hover.over(t.background));
                let label = self.column_label(col);
                let label = if caps {
                    label.to_uppercase()
                } else {
                    label.to_string()
                };
                let sorts = col.sort_field().is_some() || self.meta_sort_of(col).is_some();
                let button = div()
                    .id(SharedString::from(format!(
                        "col-{}",
                        self.column_label(col)
                    )))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .px(tk.px(8.))
                    // Compact's `[data-region="column-header"] button`
                    // padding misses Type's `<div>`.
                    .py(tk.px(if sorts { btn_pad_y } else { 4. }))
                    .rounded(tk.radius(btn_radius))
                    .text_size(tk.text_px(11.))
                    // `.column-header { letter-spacing:
                    // var(--letter-spacing-wide) }` on the `<button>` (the
                    // layouts keep it).
                    .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
                    .when_some(hdr_mono.clone(), |d, f| d.font_family(f))
                    // A `<button>` keeps the UA's `line-height: normal`, a
                    // `<div>` the body's 1.5 (PIX-4(g)).
                    .line_height(if sorts {
                        tk.px(crate::domain::dialog::webkit_normal_line(11., tk.scale))
                            .into()
                    } else {
                        relative(1.5)
                    })
                    .font_weight(if btn_bold {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active || tk.bevel.is_some() {
                        primary
                    } else {
                        tk.c(|t| t.text_tertiary)
                    })
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(label.clone().test_text(label)),
                    )
                    .when(active, |d| {
                        d.child(
                            div().opacity(0.7).child(
                                Icon::new(if direction == SortDirection::Asc {
                                    IconName::ArrowUp
                                } else {
                                    IconName::ArrowDown
                                })
                                .with_size(tk.px(10.)),
                            ),
                        )
                    })
                    .when(sorts, |d| {
                        d.cursor_pointer()
                            .relative()
                            .hover(move |s| s.bg(hover).text_color(primary))
                    });
                // A sorting column's header is a `<button>` (Type is a
                // `<div>`): a Tab stop ahead of its
                // separator, pressed by Enter and Space.
                let button: AnyElement = if sorts {
                    let pane = cx.weak_entity();
                    let (field, meta) = (col.sort_field(), self.meta_sort_of(col));
                    let press: crate::ui::keyed::Press = std::rc::Rc::new(move |_, cx| {
                        pane.update(cx, |this, cx| {
                            match (field, meta) {
                                (Some(f), _) => this.sort_by(f, cx),
                                (None, Some(m)) => this.sort_by_meta(m, cx),
                                (None, None) => {}
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                    let stop = crate::ui::keyed::Stop {
                        id: format!("col-header-{i}").into(),
                        radius: tk.px(btn_radius),
                        keys: crate::ui::keyed::Keys::Button,
                        click: true,
                    };
                    crate::ui::keyed::control(button, stop, press, tk, window, cx)
                        .into_any_element()
                } else {
                    button.into_any_element()
                };
                // `.column-resize-handle::after` (#1644, #1925, #2260): the
                // hairline grows into ResizeHandle's accent bar on drag, focus
                // or after `--resize-hover-delay`, instead of a translucent
                // block.
                let resize_tok = self.layout.as_ref().map(|lt| &lt.resize);
                let dragging = matches!(self.resize_origin, Some((col, _, _)) if col == i);
                let focused = self.separator_ring == Some(i);
                let hovered = self.column_hover == Some(i) && self.column_hover_delay.lit();
                let active_sep = dragging || focused || hovered;
                let sep_width = if active_sep {
                    resize_tok.map_or(3.0, |r| r.active_width)
                } else {
                    resize_tok.map_or(1.0, |r| r.rest_width)
                };
                let sep_color = if dragging {
                    resize_tok.map_or(tk.t.accent, |r| r.dragging)
                } else if active_sep {
                    resize_tok.map_or(tk.t.accent, |r| r.hot)
                } else {
                    tk.bevel
                        .map_or_else(|| header_separator(&tk.t), |b| b.shade)
                };
                let sep_left = px(4.0 - (sep_width - 1.0) / 2.0);
                div()
                    .id(SharedString::from(format!("col-cell-{i}")))
                    .test_support()
                    .relative()
                    .flex()
                    .items_center()
                    .w(tk.px(self.column_width(i)))
                    .flex_none()
                    .child(button)
                    // Resize hit strip centred on the column edge, wider
                    // than its drawn hairline (#1644, #1925, #2260).
                    .child(
                        div()
                            .id(SharedString::from(format!("resize-{i}")))
                            .test_support()
                            .absolute()
                            .right(px(-4.))
                            .top_0()
                            .h_full()
                            .w(px(8.))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .on_hover(cx.listener(move |this, &over, _, cx| {
                                if over {
                                    this.column_hover = Some(i);
                                    this.column_hover_delay.set(
                                        true,
                                        |p: &mut Self| &mut p.column_hover_delay,
                                        cx,
                                    );
                                } else if this.column_hover == Some(i) {
                                    this.column_hover = None;
                                    this.column_hover_delay.set(
                                        false,
                                        |p: &mut Self| &mut p.column_hover_delay,
                                        cx,
                                    );
                                }
                            }))
                            // The hairline, inset 20% top and bottom at rest,
                            // full height and `--resize-active-width` when hot.
                            .child(
                                div()
                                    .id(("col-sep", i))
                                    .test_support()
                                    .absolute()
                                    .left(sep_left)
                                    .when(active_sep, |d| d.top_0().bottom_0())
                                    .when(!active_sep, |d| {
                                        d.top(relative(0.2)).bottom(relative(0.2))
                                    })
                                    .w(px(sep_width))
                                    .rounded(px(2.))
                                    .bg(hsla(sep_color)),
                            )
                            // Etched beside it, the lit side of the groove.
                            .when_some(tk.bevel.filter(|_| !active_sep), |d, b| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(sep_left + px(1.))
                                        .top(relative(0.2))
                                        .bottom(relative(0.2))
                                        .w(px(1.))
                                        .bg(hsla(b.light)),
                                )
                            })
                            .track_focus(&self.column_focus[i])
                            .when(self.separator_ring == Some(i), |el| {
                                el.child(
                                    div()
                                        .id(("col-sep-ring", i))
                                        .test_support()
                                        .absolute()
                                        .inset_0()
                                        .border(tk.px(2.))
                                        .border_color(tk.c(|t| t.focus_stroke)),
                                )
                            })
                            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                                let m = &e.keystroke.modifiers;
                                if m.alt || m.control || m.platform {
                                    return;
                                }
                                let Some(width) = width_from_key(
                                    this.column_width(i),
                                    &e.keystroke.key,
                                    this.column_at(i).min_width(),
                                    COLUMN_MAX_WIDTH,
                                ) else {
                                    return;
                                };
                                // A key retires any drag first, so its
                                // samples cannot move this column.
                                this.resize_origin = None;
                                this.set_column_width(i, width);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.resize_origin =
                                        Some((i, f32::from(e.position.x), this.column_width(i)));
                                    cx.stop_propagation();
                                }),
                            )
                            .on_drag(ColumnResize(i), |_, _, _, cx| cx.new(|_| EmptyDrag)),
                    )
            }))
    }

    /// The grid's full width in design pixels: every column plus the row
    /// insets and 1px left/right borders (#2261).
    fn details_width(&self, cx: &App) -> f32 {
        self.shown_columns(cx)
            .iter()
            .map(|&(i, _)| self.column_width(i))
            .sum::<f32>()
            + DETAILS_INSET_LEFT
            + DETAILS_INSET
            + 2.0 * ROW_BORDER
    }

    /// The Details columns the settings show, with their index in
    /// [`Column::ALL`]; Name always first.
    fn shown_columns(&self, cx: &App) -> Vec<(usize, Column)> {
        let settings = &AppState::get(cx).settings;
        let visibility = settings.column_visibility;
        let plugins = self.plugin_columns.iter().enumerate().filter(|(_, c)| {
            crate::domain::details_columns::plugin_column_shown(
                &settings.plugin_column_visibility,
                &c.key,
            )
        });
        let has_prompt = self.state.lineage_labels().is_some();
        Column::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, c)| {
                if *c == Column::Prompt && !has_prompt {
                    return false;
                }
                visibility.shows(*c)
            })
            .chain(plugins.map(|(k, _)| (COLUMN_COUNT + k, Column::Plugin(k))))
            .collect()
    }

    fn column_label(&self, col: Column) -> String {
        match col {
            Column::Plugin(k) => self
                .plugin_columns
                .get(k)
                .map(|c| c.label.clone())
                .unwrap_or_default(),
            // The Recycle Bin's date is its deletion and its type column
            // the original location (`DetailsView.svelte`'s `inTrash`).
            Column::Date if self.in_bin() => "Date deleted".into(),
            Column::Type if self.in_bin() => "Original location".into(),
            other => other.label().to_string(),
        }
    }

    /// The shown plugin columns' values for the entry rows of `range`, by
    /// path and plugin column index; their owners start any jobs the rows
    /// need (`ui::plugins::column_cells`).
    fn plugin_cells(
        &self,
        range: &std::ops::Range<usize>,
        shown: &[(usize, Column)],
        window: &Window,
        cx: &mut App,
    ) -> std::collections::HashMap<String, std::collections::HashMap<usize, Option<String>>> {
        let ks: Vec<usize> = shown
            .iter()
            .filter_map(|&(_, c)| match c {
                Column::Plugin(k) => Some(k),
                _ => None,
            })
            .collect();
        if ks.is_empty() {
            return Default::default();
        }
        let rows = self.entries_in(range);
        let (own, ai): (Vec<usize>, Vec<usize>) = ks
            .iter()
            .copied()
            .partition(|&k| self.plugin_columns[k].cells != Cells::Agent);
        let keys: Vec<String> = ai
            .iter()
            .map(|&k| self.plugin_columns[k].key.clone())
            .collect();
        let listing = || {
            let Some(listing) = self.state.listing() else {
                return Vec::new();
            };
            let arena = listing.arena();
            (0..arena.len() as u32)
                .filter_map(|i| arena.row(i))
                .map(|r| column_entry(&r))
                .collect()
        };
        let request = crate::ui::ai::columns::CellRequest {
            columns: &keys,
            rows: &rows,
            folder: self.state.path(),
            listing: &listing,
            window: window.window_handle(),
        };
        let values = if ai.is_empty() {
            vec![Vec::new(); rows.len()]
        } else {
            crate::ui::ai::columns::cells(&request, cx)
        };
        let own: Vec<(usize, Vec<Option<String>>)> = own
            .into_iter()
            .map(|k| {
                let texts = match &self.plugin_columns[k].cells {
                    Cells::Agent => Vec::new(),
                    Cells::Fixed(f) => (rows.iter())
                        .map(|row| f.cell(&row.name).map(str::to_string))
                        .collect(),
                    Cells::Backend(b) => {
                        let folder = self.state.path();
                        (crate::ui::plugin_columns::answers(b, &rows, folder, cx).into_iter())
                            .map(|a| Some(a?.text.clone()).filter(|t| !t.is_empty()))
                            .collect()
                    }
                };
                (k, texts)
            })
            .collect();
        rows.iter()
            .zip(values)
            .enumerate()
            .map(|(at, (row, values))| {
                let mut cells: std::collections::HashMap<usize, Option<String>> =
                    ai.iter().copied().zip(values).collect();
                for (k, texts) in &own {
                    cells.insert(*k, texts.get(at).cloned().flatten());
                }
                (row.path.clone(), cells)
            })
            .collect()
    }

    fn render_details(
        &mut self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let creating = self.is_creating();
        let count = self.details_row_count() + usize::from(creating);
        // Rows and header share one horizontal scroller: a pane narrower
        // than the grid scrolls sideways instead of clipping the last
        // columns (`.details-view { min-width: fit-content }`).
        // The rows' vertical bar sits at the pane's right edge below the
        // header, outside the sideways scroller so it never scrolls away.
        let header_h = self.details_header_h.get();
        // Both gutters from the grid's size against the measured list area
        // (which no gutter changes), so they cannot feed back on each other.
        let area = self.list_bounds.get().size;
        let (v_gutter, h_gutter) = crate::ui::scrollbar::gutters(
            (
                self.details_width(cx) * tk.scale,
                (count as f32 * self.state.row_metrics.details_row + self.clipboard_room)
                    * tk.scale,
            ),
            (f32::from(area.width), f32::from(area.height - header_h)),
            tk.scrollbar().gutter * tk.scale,
        );
        let (corner, square) = crate::ui::scrollbar::corner(v_gutter && h_gutter, tk);
        let bars = div()
            .absolute()
            .inset_0()
            // The header's own end over the vertical bar, which the sideways
            // scroller stops short of.
            .when_some(tk.bevel.filter(|_| v_gutter && h_gutter), |d, b| {
                d.child(
                    crate::ui::bevel::raised(div(), &b, tk)
                        .absolute()
                        .top_0()
                        .right_0()
                        .w(corner)
                        .h(header_h),
                )
            })
            .child(square)
            .child(
                div()
                    .absolute()
                    .top(header_h)
                    .bottom(corner)
                    .left_0()
                    .right_0()
                    .child(crate::ui::scrollbar::vertical(
                        "details-vbar",
                        &self.rows_scroll,
                        tk,
                    )),
            )
            .child(div().absolute().inset_0().right(corner).child(
                crate::ui::scrollbar::horizontal("details-hbar", &self.details_hscroll, tk),
            ));
        // The vertical bar's gutter keeps rows short of the bar, which owns
        // the presses there. A grid that fits takes it out of the rows' port
        // alone, so the header runs on over it, as the WebView's sticky
        // header spans the `.virtual-viewport` whose bar sits below it
        // (PIX-4(k)); a wider grid takes it out of the sideways scroller, so
        // rows scrolled sideways never pass under the bar.
        let gutter = if v_gutter {
            tk.px(tk.scrollbar().gutter)
        } else {
            px(0.)
        };
        let (scroller_gutter, port_gutter) = if h_gutter {
            (gutter, px(0.))
        } else {
            (px(0.), gutter)
        };
        let grid = div()
            .id("details-scroll")
            .test_support()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right(scroller_gutter)
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.details_hscroll)
            .child(
                div()
                    .id("details-grid")
                    .test_support()
                    .flex()
                    .flex_col()
                    .h_full()
                    .w_full()
                    .min_w(tk.px(self.details_width(cx)))
                    .child(self.render_header(tk, window, cx))
                    .child(
                        // The rows' port: `::-webkit-scrollbar` takes its
                        // gutter from the scrollport, so rows stop short of
                        // the horizontal bar. A margin on a clipping box,
                        // not padding: a uniform list clips to its padding
                        // box, so rows scrolled past the bottom would still
                        // paint under the bar.
                        div()
                            .id("details-rows-port")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .mr(port_gutter)
                            .overflow_hidden()
                            .relative()
                            .when(h_gutter, |d| d.mb(tk.px(tk.scrollbar().gutter)))
                            .child(self.scroller_probe())
                            .child(
                                // A sideways wheel or swipe belongs to the
                                // grid's horizontal scroller; unrestricted,
                                // GPUI turns it into a vertical scroll of
                                // the rows.
                                // Rows on WebKit's fractional pitch, each on
                                // its snapped edges (44.8px at 140%, PIX-3(a)).
                                axis_locked(
                                    uniform_list(
                                        "details-rows",
                                        count,
                                        cx.processor(|this, range, window, cx| {
                                            this.render_details_rows(range, window, cx)
                                        }),
                                    )
                                    .item_pitch(
                                        px(0.),
                                        px(self.state.row_metrics.details_row * tk.scale),
                                    ),
                                )
                                .track_scroll(&self.rows_scroll)
                                .size_full()
                                .pb(tk.px(self.clipboard_room)),
                            ),
                    ),
            )
            .on_drag_move::<ColumnResize>(cx.listener(
                |this, e: &DragMoveEvent<ColumnResize>, _, cx| {
                    if let Some((i, start_x, start_w)) = this.resize_origin {
                        // Hiding the dragged column retires its drag; the
                        // width it reached stays (`useColumnResize`).
                        if !this.shown_columns(cx).iter().any(|&(c, _)| c == i) {
                            this.resize_origin = None;
                            return;
                        }
                        let delta = f32::from(e.event.position.x) - start_x;
                        let scale = Tokens::get(cx).scale;
                        let width = (start_w + delta / scale)
                            .clamp(this.column_at(i).min_width(), COLUMN_MAX_WIDTH);
                        this.set_column_width(i, width);
                        cx.notify();
                    }
                },
            ));
        div()
            .relative()
            .size_full()
            .child(grid)
            .child(bars)
            .into_any_element()
    }

    /// Runs the removable-drive fold over the listed path and the platform's
    /// drives (`AppState::drives`, kept current by `ui::drives`).
    fn sync_drive(&mut self, cx: &App) {
        use crate::domain::removable_drive::{drive_state, MountedDrive};
        use explorer_platform::files::drives::DriveKind;
        let drives: Vec<MountedDrive> = AppState::get(cx)
            .drives
            .iter()
            .map(|d| MountedDrive {
                root: d.path.clone(),
                removable: matches!(d.kind, DriveKind::Removable | DriveKind::Unknown),
            })
            .collect();
        let (root, gone) = drive_state(self.removable_root.as_deref(), self.state.path(), &drives);
        self.removable_root = root;
        self.drive_gone = gone;
    }

    /// The list's contents laid out in `size`, the size layout gave it.
    fn render_body(
        &mut self,
        size: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let origin = self.list_bounds.get().origin;
        self.list_bounds.set(Bounds { origin, size });
        self.device_scale = window.scale_factor();
        if size != self.seen_viewport {
            self.seen_viewport = size;
            if self.reveal_owner.as_deref() == Some(self.state.path()) {
                self.reveal_cursor();
            }
        }
        let tk = Tokens::in_window(window, cx);
        match self.render_placeholder(&tk, window, cx) {
            Some(p) => p,
            None if self.holds_for_file_view() => div().size_full().into_any_element(),
            None if self.state.shows_file_view() => self.render_file_view(&tk, cx),
            None if self.state.shows_images() => self.render_photos(&tk, cx),
            None => match self.state.drawn_view() {
                ViewMode::Details => self.render_details(&tk, window, cx),
                ViewMode::List => self.render_list(&tk, cx),
                ViewMode::Tiles | ViewMode::Images => self.render_tiles(&tk, window, cx),
            },
        }
    }

    /// Whether the list shows a message (error, loading, empty) instead of
    /// entries; `render_placeholder`'s conditions.
    fn shows_placeholder(&self) -> bool {
        self.drive_gone
            || self.state.error().is_some()
            || self.state.listing().is_none()
            || (self.state.is_empty() && self.state.edit.is_none() && !self.state.shows_file_view())
    }

    /// True when this pane renders inline Miller columns or an inline SCM panel
    /// to the left of its file list.
    pub(crate) fn has_inline_left(&self, cx: &App) -> bool {
        (!self.miller_hoisted && !self.miller_specs(cx).is_empty()) || self.scm_panel(cx).is_some()
    }

    /// The column header's fill, while one runs along the pane's whole top:
    /// not beside Miller columns or the SCM panel.
    pub(super) fn header_fill(&self, cx: &App) -> Option<crate::domain::theme::Rgba> {
        let listed = (self.miller_hoisted || self.miller_specs(cx).is_empty())
            && self.scm_panel(cx).is_none()
            && !self.shows_placeholder()
            && self.graph().is_none()
            && !self.holds_for_file_view()
            && !self.state.shows_file_view();
        self.layout
            .as_ref()
            .filter(|_| listed && self.state.drawn_view() == ViewMode::Details)?
            .column_header
            .fill
    }

    fn render_placeholder(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let msg = |title: &str,
                   body: Option<String>,
                   back: bool,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(tk.px(8.))
                .text_color(tk.c(|t| t.text_secondary))
                .child(
                    Icon::new(IconName::FolderOpen)
                        .with_size(tk.px(48.))
                        .text_color(tk.c(|t| t.text_tertiary)),
                )
                .child(
                    div()
                        .text_size(tk.text_px(14.))
                        .child(SharedString::from(title.to_string()).test_text(title.to_string())),
                )
                .children(body.map(|b| {
                    div()
                        .text_size(tk.text_px(12.))
                        .child(SharedString::from(b.clone()).test_text(b))
                }))
                .when(back, |d| d.child(self.go_back_button(tk, window, cx)))
                .into_any_element()
        };
        // The drive-gone state wins over a listing error or a load still
        // pending on the vanished drive (`FileList.svelte`'s first branch).
        // `fadeIn` (AUD-7) on the drive-gone, error and empty states, once
        // per state and path: any other draw ends the state.
        let now = cx.background_executor().now();
        let previous = self.status_shown.take();
        let fade = |el: AnyElement, id: &'static str| {
            let path = self.state.path();
            let since = match &previous {
                Some((was, at, since)) if *was == id && at == path => *since,
                _ => now,
            };
            self.status_shown.set(Some((id, path.to_string(), since)));
            crate::ui::motion::fade_in_after(
                div().size_full().child(el),
                id,
                crate::ui::motion::STATUS_FADE,
                now - since,
                ease_out_quint(),
            )
        };
        if self.drive_gone {
            return Some(fade(self.drive_gone_state(tk, window, cx), "drive-gone-in"));
        }
        if let Some(err) = self.state.error() {
            let body = match err {
                // The listing's own error names the path (`Path not
                // found: …`, explorer-core's `CoreError::NotFound`), as the
                // WebView's `.error-message` shows it.
                LoadError::NotFound => format!("Path not found: {}", self.state.path()),
                LoadError::Other(m) => m.clone(),
            };
            return Some(fade(
                msg(err.title(), Some(body), true, window, cx),
                "error-state-in",
            ));
        }
        if self.loading_reveal.1 {
            return Some(self.loading_state(tk));
        }
        // `FileList.svelte` draws nothing until `showLoadingSpinner`.
        if self.state.listing().is_none() {
            return Some(div().size_full().into_any_element());
        }
        if self.state.is_empty() && self.state.edit.is_none() {
            if !self.state.filter().is_empty() {
                return Some(fade(
                    msg("No items match the filter", None, false, window, cx),
                    "empty-state-in",
                ));
            }
            return Some(fade(self.empty_state(tk, window, cx), "empty-state-in"));
        }
        None
    }

    /// `FileList.svelte`'s loading `.status` (AUD-8b): the 24px ring over
    /// "Loading..." at the body size in the secondary colour, 12px apart.
    fn loading_state(&self, tk: &Tokens) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(tk.px(12.))
            .text_size(tk.text_px(14.))
            .text_color(tk.c(|t| t.text_secondary))
            .child(crate::ui::spinner::spinner(
                "folder-loading-spinner",
                crate::ui::spinner::Size::Folder,
                tk,
            ))
            .child("Loading...".test_text("Loading..."))
            .into_any_element()
    }

    /// `FileList.svelte`'s `.status.drive-gone-state` (`windows-fixes.spec.ts`):
    /// the pane's removable drive was unplugged or ejected. The 48px struck
    /// drive in the caution text colour, "Removable drive removed" (500,
    /// primary), the caption (secondary, at most 300px wide) and the Go back
    /// pill, 12px apart.
    fn drive_gone_state(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = crate::ui::icons::rgb_hex(tk.t.status_text.caution.over(tk.t.background));
        let drive = crate::ui::icons::Artwork::Markup {
            key: format!("drive-gone:{ink}"),
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48" fill="none"><rect x="6" y="14" width="36" height="20" rx="3" stroke="{ink}" stroke-width="2" opacity="0.4"/><circle cx="34" cy="24" r="2" fill="{ink}"/><path d="M10 8L38 40" stroke="{ink}" stroke-width="2.5" stroke-linecap="round"/></svg>"#
            ),
        };
        div()
            .id("drive-gone-state")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(tk.px(12.))
            .text_size(tk.text_px(14.))
            .child(div().id("drive-gone-glyph").test_support().child(
                crate::ui::icons::artwork_image(drive, (48. * tk.scale).round()),
            ))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tk.c(|t| t.text_primary))
                    .child("Removable drive removed".test_text("Removable drive removed")),
            )
            .child(
                div()
                    .max_w(tk.px(300.))
                    .text_center()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(DRIVE_GONE_MESSAGE.test_text(DRIVE_GONE_MESSAGE)),
            )
            .child(self.go_back_button(tk, window, cx))
            .into_any_element()
    }

    /// `FileList.svelte`'s `.status.empty-state` (DV-P4): the 48px folder
    /// outline with a dash (its outline at 30%, the dash at 50% of the
    /// secondary text colour), "This folder is empty" at the body size,
    /// 12px apart, and the `.go-up-button` pill: a 14px chevron and "Go
    /// back" at 13px, 6px apart, padded 6px 14px in the control fill with a
    /// 1px control stroke and the medium radius, 8px below the text. The
    /// Recycle Bin says "The Trash is empty" (`trashText`: "Recycle Bin" on
    /// Windows).
    fn empty_state(&self, tk: &Tokens, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let empty = if self.in_bin() {
            crate::domain::trash_label::platform_trash_text("The Trash is empty")
        } else {
            "This folder is empty".to_string()
        };
        let ink = crate::ui::icons::rgb_hex(tk.t.text_secondary.over(tk.t.background));
        let folder = crate::ui::icons::Artwork::Markup {
            key: format!("empty-folder:{ink}"),
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48" fill="none"><path d="M8 16C8 13.7909 9.79086 12 12 12H19.1716C19.702 12 20.2107 12.2107 20.5858 12.5858L23 15H36C38.2091 15 40 16.7909 40 19V34C40 36.2091 38.2091 38 36 38H12C9.79086 38 8 36.2091 8 34V16Z" stroke="{ink}" stroke-width="2" opacity="0.3"/><path d="M20 27H28" stroke="{ink}" stroke-width="2" stroke-linecap="round" opacity="0.5"/></svg>"#
            ),
        };
        div()
            .id("empty-state")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(tk.px(12.))
            .text_color(tk.c(|t| t.text_secondary))
            .child(div().id("empty-state-glyph").test_support().child(
                crate::ui::icons::artwork_image(folder, (48. * tk.scale).round()),
            ))
            .child(
                div()
                    .text_size(tk.text_px(14.))
                    .child(empty.clone().test_text(empty)),
            )
            .child(self.go_back_button(tk, window, cx))
            .into_any_element()
    }

    /// `.go-up-button` (`ui::button::go_up`, `KIT-7`): back to the folder
    /// the user came from, else up (`explorer.goBack()`, C:f08a28e79). A
    /// `<button>` (KIT-B-R5): a Tab stop, pressed by Enter (on its press)
    /// and Space (on its release) as `domain::button_keys` has it, with the
    /// page's `:focus-visible` ring.
    fn go_back_button(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use crate::ui::{button, keyed};
        let ring = FocusRing::focus_visible(&self.go_back_focus, window, cx)
            .then(|| button::focus_ring(button::Family::GoUp, tk));
        let el = button::go_up("go-back", tk)
            .test_support()
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "enter" && !e.keystroke.modifiers.modified() {
                    this.swallow_held_enter(w, cx);
                }
            }));
        let press = keyed::press(cx, Self::press_go_back);
        let stop = keyed::Stop {
            id: "go-back".into(),
            radius: px(0.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let handle = Some(&self.go_back_focus);
        keyed::control_on(el, handle, stop, press, &unringed(tk), window, cx).children(ring)
    }

    /// Enter pressed the Go back pill, which leaves with its folder and
    /// hands the keyboard to the list. In the WebView focus drops to the
    /// body with the pill, so the held key's auto-repeats go nowhere; here
    /// they would reach the list and open its cursor row. Until Enter is
    /// released (the list's key-up), another key is pressed (which ends an
    /// auto-repeat) or the window loses focus (its key-up goes elsewhere),
    /// Enter in this window does nothing: every Enter before its release
    /// is a repeat.
    pub(super) fn swallow_held_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ours = window.window_handle();
        let pane = cx.entity().downgrade();
        let keys = cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != ours {
                return;
            }
            if ev.keystroke.key == "enter" && !ev.keystroke.modifiers.modified() {
                cx.stop_propagation();
            } else {
                let pane = pane.clone();
                cx.defer(move |cx| {
                    pane.update(cx, |p, _| p.held_enter = None).ok();
                });
            }
        });
        let focus = cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.held_enter = None;
            }
        });
        self.held_enter = Some((keys, focus));
    }

    /// The Go back pill pressed: the keyboard goes back to the list (the
    /// pill leaves with the folder it stood in, and a focus left on it
    /// would take no list keys), then back, else up.
    fn press_go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.go_back_focus.is_focused(window) {
            self.focus.focus(window, cx);
        }
        if self.state.can_go_back() {
            self.back(cx)
        } else {
            self.up(cx)
        }
    }
}

/// `tk` for a `ui::keyed` control that draws a focus ring of its own (one
/// outside its border, say): `keyed`'s inset one paints clear.
pub(crate) fn unringed(tk: &Tokens) -> Tokens {
    let mut tk = *tk;
    tk.t.focus_stroke = crate::domain::theme::Rgba::with_alpha(0, 0.);
    tk
}

/// A non-name Details cell (`.date-cell` … `.resolution-cell`): 11px
/// tertiary, ellipsised; Size and Length right-aligned with 8px to spare.
/// As in `FileItem.svelte`, a folder's Size is the dash at 30%
/// (`.empty-cell`), Length is blank without media metadata, and Resolution
/// reads "—" until an image's size is known (`formatImageResolution`).
#[allow(clippy::too_many_arguments)]
fn detail_cell(
    col: Column,
    texts: &RowTexts,
    lazy: &LazyCells,
    width: f32,
    font_size: f32,
    mono: Option<&SharedString>,
    fg_override: Option<Hsla>,
    tk: &Tokens,
) -> AnyElement {
    let (shown, faded) = match col {
        Column::Date => (texts.date.clone(), false),
        Column::Type => (texts.kind.clone(), false),
        Column::Size => (texts.size.clone(), texts.is_dir),
        Column::Resolution => (
            lazy.resolution.as_deref().unwrap_or(EMPTY_CELL).to_string(),
            false,
        ),
        Column::Length => (lazy.length.clone(), false),
        // Date opened is blank for a file never opened (`.opened-cell`).
        Column::Opened => (
            lazy.opened
                .as_ref()
                .map(|(t, _)| t.clone())
                .unwrap_or_default(),
            false,
        ),
        Column::Prompt => (
            texts.prompt.as_deref().unwrap_or(EMPTY_CELL).to_string(),
            false,
        ),
        Column::Name | Column::Plugin(_) => (String::new(), false),
    };
    let use_mono = matches!(
        col,
        Column::Date | Column::Size | Column::Length | Column::Resolution
    );
    let cell = div()
        .w(tk.px(width))
        .flex_none()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(tk.text_px(font_size))
        .when(use_mono, |d| {
            d.when_some(mono.cloned(), |d, f| d.font_family(f))
        })
        .text_color(fg_override.unwrap_or_else(|| tk.c(|t| t.text_tertiary)))
        .when(col.right_aligned(), |d| d.justify_end().pr(tk.px(8.)))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .when(faded, |d| d.opacity(0.3))
                .child(shown.clone().test_text(shown)),
        );
    let title = match col {
        Column::Date => Some(texts.date_title.clone()),
        Column::Opened => lazy.opened.as_ref().map(|(_, title)| title.clone()),
        Column::Prompt => texts.prompt.clone(),
        _ => None,
    };
    let id = match col {
        Column::Date => Some("date"),
        Column::Length => Some("length"),
        Column::Opened => Some("opened"),
        Column::Prompt => Some("prompt"),
        _ => None,
    };
    match (id, title) {
        (Some(id), Some(title)) => {
            let title: SharedString = title.into();
            cell.id(SharedString::from(format!("{id}-{}", texts.path)))
                .gtk_tooltip(title.clone())
                .test_support()
                .into_any_element()
        }
        (Some(id), None) => cell
            .id(SharedString::from(format!("{id}-{}", texts.path)))
            .test_support()
            .into_any_element(),
        _ => cell.into_any_element(),
    }
}

/// A plugin column's cell (`PluginDetailCells.svelte` `.plugin-cell`):
/// the caption size in the tertiary colour, ellipsised, its value as its
/// tooltip; empty while loading or unknown.
fn plugin_cell(
    key: &str,
    path: &str,
    value: Option<String>,
    width: f32,
    font_size: f32,
    fg_override: Option<Hsla>,
    tk: &Tokens,
) -> AnyElement {
    let text = value.clone().unwrap_or_default();
    div()
        .id(SharedString::from(format!("plugin-cell-{key}-{path}")))
        .test_support()
        .w(tk.px(width))
        .flex_none()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(tk.text_px(font_size))
        .text_color(fg_override.unwrap_or_else(|| tk.c(|t| t.text_tertiary)))
        .when_some(value, |d, v| d.gtk_tooltip(SharedString::from(v)))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(text.clone().test_text(text)),
        )
        .into_any_element()
}

/// A listing row as the plugin columns see it.
fn column_entry(row: &explorer_core::dir_arena::RowRef<'_>) -> crate::domain::ai_column::Entry {
    crate::domain::ai_column::Entry {
        name: wire::display(&row.name_wire()),
        path: row.path_wire(),
        size: row.size(),
        modified: row.formatted_modified(),
    }
}

/// The lazily read Details cells of one row: Resolution's text (`None`:
/// the dash), Length's (empty when unknown) and Date opened's (text, title).
#[derive(Default)]
struct LazyCells {
    resolution: Option<String>,
    length: String,
    opened: Option<(String, String)>,
}

/// The WebView's empty-cell glyph.
pub const EMPTY_CELL: &str = "\u{2014}";

/// One rendered row: an entry, or a peek's status or lineage group row.
enum ViewRow<'a> {
    Entry {
        pos: usize,
        depth: usize,
        expanded: bool,
        is_dir: bool,
    },
    Note(&'a PeekRow<crate::model::peek::Slot>),
}

/// Folder Peek decorations of a name cell.
#[derive(Default)]
struct NameDeco {
    /// Depth indent (design px).
    indent: f32,
    /// The caret slot's (width, right margin).
    slot: (f32, f32),
    /// The caret slot (with carets shown): the caret, or an empty slot for
    /// a row that cannot peek.
    caret: Option<Option<AnyElement>>,
    /// An open folder's name is semibold.
    bold: bool,
    /// The caret-less hover Open action.
    trailing: Option<AnyElement>,
    /// Whether this entry is selected (#2261).
    selected: bool,
    /// Foreground ink override for filled selected rows (Terminal).
    sel_ink: Option<crate::domain::theme::Rgba>,
    /// Details (`.name-cell`): the chip's 8px margin and the clipboard
    /// badge.
    chip_at_end: bool,
}

/// `EntrySymlinkBadge.svelte`: the link mark, for files and folders alike
/// (#2127). Its id is `link-<path>`; its tooltip names the target.
pub fn link_badge(texts: &RowTexts, tk: &Tokens) -> impl IntoElement {
    let tip: SharedString = texts
        .symlink_target
        .as_ref()
        .map_or("Symbolic link".into(), |t| format!("Link to {t}").into());
    div()
        .id(SharedString::from(format!("link-{}", texts.path)))
        .test_support()
        .flex_none()
        .gtk_tooltip(tip)
        .child(
            Icon::new(IconName::Link)
                .with_size(tk.px(10.))
                .text_color(tk.c(|t| t.text_secondary)),
        )
}

/// How much of the accent lights what takes a drop, in percent.
const DROP_TINT: f32 = 18.0;

pub struct RowTexts {
    pub path: String,
    /// The file's name, whatever is drawn in its place.
    pub name: String,
    /// Drawn instead of the name: a lineage child's prompt title (#1449).
    pub label: Option<String>,
    /// Where `name` starts to differ from its neighbours' (`distinct_name`).
    pub diff_at: usize,
    pub date: String,
    pub date_title: String,
    pub kind: String,
    pub size: String,
    pub hidden: bool,
    pub empty_dir: bool,
    /// Cut to the clipboard (pending a move).
    pub cut: bool,
    pub is_dir: bool,
    pub is_git: bool,
    pub is_symlink: bool,
    pub symlink_target: Option<String>,
    /// The name that picks the icon: a file link's target (#2127).
    pub icon_name: String,
    /// Git status chip and name tint, when indicators are on.
    pub git: Option<Presentation>,
    /// Optional lineage prompt column text (#1449).
    pub prompt: Option<String>,
}

/// How a ghosted entry (hidden, empty folder, cut) is drawn in every view
/// (`FileItem.svelte`, `92c38331d`, #785): its icon fades and its name
/// quiets to the secondary text colour; the row itself keeps full contrast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ghost {
    pub icon_opacity: f32,
    /// The icon on a hovered or selected row: a hidden or empty entry's
    /// lifts to 0.8 (`:is(:hover, .selected) [data-drag-icon]`); a cut one
    /// stays at 0.5.
    pub icon_opacity_lit: f32,
    pub quiet_name: bool,
}

impl Ghost {
    /// `.file-item:is(.hidden-entry, .empty-folder, .cut)`.
    pub fn of(hidden: bool, empty_dir: bool, cut: bool) -> Ghost {
        let (rest, lit) = if cut {
            (0.5, 0.5)
        } else if hidden || empty_dir {
            (0.55, 0.8)
        } else {
            (1.0, 1.0)
        };
        Ghost {
            icon_opacity: rest,
            icon_opacity_lit: lit,
            quiet_name: cut || hidden || empty_dir,
        }
    }

    pub fn opacity(&self, lit: bool) -> f32 {
        if lit {
            self.icon_opacity_lit
        } else {
            self.icon_opacity
        }
    }
}

impl RowTexts {
    /// The name as drawn, and where it starts to differ from its neighbours'.
    pub fn shown_name(&self) -> (&str, usize) {
        match &self.label {
            Some(label) => (label, 0),
            None => (&self.name, self.diff_at),
        }
    }

    /// What a labelled file's name says under the pointer: the file name,
    /// then the prompt (`FileItem.svelte`, #1449).
    pub fn label_tooltip(&self) -> Option<String> {
        let label = self.label.as_ref()?;
        let prompt = self.prompt.as_ref().unwrap_or(label);
        Some(format!("{}\n{prompt}", self.name))
    }

    pub fn ghost(&self) -> Ghost {
        Ghost::of(self.hidden, self.empty_dir, self.cut)
    }
}

/// An entry icon's box at its ghosted opacity (`lit` when the row is
/// selected). A ghosted icon is addressable as `ghost-<path>` in tests,
/// since element snapshots carry no opacity.
pub(crate) fn ghost_icon(path: &str, ghost: Ghost, lit: bool) -> Stateful<Div> {
    let id = if ghost.quiet_name {
        format!("ghost-{path}")
    } else {
        format!("icon-{path}")
    };
    div().id(SharedString::from(id)).opacity(ghost.opacity(lit))
}

/// The Details header's column separators (`.column-resize-handle::after`):
/// `--divider` (default layout: no `--layout-hairline`) over the header's
/// `--background-solid`, opaque so it never compounds over the hover tint.
pub fn header_separator(t: &crate::domain::theme::ThemeTokens) -> crate::domain::theme::Rgba {
    t.divider.over(t.background)
}

/// The entry name's colour: its Git tone (ignored entries dim), else dimmed
/// for hidden and empty entries. Selected rows move muted text and Git tints
/// toward `sel_ink` (`selection.css`, #2261).
fn name_color(
    texts: &RowTexts,
    selected: bool,
    sel_ink: Option<crate::domain::theme::Rgba>,
    tk: &Tokens,
) -> Hsla {
    tk.c(|t| name_rgba(texts, selected, sel_ink, t))
}

fn name_rgba(
    texts: &RowTexts,
    selected: bool,
    sel_ink: Option<crate::domain::theme::Rgba>,
    t: &crate::domain::theme::ThemeTokens,
) -> crate::domain::theme::Rgba {
    if selected {
        if let Some(ink) = sel_ink {
            return ink;
        }
        let ink = t.text_primary;
        return match texts.git {
            Some(git) if git.dimmed => t.selected_muted(),
            Some(git) => t.selected_git_color(git.tone, ink),
            None if texts.ghost().quiet_name => t.selected_muted(),
            None => ink,
        };
    }
    match texts.git {
        Some(git) if git.dimmed => t.text_secondary,
        Some(git) => t.git_color(git.tone),
        None if texts.ghost().quiet_name => t.text_secondary,
        None => t.text_primary,
    }
}

/// `.clipboard-badge`: a 16px square with 3px corners in the accent (the
/// caution colour for a Cut), its 10px copy or cut glyph in the on-accent
/// text colour, at the end of a Details name cell.
fn clipboard_badge(path: &str, cut: bool, tk: &Tokens) -> AnyElement {
    let ink = crate::ui::icons::rgb_hex(tk.t.text_on_accent);
    let glyph = if cut {
        "M3 2L1.5 3.5L3 5M7 2L8.5 3.5L7 5M2 3.5H8"
    } else {
        "M2.5 2.5H7.5M2.5 2.5V7.5C2.5 7.77614 2.72386 8 3 8H7C7.27614 8 7.5 7.77614 7.5 7.5V2.5M2.5 2.5L3 1.5H7L7.5 2.5M4.5 4.5V6M5.5 4.5V6"
    };
    let art = crate::ui::icons::Artwork::Markup {
        key: format!("clipboard-badge:{cut}:{ink}"),
        svg: format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="{glyph}" stroke="{ink}" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        ),
    };
    div()
        .id(SharedString::from(format!("clipboard-badge-{path}")))
        .test_support()
        .flex_none()
        .size(tk.px(16.))
        .rounded(tk.radius(3.))
        .bg(if cut {
            tk.c(|t| t.caution)
        } else {
            tk.c(|t| t.accent)
        })
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::icons::artwork_image(
            art,
            (10. * tk.scale).round(),
        ))
        .into_any_element()
}

/// The Git status chip (`GitStatusBadge.svelte`): the letter on a 14% tint
/// of its tone, outlined for conflicts. Ignored entries have none. Selected
/// rows mix the letter toward `sel_ink` (`selection.css`, #2261).
fn git_chip(
    texts: &RowTexts,
    selected: bool,
    sel_ink: Option<crate::domain::theme::Rgba>,
    tk: &Tokens,
) -> Option<AnyElement> {
    let git = texts.git?;
    let letter = git.letter?;
    let tone = tk.t.git_color(git.tone);
    let text_tone = if selected {
        sel_ink.unwrap_or_else(|| tk.t.selected_git_color(git.tone, tk.t.text_primary))
    } else {
        tone
    };
    Some(
        div()
            .id(SharedString::from(format!("git-{}", texts.path)))
            .gtk_tooltip(format!("Git: {:?}", git.tone))
            .test_support()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(tk.px(16.))
            .h(tk.px(16.))
            .px(tk.px(3.))
            .rounded(px(4.))
            .bg(crate::ui::theme::hsla(tone.mix_transparent(14.0)))
            .text_color(crate::ui::theme::hsla(text_tone))
            .text_size(tk.text_px(10.))
            .font_weight(if git.emphasis {
                FontWeight::EXTRA_BOLD
            } else {
                FontWeight::BOLD
            })
            .when(git.emphasis, |d| {
                d.border_1()
                    .border_color(crate::ui::theme::hsla(tone.mix_transparent(60.0)))
            })
            .child(letter.test_text(letter))
            .into_any_element(),
    )
}

impl Render for PaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.plugin_columns = self.offered_plugin_columns(cx);
        self.refresh_meta_order(cx);
        self.sync_edit_field(window, cx);
        {
            let state = AppState::get(cx);
            let (hidden, show) = (
                state.manual_hidden.clone(),
                state.settings.show_manually_hidden,
            );
            self.state.set_manual_hidden(&hidden, show);
        }
        self.sync_photos(cx);
        self.restore_graph_focus(window, cx);
        self.miller_focus_frame(window, cx);
        self.drop_orphaned_editor(window, cx);
        self.cancel_vanished_drag(window, cx);
        let tk = Tokens::in_window(window, cx);
        // `--layout-row-height` and Compact density set the rows' pitch
        // (`layoutStore.detailsRowHeight`, #1878).
        let lt = crate::ui::layout::tokens(window, cx);
        self.layout = Some(lt);
        let metrics = AppState::get(cx)
            .settings
            .row_metrics_for(self.layout_row_height());
        if metrics != self.state.row_metrics {
            self.state.row_metrics = metrics;
            self.reveal_cursor();
        }
        self.zoom = tk.scale;
        self.gutter = tk.scrollbar().gutter;
        self.clipboard_room = match self.clipboard_offer(cx) {
            Some(_) => CLIPBOARD_ROOM,
            None => 0.,
        };
        self.clipboard_open &= self.shows_clipboard_icon(cx);
        let list_bounds = self.list_bounds.clone();
        // Rows record the cursor's bounds as they paint; a cursor scrolled
        // out of view leaves none. Likewise every painted entry and the
        // Details header, for the marquee.
        self.cursor_row.set(None);
        self.listen_for_focus(window, cx);
        while self.column_focus.len() < COLUMN_COUNT + self.plugin_columns.len() {
            self.column_focus.push(cx.focus_handle().tab_stop(true));
        }
        self.separator_ring = self
            .column_focus
            .iter()
            .position(|h| FocusRing::focus_visible(h, window, cx));
        // A folder's own Icon Size applies once the pane lists it.
        let tiles = self.wanted_tile_layout(cx);
        if tiles != self.state.tile_layout {
            self.state.tile_layout = tiles;
            self.reveal_cursor();
        }
        self.ring_row = (self.focus.is_focused(window) && FocusRing::shown(self.client, cx))
            .then(|| self.cursor_pos())
            .flatten();
        self.marquee.hits.borrow_mut().clear();
        self.marquee.header.set(None);
        let band = self.render_marquee(&tk, cx);
        self.begin_spring_frame(cx);
        if self.state.drawn_view() != ViewMode::Tiles || self.state.shows_images() {
            self.tile_anchor = tile_anchor::TileAnchor::default();
        }
        self.sync_drive(cx);
        // The list lays out at the size layout gives it this frame: read
        // from the last paint, a resize (or a folder change that resized
        // the list) drew one frame laid out for the old size (USER-5b).
        let this = cx.entity();
        let body = container_query(move |size, window, cx| {
            this.update(cx, |this, cx| this.render_body(size, window, cx))
        });
        // A pane following `showScmPanel` builds its panel on first draw.
        self.sync_scm(window, cx);
        // The SCM panel sits beside the file list, outside its key context:
        // Enter in the commit box must not open the selected file.
        let scm = self.scm_panel(cx);
        let list = div()
            .id(SharedString::from(format!("pane-{}", self.id)))
            .test_support()
            .key_context(FILE_LIST)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .on_key_down(cx.listener(Self::key_down))
            // The rename box's word keys take the WebView's boundaries
            // (#1746), ahead of the kit's own.
            .capture_action(cx.listener(|this, _: &input::MoveToPreviousWord, w, cx| {
                this.word_command(WordEdit::Move { forward: false }, false, w, cx)
            }))
            .capture_action(cx.listener(|this, _: &input::MoveToNextWord, w, cx| {
                this.word_command(WordEdit::Move { forward: true }, false, w, cx)
            }))
            .capture_action(
                cx.listener(|this, _: &input::SelectToPreviousWordStart, w, cx| {
                    this.word_command(WordEdit::Move { forward: false }, true, w, cx)
                }),
            )
            .capture_action(cx.listener(|this, _: &input::SelectToNextWordEnd, w, cx| {
                this.word_command(WordEdit::Move { forward: true }, true, w, cx)
            }))
            .capture_action(
                cx.listener(|this, _: &input::DeleteToPreviousWordStart, w, cx| {
                    this.word_command(WordEdit::Delete { forward: false }, false, w, cx)
                }),
            )
            .capture_action(cx.listener(|this, _: &input::DeleteToNextWordEnd, w, cx| {
                this.word_command(WordEdit::Delete { forward: true }, false, w, cx)
            }))
            // The Enter that pressed the Go back pill is released.
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, _| {
                if e.keystroke.key == "enter" {
                    this.held_enter = None;
                }
            }))
            // The Recycle Bin's menu dispatches from the pane's menu layer.
            .on_action(cx.listener(|this, a: &BinAction, w, cx| this.bin_action(a, w, cx)))
            // Pointer and wheel input take the scroll position over from a
            // keyboard reveal (`L:trace-virtual-viewport`).
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| {
                this.release_reveal();
                // A control that kept the last press to itself may have
                // left it claimed: the background, which takes the
                // claim, never saw it (#2569).
                this.press_claimed = Press::Free;
            }))
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, _| this.release_reveal()))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::background_mouse_down))
            // The menu opens after the row or background has settled the
            // selection, and keeps the focus it takes: without
            // `prevent_default`, GPUI's own focus-on-press for this tracked
            // element runs next and hands the keys back to the list.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    this.background_mouse_down(e, w, cx);
                    this.open_file_menu(e.position, false, w, cx);
                    w.prevent_default();
                }),
            )
            .on_action(cx.listener(|this, _: &ShowContextMenu, w, cx| {
                this.open_file_menu_from_keyboard(w, cx)
            }))
            .on_action(cx.listener(Self::tab_from_list))
            .on_action(cx.listener(|this, a: &Run, w, cx| {
                // Space and "?" continue a type-ahead ("my file") instead of
                // toggling the preview and listing the shortcuts.
                let typed = match a.0 {
                    CommandId::TogglePreviewPane => Some(' '),
                    CommandId::ShortcutCheatsheet if a.1 == Origin::Keys => Some('?'),
                    _ => None,
                };
                let now = cx.background_executor().now();
                if let Some(ch) = typed.filter(|_| this.state.type_ahead_active(now)) {
                    if this.state.type_ahead(ch, now).is_some() {
                        this.reveal_cursor();
                    }
                    cx.notify();
                    return;
                }
                // Ctrl+Enter is a file view's own key: it opens or closes a
                // tile, as a second click on it does.
                if *a == Run::keys(CommandId::OpenLargePreview) && this.state.shows_file_view() {
                    return this.flip_file_tile(cx);
                }
                // File-list keys are handled here; everything else bubbles
                // to the workspace.
                if crate::ui::actions::is_file_list_scoped(a.0) {
                    a.taken(cx);
                    this.run(a.0, w, cx);
                } else {
                    cx.propagate();
                }
            }))
            .drag_over::<ExternalPaths>(|s, _, _, cx| {
                s.bg(Tokens::get(cx).c(|t| t.accent.mix_transparent(6.0)))
            })
            .on_drop(cx.listener(|this, p: &ExternalPaths, w, cx| {
                // A spring bridge (a gap of a temporary peek) drops into
                // its folder; elsewhere the listed folder takes it.
                let dest = this
                    .spring_drop_at(w.mouse_position())
                    .unwrap_or_else(|| this.state.path().to_string());
                this.drop_external(p.paths().to_vec(), native(&dest), w, cx);
            }))
            .on_drop(cx.listener(|this, d: &bin::TrashDrag, w, cx| {
                // Bin rows dropped on the listed folder restore into it (a
                // spring bridge: into its temporary peek's folder).
                let dest = this
                    .spring_drop_at(w.mouse_position())
                    .unwrap_or_else(|| this.state.path().to_string());
                this.restore_dropped(d, dest, w, cx);
            }))
            // A Recycle Bin restore drag springs folders open too: the
            // WebView's pointer drag feeds `springHover` whatever it
            // carries; bin entries are never folders of the listing.
            .on_drag_move::<bin::TrashDrag>(
                cx.listener(|this, e, _, cx| this.spring_hover(e, |_| &[], cx)),
            )
            .on_drag_move::<EntryDrag>(
                cx.listener(|this, e, _, cx| this.spring_hover(e, EntryDrag::paths, cx)),
            )
            .on_drag_move::<ExternalPaths>(
                cx.listener(|this, e, _, cx| this.spring_hover(e, ExternalPaths::paths, cx)),
            )
            .on_drop(cx.listener(|this, d: &EntryDrag, w, cx| {
                // The listed folder: skip what is already in it, and an
                // ancestor (a Miller column's entry) that contains it. A
                // spring bridge drops into its temporary peek's folder.
                let bridged = this.spring_drop_at(w.mouse_position());
                let listed = bridged.is_none();
                let dest = native(bridged.as_deref().unwrap_or(this.state.path()));
                this.drop_entries(d, dest, drop_mode(w), listed, w, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| {
                let text = this
                    .selected_paths()
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    // `ContextMenu.svelte`: `toastStore.clipboard("Copied path")`.
                    cx.emit(PaneEvent::Toast(
                        ToastKind::Clipboard { cut: false },
                        "Copied path".into(),
                    ));
                }
            }))
            .on_action(cx.listener(|this, _: &CompressSelection, w, cx| {
                // Peeked children of different folders can share a name,
                // which one archive cannot hold: refuse before writing.
                let roots =
                    match folder_peek::archive_roots(this.state.operation_roots(), cfg!(windows)) {
                        Ok(roots) => roots,
                        Err(why) => {
                            cx.emit(PaneEvent::Toast(ToastKind::Error, why.into()));
                            return;
                        }
                    };
                if !roots.is_empty() {
                    record_actioned(&roots, cx);
                    crate::ui::file_actions::run_archive(
                        crate::ui::file_actions::ArchiveOp::Compress(roots),
                        w,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, a: &ExtractArchive, w, cx| {
                if let [(archive, false)] = this.state.selected_entries().as_slice() {
                    record_actioned(std::slice::from_ref(archive), cx);
                    crate::ui::file_actions::run_archive(
                        crate::ui::file_actions::ArchiveOp::Extract {
                            archive: archive.clone(),
                            here: a.0,
                        },
                        w,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &CreateSymlink, w, cx| {
                if let [(target, is_dir)] = this.state.selected_entries().as_slice() {
                    record_actioned(std::slice::from_ref(target), cx);
                    let folder = this.state.path().to_string();
                    crate::ui::file_actions::create_symlink(target.clone(), *is_dir, folder, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenInTerminal, w, cx| {
                crate::ui::file_actions::open_terminal(this.state.path().to_string(), w, cx);
            }))
            .on_action(cx.listener(|_, a: &SetWallpaper, w, cx| {
                record_actioned(std::slice::from_ref(&a.0), cx);
                crate::ui::file_actions::set_wallpaper(a.0.clone(), w, cx);
            }))
            .on_action(cx.listener(|this, a: &HideSelection, _, cx| {
                let paths: Vec<String> = this
                    .state
                    .selected_entries()
                    .into_iter()
                    .map(|(p, _)| p)
                    .collect();
                if !paths.is_empty() {
                    record_actioned(&paths, cx);
                    crate::ui::file_actions::set_hidden(&paths, a.0, cx);
                    cx.notify();
                }
            }))
            .on_action(
                cx.listener(|_, a: &crate::ui::menus::SetListColumns, _, cx| {
                    let n = a.0;
                    AppState::update_settings(cx, |s| s.list_view_columns = n);
                }),
            )
            .on_action(
                cx.listener(|this, a: &crate::ui::menus::SetFolderTileSize, _, cx| {
                    let folder = this.state.path().to_string();
                    AppState::set_folder_tile_size(cx, &folder, a.0);
                }),
            )
            .on_action(
                cx.listener(|this, a: &miller_tree::OpenAsRoot, _, cx| this.open_as_root(&a.0, cx)),
            )
            .on_action(
                cx.listener(|this, a: &crate::ui::menus::ShowFileView, _, cx| {
                    this.choose_file_view(Some(a.0.clone()), cx)
                }),
            )
            .on_action(cx.listener(Self::on_file_view_act))
            .on_action(
                cx.listener(|this, a: &file_view::OpenLoose, _, cx| {
                    this.open_file(a.0.clone(), cx)
                }),
            )
            .on_action(cx.listener(|this, a: &file_view::ShowLoose, _, cx| {
                this.reveal_entry(a.0.clone(), cx)
            }))
            .on_action(
                cx.listener(|this, a: &crate::ui::menus::ToggleLineageProvider, _, cx| {
                    this.toggle_lineage_provider(&a.0, cx)
                }),
            )
            .on_action(
                cx.listener(|_, a: &crate::ui::menus::TogglePluginColumn, _, cx| {
                    let id = a.0.clone();
                    AppState::update_settings(cx, |s| {
                        s.plugin_column_visibility =
                            crate::domain::details_columns::toggle_plugin_column(
                                &s.plugin_column_visibility,
                                &id,
                            )
                    });
                }),
            )
            .on_action(cx.listener(|_, a: &ToggleColumn, _, cx| {
                let column = a.0;
                AppState::update_settings(cx, |s| {
                    s.column_visibility = s.column_visibility.toggled(column)
                });
            }))
            .on_action(cx.listener(|_, a: &ToggleBookmark, _, cx| {
                let path = a.0.clone();
                AppState::update_store(cx, |s| {
                    if !s.remove_bookmark(&path) {
                        s.add_bookmark(&path);
                    }
                });
                cx.notify();
            }))
            .children(self.file_menu.as_ref().map(|(menu, at, _)| {
                // `fixedMenuPosition(..., 12)`: at the pointer, clamped 12px
                // inside the window. The kit's positioner leaves out the
                // client inset along tiled edges, which `anchored` adds.
                deferred(
                    gpui_kit::base::Positioner::corner(Anchor::TopLeft, *at)
                        .margin(px(12.))
                        .child(menu.clone()),
                )
                .with_priority(1)
            }))
            .child(
                canvas(move |bounds, _, _| list_bounds.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(body)
            .child(band)
            .children(self.clipboard_icon(&tk, cx))
            // Painted last, so its Tab stop follows the separators. A list
            // with no rows has no row stop (KIT-C1-R3): Tab passes it.
            .child(
                div()
                    .id("list-stop")
                    .absolute()
                    .size_0()
                    .track_focus(&self.list_stop.clone().tab_stop(!self.shows_placeholder())),
            )
            .children(self.editor_layer(cx));
        // The commit graph replaces the file list while it is shown
        // (`git.showGraph`); the SCM panel stays beside it (#333).
        let main = match self.graph() {
            Some(graph) => div()
                .id(SharedString::from(format!("pane-graph-{}", self.id)))
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.emit(PaneEvent::Activated)),
                )
                .child(graph)
                .into_any_element(),
            None => list.into_any_element(),
        };
        // Miller columns, then the SCM panel, then the list (#227); hoisted
        // to the workspace's left island, the columns are drawn there. The
        // panels' widths come from the row's own width, so a narrow pane
        // shrinks them in the contract's order (`domain::inline_panels`).
        let this = cx.entity();
        container_query(move |size, window, cx| {
            this.update(cx, |this, cx| {
                this.render_row(size.width, scm, main, window, cx)
            })
        })
    }
}

impl PaneView {
    /// The pane's row: the panels beside the main view, `width` wide.
    fn render_row(
        &mut self,
        width: Pixels,
        scm: Option<Entity<ScmPanel>>,
        main: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tk = Tokens::in_window(window, cx);
        let miller_shown = match self.layout.as_ref() {
            Some(_) if !self.miller_hoisted => !self.miller_specs(cx).is_empty(),
            _ => false,
        };
        let miller_pref = miller_shown.then(|| self.panel_width(Panel::Miller, cx));
        let scm_pref = scm.is_some().then(|| self.panel_width(Panel::Scm, cx));
        let widths = crate::domain::inline_panels::widths(
            f32::from(width) / tk.scale,
            miller_pref,
            scm_pref,
        );
        let miller = match self.layout.clone() {
            Some(lt) if !self.miller_hoisted => {
                self.render_miller(&tk, &lt, window, widths.miller, cx)
            }
            _ => None,
        };
        let scm = scm.zip(self.layout.clone()).map(|(panel, lt)| {
            let wrap = div()
                .id(SharedString::from(format!("scm-wrap-{}", self.id)))
                .relative()
                .flex_none()
                .h_full()
                .w(tk.px(widths.scm.unwrap_or(0.0)))
                .child(panel);
            self.with_panel_handle(wrap, Panel::Scm, ScmResize, &tk, &lt, window, cx)
        });
        if let Some(lt) = self.layout.clone() {
            if let Some(cutout) = lt.cutout {
                if self.cutout_inline && (miller.is_some() || scm.is_some()) {
                    let inline_left_w = widths.miller.unwrap_or(0.0) + widths.scm.unwrap_or(0.0);
                    let top_band = self.cutout_has_top.then_some(tk.px(cutout.notch_height));
                    let wrap_left = |el: AnyElement| {
                        div()
                            .h_full()
                            .flex()
                            .flex_col()
                            .when_some(top_band, |d, h| {
                                d.border_t(h)
                                    .border_color(crate::ui::theme::hsla(cutout.frame))
                            })
                            .child(div().flex().flex_col().flex_1().min_h_0().child(el))
                            .into_any_element()
                    };
                    let tl_w_hint = self.cutout_tl.get().map(|b| {
                        (f32::from(b.size.width) / tk.scale + 6.0 - inline_left_w).max(0.0)
                    });
                    let has_main_top = self.cutout_tr.get().is_some()
                        || tl_w_hint.is_none_or(|w| w > 0.5) && self.cutout_has_top;
                    let scm_open = scm.map(|s| {
                        let open = crate::ui::cutout::opening(
                            SharedString::from(format!("scm-cutout-{}", self.id)),
                            cutout,
                            false,
                            lt.app.color,
                            Default::default(),
                            Default::default(),
                            s.into_any_element(),
                            &tk,
                        );
                        wrap_left(
                            div()
                                .flex()
                                .flex_col()
                                .size_full()
                                .border_r(tk.px(10.))
                                .border_color(crate::ui::theme::hsla(cutout.frame))
                                .child(open)
                                .into_any_element(),
                        )
                    });
                    let main_open = crate::ui::cutout::opening(
                        SharedString::from(format!("pane-main-cutout-{}", self.id)),
                        cutout,
                        self.active,
                        lt.app.color,
                        Default::default(),
                        crate::ui::cutout::NotchHints {
                            tl_override: Some(self.cutout_tl.clone()),
                            top_left_offset_x: inline_left_w,
                            tr_override: Some(self.cutout_tr.clone()),
                            br_override: Some(self.cutout_br.clone()),
                            reserve_top: has_main_top,
                            reserve_bottom: self.cutout_has_bottom,
                            pad_x: 6.0,
                        },
                        main,
                        &tk,
                    );
                    return div()
                        .size_full()
                        .flex()
                        .children(miller.map(wrap_left))
                        .children(scm_open)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(main_open),
                        );
                }
            }
        }
        div()
            .size_full()
            .flex()
            .children(miller)
            .children(scm)
            .child(div().flex_1().min_w_0().h_full().child(main))
    }
}

#[cfg(test)]
mod ghost_tests {
    use super::{header_separator, Ghost};
    use crate::domain::theme::{Rgba, DARK, LIGHT};

    /// `--divider` over `--background-solid`: a visible hairline in both
    /// themes (light #e7e7e8, dark #29292b).
    #[test]
    fn header_separators_are_the_divider_over_the_header() {
        assert_eq!(header_separator(&LIGHT), Rgba(231, 231, 232, 255));
        assert_eq!(header_separator(&DARK), Rgba(41, 41, 43, 255));
        for t in [LIGHT, DARK] {
            assert!(
                header_separator(&t).contrast(t.background) > 1.1,
                "dark {}: distinguishable from the header",
                t.dark
            );
        }
    }

    /// `FileItem.svelte`: hidden and empty icons at 0.55 (0.8 hovered or
    /// selected), cut at 0.5 throughout; all three quiet their name.
    #[test]
    fn ghosts_fade_like_the_webview() {
        let hidden = Ghost::of(true, false, false);
        assert_eq!((hidden.opacity(false), hidden.opacity(true)), (0.55, 0.8));
        assert!(hidden.quiet_name);
        assert_eq!(Ghost::of(false, true, false), hidden, "empty folders too");
        let cut = Ghost::of(true, true, true);
        assert_eq!((cut.opacity(false), cut.opacity(true)), (0.5, 0.5));
        let plain = Ghost::of(false, false, false);
        assert_eq!((plain.opacity(true), plain.quiet_name), (1.0, false));
    }
}
