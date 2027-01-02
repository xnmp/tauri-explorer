//! The window root: tab strip, split-pane tree, sidebar, navigation bar,
//! status bar, overlays and the window-level command router.

use std::collections::HashMap;
use std::time::Duration;

use crate::ui::tooltip::TooltipExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_resizable, resizable_panel, v_resizable, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::button::Unavailable as _;

use crate::domain::address_anchor::{address_bar, AddressBar, AnchorKind};
use crate::domain::commands::{available, Availability, CommandId};
use crate::domain::file_icons::pixel::Picture;
use crate::domain::focus_ring::RowFocusRing;
use crate::domain::folder_peek::ExpandedPaths;
use crate::domain::git_graph::{LineDirection, PaletteTarget};
use crate::domain::layout::{Frame, LayoutTokens};
use crate::domain::option_picker::PickerOption;
use crate::domain::preview::{DockMode, DockPosition, DOCK_FILE_FLOOR, DOCK_LEAST};
use crate::domain::settings::{Section, Settings};
use crate::domain::sidebar_mode::SidebarMode;
use crate::domain::status::{listing_summary, selection_summary, StatusItem};
use crate::domain::toast::Toasts;
use crate::domain::window_session::{
    prefers_pane_restore, push_closed_pane, ClosedPaneRecord, ClosedTab, ClosedTabRecord,
    SavedFrame, SavedLeaf, SavedTab, SavedWindow,
};
use crate::domain::{paths, wire};
use crate::model::pane::PaneState;
use crate::model::peek::PeekSession;
use crate::model::preview::preview_file_for;
use crate::model::workspace::{Axis, Closed, Leaving, Node, PaneId, Side, Tab, Workspace};
use crate::ui::about::AboutView;
use crate::ui::actions::{self, Run, WORKSPACE};
use crate::ui::ai::{columns::AiColumnView, suggest::SuggestView};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::cheatsheet::CheatsheetView;
use crate::ui::content_search::{ContentSearchView, OpenMatch};
use crate::ui::drives;
use crate::ui::field;
use crate::ui::image_editor::ImageEditorView;
use crate::ui::jobs_panel::JobsView;
use crate::ui::keyed;
use crate::ui::layout::{self, FrameText};
use crate::ui::open_with::OpenWithView;
use crate::ui::pane::{EntryDrag, Luggage, PaneEvent, PaneView};
use crate::ui::pane_grip::{Moves, PaneGrip};
use crate::ui::pane_title::{self, PaneTitle};
use crate::ui::picker::{Picker, PickerEvent, PickerKind, Place};
use crate::ui::plugin_surface::PluginSurfaceView;
use crate::ui::preview::{self, PreviewEvent, PreviewView};
use crate::ui::recovery::RecoveryView;
use crate::ui::report::ReportView;
use crate::ui::settings::{DialogEvent, SettingsView};
use crate::ui::sidebar;
use crate::ui::tab_keys;
use crate::ui::theme::{self, Tokens};
use crate::ui::theme_picker::Kind as ThemePickerKind;
use crate::ui::workspaces_dialog::WorkspacesView;

mod ai_filter;
mod caret_picker;
mod file_picker;
mod history_menu;
mod home;
mod large_preview;
mod miller_island;
mod notices;
mod pane_drop;
mod tabs;
mod terminal_dock;
mod title_menu;
pub mod transfer;
pub use transfer::{Arrival, Transfer};

pub(super) use home::Home;
pub use notices::ShowToast;
pub(crate) use tabs::DraggedTab;

/// `NavigationBar.svelte`'s `.chevron-icon`: a 12px box on a 10-unit
/// view, 1.5-unit round stroke (the kit's chevron was thinner, lighter and
/// 1-2px right, PIX-4(i)).
pub const CRUMB_CHEVRON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 10 10" fill="none"><path d="M3 2L6 5L3 8" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;

/// Address-bar autocomplete trailing debounce (`BreadcrumbAutocomplete`).
const SUGGEST_DEBOUNCE: Duration = Duration::from_millis(150);

/// One navigation bar's measured widths, in design pixels.
#[derive(Clone)]
struct NavMeasure {
    /// The breadcrumb strip (truncation input).
    crumbs: std::rc::Rc<std::cell::Cell<f32>>,
    /// The whole bar: its buttons hide in a narrow one
    /// (`paths::nav_controls_fit`, a container query per bar).
    nav: std::rc::Rc<std::cell::Cell<f32>>,
    /// Back's and Forward's bounds: the history popup hangs below the one
    /// right-clicked.
    history_anchors: std::rc::Rc<std::cell::Cell<[Option<Bounds<Pixels>>; 2]>>,
    /// The breadcrumbs' boxes this frame: entries drop into their folders.
    crumb_boxes: std::rc::Rc<std::cell::RefCell<Vec<Bounds<Pixels>>>>,
}

impl Default for NavMeasure {
    fn default() -> Self {
        Self {
            crumbs: std::rc::Rc::new(std::cell::Cell::new(f32::MAX)),
            nav: std::rc::Rc::new(std::cell::Cell::new(f32::MAX)),
            history_anchors: Default::default(),
            crumb_boxes: Default::default(),
        }
    }
}

/// The subfolder names of `dir`, symlinked folders included (A:127).
/// Unreadable folders give none. Runs on the background executor.
fn subfolder_names(dir: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| match e.file_type() {
            Ok(t) if t.is_symlink() => std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()),
            Ok(t) => t.is_dir(),
            Err(_) => false,
        })
        .map(|e| wire::name_to_wire(&e.file_name()))
        .collect()
}

/// Tab strip actions carrying the tab index.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub enum TabAction {
    Close(usize),
    CloseOthers(usize),
    CloseRight(usize),
    Duplicate(usize),
}

/// A modal dialog over the window.
#[derive(Clone)]
pub enum Overlay {
    Settings(Entity<SettingsView>),
    Cheatsheet(Entity<CheatsheetView>),
    ContentSearch(Entity<ContentSearchView>),
    Recovery(Entity<RecoveryView>),
    OpenWith(Entity<OpenWithView>),
    About(Entity<AboutView>),
    Report(Entity<ReportView>),
    AiSuggest(Entity<SuggestView>),
    Jobs(Entity<JobsView>),
    AiColumn(Entity<AiColumnView>),
    ImageEditor(Entity<ImageEditorView>),
    Workspaces(Entity<WorkspacesView>),
    PluginSurface(Entity<PluginSurfaceView>),
}

/// The dialog on screen.
struct OpenOverlay {
    dialog: Overlay,
    view: AnyView,
    /// What held focus when File recovery opened: closing it hands focus
    /// back there (`FileRecoveryDialog.svelte`), any other dialog to the
    /// active pane.
    opener: Option<gpui_kit::WeakFocusHandle>,
    /// The pane a plugin dialog belongs to and covers; the others stay in
    /// use. See [`WorkspaceView::dialog_pane`].
    pane: Option<PaneId>,
    _events: Subscription,
}

impl OpenOverlay {
    /// Ends what the dialog holds open: its plugin session, its image.
    fn release(&self, window: &mut Window, cx: &mut App) {
        match &self.dialog {
            Overlay::PluginSurface(v) => v.update(cx, |v, cx| v.notify_closed(cx)),
            Overlay::ImageEditor(v) => v.update(cx, |v, cx| v.release(window, cx)),
            _ => {}
        }
    }
}

/// Navigate the active pane (sidebar rows, breadcrumbs).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct NavigateTo(pub String);

/// How focus comes back to the active pane (`domain::focus_ring`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusReturn {
    /// Script focus: the ring follows the last input.
    Ordinary,
    /// A new tab's or pane's first focus: the ring stays as it was.
    Restore,
    /// No focus at all: the keyboard stays on the control that switched
    /// (a window tab's Enter, `handleTabKeydown`).
    Stay,
}

/// What heads a split pane's box: its section stop, the stop's focus ring
/// (laid over the box, which clips its own children inside its border) and
/// its navigation bar.
#[derive(Default)]
struct PaneHead {
    /// What stands in the pane's place: the home screen.
    body: Option<AnyElement>,
    section: Option<AnyElement>,
    ring: Option<AnyElement>,
    nav: Option<AnyElement>,
    /// Folder title in the top-left notch when the address bar is hidden.
    title_notch: Option<AnyElement>,
    /// Single-tab window controls in the top-right notch.
    controls: Option<AnyElement>,
    /// Focused pane's status bar in the bottom-right notch.
    status: Option<AnyElement>,
    /// The dialog over this pane alone.
    dialog: Option<AnyElement>,
}

/// The top-rightmost leaf pane in a split tree (hosts single-tab window
/// controls when no preview is docked to the right).
fn top_right_pane(node: &Node) -> PaneId {
    match node {
        Node::Leaf(id) => *id,
        Node::Split {
            axis: Axis::Row,
            second,
            ..
        } => top_right_pane(second),
        Node::Split {
            axis: Axis::Column,
            first,
            ..
        } => top_right_pane(first),
    }
}

/// Whose split dividers a tree draws: the window (to commit a ratio), the
/// tab, and the blur count that retires a drag in progress.
struct SplitOwner {
    this: WeakEntity<WorkspaceView>,
    tab: u64,
    epoch: u64,
    /// Each pane's title, frame foot and grip.
    captions: HashMap<PaneId, Caption>,
}

type Caption = (SharedString, Option<SharedString>, Option<PaneGrip>);

impl SplitOwner {
    /// What pane `id`'s frame says.
    fn frame_text(&self, id: PaneId, active: bool) -> Option<FrameText> {
        let (title, foot, grip) = self.captions.get(&id)?.clone();
        Some(FrameText {
            title,
            foot,
            active,
            icon: Some(Picture::Folder),
            grip,
            ..Default::default()
        })
    }
}

pub use file_picker::Answer as PickerAnswer;

/// What a window keeps showing of the shared `showSidebar` and
/// `showPreviewPane` once another window or the file changed them (#2110,
/// #2372): only its own toggles move them. `None` follows the setting.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PanelPins {
    pub sidebar: Option<bool>,
    pub preview: Option<bool>,
}

pub struct WorkspaceView {
    model: Workspace,
    /// Set when the window is a file picker (`ui::open_file_picker`).
    file_picker: Option<file_picker::FilePicker>,
    /// The pane a split just framed: it was the lit lone pane, so its
    /// frame's activation starts lit and dims (`.explorer-pane.inactive`'s
    /// transition), where a frame drawn anew starts where it is.
    dimming: std::cell::Cell<Option<PaneId>>,
    /// The split's anchored reveal while it runs (RN-11,
    /// `domain::pane_reveal`). It runs its 220ms whatever the input: the
    /// WebView's pause on a press and finish on a key are not ported, and a
    /// split during it replaces it (no inherited clip).
    reveal: Option<crate::domain::pane_reveal::Reveal>,
    /// A pane closing (USER-7): it stays in its tab while the survivor's
    /// frame grows over it (`reveal`, run backwards), and leaves the model
    /// when the task's clock runs out, or at once when a command or
    /// another close comes first (`finish_closing`).
    closing: Option<(PaneId, Task<()>)>,
    /// This frame's reveal (source, new pane, eased share), for
    /// `render_node`.
    reveal_frame: std::cell::Cell<Option<(PaneId, PaneId, f32, bool)>>,
    /// The split the reveal runs in: its axis is a row, and the source
    /// comes first. `render_node` sets it before drawing the source.
    reveal_facing: std::cell::Cell<Option<(bool, bool)>>,
    /// The source's frame style this frame, which its held part reuses.
    reveal_panel: std::rc::Rc<std::cell::RefCell<Option<crate::domain::layout::Panel>>>,
    /// The new pane a drag over this window would open (#2369).
    pane_drop: pane_drop::PaneDrop,
    /// Bumped when the window loses focus, dropping any split divider drag
    /// (`PaneSplit.svelte` cancels on `blur`).
    split_epoch: u64,
    panes: HashMap<PaneId, Entity<PaneView>>,
    _pane_subs: HashMap<PaneId, Subscription>,
    next_pane: PaneId,
    /// Closed split panes of this window, restorable back into their tab (#229).
    closed_panes: Vec<ClosedPaneRecord>,
    /// This window's session client id (`window_id().as_u64()`).
    client: u64,
    focus: FocusHandle,
    address: Option<(Entity<InputState>, Subscription)>,
    suggestions: Vec<String>,
    suggestion: Option<usize>,
    /// The debounce before the next address-bar listing; replacing it
    /// drops the older one.
    suggest_task: Option<Task<()>>,
    /// Address-bar listings: whether a `read_dir` is in flight (one at a
    /// time: a hung mount must not park a pool thread per typing pause), the
    /// latest wanted text and its generation. Results of an older generation
    /// are dropped.
    suggest_listing: bool,
    suggest_want: Option<String>,
    suggest_gen: u64,
    filter: Option<(Entity<InputState>, Subscription)>,
    /// The pane the filter bar (and its AI filter) belongs to.
    filter_pane: Option<PaneId>,
    picker: Option<(Entity<Picker>, Subscription)>,
    /// Each pane's navigation bar measurements (a split gives every pane
    /// its own bar, as `ExplorerPane.svelte` holds its `NavigationBar`).
    nav_measures: HashMap<PaneId, NavMeasure>,
    /// The last Search in Files of this window, for this session.
    last_search: Option<crate::ui::content_search::Memory>,
    /// The preview pane; it follows the active pane's selection.
    preview: Entity<PreviewView>,
    _preview_sub: Subscription,
    /// Settings, keybinding editor or shortcut cheatsheet.
    overlay: Option<OpenOverlay>,
    /// Dialogs waiting under a plugin dialog they opened (e.g. shared
    /// provider settings).
    covered: Vec<OpenOverlay>,
    /// The settings this window last applied (theme, panes, git, graph).
    applied: Settings,
    _settings_subs: [Subscription; 6],
    /// Sidebar sections the user folded (by title), for this window.
    pub(crate) sidebar_collapsed: std::collections::HashSet<&'static str>,
    /// The bookmark folder being named (#2426).
    pub(crate) sidebar_rename: Option<sidebar::FolderRename>,
    /// The narrow sidebar's open card.
    pub(crate) sidebar_card: sidebar::Cards,
    /// The sidebar's resize handle: its drag, hover delay and focus.
    pub(crate) sidebar_resize: sidebar::SidebarResize,
    /// Tab strip measurements, scroll, search and the tab drag.
    tabs: tabs::TabStrip,
    /// The Back/Forward history popup, while open.
    history_menu: Option<history_menu::HistoryMenu>,
    /// The breadcrumb caret picker.
    caret: caret_picker::CaretPicker,
    /// The menu of a pane's title.
    title_menu: Entity<crate::ui::menus::MenuHost>,
    /// The window's content size when its bounds observer last ran: the
    /// menus close when it changes, not on every bounds notification.
    viewport: Size<Pixels>,
    /// Where the window is, for the next launch (#2296).
    frame: Option<SavedFrame>,
    /// The toasts on screen (`ToastOverlay.svelte`).
    toasts: Toasts,
    /// The crash report the notice banner offers.
    notice: Option<crate::model::crash::Offered>,
    /// The update offer shown by the update notice banner (#185, #1679).
    update_offer: Option<explorer_platform::update_check::UpdateOffer>,
    update_checking: bool,
    update_installing: bool,
    _update_startup: Option<Task<()>>,
    /// This window was built with the macOS integrated title bar (traffic
    /// lights over the title row): fixed for its life, as the native
    /// title bar style is (`domain::titlebar::integrated_title_bar`).
    pub(crate) integrated_title_bar: bool,
    /// The sidebar and preview pane this window keeps, whatever the settings say.
    pub(crate) panel_pins: PanelPins,
    /// The integrated terminal (one per window).
    terminal: terminal_dock::TerminalDock,
    /// "Switch Theme...".
    theme_picker: Option<(Entity<crate::ui::theme_picker::ThemePicker>, Subscription)>,
    option_picker: Option<(Entity<crate::ui::option_picker::OptionPicker>, Subscription)>,
    /// The theme catalog revision this window last drew with.
    applied_themes: u64,
    /// The user layouts revision last drawn.
    applied_layouts: u64,
    /// The SCM diff in the preview: the pane it came from and that pane's
    /// selected entry then. A new selection (or pane) closes it.
    diff_anchor: std::cell::RefCell<Option<(PaneId, Option<String>)>>,
    /// This window's identity and lifetime for AI requests (ADR 0033).
    ai: ai_filter::WindowAi,
    /// Whether the default text profile was available when the filter box
    /// last opened (shows the Alt+Enter hint).
    ai_available: bool,
    /// Retires the file-history session when the window closes.
    _retire_on_close: Subscription,
    /// The wallpaper and animation under the window body (AUD-1).
    backdrop: Entity<crate::ui::backdrop::BackdropView>,
    /// Whether the status bar's "File names are hidden" card is open (#2262).
    names_hint_open: bool,
}

impl WorkspaceView {
    pub fn new(start: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(start, None, None, None, None, window, cx)
    }

    /// A file picker window for `request`, starting in `start`, that
    /// answers on `answer` (`ui::open_file_picker`).
    pub fn file_picker_window(
        start: String,
        request: crate::domain::file_picker::PickerRequest,
        answer: futures::channel::oneshot::Sender<PickerAnswer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(start, None, None, None, Some((request, answer)), window, cx)
    }

    fn build(
        start: String,
        view_mode: Option<crate::domain::navigation::ViewMode>,
        restore_window: Option<SavedWindow>,
        tab_seed: Option<Transfer>,
        picker: Option<(
            crate::domain::file_picker::PickerRequest,
            futures::channel::oneshot::Sender<PickerAnswer>,
        )>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // This window's file history and session lifetime end with it.
        let client = crate::ui::mutations::session(window, cx).client;
        let me = cx.entity().downgrade();
        // A dialog whose opener is gone gives focus back to the active pane.
        crate::ui::modal::set_default_focus(
            window,
            std::rc::Rc::new({
                let me = me.clone();
                move |window, cx| {
                    me.update(cx, |ws, cx| {
                        ws.focus_active_as(FocusReturn::Restore, window, cx)
                    })
                    .ok();
                }
            }),
            cx,
        );
        AppState::register_window(client, window.window_handle(), me, cx);
        // Whichever comes first: the window closing, or the view's release
        // (a strong handle elsewhere keeps a closed window's view alive;
        // docs/lessons/2022-gpui-window-close-vs-release.md).
        cx.on_release(move |_, cx| {
            AppState::window_closed(client, cx);
            crate::ui::mutations::retire(client, cx);
        })
        .detach();
        let window_id = window.window_handle().window_id();
        let initial_material = {
            let st = AppState::get(cx);
            st.settings
                .translucency
                .then_some(st.platform_material)
                .flatten()
        };
        layout::set_window_material(window_id.as_u64(), initial_material, cx);
        let retire_on_close = cx.on_window_closed(move |cx, closed| {
            if closed == window_id {
                AppState::window_closed(client, cx);
                crate::ui::mutations::retire(client, cx);
                crate::ui::pane::FocusRing::forget(client, cx);
                crate::ui::tooltip::forget(client, cx);
                layout::forget_window(closed.as_u64(), cx);
            }
        });
        let ai = ai_filter::WindowAi::new(client, window, cx);
        crate::ui::jobs::open_window(client, cx);
        let grip = PaneGrip::preview(cx.weak_entity());
        let preview = cx.new(|cx| PreviewView::new(cx).moved_by(grip));
        let preview_sub = cx.subscribe_in(&preview, window, Self::on_preview_event);
        // Settings change from any window, the Settings dialog, commands or
        // settings.json on disk; each window applies what changed to itself.
        let settings_subs = [
            cx.observe_global_in::<AppState>(window, |this, window, cx| {
                this.settings_changed(window, cx)
            }),
            // Switch Layout...'s preview redraws the window's regions.
            cx.observe_global::<layout::ActiveLayout>(|_, cx| cx.notify()),
            cx.observe_window_appearance(window, |_, window, cx| {
                let settings = AppState::get(cx).settings.clone();
                theme::apply_settings(&settings, window, cx);
                window.refresh();
            }),
            // Paths deleted while the window was in the background leave
            // the history when the user comes back (`visibilitychange`).
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    AppState::window_focused(this.client, cx);
                    AppState::request_prune(cx);
                    crate::ui::clipboard::observe(cx);
                } else {
                    // Leaving the window ends any marquee drag, and a
                    // preview resize where it was (`blur` → `owner.cancel`).
                    for pane in this.panes.values() {
                        pane.update(cx, |p, cx| {
                            p.cancel_marquee(cx);
                            p.cancel_column_resize();
                        });
                    }
                    this.preview.update(cx, |p, cx| p.end_resize(cx));
                    this.end_terminal_resize(cx);
                    this.end_panel_resizes(cx);
                    // A split divider drag ends where it started.
                    this.split_epoch += 1;
                    cx.notify();
                    // `WindowTabMenu.svelte`: `onblur={onClose}`.
                    this.close_tab_menu(window, cx);
                    this.close_history_menu(window, cx);
                    end_pending_chord(window, cx);
                }
            }),
            // A window resize ends a preview resize where it was.
            cx.observe_window_bounds(window, |this, window, cx| {
                let viewport = window.viewport_size();
                // `onresize={onClose}`: a resize only. GPUI runs this on
                // every activation change and move too, and on Wayland a
                // right press on a window without the keyboard is followed
                // by `wl_keyboard.enter`, which would close the menu that
                // press just opened.
                if std::mem::replace(&mut this.viewport, viewport) != viewport {
                    this.close_tab_menu(window, cx);
                    this.close_history_menu(window, cx);
                }
                this.preview
                    .update(cx, |p, cx| p.viewport_changed(viewport, cx));
                this.terminal_viewport_changed(viewport, cx);
                this.frame_changed(window, cx);
            }),
            // GPUI learns of a jump to another display after its bounds.
            cx.observe_window_display(window, Self::frame_changed),
        ];
        AppState::request_prune(cx);
        AppState::refresh_command_history(cx);
        let applied = AppState::get(cx).settings.clone();
        let integrated_title_bar = crate::domain::titlebar::integrated_title_bar(
            AppState::get(cx).window_os,
            applied.integrated_title_bar,
        );
        theme::apply_settings(&applied, window, cx);
        let mut view = Self {
            model: Workspace::new(1),
            file_picker: None,
            panes: HashMap::new(),
            _pane_subs: HashMap::new(),
            next_pane: 2,
            closed_panes: Vec::new(),
            client,
            focus: cx.focus_handle(),
            address: None,
            suggestions: Vec::new(),
            suggestion: None,
            suggest_task: None,
            suggest_listing: false,
            suggest_want: None,
            suggest_gen: 0,
            filter: None,
            filter_pane: None,
            picker: None,
            nav_measures: HashMap::new(),
            last_search: None,
            split_epoch: 0,
            dimming: Default::default(),
            reveal: None,
            closing: None,
            reveal_frame: Default::default(),
            reveal_facing: Default::default(),
            reveal_panel: Default::default(),
            pane_drop: Default::default(),
            preview,
            _preview_sub: preview_sub,
            overlay: None,
            covered: Vec::new(),
            applied,
            _settings_subs: settings_subs,
            sidebar_collapsed: Default::default(),
            sidebar_rename: None,
            sidebar_card: sidebar::Cards::new(cx),
            sidebar_resize: sidebar::SidebarResize::new(window, cx),
            tabs: Default::default(),
            toasts: Default::default(),
            history_menu: None,
            caret: caret_picker::CaretPicker::new(cx),
            title_menu: cx.new(|_| Default::default()),
            viewport: window.viewport_size(),
            frame: crate::ui::window_frame(
                window,
                restore_window.as_ref().and_then(|w| w.frame.as_ref()),
                cx,
            ),
            notice: None,
            update_offer: None,
            update_checking: false,
            update_installing: false,
            _update_startup: None,
            integrated_title_bar,
            panel_pins: PanelPins::default(),
            terminal: terminal_dock::TerminalDock::default(),
            theme_picker: None,
            option_picker: None,
            applied_themes: 0,
            applied_layouts: 0,
            diff_anchor: Default::default(),
            ai,
            ai_available: false,
            _retire_on_close: retire_on_close,
            backdrop: cx.new(|cx| crate::ui::backdrop::BackdropView::new(window, cx)),
            names_hint_open: false,
        };
        if let Some((request, answer)) = picker {
            let prefs = AppState::get(cx).store.file_picker;
            view.start_picker(start.clone(), request, prefs, answer, window, cx);
        } else {
            view.load_crash_notice(cx);
            view.schedule_update_check(cx);
            // An unreadable gpui-state.json was kept aside at start (W-R1).
            if let Some(notice) = cx.global_mut::<AppState>().store_notice.take() {
                view.show_toast(crate::domain::toast::ToastKind::Error, notice, cx);
            }
        }
        if let Some(saved) = restore_window {
            view.next_pane = 1;
            view.apply_saved_window(saved, window, cx);
        } else if let Some(moving) = tab_seed {
            view.next_pane = 1;
            view.start_with(moving, window, cx);
            view.start_bare(window, cx);
        } else {
            let mut state = view.initial_pane_state(&start, cx);
            if let Some(mode) = view_mode {
                state.view = mode;
            }
            if let Some(p) = &view.file_picker {
                state = file_picker::picker_pane(state, &p.request, p.prefs);
            }
            view.insert_pane(1, state, true, window, cx);
        }
        view.focus_active(window, cx);
        view.persist_session(cx);
        view
    }

    /// A torn-off window starts without sidebar, preview pane or Miller
    /// columns (#2371); each comes back with its usual toggle.
    fn start_bare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_pins = PanelPins {
            sidebar: Some(false),
            preview: Some(false),
        };
        for pane in self.panes.values() {
            pane.update(cx, |p, cx| p.run(CommandId::MillerLayers0, window, cx));
        }
    }

    /// A window opened for `request` (`ui::open_workspace_window`).
    pub fn opened(
        request: crate::ui::WindowRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::build(
            request.path,
            request.view,
            request.restore_window,
            request.tab_seed,
            None,
            window,
            cx,
        );
        // R:state-12: the path is known before the first listing, so the
        // field opens with it selected now; the listing landing later
        // never moves focus out of a field the user is typing in.
        // A pane showing the commit graph has no address bar (the graph
        // takes its place), so a torn-off graph tab keeps keyboard focus in
        // the graph instead of an address field nobody can see.
        if request.focus_address
            && view.effective_settings(cx).show_address_bar
            && !view.at_home(cx)
            && view.active_pane().read(cx).graph().is_none()
        {
            view.begin_address_edit(window, cx);
        }
        view
    }

    /// The address bar's text and selected byte range while it is being
    /// edited.
    pub fn address_field(&self, cx: &App) -> Option<(String, std::ops::Range<usize>)> {
        self.address.as_ref().map(|(input, _)| {
            let input = input.read(cx);
            (input.value().to_string(), input.selected_range())
        })
    }

    /// The address field's text line while it is being edited, in window
    /// px: the selection's and the caret's height (`PX3-N6`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn address_line_height(&self, cx: &App) -> Option<Pixels> {
        self.address
            .as_ref()
            .and_then(|(input, _)| input.read(cx).line_height())
    }

    /// The address field's text box height while it is being edited, in
    /// window px.
    #[cfg(any(test, feature = "test-support"))]
    pub fn address_box_height(&self, cx: &App) -> Option<Pixels> {
        self.address.as_ref().and_then(|(input, _)| {
            Some(
                input
                    .read(cx)
                    .prepaint_caret_geometry()?
                    .input_bounds()
                    .size
                    .height,
            )
        })
    }

    /// How far the address field's caret sits from the field's left edge,
    /// in window px (the typed text's advance with the caret at its end).
    #[cfg(any(test, feature = "test-support"))]
    pub fn address_caret_x(&self, cx: &App) -> Option<Pixels> {
        self.address.as_ref().and_then(|(input, _)| {
            let g = input.read(cx).prepaint_caret_geometry()?;
            Some(g.cursor_bounds().left() - g.input_bounds().left())
        })
    }

    /// The filter bar's text while it is open.
    pub fn filter_field(&self, cx: &App) -> Option<String> {
        self.filter
            .as_ref()
            .map(|(input, _)| input.read(cx).value().to_string())
    }

    /// The colour the filter bar's input paints its placeholder in, while
    /// it is open.
    #[cfg(any(test, feature = "test-support"))]
    pub fn filter_placeholder_colour(&self, cx: &App) -> Option<Hsla> {
        self.filter
            .as_ref()
            .map(|(input, _)| input.read(cx).placeholder_paint_color())
    }

    /// Whether the address field has keyboard focus.
    pub fn address_focused(&self, window: &Window, cx: &App) -> bool {
        self.address
            .as_ref()
            .is_some_and(|(input, _)| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn initial_pane_state(&self, path: &str, cx: &App) -> PaneState {
        let settings = &AppState::get(cx).settings;
        let mut state = PaneState::new(path);
        state.view = settings.view_mode();
        state.file_view_choice =
            Some(settings.default_file_view.clone()).filter(|id| !id.is_empty());
        state.set_show_hidden(settings.show_hidden);
        state
    }

    fn insert_pane(
        &mut self,
        id: PaneId,
        state: PaneState,
        eager: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PaneView> {
        let client = crate::ui::mutations::session(window, cx).client;
        let pane = cx.new(|cx| {
            let mut pane = if eager {
                PaneView::new(id, state, cx)
            } else {
                PaneView::new_deferred(id, state, cx)
            };
            pane.client = client;
            pane
        });
        let sub = cx.subscribe_in(
            &pane,
            window,
            move |this, _pane, ev: &PaneEvent, window, cx| this.on_pane_event(id, ev, window, cx),
        );
        cx.observe(&pane, |this, _, cx| {
            this.sync_preview(cx);
            cx.notify();
        })
        .detach();
        self.panes.insert(id, pane.clone());
        self._pane_subs.insert(id, sub);
        pane
    }

    /// Materializes `saved`'s tabs into `self.model`, loading only the active
    /// tab eagerly and restoring each tab's name.
    fn apply_saved_window(
        &mut self,
        saved: SavedWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_tab = saved.active_tab.min(saved.tabs.len().saturating_sub(1));
        let mut built = Vec::with_capacity(saved.tabs.len());
        let mut names = Vec::with_capacity(saved.tabs.len());
        for (idx, tab) in saved.tabs.into_iter().enumerate() {
            let (root, active, name) =
                self.materialize_saved_tab(tab, &[], idx == active_tab, window, cx);
            built.push((root, active));
            names.push(name);
        }
        self.model = Workspace::from_tabs(built, active_tab);
        for (idx, name) in names.into_iter().enumerate() {
            self.model.set_tab_name(idx, name);
        }
    }

    /// Materializes a persisted/transferred `SavedTab` into fresh pane entities
    /// and a live `Node` tree, returning `(root, active_pane_id, name)`.
    fn materialize_saved_tab(
        &mut self,
        saved: SavedTab,
        peeks: &[ExpandedPaths],
        eager: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Node, PaneId, Option<String>) {
        let mut peeks = peeks.iter();
        let root = saved
            .layout
            .map(&mut |leaf| self.materialize_leaf(leaf, peeks.next(), None, eager, window, cx));
        let panes = root.panes();
        let active = *panes.get(saved.active_leaf).unwrap_or(&panes[0]);
        (root, active, saved.name)
    }

    fn materialize_leaf(
        &mut self,
        leaf: SavedLeaf,
        peeks: Option<&ExpandedPaths>,
        luggage: Option<Luggage>,
        eager: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneId {
        let id = self.alloc_pane();
        let home = leaf.home && AppState::get(cx).settings.new_tab_home;
        let path = match home {
            true => &AppState::get(cx).home,
            false => &leaf.path,
        };
        // A pane brought along goes on as it was; a home screen starts anew.
        let luggage = luggage.filter(|_| !home);
        let mut state = match &luggage {
            Some(luggage) => luggage.state.clone(),
            None => self.initial_pane_state(path, cx),
        };
        if let Some(mode) = leaf.view.filter(|_| luggage.is_none()) {
            state.view = mode;
        }
        if let Some(id) = leaf.file_view {
            state.file_view_choice = Some(id).filter(|id| !id.is_empty());
        }
        state.address_bar = leaf.address_bar;
        if home {
            let at = state.path().to_string();
            state.start_at_home(&at, leaf.path);
            self.insert_home_pane(id, state, window, cx);
            return id;
        }
        if let Some(expanded) = peeks.filter(|p| !p.is_empty()) {
            state.peek = PeekSession::seeded(expanded.clone());
        }
        let pane = self.insert_pane(id, state, eager, window, cx);
        // The graph comes back with its pane, hidden while the feature is
        // off.
        if let Some(root) = leaf.git_graph {
            pane.update(cx, |p, cx| p.restore_graph_or_hide(&root, cx));
        }
        if let Some(luggage) = luggage {
            pane.update(cx, |p, _| p.unpack(luggage));
        }
        id
    }

    /// `pane` as a session saves it, and its Folder Peek expansions.
    fn capture_leaf(&self, pane: PaneId, cx: &App) -> (SavedLeaf, ExpandedPaths) {
        let Some(pane) = self.panes.get(&pane).map(|p| p.read(cx)) else {
            let leaf = SavedLeaf {
                path: AppState::get(cx).home.clone(),
                view: None,
                git_graph: None,
                file_view: None,
                address_bar: None,
                home: false,
            };
            return (leaf, ExpandedPaths::default());
        };
        let leaf = SavedLeaf {
            path: (pane.state.at_home().unwrap_or(pane.state.path())).to_string(),
            home: pane.home.is_some(),
            view: Some(pane.state.pane_view()),
            // `persistTab` keeps the pane's `gitGraph` (#272).
            git_graph: pane.saved_graph(cx),
            file_view: Some(pane.state.file_view_choice.clone().unwrap_or_default())
                .filter(|id| *id != AppState::get(cx).settings.default_file_view),
            address_bar: pane.state.address_bar,
        };
        (leaf, pane.state.peek.expanded.clone())
    }

    /// Captures the tab at `index` as a serializable `SavedTab` plus its
    /// transient Folder Peek expansions per leaf.
    pub fn capture_tab(&self, index: usize, cx: &App) -> Option<(SavedTab, Vec<ExpandedPaths>)> {
        let tab = self.model.tabs().get(index)?;
        let mut peeks = Vec::new();
        let layout = tab.root.clone().map(&mut |pane| {
            let (leaf, expanded) = self.capture_leaf(pane, cx);
            peeks.push(expanded);
            leaf
        });
        let active_leaf = tab
            .panes()
            .iter()
            .position(|&p| p == tab.active)
            .unwrap_or(0);
        Some((
            SavedTab {
                layout,
                active_leaf,
                name: tab.name.clone(),
            },
            peeks,
        ))
    }

    /// Captures this whole window's tabs and split layouts for persistence.
    pub fn capture_window(&self, cx: &App) -> SavedWindow {
        let tabs = (0..self.model.tabs().len())
            .filter_map(|i| self.capture_tab(i, cx).map(|(t, _)| t))
            .collect();
        SavedWindow {
            tabs,
            active_tab: self.model.active_index(),
            frame: self.frame.clone(),
        }
    }

    /// Keeps the session's record of where the window is (#2296).
    fn frame_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = crate::ui::window_frame(window, self.frame.as_ref(), cx);
        if frame != self.frame {
            self.frame = frame;
            self.persist_session(cx);
        }
    }

    fn persist_session(&self, cx: &mut App) {
        // A picker is no part of the session.
        if self.file_picker.is_some() {
            return;
        }
        let snapshot = self.capture_window(cx);
        AppState::record_window_session(self.client, snapshot, cx);
    }

    fn activate_current_tab_panes(&self, cx: &mut Context<Self>) {
        let ids = self.model.active_tab().panes();
        for id in ids {
            if self.pane_at_home(id, cx) {
                continue;
            }
            if let Some(pane) = self.panes.get(&id).cloned() {
                pane.update(cx, |p, cx| p.ensure_loaded(cx));
            }
        }
    }

    fn alloc_pane(&mut self) -> PaneId {
        let id = self.next_pane;
        self.next_pane += 1;
        id
    }

    pub fn active_pane(&self) -> Entity<PaneView> {
        self.panes[&self.model.active_pane()].clone()
    }

    /// The wallpaper picture this window draws, if any (AUD-1).
    #[cfg(any(test, feature = "test-support"))]
    pub fn wallpaper_image(&self, cx: &App) -> Option<std::sync::Arc<RenderImage>> {
        self.backdrop.read(cx).wallpaper_image()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn wallpaper_frame(&self, cx: &App) -> usize {
        self.backdrop.read(cx).wallpaper_frame()
    }

    /// The open Quick Open / command palette, if any.
    /// The address bar's folder suggestions, in display order.
    pub fn address_suggestions(&self) -> &[String] {
        &self.suggestions
    }

    /// Whether a modal surface is open (`dialogStore.hasModalOpen` over
    /// `OVERLAY_IDS`): a confirmation, a dialog, Quick Open, the command
    /// palette or the theme picker. Fullscreen preview is not one.
    pub fn modal_open(&self, cx: &App) -> bool {
        crate::ui::modal::is_open_in(self.client, cx)
            || self.dialog_blocks(cx)
            || self.picker.is_some()
            || self.theme_picker.is_some()
            || self.option_picker.is_some()
    }

    /// The pane the dialog on screen covers by itself: its own, while that is
    /// beside another and has the room. Otherwise it covers the window.
    fn dialog_pane(&self, cx: &App) -> Option<PaneId> {
        /// In design px.
        const ROOM: f32 = 440.;
        let pane = self.overlay.as_ref()?.pane?;
        let beside = self.model.active_tab().panes();
        let room = f32::from(self.panes.get(&pane)?.read(cx).seen_viewport().width);
        (beside.len() > 1 && beside.contains(&pane) && room / Tokens::get(cx).scale >= ROOM)
            .then_some(pane)
    }

    /// Whether a dialog is between the user and the active pane.
    fn dialog_blocks(&self, cx: &App) -> bool {
        self.overlay.is_some()
            && self
                .dialog_pane(cx)
                .is_none_or(|pane| pane == self.model.active_pane())
    }

    pub fn picker(&self) -> Option<Entity<Picker>> {
        self.picker.as_ref().map(|(p, _)| p.clone())
    }

    pub fn pane(&self, id: PaneId) -> Option<&Entity<PaneView>> {
        self.panes.get(&id)
    }

    pub fn workspace(&self) -> &Workspace {
        &self.model
    }

    pub fn preview(&self) -> &Entity<PreviewView> {
        &self.preview
    }

    /// The open Settings / Keyboard Shortcuts / cheatsheet dialog, if any.
    pub fn overlay(&self) -> Option<&Overlay> {
        self.overlay.as_ref().map(|o| &o.dialog)
    }

    /// Applies settings that changed since this window last looked: list
    /// options to its panes, the theme, and the graph's feature flag.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = AppState::get(cx);
        let (themes, layouts) = (state.themes_revision, state.layouts_revision);
        // Most changes to `AppState` are not to settings: every window looks
        // at each, so nothing is copied until something differs (#2550).
        if (themes, layouts) == (self.applied_themes, self.applied_layouts)
            && state.settings == self.applied
        {
            return;
        }
        let now = state.settings.clone();
        if themes != self.applied_themes {
            // User themes changed on disk: draw the theme as it reads now.
            self.applied_themes = themes;
            if self.theme_picker.is_none() {
                theme::apply_settings(&now, window, cx);
                window.refresh();
            }
        }
        if layouts != self.applied_layouts {
            // User layouts changed on disk: the regions draw as they read now.
            self.applied_layouts = layouts;
            cx.notify();
        }
        if now == self.applied {
            return;
        }
        let before = std::mem::replace(&mut self.applied, now.clone());
        let panes: Vec<Entity<PaneView>> = self.panes.values().cloned().collect();
        if before.show_hidden != now.show_hidden {
            for pane in &panes {
                pane.update(cx, |p, cx| p.set_show_hidden(now.show_hidden, cx));
            }
        }
        if before.show_git_status != now.show_git_status
            || before.show_scm_panel != now.show_scm_panel
        {
            for pane in &panes {
                pane.update(cx, |p, cx| p.git_setting_changed(window, cx));
            }
        }
        if before.enable_git_graph != now.enable_git_graph {
            for pane in &panes {
                pane.update(cx, |p, cx| {
                    p.graph_flag_changed(now.enable_git_graph, window, cx)
                });
            }
            if !now.enable_git_graph {
                self.focus_active(window, cx);
            }
        }
        if before.zoom_level != now.zoom_level {
            // The gesture's pixels per design pixel changed: end it where
            // it was (the WebView's root-style observer).
            self.preview.update(cx, |p, cx| p.end_resize(cx));
            self.end_terminal_resize(cx);
            self.end_panel_resizes(cx);
        }
        if before.theme != now.theme
            || before.zoom_level != now.zoom_level
            || before.premium_theme != now.premium_theme
            || before.icon_theme != now.icon_theme
        {
            theme::apply_settings(&now, window, cx);
            window.refresh();
        }
        if before.enable_terminal != now.enable_terminal {
            self.terminal_setting_changed(window, cx);
        }
        // Translucency is not applied here: a window keeps the material it
        // was built with (`ui::window_options`, #1757).
        self.sync_preview(cx);
        cx.notify();
    }

    /// Points the preview at the active pane's selection (nothing while
    /// the preview is hidden, so a hidden preview never reads files).
    /// The selected entry of pane `id` the preview follows.
    fn selected_path(&self, id: PaneId, cx: &App) -> Option<String> {
        let pane = self.panes.get(&id)?;
        match pane.read(cx).state.preview_selection() {
            crate::model::preview::PaneSelection::One(s) => Some(s.path),
            _ => None,
        }
    }

    /// Whether the preview is on screen: docked, or a large card (#2435).
    fn shows_preview(&self, cx: &App) -> bool {
        self.effective_settings(cx).show_preview_pane || self.preview.read(cx).is_modal()
    }

    fn sync_preview(&self, cx: &mut Context<Self>) {
        // "selecting a file in the explorer clears the diff". The diff
        // also belongs to its Source Control panel, whose reloads keep it
        // current: closing the panel (or turning Git status off) closes it,
        // so it can never go stale (review of batch G).
        // A commit's diff (from the graph, #366) needs no panel.
        let commit = self
            .preview
            .read(cx)
            .diff_target()
            .is_some_and(|t| t.commit.is_some());
        let stale = self
            .diff_anchor
            .borrow()
            .as_ref()
            .is_some_and(|(id, selected)| {
                *id != self.model.active_pane()
                    || self.selected_path(*id, cx) != *selected
                    || (!commit
                        && self
                            .panes
                            .get(id)
                            .is_none_or(|p| p.read(cx).scm_panel(cx).is_none()))
            });
        if stale {
            if let Some((id, _)) = self.diff_anchor.replace(None) {
                if let Some(pane) = self.panes.get(&id).cloned() {
                    pane.update(cx, |p, cx| p.scm_diff_closed(cx));
                }
            }
            self.preview.update(cx, |p, cx| p.close_diff(cx));
        }
        let subject = if self.shows_preview(cx) && self.at_home(cx) {
            None
        } else if self.shows_preview(cx) {
            let pane = self.active_pane();
            let state = &pane.read(cx).state;
            let shown = self.preview.read(cx).subject().cloned();
            preview_file_for(
                state.preview_selection(),
                state.awaiting_first_listing(),
                state.path(),
                shown.as_ref(),
            )
        } else {
            // Hiding the preview ends its resize, keeping the published
            // size (later input of that pointer goes nowhere), and forgets the pictures it remembered.
            self.preview.update(cx, |p, cx| {
                p.end_resize(cx);
                p.release_images(cx);
            });
            None
        };
        // A lineage group row stands in for the file while none is selected;
        // asking ends it once a file is (also with the preview hidden).
        let target = self
            .active_pane()
            .update(cx, |p, _| p.state.preview_target())
            .filter(|_| subject.is_none() && self.shows_preview(cx));
        self.preview.update(cx, |p, cx| {
            p.show(subject, cx);
            p.show_target(target, cx);
        });
        self.follow_terminal(cx);
    }

    fn on_preview_event(
        &mut self,
        _: &Entity<PreviewView>,
        ev: &PreviewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            PreviewEvent::StepSibling(delta) => {
                let Some(path) = self.preview.read(cx).subject().map(|s| s.path.clone()) else {
                    return;
                };
                self.active_pane()
                    .update(cx, |p, cx| p.select_sibling_file(&path, *delta, cx));
            }
            PreviewEvent::Open => {
                let pane = self.active_pane().clone();
                pane.update(cx, |p, cx| {
                    p.swallow_held_enter(window, cx);
                    p.open_selected(cx);
                });
            }
            PreviewEvent::ExitedFullscreen => {
                self.focus_active(window, cx);
                if !self.shows_preview(cx) {
                    self.sync_preview(cx);
                }
            }
            PreviewEvent::Diff(target, request) => {
                self.on_diff_request(target.clone(), request.clone(), window, cx)
            }
            PreviewEvent::ShowFile(path) => self.reveal_job_output(path.clone(), window, cx),
            PreviewEvent::RunPluginAction { package_id, action } => {
                let ctx = self.current_plugin_ui_context(cx);
                self.run_plugin_action(package_id.clone(), action.clone(), ctx, window, cx);
            }
        }
    }

    /// A diff button: the pane whose Source Control panel opened the diff
    /// owns it (`ownerPaneId`), and its panel runs the operation.
    fn on_diff_request(
        &mut self,
        target: crate::model::git::DiffTarget,
        request: preview::DiffRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self
            .diff_anchor
            .borrow()
            .as_ref()
            .and_then(|(id, _)| self.panes.get(id).cloned());
        match request {
            preview::DiffRequest::Close => self.close_scm_diff(cx),
            preview::DiffRequest::OpenFile => {
                if let Some(pane) = owner {
                    let path = paths::join(&target.root, &target.path);
                    pane.update(cx, |p, cx| p.open_file(path, cx));
                }
            }
            preview::DiffRequest::Op(op, patch) => {
                if let Some(pane) = owner {
                    pane.update(cx, |p, cx| p.scm_diff_action(target, op, patch, window, cx));
                }
            }
        }
    }

    /// Closes the preview's diff and clears its row in the panel that
    /// opened it.
    fn close_scm_diff(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.diff_anchor.replace(None) {
            if let Some(pane) = self.panes.get(&id).cloned() {
                pane.update(cx, |p, cx| p.scm_diff_closed(cx));
            }
        }
        self.preview.update(cx, |p, cx| p.close_diff(cx));
    }

    /// Shows the preview (if hidden) docked at `mode`.
    fn dock_preview(&mut self, mode: impl FnOnce(DockMode) -> DockMode, cx: &mut Context<Self>) {
        self.set_preview_pane(true, cx);
        AppState::update_settings(cx, |s| {
            s.preview_pane_position = mode(s.dock_mode()).as_str().into();
        });
    }

    /// This window's own change of the preview pane (`settingsStore`'s
    /// `showPreviewPane`, #2110): written to the shared settings for the next
    /// window to start from, while every other window keeps what it shows.
    fn set_preview_pane(&mut self, shown: bool, cx: &mut Context<Self>) {
        AppState::pin_panels(cx, Some(self.client));
        self.panel_pins.preview = None;
        AppState::update_settings(cx, |s| s.show_preview_pane = shown);
    }

    /// This window's own change of the sidebar (#2372), as
    /// [`Self::set_preview_pane`].
    /// The style this window's sidebar is drawn in.
    pub(crate) fn sidebar_mode(&self, cx: &App) -> SidebarMode {
        match self.file_picker {
            Some(_) => SidebarMode::Full,
            None => AppState::get(cx).settings.sidebar_mode(),
        }
    }

    fn set_sidebar_mode(&mut self, mode: SidebarMode, cx: &mut Context<Self>) {
        AppState::update_settings(cx, |s| s.set_sidebar_mode(mode));
        cx.notify();
    }

    pub(crate) fn set_sidebar(&mut self, shown: bool, cx: &mut Context<Self>) {
        AppState::pin_panels(cx, Some(self.client));
        self.panel_pins.sidebar = None;
        AppState::update_settings(cx, |s| s.show_sidebar = shown);
        cx.notify();
    }

    /// A pane switch from the keyboard leaves no row focused, so no ring
    /// (PS-47, `RowFocusRing::pane_switched`).
    fn keyboard_pane_switched(&self, cx: &mut Context<Self>) {
        crate::ui::pane::FocusRing::apply(self.ai.client, RowFocusRing::pane_switched, cx);
    }

    pub(crate) fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active_as(FocusReturn::Ordinary, window, cx);
    }

    /// Gives the active pane the keyboard. Focus coming in from outside
    /// every pane (an overlay, the address bar) is ordinary script focus
    /// for the row's ring unless it is a restore (`domain::focus_ring`).
    fn focus_active_as(&mut self, how: FocusReturn, window: &mut Window, cx: &mut Context<Self>) {
        // Restored inactive tabs load lazily on first activation.
        self.activate_current_tab_panes(cx);
        // Every pane or tab switch lands here: the filter bar, and an AI
        // filter or its request, end with the pane they belong to.
        if self
            .filter_pane
            .is_some_and(|p| p != self.model.active_pane())
        {
            self.close_filter(cx);
        }
        self.sync_preview(cx);
        // A pane's confirmation shows with its tab (`ui::modal::open_for`).
        let shown = self.model.active_tab().panes();
        let shown = shown.iter().filter_map(|id| self.panes.get(id));
        crate::ui::modal::show_owners(shown.map(|p| p.entity_id()).collect(), window, cx);
        let pane = self.active_pane();
        // An open dialog or palette keeps the keyboard: the list behind it
        // must not take keys (it gets focus back when the dialog closes).
        if how != FocusReturn::Stay && !self.modal_open(cx) {
            let from_outside = !self
                .panes
                .values()
                .any(|p| p.read(cx).holds_focus(window, cx));
            // The pane's graph when it shows one: its list is not rendered then.
            pane.update(cx, |p, cx| p.focus(window, cx));
            if from_outside && how == FocusReturn::Ordinary {
                crate::ui::pane::FocusRing::apply(self.ai.client, RowFocusRing::focus_returned, cx);
            }
        } else if self.dialog_pane(cx) == Some(self.model.active_pane()) {
            // Back to a pane its dialog covers.
            if let Some(Overlay::PluginSurface(v)) = self.overlay() {
                let focus = v.focus_handle(cx);
                if !focus.contains_focused(window, cx) {
                    focus.focus(window, cx);
                }
            }
        }
        self.title_window(window, cx);
    }

    /// Names the window after what its active pane shows.
    pub(super) fn title_window(&self, window: &mut Window, cx: &App) {
        if self.at_home(cx) {
            window.set_window_title(match self.home_alone(cx) {
                true => home::TITLE,
                false => home::PANE_TITLE,
            });
        } else if self.file_picker.is_none() {
            let pane = self.active_pane();
            let path = pane.read(cx).state.path();
            window.set_window_title(&match crate::model::trash::is_location(path) {
                true => "Recycle Bin".to_string(),
                false => wire::display(&paths::window_title(
                    path,
                    Some(&AppState::get(cx).home),
                    drives::name_of_root(path, cx),
                )),
            });
        }
    }

    fn on_pane_event(
        &mut self,
        id: PaneId,
        ev: &PaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            PaneEvent::Activated => {
                if self.model.active_pane() != id {
                    // The filter bar (and an AI filter or its request)
                    // belongs to the pane being left: end it there first.
                    self.close_filter(cx);
                    self.model.focus_pane(id);
                    self.sync_preview(cx);
                    cx.notify();
                }
            }
            // `ExplorerPane.svelte`'s pointer focus: a Ctrl press in another
            // pane leaves the active one active, and focus in it (#31).
            PaneEvent::AdditivePress => {
                let active = self.active_pane();
                if !active.read(cx).holds_focus(window, cx) {
                    active.update(cx, |p, cx| p.focus(window, cx));
                }
            }
            // A pane's first folder is a visit too: the WebView's
            // `navigateTo` records the startup load and every new tab's.
            PaneEvent::Visited(path) => record_visit(path, cx),
            // The search that had the keyboard is gone.
            PaneEvent::LeftHome => {
                if self.model.active_pane() == id {
                    self.focus_active(window, cx);
                }
            }
            PaneEvent::BackHome => self.back_home(id, window, cx),
            PaneEvent::Preview => self.open_large_preview(window, cx),
            PaneEvent::Choose(path) => self.picker_choose(path.clone(), window, cx),
            PaneEvent::Selected(path, is_dir) => self.picker_selected(path, *is_dir, window, cx),
            PaneEvent::Navigated(_) => {
                self.picker_intent();
                if self.model.active_pane() == id {
                    self.title_window(window, cx);
                    self.close_filter(cx);
                }
                self.persist_session(cx);
            }
            PaneEvent::Toast(kind, message) => self.show_toast(*kind, message.clone(), cx),
            PaneEvent::PluginEffects(package, effects) => {
                self.apply_plugin_effects(package.clone(), effects.clone(), window, cx)
            }
            PaneEvent::FileViewChosen => self.persist_session(cx),
            PaneEvent::TileNamesHidden => {
                self.show_toast_with(
                    crate::domain::toast::ToastKind::Info,
                    "File names are hidden in Tiles view. Show them to rename.".into(),
                    None,
                    Some(crate::domain::toast::ToastAction {
                        label: "Show names".into(),
                        effect: crate::domain::toast::ToastEffect::ShowTileNames,
                    }),
                    std::time::Duration::from_millis(6000),
                    cx,
                );
            }
            PaneEvent::OpenDiff(target) => {
                // The diff this replaces loses its row in the panel that
                // opened it, unless that panel is opening the new one.
                let previous = self.diff_anchor.borrow().as_ref().map(|(p, _)| *p);
                if let Some(prev) = previous.filter(|p| *p != id || target.commit.is_some()) {
                    if let Some(pane) = self.panes.get(&prev).cloned() {
                        pane.update(cx, |p, cx| p.scm_diff_closed(cx));
                    }
                }
                self.diff_anchor
                    .replace(Some((id, self.selected_path(id, cx))));
                // `settingsStore.openPreviewPane()`.
                if !self.effective_settings(cx).show_preview_pane {
                    self.set_preview_pane(true, cx);
                }
                let target = target.clone();
                self.preview.update(cx, |p, cx| p.open_diff(target, cx));
            }
            PaneEvent::CloseDiff => {
                if self
                    .diff_anchor
                    .borrow()
                    .as_ref()
                    .is_some_and(|(anchor, _)| *anchor == id)
                {
                    self.close_scm_diff(cx);
                }
            }
            PaneEvent::ScmLoaded(root) => {
                let root = root.clone();
                self.preview.update(cx, |p, cx| p.recheck_diff(&root, cx));
            }
            PaneEvent::GraphTargetsChanged => {
                if self.model.active_pane() == id {
                    self.sync_picker_targets(cx);
                }
            }
            PaneEvent::TransferToOther(sources, mode) => {
                let other = self.transfer_target(id, cx);
                if let Some(other) = other.and_then(|o| self.panes.get(&o)).cloned() {
                    let dest = wire::native(other.read(cx).state.path());
                    other.update(cx, |p, cx| {
                        p.transfer(sources.clone(), dest, *mode, window, cx)
                    });
                }
            }
        }
        cx.notify();
    }

    /// The pane "Copy to Other Pane" takes `id`'s selection to. One on its
    /// home screen has no folder to put it in.
    fn transfer_target(&self, id: PaneId, cx: &App) -> Option<PaneId> {
        (self.model.other_pane(id)).filter(|other| !self.pane_at_home(*other, cx))
    }

    fn remove_pane_entities(&mut self, ids: &[PaneId]) {
        for id in ids {
            self.panes.remove(id);
            self._pane_subs.remove(id);
            self.nav_measures.remove(id);
        }
    }

    fn prune_closed_panes(&mut self) {
        self.closed_panes
            .retain(|p| self.model.tab_by_id(p.tab_id).is_some());
    }

    fn has_live_closed_pane(&self) -> bool {
        self.closed_panes
            .iter()
            .any(|p| self.model.tab_by_id(p.tab_id).is_some())
    }

    /// This window's session / registry client id (`window_id().as_u64()`).
    pub fn client_id(&self) -> u64 {
        self.client
    }

    /// Snapshots and closes tab `index`.
    fn close_tab_at(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab_indices([index], window, cx);
    }

    /// Snapshots and closes tabs at `indices` (strictly descending); closes the
    /// window when closing the last remaining tab, marking the record
    /// `from_closed_window = true` (`d9c8e661a`). The last tab of the last
    /// window is not pushed: closing it ends the app, and the next launch
    /// restores it from the session ([`AppState::window_closed`]), so
    /// Ctrl+Shift+T must not reopen it too.
    fn close_tab_indices(
        &mut self,
        indices: impl IntoIterator<Item = usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut closed_any = false;
        for index in indices {
            let Some((saved, peeks)) = self.capture_tab(index, cx) else {
                continue;
            };
            let is_last = self.model.tabs().len() <= 1;
            // A home screen has no folder to bring back.
            let reopens = !saved.is_home();
            if reopens && (!is_last || AppState::other_windows_open(self.client, cx)) {
                let seq = AppState::next_close_seq(cx);
                AppState::push_closed_tab(
                    ClosedTabRecord {
                        tab: saved,
                        closed_at: index,
                        from_closed_window: is_last,
                        window_tabs: None,
                        closed_seq: seq,
                    },
                    peeks,
                    cx,
                );
            }
            if is_last {
                AppState::mark_window_closing_recorded(self.client, cx);
                window.remove_window();
                return;
            }
            if let Closed::Panes(ids) = self.model.close_tab(index) {
                self.remove_pane_entities(&ids);
            }
            closed_any = true;
        }
        if closed_any {
            self.prune_closed_panes();
            self.focus_active(window, cx);
            self.persist_session(cx);
        }
    }

    /// Closes `pane`. One leaving a split with a single other pane in the
    /// active tab first slides away (USER-7): the survivor takes the
    /// keyboard and lays out at its full size now, its entries going
    /// straight to their places, and the closing pane is covered from the
    /// divider's side over the split's 220ms before it leaves (`closing`). Elsewhere, or with
    /// reduced motion, it closes at once, as the WebView's always does.
    fn close_pane_id(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_closing(window, cx);
        let tab = self.model.active_tab();
        let survivor = match tab.root.sibling_context(pane) {
            Some((leaves, _, _)) if leaves.len() == 1 && tab.panes().contains(&pane) => {
                Some(leaves[0])
            }
            _ => None,
        };
        match survivor.filter(|_| !cx.reduce_motion()) {
            Some(survivor) => {
                self.activate_pane(survivor, window, cx);
                self.reveal = Some(crate::domain::pane_reveal::Reveal::closing(survivor, pane));
                let task = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(crate::domain::pane_reveal::REVEAL)
                        .await;
                    let _ = this.update_in(cx, |ws, window, cx| ws.finish_closing(window, cx));
                });
                self.closing = Some((pane, task));
                cx.notify();
            }
            None => self.close_pane_now(pane, window, cx),
        }
    }

    /// The closing pane leaves now, if one is closing, and the window
    /// redraws without it (the timer's update draws nothing by itself).
    fn finish_closing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, _task)) = self.closing.take() else {
            return;
        };
        if self.reveal.is_some_and(|r| r.closing) {
            self.reveal = None;
        }
        self.close_pane_now(pane, window, cx);
        cx.notify();
    }

    /// Closes a pane: if it was the only pane in its tab, closes that tab;
    /// otherwise snapshots its split sibling context for Ctrl+Shift+T (#229).
    fn close_pane_now(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_index) = self.model.tab_of(pane) else {
            return;
        };
        if self.model.tabs()[tab_index].panes().len() <= 1 {
            self.close_tab_at(tab_index, window, cx);
            return;
        }
        let tab = &self.model.tabs()[tab_index];
        let tab_id = tab.id;
        let entity = self.panes.get(&pane);
        if let (Some((sibling_leaves, side, ratio)), Some(entity)) = (
            tab.root.sibling_context(pane),
            entity.filter(|p| p.read(cx).home.is_none()),
        ) {
            let st = &entity.read(cx).state;
            let record = ClosedPaneRecord {
                tab_id,
                sibling_leaves,
                side,
                ratio,
                path: st.path().to_string(),
                view: st.pane_view(),
                file_view: st.file_view_choice.clone(),
                address_bar: st.address_bar,
                peeks: st.peek.expanded.clone(),
                closed_seq: AppState::next_close_seq(cx),
            };
            push_closed_pane(&mut self.closed_panes, record);
        }
        if let Closed::Panes(ids) = self.model.close_pane(pane) {
            self.remove_pane_entities(&ids);
        }
        self.focus_active(window, cx);
        self.persist_session(cx);
    }

    /// Restores the most recently closed surface (#229, A:122, `d9c8e661a`):
    /// a closed split pane back into its tab if newer than the newest closed
    /// tab, else a closed tab (in this window) or closed window (a new window
    /// with address bar selected).
    fn restore_closed_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prune_closed_panes();
        let pane_seq = self.closed_panes.last().map(|p| p.closed_seq);
        let tab_seq = AppState::get(cx).closed_tabs.peek().map(|t| t.closed_seq);
        if prefers_pane_restore(pane_seq, tab_seq) {
            if let Some(record) = self.closed_panes.pop() {
                let id = self.alloc_pane();
                let mut state = self.initial_pane_state(&record.path, cx);
                state.view = record.view;
                state.file_view_choice = record.file_view;
                state.address_bar = record.address_bar;
                if !record.peeks.is_empty() {
                    state.peek = PeekSession::seeded(record.peeks);
                }
                self.insert_pane(id, state, true, window, cx);
                if self.model.reinsert_pane(
                    record.tab_id,
                    &record.sibling_leaves,
                    id,
                    record.side,
                    record.ratio,
                ) {
                    self.focus_active(window, cx);
                    self.persist_session(cx);
                } else {
                    self.remove_pane_entities(&[id]);
                }
            }
            return;
        }
        if let Some(closed) = AppState::pop_closed_tab(cx) {
            self.reopen(closed, window, cx);
        }
    }

    /// Opens a closed tab where it was, or a closed window.
    fn reopen(&mut self, (record, peeks): ClosedTab, window: &mut Window, cx: &mut Context<Self>) {
        if record.from_closed_window {
            let restore = record
                .window_tabs
                .unwrap_or_else(|| SavedWindow::single(record.tab.clone()));
            let path = restore.active_path().to_string();
            let view = restore.active_view();
            let request = crate::ui::WindowRequest {
                path,
                view,
                parent: Some(window.bounds()),
                focus_address: true,
                restore_window: Some(restore),
                ..Default::default()
            };
            crate::ui::open_workspace_window(request, cx);
            return;
        }
        let (root, active, name) = self.materialize_saved_tab(record.tab, &peeks, true, window, cx);
        self.model.insert_tab_at(record.closed_at, root, active);
        self.model.set_tab_name(self.model.active_index(), name);
        self.focus_active(window, cx);
        self.persist_session(cx);
    }

    pub(crate) fn new_tab_at(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.new_tab_seeded(path, None, window, cx);
    }

    /// A new tab; a restored one gets back its peeks (#1308).
    fn new_tab_seeded(
        &mut self,
        path: &str,
        peeks: Option<ExpandedPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_address_edit(window, cx);
        // A new tab takes the Miller and address bar choices of the pane it
        // opened from; a pane following Settings passes that on by having
        // none (#1964, #2387).
        let source = self.panes.get(&self.model.active_pane()).cloned();
        let (miller, address_bar) = source.as_ref().map_or((None, None), |p| {
            let state = &p.read(cx).state;
            (state.miller, state.address_bar)
        });
        let id = self.alloc_pane();
        // A new tab on the source pane's own folder is seeded with its rows,
        // view and sort, and selects the row its listing will pick, so it
        // draws no empty or unselected frame while that listing runs
        // (`createAndRegisterExplorer`'s seed, A:077, #1729).
        let mut state = match source.map(|p| p.read(cx).state.clone_seed(path)) {
            Some(Some(seeded)) => seeded,
            _ => self.initial_pane_state(path, cx),
        };
        state.miller = miller;
        state.address_bar = address_bar;
        if let Some(expanded) = peeks {
            state.peek = PeekSession::seeded(expanded);
        }
        self.insert_pane(id, state, true, window, cx);
        self.model.new_tab(id);
        self.focus_active(window, cx);
        self.persist_session(cx);
    }

    /// Where New Pane opens one (`defaultPaneLayout`, #228): dwindle along
    /// the longer axis, or always right or down.
    fn new_pane_side(&self, window: &Window, cx: &App) -> Side {
        match AppState::get(cx).settings.default_pane_layout.as_str() {
            "right" => Side::Right,
            "down" => Side::Down,
            _ => {
                let vp = window.viewport_size();
                Workspace::dwindle_side(f32::from(vp.width), f32::from(vp.height))
            }
        }
    }

    fn split(&mut self, side: Option<Side>, window: &mut Window, cx: &mut Context<Self>) {
        let source_id = self.model.active_pane();
        let source = self.active_pane();
        let side = side.unwrap_or_else(|| self.new_pane_side(window, cx));
        if AppState::get(cx).settings.new_tab_home {
            let id = self.insert_home(window, cx);
            self.place_beside(&[source_id], id, side, window, cx);
            return;
        }
        let state = PaneState::split_from(&source.read(cx).state);
        self.open_beside(&[source_id], state, side, window, cx);
    }

    /// Opens a pane with `state` on `side` of `beside`, and focuses it.
    fn open_beside(
        &mut self,
        beside: &[PaneId],
        state: PaneState,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.alloc_pane();
        self.insert_pane(id, state, true, window, cx);
        self.place_beside(beside, id, side, window, cx);
    }

    fn place_beside(
        &mut self,
        beside: &[PaneId],
        id: PaneId,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_active = self.model.active_pane();
        self.model.split(beside, id, side);
        self.show_split(beside, was_active, window, cx);
    }

    // ── Command routing ───────────────────────────────────────────────────

    /// Runs `id` if it is available now. Every way of starting a command
    /// (its key, the palette, a menu, a terminal route, a toolbar button, a
    /// test's `Run`) ends here or at the `Run` capture below, which refuses
    /// the same commands before a pane can handle one: `executeCommand`
    /// runs only a command whose `when` admits it.
    pub fn run(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.admits(id, cx) {
            return;
        }
        // A command finds the tab as it will be: a closing pane has left.
        self.finish_closing(window, cx);
        use CommandId::*;
        match id {
            OpenTerminal => self.terminal_here(window, cx),
            ToggleTerminal => self.toggle_terminal(window, cx),
            InsertPathsIntoTerminal => self.insert_paths_into_terminal(window, cx),
            NewTab if AppState::get(cx).settings.new_tab_home => self.open_home_tab(window, cx),
            NewTab => {
                let path = self.active_pane().read(cx).state.path().to_string();
                self.new_tab_at(&path, window, cx);
            }
            CloseTab => self.close_tab_at(self.model.active_index(), window, cx),
            // The large card is in front of what the others close (#2520).
            // The full-screen preview is the pane's own, and leaves the
            // shortcut what it does there (#2593).
            CloseSurface if self.preview.read(cx).is_modal() => {
                (self.preview).update(cx, |p, cx| p.set_fullscreen(false, window, cx));
            }
            CloseSurface | ClosePane => {
                let pane = self.model.active_pane();
                if id == ClosePane || self.model.active_tab().panes().len() > 1 {
                    self.close_pane_id(pane, window, cx);
                } else {
                    self.close_tab_at(self.model.active_index(), window, cx);
                }
            }
            RestoreClosedTab => self.restore_closed_surface(window, cx),
            OpenWorkspace => self.open_workspace_picker(window, cx),
            // `workspace.open` and `workspace.saveQuick` both open the
            // dialog on its list.
            ManageWorkspaces | SaveWorkspace => self.open_workspaces(window, cx),
            NextTab => {
                self.end_address_edit(window, cx);
                self.model.next_tab();
                self.focus_active(window, cx);
                self.persist_session(cx);
            }
            PrevTab => {
                self.end_address_edit(window, cx);
                self.model.prev_tab();
                self.focus_active(window, cx);
                self.persist_session(cx);
            }
            NewPane => self.split(None, window, cx),
            SplitLeft => self.split(Some(Side::Left), window, cx),
            SplitRight => self.split(Some(Side::Right), window, cx),
            SplitUp => self.split(Some(Side::Up), window, cx),
            SplitDown => self.split(Some(Side::Down), window, cx),
            FocusPaneLeft | FocusPaneRight | FocusPaneUp | FocusPaneDown => {
                let side = match id {
                    FocusPaneLeft => Side::Left,
                    FocusPaneRight => Side::Right,
                    FocusPaneUp => Side::Up,
                    _ => Side::Down,
                };
                if self.model.focus_direction(side) {
                    self.focus_active(window, cx);
                    self.keyboard_pane_switched(cx);
                    self.persist_session(cx);
                }
            }
            ToggleDualPane => {
                let removed = self.model.collapse_to_active();
                if removed.is_empty() {
                    self.split(Some(Side::Right), window, cx);
                } else {
                    self.remove_pane_entities(&removed);
                    self.focus_active(window, cx);
                    self.persist_session(cx);
                }
            }
            FocusNextPane | FocusPane1 | FocusPane2 | FocusPane3 | FocusPane4 | FocusPane5
            | FocusPane6 | FocusPane7 | FocusPane8 => {
                let focused = match crate::domain::commands::pane_number(id) {
                    Some(n) => self.model.focus_nth_pane(n),
                    None => self.model.focus_next_pane(),
                };
                if focused {
                    self.focus_active(window, cx);
                    self.keyboard_pane_switched(cx);
                    self.persist_session(cx);
                }
            }
            PaneToNewTab => {
                self.pane_to_tab(self.model.active_pane(), None, window, cx);
            }
            PaneToNewWindow => {
                if let Some(pane) = self.model.leaving(self.model.active_pane()) {
                    // It reads this workspace, which is being updated.
                    let this = cx.entity();
                    window.defer(cx, move |window, cx| {
                        crate::ui::tear_off_tab(this, pane, None, window, cx);
                    });
                }
            }
            NewWindow => {
                // The new window inherits this window's folder and view
                // (`52d0022ae`) and opens over it, offset (`b4eaa1212`),
                // with its address bar ready for typing (#820).
                let state = &self.active_pane().read(cx).state;
                let request = crate::ui::WindowRequest {
                    path: state.path().to_string(),
                    view: Some(state.pane_view()),
                    parent: Some(window.bounds()),
                    focus_address: true,
                    ..Default::default()
                };
                crate::ui::open_workspace_window(request, cx);
            }
            Quit => cx.quit(),
            SidebarFull => self.set_sidebar_mode(SidebarMode::Full, cx),
            SidebarNames => self.set_sidebar_mode(SidebarMode::Names, cx),
            SidebarIcons => self.set_sidebar_mode(SidebarMode::Icons, cx),
            FocusFilesSidebar | ToggleSidebar => {
                let shown = self.effective_settings(cx).show_sidebar;
                self.set_sidebar(!shown, cx);
            }
            TogglePreviewPane => {
                let shown = !self.effective_settings(cx).show_preview_pane;
                self.set_preview_pane(shown, cx);
                // Focus anywhere in the pane stays (Space on its section
                // stop); focus the preview held, or none, goes to the list.
                if !self.active_pane().read(cx).holds_focus(window, cx) {
                    self.focus_active(window, cx);
                }
            }
            OpenLargePreview => self.open_large_preview(window, cx),
            // The active pane's own, saved with it (#2387); Settings holds
            // what the other panes follow.
            ToggleAddressBar => {
                let shown = !self.effective_settings(cx).show_address_bar;
                let pane = self.active_pane();
                pane.update(cx, |p, _| p.state.address_bar = Some(shown));
                self.persist_session(cx);
            }
            ToggleScmTreeView => {
                AppState::update_settings(cx, |s| s.scm_tree_view = !s.scm_tree_view)
            }
            GitShowGraph => {
                // `when: settingsStore.enableGitGraph`: keys do nothing
                // while the feature flag is off.
                if AppState::get(cx).settings.enable_git_graph {
                    self.active_pane()
                        .update(cx, |p, cx| p.toggle_graph(window, cx));
                }
            }
            GitFetch => self.active_pane().update(cx, |p, cx| p.git_fetch(cx)),
            GitOpenIssues => self.active_pane().update(cx, |p, cx| p.git_open_issues(cx)),
            GitGraphRefresh
            | GitGraphSelectOlderOnLine
            | GitGraphSelectNewerOnLine
            | GitGraphUndo => {
                if let Some(graph) = self.active_pane().read(cx).graph() {
                    graph.update(cx, |g, cx| match id {
                        GitGraphRefresh => g.refresh_with_fetch(cx),
                        GitGraphSelectOlderOnLine => g.step_on_line(LineDirection::Older, cx),
                        GitGraphSelectNewerOnLine => g.step_on_line(LineDirection::Newer, cx),
                        _ => g.request_undo(cx),
                    });
                }
            }
            ToggleScmPanel => {
                let opened = self
                    .active_pane()
                    .update(cx, |p, cx| p.toggle_scm(window, cx));
                // The panel depends on the indicators, so opening it turns
                // them on (`view.toggleScmPanel`).
                if opened {
                    AppState::update_settings(cx, |s| s.show_git_status = true);
                }
            }
            CyclePreviewPanePosition => self.dock_preview(DockMode::cycle, cx),
            PreviewPanePositionRight => self.dock_preview(|_| DockMode::Right, cx),
            PreviewPanePositionBottom => self.dock_preview(|_| DockMode::Bottom, cx),
            PreviewPanePositionTop => self.dock_preview(|_| DockMode::Top, cx),
            PreviewPanePositionAuto => self.dock_preview(|_| DockMode::Auto, cx),
            // `view.toggleTheme`: dark goes light, anything else dark.
            ToggleTheme => AppState::update_settings(cx, |s| {
                s.theme = if s.theme == "dark" { "light" } else { "dark" }.into()
            }),
            SwitchTheme => self.open_theme_picker(ThemePickerKind::Color, window, cx),
            SwitchLayout => self.open_theme_picker(ThemePickerKind::Layout, window, cx),
            SwitchIconTheme => self.open_theme_picker(ThemePickerKind::Icon, window, cx),
            SetListColumns => {
                let current = AppState::get(cx).settings.list_view_columns;
                self.open_option_picker(
                    OptionPurpose::ListColumns,
                    "Select column count",
                    crate::domain::option_picker::list_column_options(current),
                    window,
                    cx,
                )
            }
            SetTileSize => {
                let current = self.active_pane().read(cx).wanted_tile_size(cx);
                self.open_option_picker(
                    OptionPurpose::TileSize,
                    "Select tile size",
                    crate::domain::option_picker::tile_size_options(current),
                    window,
                    cx,
                )
            }
            ToggleFloatingIslands => AppState::update_settings(cx, |s| {
                use crate::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID};
                s.layout_theme = if s.layout_theme == FLOATING_ISLANDS_ID {
                    DEFAULT_ID
                } else {
                    FLOATING_ISLANDS_ID
                }
                .into()
            }),
            ToggleTranslucency => {
                if AppState::get(cx).platform_material.is_some() {
                    AppState::update_settings(cx, |s| s.translucency = !s.translucency);
                }
            }
            About => {
                self.open_dialog(Overlay::About, AboutView::new, window, cx);
            }
            CheckForUpdates => self.check_for_updates(true, cx),
            ReportIssue => {
                self.open_dialog(Overlay::Report, ReportView::new, window, cx);
            }
            OpenLogs => {
                if let Some(dir) = AppState::get(cx).log_dir.clone() {
                    let _ = std::fs::create_dir_all(&dir);
                    let wire = crate::domain::wire::to_wire(&dir);
                    self.navigate_active(&wire, cx);
                } else {
                    self.show_toast(
                        crate::domain::toast::ToastKind::Error,
                        "Could not open the logs folder.".into(),
                        cx,
                    );
                }
            }
            ZoomIn | ZoomOut | ZoomReset => AppState::update_settings(cx, |s| match id {
                ZoomIn => s.zoom_by(10.),
                ZoomOut => s.zoom_by(-10.),
                _ => s.zoom_level = 100.,
            }),
            OpenSettings => self.open_settings(window, cx),
            OpenKeybindings => drop(self.open_settings_at(Section::Shortcuts, window, cx)),
            OpenPlugins => drop(self.open_settings_at(Section::Plugins, window, cx)),
            OpenJobsPanel => {
                let me = cx.entity().downgrade();
                let new = |w: &mut Window, cx: &mut Context<_>| JobsView::new(me, w, cx);
                self.open_dialog(Overlay::Jobs, new, window, cx);
            }
            CropImage => self.open_image_editor(window, cx),
            InstallPlugin => {
                let settings = self.open_settings_at(Section::Plugins, window, cx);
                let plugins = settings.read(cx).plugins().clone();
                if let Some(error) = plugins.update(cx, |v, cx| v.install(window, cx)) {
                    self.show_toast(crate::ui::pane::ToastKind::Error, error, cx);
                }
            }
            ShortcutCheatsheet => {
                let available = self.availability(cx);
                let new =
                    |w: &mut Window, cx: &mut Context<_>| CheatsheetView::new(available, w, cx);
                self.open_dialog(Overlay::Cheatsheet, new, window, cx);
            }
            FileRecovery => {
                let opener = window.focused(cx).map(|h| h.downgrade());
                self.open_dialog(Overlay::Recovery, RecoveryView::new, window, cx);
                if let Some(open) = &mut self.overlay {
                    open.opener = opener;
                }
            }
            // A hidden address bar has no field to focus (`admits` refuses
            // it): an unrendered input would swallow every key.
            FocusAddressBar => self.begin_address_edit(window, cx),
            FilterCurrentDir => self.open_filter(window, cx),
            // `recent.openRecent` opens Quick Open, whose empty query lists
            // the recent files (`general-commands.ts`).
            QuickOpen | OpenRecent => self.open_picker(PickerKind::QuickOpen, window, cx),
            ClearRecentFiles => {
                AppState::update_history(cx, [crate::model::history::Op::ClearRecent]);
            }
            OpenContentSearch => self.open_content_search(window, cx),
            CommandPalette => self.open_picker(PickerKind::Commands, window, cx),
            BookmarkCurrent | RemoveCurrentBookmark => {
                let path = self.active_pane().read(cx).state.path().to_string();
                AppState::update_store(cx, |s| {
                    if id == BookmarkCurrent {
                        s.add_bookmark(&path);
                    } else {
                        s.remove_bookmark(&path);
                    }
                });
            }
            OpenRecycleBin => self.navigate_active(crate::model::trash::LOCATION, cx),
            Undo | Redo | RedoAlt => {
                let direction = if id == Undo {
                    crate::model::mutations::Direction::Undo
                } else {
                    crate::model::mutations::Direction::Redo
                };
                crate::ui::mutations::run_history(direction, window, cx);
            }
            _ => match crate::domain::commands::setting_toggle(id) {
                // A generated settings toggle (A:032): flip it through the
                // shared settings, as the Settings switch does.
                Some(key) => AppState::update_settings(cx, |s| *s = s.toggled(key)),
                None => {
                    let pane = self.active_pane();
                    pane.update(cx, |p, cx| p.run(id, window, cx));
                }
            },
        }
        self.sync_preview(cx);
        cx.notify();
    }

    /// What palette rows and keys are offered now.
    /// Switch Theme... or Switch Layout... (one picker, `ThemePicker.svelte`).
    fn open_theme_picker(
        &mut self,
        kind: ThemePickerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::theme_picker::{ThemePicker, ThemePickerEvent};
        let picker = cx.new(|cx| ThemePicker::with_kind(kind, window, cx));
        let sub = cx.subscribe_in(
            &picker,
            window,
            |this, _, ev: &ThemePickerEvent, window, cx| match ev {
                ThemePickerEvent::Closed => {
                    this.theme_picker = None;
                    this.focus_active(window, cx);
                    cx.notify();
                }
            },
        );
        self.theme_picker = Some((picker, sub));
        cx.notify();
    }

    /// "Set List View Column Count" or "Tile View: Set Size"
    /// (`dialogStore.openPicker`, `OptionPicker.svelte`).
    fn open_option_picker(
        &mut self,
        purpose: OptionPurpose,
        title: &str,
        options: Vec<PickerOption>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::option_picker::{OptionPicker, OptionPickerEvent};
        let picker = cx.new(|cx| OptionPicker::new(title, options, window, cx));
        let sub = cx.subscribe_in(
            &picker,
            window,
            move |this, _, ev: &OptionPickerEvent, window, cx| {
                if let OptionPickerEvent::Chosen(id) = ev {
                    this.option_chosen(purpose, id, window, cx);
                }
                this.option_picker = None;
                this.focus_active(window, cx);
                cx.notify();
            },
        );
        self.option_picker = Some((picker, sub));
        cx.notify();
    }

    /// "Workspaces: Open..." (`workspace.openNamed`): a second menu listing
    /// the saved workspaces; picking one restores its layout.
    fn open_workspace_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = AppState::get(cx)
            .store
            .workspaces
            .iter()
            .map(|w| PickerOption::plain(&w.id, &w.name))
            .collect();
        self.open_option_picker(
            OptionPurpose::Workspace,
            "Open workspace",
            options,
            window,
            cx,
        );
    }

    /// `windowTabsManager.restoreFromState(workspace.state)`: the window's
    /// tabs become the workspace's.
    pub(crate) fn restore_workspace(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(saved) = AppState::get(cx)
            .store
            .workspaces
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.state.clone())
        else {
            return;
        };
        self.replace_tabs(saved, window, cx);
    }

    /// Replaces every tab with `saved`'s (the old panes are released; a
    /// closed pane of a replaced tab can no longer come back).
    fn replace_tabs(&mut self, saved: SavedWindow, window: &mut Window, cx: &mut Context<Self>) {
        if saved.tabs.is_empty() {
            return;
        }
        self.close_filter(cx);
        self.end_address_edit(window, cx);
        let old = self.model.all_panes();
        self.apply_saved_window(saved, window, cx);
        self.remove_pane_entities(&old);
        // Tab ids restart with the new tabs: old records would name them.
        self.closed_panes.clear();
        self.tabs.clear_reveal();
        self.focus_active(window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    /// Renames the tab at `index` (`renameTab`): a split tab only, and the
    /// named layout is saved as a workspace (#228).
    pub(crate) fn rename_tab(&mut self, index: usize, input: &str, cx: &mut Context<Self>) -> bool {
        if !self.model.rename_tab(index, input) {
            return false;
        }
        if let (Some((tab, _)), Some(name)) = (
            self.capture_tab(index, cx),
            self.model.tabs()[index].name.clone(),
        ) {
            let now = AppState::now_ms();
            AppState::update_store(cx, |s| {
                crate::domain::window_session::save_workspace(
                    &mut s.workspaces,
                    &name,
                    SavedWindow::single(tab),
                    now,
                );
            });
        }
        self.persist_session(cx);
        cx.notify();
        true
    }

    fn option_chosen(
        &mut self,
        purpose: OptionPurpose,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match purpose {
            OptionPurpose::ListColumns => {
                if let Ok(n) = id.parse::<usize>() {
                    AppState::update_settings(cx, |s| s.list_view_columns = n);
                }
            }
            OptionPurpose::TileSize => {
                let Some(size) = crate::domain::thumbnails::ThumbnailSize::parse(id) else {
                    return;
                };
                // The folder takes the size, and a built-in view switches
                // to Tiles to show it (`view.setTileSize`).
                let pane = self.active_pane().clone();
                let folder = pane.read(cx).state.path().to_string();
                pane.update(cx, |p, cx| {
                    if !p.state.shows_images() {
                        p.set_view(crate::domain::navigation::ViewMode::Tiles, cx)
                    }
                });
                AppState::set_folder_tile_size(cx, &folder, size);
            }
            OptionPurpose::Workspace => self.restore_workspace(id, window, cx),
        }
    }

    /// The open option picker, if any.
    pub fn option_picker(&self) -> Option<Entity<crate::ui::option_picker::OptionPicker>> {
        self.option_picker.as_ref().map(|(p, _)| p.clone())
    }

    /// The open theme picker, if any.
    pub fn theme_picker(&self) -> Option<Entity<crate::ui::theme_picker::ThemePicker>> {
        self.theme_picker.as_ref().map(|(p, _)| p.clone())
    }

    /// Runs the window's surface key for `key`, if it is one now
    /// (`domain::window_keys`); true when the key goes no further. Text
    /// fields (gpui-component's `Input` context) and the terminal keep their
    /// keys. An open menu still gets the Escape that closed the filter, as
    /// `ContextMenu.svelte`'s own window listener does; no command runs from
    /// it there, since the menu's binding is the deeper one.
    pub(crate) fn surface_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::domain::window_keys::{
            surface_key, swallows_unmatched_suffix, KeyScope, SurfaceKey, WindowKey,
        };
        let stack = window.context_stack();
        let within = |name: &str| stack.iter().any(|c| c.contains(name));
        let scope = KeyScope {
            input: within("Input"),
            exclusive_field: within(crate::ui::actions::RENAME_FIELD),
            terminal: within("Terminal"),
            modal: self.modal_open(cx),
            chord_pending: window.has_pending_keystrokes(),
            chord_prefix: !window
                .possible_bindings_for_input(std::slice::from_ref(keystroke))
                .is_empty(),
            filter_open: self.filter.is_some(),
        };
        // A chord's prefix, then a key that continues none of its bindings:
        // the key is swallowed and the chord ends, instead of GPUI
        // replaying the prefix and typing the key.
        if scope.chord_pending {
            let continues = window.pending_input_keystrokes().is_some_and(|pending| {
                window
                    .possible_bindings_for_input(pending)
                    .iter()
                    .any(|binding| {
                        binding
                            .keystrokes()
                            .get(pending.len())
                            .is_some_and(|next| keystroke.should_match(next))
                    })
            });
            if swallows_unmatched_suffix(scope, continues, keystroke.is_modifier_key()) {
                end_pending_chord(window, cx);
                return true;
            }
        }
        let m = &keystroke.modifiers;
        let key = WindowKey {
            key: &keystroke.key,
            ctrl: m.control,
            platform: m.platform,
            alt: m.alt,
            shift: m.shift,
        };
        // A picker's own keys, ahead of bindings that share them (Alt+Right
        // is Focus Next Pane's).
        let own = crate::domain::file_picker::own_key(
            key.key,
            key.alt,
            key.ctrl || key.platform,
            scope.input,
        );
        if let Some(id) = own.filter(|_| self.file_picker.is_some() && !scope.modal) {
            if self.admits(id, cx) {
                self.run(id, window, cx);
            }
            return true;
        }
        let command = match surface_key(key, scope) {
            // `explorer.closeFilter()`: the bar closes and the full listing
            // returns; the keyboard stays where it was.
            Some(SurfaceKey::CloseFilter) => {
                self.close_filter(cx);
                cx.notify();
                return !within(crate::ui::menus::MENU_CONTEXT);
            }
            // `explorer.openFilter()` unless it is open already.
            Some(SurfaceKey::OpenFilter) => {
                if self.filter.is_none() && self.admits(CommandId::FilterCurrentDir, cx) {
                    self.open_filter(window, cx);
                }
                return true;
            }
            Some(SurfaceKey::OpenJobs) => CommandId::OpenJobsPanel,
            Some(SurfaceKey::OpenSettings) => CommandId::OpenSettings,
            Some(SurfaceKey::ToggleDualPane) => CommandId::ToggleDualPane,
            None => return false,
        };
        // From a text field, an unavailable surface shortcut stays the
        // field's key (`SURFACE_COMMANDS`).
        if scope.input && !self.admits(command, cx) {
            return false;
        }
        self.run(command, window, cx);
        true
    }

    /// Whether `id` may run now (`commands::available`).
    fn admits(&self, id: CommandId, cx: &App) -> bool {
        available(id, self.availability(cx))
    }

    fn availability(&self, cx: &App) -> Availability {
        let pane = self.active_pane().read(cx);
        Availability {
            graph_active: pane.graph().is_some(),
            git_graph_enabled: AppState::get(cx).settings.enable_git_graph,
            address_bar_hidden: !self.effective_settings(cx).show_address_bar,
            peek_enabled: pane.state.capability()
                != crate::domain::folder_peek::PeekCapability::None,
            peek_target: pane.state.peek_command_target().is_some(),
            peek_escape: pane.state.peek_escape_target().is_some(),
            lineage_offered: !pane.state.lineage.offered().is_empty(),
            selection_has_edits: pane.state.selection_has_edits(),
            terminal_enabled: AppState::get(cx).settings.enable_terminal,
            can_go_back: pane.state.can_go_back(),
            can_go_forward: pane.state.can_go_forward(),
            can_go_up: pane.state.can_go_up(),
            has_selection: !pane.state.selection.is_empty(),
            several_tabs: self.model.tabs().len() > 1,
            can_restore_tab: self.has_live_closed_pane()
                || !AppState::get(cx).closed_tabs.is_empty(),
            panes: self.model.active_tab().panes().len(),
            transfer_target: (self.transfer_target(self.model.active_pane(), cx)).is_some(),
            crop_target: self.crop_target(cx).is_some(),
            translucency_available: AppState::get(cx).platform_material.is_some(),
            folder_peek: AppState::get(cx).settings.folder_peek,
            bookmarked: AppState::get(cx).store.is_bookmarked(pane.state.path()),
            has_workspaces: !AppState::get(cx).store.workspaces.is_empty(),
            has_recent: !AppState::get(cx).store.recent.is_empty(),
            picking: self.file_picker.is_some(),
            home: self.at_home(cx),
        }
    }

    fn open_settings_at(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SettingsView> {
        let view = self.open_dialog(Overlay::Settings, SettingsView::new, window, cx);
        view.update(cx, |v, cx| v.select_section(section, window, cx));
        view
    }

    fn open_workspaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let new = |w: &mut Window, cx: &mut Context<_>| WorkspacesView::new(me, w, cx);
        self.open_dialog(Overlay::Workspaces, new, window, cx);
    }

    /// Makes a dialog and shows it as `overlay`, in place of the palette or
    /// the dialog on screen; its `DialogEvent`s close it or open the dialog
    /// they name. Returns its view.
    fn open_dialog<V: Render + EventEmitter<DialogEvent>>(
        &mut self,
        overlay: fn(Entity<V>) -> Overlay,
        new: impl FnOnce(&mut Window, &mut Context<V>) -> V,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<V> {
        // A dialog beside the active pane is not in the way of what the user
        // is doing: it waits under this one instead of being thrown away.
        let mut covered = Vec::new();
        if self.overlay.is_some() && !self.dialog_blocks(cx) && self.covered.len() < 4 {
            covered = std::mem::take(&mut self.covered);
            covered.extend(self.overlay.take());
        }
        let view = cx.new(|cx| new(window, cx));
        let events = cx.subscribe_in(&view, window, |this, from, ev: &DialogEvent, window, cx| {
            // A dialog another one covers has no say in what is on screen.
            let shown = this.overlay.as_ref().map(|o| o.view.entity_id());
            if shown != Some(from.entity_id()) {
                return;
            }
            if let DialogEvent::PluginEffects {
                package_id,
                effects,
            } = ev
            {
                this.apply_plugin_effects(package_id.clone(), effects.clone(), window, cx);
                cx.notify();
                return;
            }
            if let DialogEvent::Close = ev {
                this.close_overlay(window, cx);
                return;
            }
            if let Some(open) = this.overlay.take() {
                open.release(window, cx);
            }
            match ev {
                DialogEvent::OpenKeybindings => {
                    this.open_settings_at(Section::Shortcuts, window, cx);
                }
                DialogEvent::OpenSettings => this.open_settings(window, cx),
                DialogEvent::OpenLayoutsFolder => this.open_layouts_folder(window, cx),
                DialogEvent::RunPluginAction { package_id, action } => {
                    let ctx = this.current_plugin_ui_context(cx);
                    this.run_plugin_action(package_id.clone(), action.clone(), ctx, window, cx);
                }
                DialogEvent::Close | DialogEvent::PluginEffects { .. } => unreachable!(),
            }
            cx.notify();
        });
        if let Some(Overlay::PluginSurface(v)) = self.overlay().cloned() {
            v.update(cx, |v, cx| v.notify_closed(cx));
        }
        for dropped in std::mem::replace(&mut self.covered, covered) {
            dropped.release(window, cx);
        }
        self.picker = None;
        self.overlay = Some(OpenOverlay {
            dialog: overlay(view.clone()),
            view: view.clone().into(),
            opener: None,
            pane: None,
            _events: events,
        });
        cx.notify();
        view
    }

    /// Search in Files over the active pane's folder. A chosen match opens
    /// in its default app at its line; when that fails, the pane goes to
    /// the match's folder instead (`selectResult`).
    fn open_content_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.active_pane().read(cx).state.path().to_string();
        let last = self.last_search.take();
        let new = |w: &mut Window, cx: &mut Context<_>| ContentSearchView::new(root, last, w, cx);
        let view = self.open_dialog(Overlay::ContentSearch, new, window, cx);
        // However it closes.
        cx.observe_release(&view, |this, view, cx| {
            this.last_search = view.memory(cx).or(this.last_search.take());
        })
        .detach();
        cx.subscribe_in(&view, window, |this, _, ev: &OpenMatch, window, cx| {
            this.overlay = None;
            this.focus_active(window, cx);
            let launch = AppState::get(cx).launcher.clone();
            let path = ev.path.clone();
            let line = u32::try_from(ev.line).ok().filter(|l| *l > 0);
            let task = AppState::spawn_blocking(cx, {
                let native = crate::domain::wire::native(&path);
                move || launch(&native, line)
            });
            let pane = this.active_pane().downgrade();
            let opened = path.clone();
            cx.spawn(async move |_, cx| {
                let result = task.await;
                if result.is_ok() {
                    cx.update(|cx| crate::ui::opened::record(&opened, cx));
                }
                if result.is_err() {
                    let name = wire::display(paths::basename(&path));
                    let failed = format!("Could not open {name}");
                    pane.update(cx, |p, cx| {
                        cx.emit(PaneEvent::Toast(crate::ui::pane::ToastKind::Error, failed));
                        if let Some(parent) = paths::parent(&path) {
                            p.navigate(&parent, cx);
                        }
                    })
                    .ok();
                }
            })
            .detach();
            cx.notify();
        })
        .detach();
    }

    /// Runs plugin contribution `key` on the active pane's folder and
    /// selection; a failure is reported under its plugin's name.
    pub fn run_plugin(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let invocation = self.plugin_invocation(cx);
        let key = key.to_string();
        // Handlers open dialogs on this view: run them once this update
        // has released it.
        window.defer(cx, move |window, cx| {
            crate::ui::plugins::run(&key, &invocation, window, cx);
        });
    }

    /// AI Rename's or AI Organize's suggestion dialog for one file. The
    /// destination candidates are the active pane's folders, then the
    /// bookmarks (`gatherCandidates`).
    pub fn open_ai_suggest(
        &mut self,
        purpose: crate::ui::ai::suggest::Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active_pane();
        let file = match &purpose {
            crate::ui::ai::suggest::Purpose::Rename(p)
            | crate::ui::ai::suggest::Purpose::Organize(p) => p.clone(),
        };
        let parent = paths::parent(&file).unwrap_or_default();
        let folders: Vec<String> = pane
            .read(cx)
            .state
            .own_entries()
            .into_iter()
            .filter(|e| e.is_dir)
            .map(|e| e.path)
            .collect();
        let state = AppState::get(cx);
        let candidates = crate::domain::ai_suggest::candidates(
            &parent,
            folders,
            state.store.all_bookmarks().cloned(),
        );
        let ctx = crate::ui::ai::suggest::Context {
            pane: pane.downgrade(),
            caller: self.ai.caller(),
            owner: self.ai.owner.check(),
            candidates,
            count: state
                .store
                .ai_rename_count
                .unwrap_or(crate::domain::ai_suggest::DEFAULT_RENAME_COUNT),
        };
        let new = |w: &mut Window, cx: &mut Context<_>| SuggestView::new(purpose, ctx, w, cx);
        self.open_dialog(Overlay::AiSuggest, new, window, cx);
    }

    /// Open with… for one file (`OpenWithDialog.svelte`, #822, #2199).
    /// On Windows, delegates to Windows' own chooser without recording open
    /// history (Windows reports success for a cancelled dialog too).
    fn open_with(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if AppState::get(cx).window_os == crate::domain::titlebar::WindowOs::Windows {
            let show = (AppState::get(cx).open_with.show_system_dialog)(path, 0);
            let show = crate::ui::mutations::tracked(show, cx);
            cx.spawn(async move |this, cx| {
                if let Err(err) = show.await {
                    this.update(cx, |this, cx| {
                        this.show_toast(crate::domain::toast::ToastKind::Error, err, cx);
                    })
                    .ok();
                }
            })
            .detach();
            return;
        }
        let new = |w: &mut Window, cx: &mut Context<_>| OpenWithView::new(path, w, cx);
        let view = self.open_dialog(Overlay::OpenWith, new, window, cx);
        // A successful launch is an open (`onFileLaunched`, #1525).
        cx.subscribe(
            &view,
            |_, _, launched: &crate::ui::open_with::Launched, cx| {
                crate::ui::opened::record(&launched.0, cx)
            },
        )
        .detach();
    }

    /// The open Search in Files dialog, if any.
    pub fn content_search(&self) -> Option<Entity<ContentSearchView>> {
        match self.overlay() {
            Some(Overlay::ContentSearch(v)) => Some(v.clone()),
            _ => None,
        }
    }

    /// Settings' Layout "Open folder" (`LayoutThemeSetting.svelte`,
    /// `ensure_layouts_dir`): makes the folder if it is missing and goes
    /// there; a failure is a toast.
    fn open_layouts_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let made = AppState::get(cx)
            .layouts_dir
            .clone()
            .ok_or_else(|| "no settings folder".to_string())
            .and_then(|dir| {
                std::fs::create_dir_all(&dir)
                    .map(|_| dir)
                    .map_err(|e| e.to_string())
            });
        match made {
            Ok(dir) => self.navigate_active(&crate::domain::wire::to_wire(&dir), cx),
            Err(e) => self.show_toast(
                crate::domain::toast::ToastKind::Error,
                format!("Could not open the layouts folder: {e}"),
                cx,
            ),
        }
        self.focus_active(window, cx);
    }

    pub fn navigate_active(&mut self, path: &str, cx: &mut Context<Self>) {
        let pane = self.active_pane();
        pane.update(cx, |p, cx| p.navigate(path, cx));
    }

    /// A breadcrumb or the anchor: an ancestor, shown as it is (no
    /// auto-enter back down into the folder just left).
    fn navigate_active_exact(&mut self, path: &str, cx: &mut Context<Self>) {
        let pane = self.active_pane();
        pane.update(cx, |p, cx| p.navigate_exact(path, cx));
    }

    // ── Address bar ───────────────────────────────────────────────────────

    fn begin_address_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.active_pane().read(cx).state.path().to_string();
        let len = path.len();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Enter path...")
                .default_value(path)
        });
        input.update(cx, |st, cx| {
            st.focus(window, cx);
            st.set_selected_range(0..len, cx);
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    // The highlight named a pick for the old text; Enter
                    // must open what is typed now, not wait for the listing.
                    this.suggestion = None;
                    let text = input.read(cx).value().to_string();
                    this.update_suggestions(&text, true, cx);
                }
                InputEvent::PressEnter { .. } => {
                    let text = match this.suggestion.and_then(|i| this.suggestions.get(i)) {
                        Some(s) => s.clone(),
                        None => input.read(cx).value().to_string(),
                    };
                    let target = paths::normalize_input(&text, Some(&AppState::get(cx).home));
                    this.end_address_edit(window, cx);
                    this.navigate_active(&target, cx);
                }
                // Ignore the blur from switching apps; keep the typed path.
                InputEvent::Blur if window.is_window_active() => this.end_address_edit(window, cx),
                _ => {}
            },
        );
        self.address = Some((input, sub));
        self.suggestions.clear();
        self.suggestion = None;
        cx.notify();
    }

    fn end_address_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.address.take().is_some() {
            self.suggest_task = None;
            self.suggest_gen += 1;
            self.suggestions.clear();
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Lists the typed folder's subfolders on the background executor,
    /// after `SUGGEST_DEBOUNCE` when `debounce` (typing; Tab lists at
    /// once). Only the newest request's result lands (A:161).
    fn update_suggestions(&mut self, text: &str, debounce: bool, cx: &mut Context<Self>) {
        self.suggest_gen += 1;
        let text = text.to_string();
        let executor = cx.background_executor().clone();
        self.suggest_task = Some(cx.spawn(async move |this, cx| {
            if debounce {
                executor.timer(SUGGEST_DEBOUNCE).await;
            }
            this.update(cx, |this, cx| {
                this.suggest_want = Some(text);
                if !std::mem::replace(&mut this.suggest_listing, true) {
                    this.run_suggest_listing(cx);
                }
            })
            .ok();
        }));
    }

    /// Runs the wanted listing, then the one wanted meanwhile, if any.
    fn run_suggest_listing(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.suggest_want.take() else {
            self.suggest_listing = false;
            return;
        };
        let gen = self.suggest_gen;
        let home = AppState::get(cx).home.clone();
        let (dir, prefix) = paths::split_autocomplete_input(&text, Some(&home));
        let native_dir = wire::native(&dir);
        let listing = AppState::spawn_blocking(cx, move || subfolder_names(&native_dir));
        cx.spawn(async move |this, cx| {
            let names = listing.await;
            let suggestions: Vec<String> =
                paths::filter_suggestions(names.iter().map(String::as_str), &prefix)
                    .into_iter()
                    .map(|n| paths::join(&dir, n))
                    .collect();
            this.update(cx, |this, cx| {
                if this.address.is_some() && this.suggest_gen == gen {
                    this.suggestions = suggestions;
                    this.suggestion = None;
                    cx.notify();
                }
                this.run_suggest_listing(cx);
            })
            .ok();
        })
        .detach();
    }

    fn address_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.suggestions.len();
        match e.keystroke.key.as_str() {
            "escape" => {
                if n > 0 {
                    // A pending listing must not reopen the dropdown.
                    self.suggest_task = None;
                    self.suggest_gen += 1;
                    self.suggestions.clear();
                    self.suggestion = None;
                } else {
                    self.end_address_edit(window, cx);
                }
            }
            "down" if n > 0 => self.suggestion = Some(self.suggestion.map_or(0, |i| (i + 1) % n)),
            "up" if n > 0 => {
                self.suggestion = Some(self.suggestion.map_or(n - 1, |i| (i + n - 1) % n))
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Tab or Shift+Tab in the address field (`BreadcrumbAutocomplete`'s
    /// `event.key === "Tab"`): with suggestions open it applies the
    /// highlighted one (else the first), a slash after it, and keeps the
    /// keyboard; with none it is the window's Tab.
    fn address_tab(&mut self, _: &tab_keys::FieldTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pick) = self
            .suggestions
            .get(self.suggestion.unwrap_or(0))
            .map(|s| paths::join(s, ""))
        else {
            return cx.propagate();
        };
        if let Some((input, _)) = &self.address {
            input.update(cx, |st, cx| st.set_value(pick.clone(), window, cx));
        }
        self.update_suggestions(&pick, false, cx);
        cx.notify();
    }

    // ── Filter bar ────────────────────────────────────────────────────────

    fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((input, _)) = &self.filter {
            input.update(cx, |st, cx| st.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter..."));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    // Editing the query returns to the substring filter.
                    this.clear_ai_filter(cx);
                    this.active_pane()
                        .update(cx, |p, cx| p.set_filter(&text, cx));
                }
                InputEvent::PressEnter { .. } => this.focus_active(window, cx),
                _ => {}
            },
        );
        self.active_pane()
            .update(cx, |p, _| p.state.filter_open = true);
        self.filter = Some((input, sub));
        self.filter_pane = Some(self.model.active_pane());
        self.refresh_ai_availability(cx);
        cx.notify();
    }

    /// The pane the filter bar belongs to (it may no longer be active),
    /// if it is still open.
    fn filter_owner(&self) -> Option<Entity<PaneView>> {
        self.filter_pane
            .and_then(|id| self.panes.get(&id).cloned())
            .or_else(|| self.filter.is_some().then(|| self.active_pane()))
    }

    fn close_filter(&mut self, cx: &mut Context<Self>) {
        if self.filter.is_some() {
            self.clear_ai_filter(cx);
        }
        let owner = self.filter_owner();
        self.filter_pane = None;
        if self.filter.take().is_some() {
            if let Some(pane) = owner {
                pane.update(cx, |p, cx| {
                    p.state.close_filter();
                    cx.notify();
                });
            }
        }
    }

    // ── Overlays ──────────────────────────────────────────────────────────

    /// The active pane's graph state for the palette: whether it shows a
    /// graph, and that graph's live Git targets.
    fn git_palette(&self, cx: &App) -> (bool, Vec<PaletteTarget>) {
        match self.active_pane().read(cx).graph() {
            Some(g) => (true, g.read(cx).state().palette_targets()),
            None => (false, Vec::new()),
        }
    }

    /// Keeps an open palette's Git rows in step with the active graph.
    fn sync_picker_targets(&mut self, cx: &mut Context<Self>) {
        let Some((picker, _)) = &self.picker else {
            return;
        };
        let picker = picker.clone();
        let (_, targets) = self.git_palette(cx);
        let available = self.availability(cx);
        picker.update(cx, |p, cx| p.set_git_targets(available, targets, cx));
    }

    fn open_picker(&mut self, kind: PickerKind, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.active_pane().read(cx).state.path().to_string();
        let (_, targets) = self.git_palette(cx);
        let available = self.availability(cx);
        let picker = cx.new(|cx| Picker::with_git(kind, cwd, available, targets, window, cx));
        if kind == PickerKind::QuickOpen {
            let pane = self.active_pane().downgrade();
            picker.update(cx, |p, _| {
                p.set_pane(std::rc::Rc::new(move |cx: &App| {
                    let pane = pane.upgrade()?;
                    let state = &pane.read(cx).state;
                    Some((state.path().to_string(), state.own_entries()))
                }))
            });
            // A file picker's: from where it started, only what it takes.
            if let Some(picking) = self.file_picker.as_mut() {
                let scope = (picking.request.clone(), picking.root.clone());
                picker.update(cx, |p, cx| p.restrict_to(scope.0, scope.1, window, cx));
                self.picker_intent();
            }
            // Vanished paths leave the history, and the open list follows.
            let prune = AppState::prune_history(cx);
            let weak = picker.downgrade();
            cx.spawn(async move |_, cx| {
                if prune.await {
                    weak.update(cx, |picker, cx| picker.requery(cx)).ok();
                }
            })
            .detach();
        }
        let sub = cx.subscribe_in(&picker, window, |this, _, ev: &PickerEvent, window, cx| {
            this.picker = None;
            match ev {
                PickerEvent::Dismissed => this.focus_active(window, cx),
                PickerEvent::RunCommand(id) => {
                    // The palette hands focus back to the row before the
                    // command runs, so a new tab or pane restores (#1729)
                    // the ring that return lit (`split-pane-hover`).
                    this.focus_active(window, cx);
                    window.dispatch_action(Box::new(Run::palette(*id)), cx);
                }
                PickerEvent::RunPlugin(key) => {
                    this.focus_active(window, cx);
                    this.run_plugin(key, window, cx);
                    // A plugin command is a registry command in the WebView,
                    // so the palette's `executeCommand` records its use too
                    // (PQO-R1).
                    crate::ui::actions::record_use(key, cx);
                }
                PickerEvent::RunGitTarget(action) => {
                    this.focus_active(window, cx);
                    if let Some(graph) = this.active_pane().read(cx).graph() {
                        let action = action.clone();
                        graph.update(cx, |g, cx| g.run_palette(action, cx));
                    }
                }
                PickerEvent::OpenPath {
                    path,
                    is_dir,
                    place,
                } if *place != Place::Here => {
                    this.focus_active(window, cx);
                    this.open_elsewhere(path, *is_dir, *place, window, cx);
                }
                PickerEvent::OpenPath { path, is_dir, .. } => {
                    this.focus_active(window, cx);
                    if *is_dir {
                        this.navigate_active(path, cx);
                    } else {
                        let path = path.clone();
                        this.active_pane().update(cx, |p, cx| p.open_file(path, cx));
                    }
                }
            }
            cx.notify();
        });
        // One modal at a time: the palette replaces an open dialog.
        if self.dialog_blocks(cx) {
            self.overlay = None;
        }
        self.picker = Some((picker, sub));
        cx.notify();
    }

    /// Opens `path` in a new tab or pane (#2440): a folder there, or a
    /// file's folder with the file selected.
    fn open_elsewhere(
        &mut self,
        path: &str,
        is_dir: bool,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_closing(window, cx);
        self.end_address_edit(window, cx);
        let folder = match is_dir {
            true => path.to_string(),
            false => crate::domain::paths::parent(path).unwrap_or_else(|| path.into()),
        };
        match place {
            Place::NewPane => {
                let side = self.new_pane_side(window, cx);
                let pane = self.model.active_pane();
                self.split_at(pane, &[pane], &folder, side, window, cx);
            }
            Place::NewTab | Place::Here => self.new_tab_at(&folder, window, cx),
        }
        if !is_dir {
            let pane = self.active_pane();
            pane.update(cx, |p, cx| p.reveal_entry(path.to_string(), cx));
        }
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    fn run_tab(&mut self, action: TabAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            TabAction::Close(i) => self.close_tab_at(i, window, cx),
            TabAction::CloseOthers(keep) => {
                let count = self.model.tabs().len();
                if keep < count {
                    self.close_tab_indices((0..count).rev().filter(|&i| i != keep), window, cx);
                }
            }
            TabAction::CloseRight(index) => {
                let count = self.model.tabs().len();
                self.close_tab_indices((index + 1..count).rev(), window, cx);
            }
            // `duplicateTab`: a copy of the whole pane layout, right after
            // it and active.
            TabAction::Duplicate(i) => {
                if let Some((saved, peeks)) = self.capture_tab(i, cx) {
                    self.end_address_edit(window, cx);
                    let (root, active, name) =
                        self.materialize_saved_tab(saved, &peeks, true, window, cx);
                    self.model.insert_tab_at(i + 1, root, active);
                    self.model.set_tab_name(self.model.active_index(), name);
                    self.tabs.clear_reveal();
                    self.focus_active(window, cx);
                    self.persist_session(cx);
                }
            }
        }
        cx.notify();
    }

    /// The panes of `tab` as its names tell them: one that is closing is
    /// still drawn (`closing`), but has left (#2424).
    fn staying(&self, tab: &Tab) -> Node {
        let left = self.closing.as_ref().map(|(pane, _)| *pane);
        let staying = left.and_then(|pane| tab.root.clone().remove(pane));
        staying.unwrap_or_else(|| tab.root.clone())
    }

    /// Whether pane `id` of the shown tab is titled, in any layout (#2409).
    /// A closing pane keeps its title until it is covered.
    fn titles_pane(&self, id: PaneId, cx: &App) -> bool {
        let tab = self.model.active_tab();
        let staying = self.staying(tab).panes();
        let panes = match staying.contains(&id) {
            true => staying.len(),
            false => tab.panes().len(),
        };
        // A home screen says what it is, but among others it is one of them.
        (panes > 1 || !self.pane_at_home(id, cx))
            && AppState::get(cx).settings.show_folder_title
            && crate::domain::pane_title::adds_a_name(panes, self.shows_tab_strip(cx))
    }

    /// Whether pane `id` has a title of its own: the layout does not frame
    /// it, and its address bar does not name the folder (#2402).
    fn titles_itself(&self, id: PaneId, lt: &LayoutTokens, cx: &App) -> bool {
        lt.frame.is_none() && self.titles_pane(id, cx) && !self.shows_address_bar(id, cx)
    }

    /// The title raised on pane `id`'s edge, where the layout has them so.
    fn pane_title(&self, id: PaneId, lt: &LayoutTokens, cx: &App) -> Option<PaneTitle> {
        let shown = lt.title_raise > 0. && self.titles_itself(id, lt, cx);
        shown.then(|| PaneTitle::new(lt, self.panes[&id].read(cx).header_fill(cx)))
    }

    /// The title that is pane `id`'s first line, in every other layout
    /// (#2425).
    fn title_row(
        &self,
        id: PaneId,
        this: &WeakEntity<Self>,
        active: bool,
        tk: &Tokens,
        lt: &LayoutTokens,
        cx: &App,
    ) -> Option<AnyElement> {
        let shown = lt.title_raise <= 0.
            && lt.placement.pane_title != crate::domain::layout::PaneTitlePlace::TopLeftNotch
            && self.titles_itself(id, lt, cx);
        shown.then(|| pane_title::row(self.title_name(id, this, active, cx), tk).into_any_element())
    }

    /// Where a pane's address bar reads the room it has in a notch.
    fn nav_room(&self, id: PaneId) -> Option<std::rc::Rc<std::cell::Cell<f32>>> {
        self.nav_measures.get(&id).map(|m| m.nav.clone())
    }

    /// Folder title placed inside a pane's top-left cutout notch when the
    /// address bar is hidden (`Placement::pane_title == TopLeftNotch`).
    fn title_notch(
        &self,
        id: PaneId,
        this: &WeakEntity<Self>,
        active: bool,
        tk: &Tokens,
        lt: &LayoutTokens,
        cx: &App,
    ) -> Option<AnyElement> {
        let shown = lt.placement.pane_title == crate::domain::layout::PaneTitlePlace::TopLeftNotch
            && self.titles_itself(id, lt, cx);
        shown.then(|| pane_title::row(self.title_name(id, this, active, cx), tk).into_any_element())
    }

    /// The names of `panes`, one tab's: those that would read the same say
    /// which parent folder each is in (#2443).
    fn pane_names(&self, panes: &[PaneId], cx: &App) -> Vec<String> {
        let path = |id: &PaneId| match self.panes.get(id) {
            Some(_) if self.pane_at_home(*id, cx) => home::PANE_TITLE.into(),
            Some(pane) => pane.read(cx).state.path().to_string(),
            None => String::new(),
        };
        let paths: Vec<String> = panes.iter().map(path).collect();
        let names =
            crate::domain::paths::disambiguate_titles(&paths, &|p| drives::name_of_root(p, cx));
        names.iter().map(|name| wire::display(name)).collect()
    }

    /// Pane `id`'s name in the shown tab. One that is closing no longer
    /// changes what the others are called.
    fn pane_name(&self, id: PaneId, cx: &App) -> SharedString {
        let mut panes = self.staying(self.model.active_tab()).panes();
        let at = panes.iter().position(|p| *p == id).unwrap_or_else(|| {
            panes = vec![id];
            0
        });
        self.pane_names(&panes, cx).swap_remove(at).into()
    }

    /// What drags pane `id` to another place in its tab, or out of it. One by
    /// itself can still go to another window (#2591).
    fn pane_grip(&self, id: PaneId, this: &WeakEntity<Self>, cx: &App) -> Option<PaneGrip> {
        let panes = self.staying(self.model.active_tab()).panes();
        (panes.contains(&id) && self.file_picker.is_none())
            .then(|| PaneGrip::new(Moves::Pane(id), self.pane_name(id, cx), this.clone()))
            .map(|grip| self.carried_by_strips(grip, id, cx))
    }

    fn title_name(
        &self,
        id: PaneId,
        this: &WeakEntity<Self>,
        active: bool,
        cx: &App,
    ) -> pane_title::Name {
        let pane = self.panes[&id].read(cx);
        let name = self.pane_name(id, cx);
        pane_title::Name {
            pane: id,
            path: match pane.home {
                Some(_) => name.clone(),
                None => wire::display(pane.state.path()).into(),
            },
            name,
            active,
            grip: self.pane_grip(id, this, cx),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_node(
        &self,
        node: &Node,
        key: String,
        owner: &SplitOwner,
        tk: &Tokens,
        lt: &LayoutTokens,
        split: bool,
        heads: &mut HashMap<PaneId, PaneHead>,
        cx: &App,
    ) -> AnyElement {
        match node {
            Node::Leaf(id) => {
                let active = *id == self.model.active_pane();
                let mut head = heads.remove(id).unwrap_or_default();
                let pane =
                    (head.body.take()).unwrap_or_else(|| self.panes[id].clone().into_any_element());
                if let Some(cutout) = lt.cutout {
                    if split {
                        let pane_ent = self.panes[id].clone();
                        let inline =
                            !self.pane_at_home(*id, cx) && pane_ent.read(cx).has_inline_left(cx);
                        let tl = head.nav.take().or_else(|| head.title_notch.take());
                        let tr = head.controls.take();
                        let br = head.status.take();
                        let inner = div()
                            .id(SharedString::from(format!("pane-frame-{id}")))
                            .test_support()
                            .key_context(actions::PANE)
                            .relative()
                            .size_full()
                            .flex()
                            .flex_col()
                            .children(head.section.take())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .min_w_0()
                                    .child(pane),
                            )
                            .children(head.dialog.take())
                            .into_any_element();
                        let open = if inline {
                            let (tl_m, tr_m, br_m) = {
                                let p = pane_ent.read(cx);
                                (
                                    p.cutout_tl.clone(),
                                    p.cutout_tr.clone(),
                                    p.cutout_br.clone(),
                                )
                            };
                            crate::ui::cutout::overlay_notches(
                                SharedString::from(format!("pane-cutout-{id}")),
                                cutout,
                                inner,
                                crate::ui::cutout::OpeningNotches {
                                    top_left: tl,
                                    top_right: tr,
                                    bottom_right: br,
                                    top_left_room: self.nav_room(*id),
                                },
                                tl_m,
                                tr_m,
                                br_m,
                                tk,
                            )
                        } else {
                            crate::ui::cutout::opening(
                                SharedString::from(format!("pane-cutout-{id}")),
                                cutout,
                                active,
                                lt.app.color,
                                crate::ui::cutout::OpeningNotches {
                                    top_left: tl,
                                    top_right: tr,
                                    bottom_right: br,
                                    top_left_room: self.nav_room(*id),
                                },
                                crate::ui::cutout::NotchHints {
                                    pad_x: 6.0,
                                    ..Default::default()
                                },
                                inner,
                                tk,
                            )
                        };
                        let open = self.pane_drop.record(open, *id, None, tk);
                        return match head.ring.take() {
                            Some(ring) => div()
                                .relative()
                                .size_full()
                                .child(open)
                                .child(ring)
                                .into_any_element(),
                            None => open.into_any_element(),
                        };
                    }
                }
                // Terminal frames the files, under the folder's name and
                // over the cursor's place among them.
                let text = owner.frame_text(*id, active);
                let pane = match (&lt.frame, text) {
                    // Bevel's title bar heads the navigation bar too, so
                    // only the files' well is drawn here.
                    (Some(Frame { bevel: Some(b), .. }), _) => {
                        bevel::well(pane, b, tk).into_any_element()
                    }
                    (Some(frame), Some(text)) => layout::framed(pane, frame, text, tk, cx)
                        .size_full()
                        .into_any_element(),
                    _ => pane,
                };
                // A split pane's section stop and navigation bar head its
                // box (`ExplorerPane.svelte`); a lone pane's head the pane
                // column (see `render`).
                let column = head.nav.is_some();
                let mut kids: Vec<AnyElement> = head.section.into_iter().collect();
                let content = match head.nav {
                    Some(nav) => vec![
                        nav,
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .child(pane)
                            .into_any_element(),
                    ],
                    None => vec![pane],
                };
                match tk
                    .bevel
                    .filter(|_| split)
                    .zip(owner.frame_text(*id, active))
                {
                    Some((b, text)) => {
                        let content = div().size_full().flex().flex_col().children(content);
                        let framed = bevel::window(content, text, &b, tk).size_full();
                        kids.push(framed.into_any_element());
                    }
                    None => kids.extend(content),
                }
                kids.extend(head.dialog);
                let frame = div()
                    .id(SharedString::from(format!("pane-frame-{id}")))
                    .test_support()
                    .key_context(actions::PANE)
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .when(column, |d| d.flex().flex_col());
                // The reveal's source: its corners on the new pane's
                // side are cut square, as the held frame's clip cuts
                // them, and its style lends the held part its look.
                let held = self
                    .reveal_frame
                    .get()
                    .filter(|(source, _, _, closing)| source == id && !closing)
                    .and(self.reveal_facing.get());
                // A title stands on the pane's edge, so the frame, which
                // clips, goes inside a box that holds both.
                let title = self.pane_title(*id, lt, cx).filter(|_| split);
                let (frame, kids) = match &title {
                    Some(title) => {
                        let content = title.content(frame, &lt.split_active, tk).children(kids);
                        let label = title.label(self.title_name(*id, &owner.this, active, cx), tk);
                        let label = match held {
                            // The held frame lies over this edge.
                            Some((false, false)) => deferred(label).into_any_element(),
                            _ => label,
                        };
                        let kids = vec![content.into_any_element(), label];
                        let slot = div()
                            .id(SharedString::from(format!("pane-slot-{id}")))
                            .test_support()
                            .size_full()
                            .relative();
                        (slot, kids)
                    }
                    None => (frame, kids),
                };
                let first = self.title_row(*id, &owner.this, active, tk, lt, cx);
                // One of several that has no title to tell the focus.
                let marks =
                    first.is_none() && self.staying(self.model.active_tab()).panes().len() > 1;
                // `.explorer-pane`: a 1px border that only a split colours
                // (the layout's split pane box: Default's accent or divider
                // edge, Floating Islands' island). A lone pane's border is
                // transparent and frames the navigation bar too, so the
                // pane column draws it (see `render`) and the frame itself
                // paints nothing.
                let frame = if split {
                    // Activation moves the border, glow and opacity between
                    // the inactive and active boxes over `--transition-fast`.
                    let (inactive, lit) = (lt.split_pane.clone(), lt.split_active.clone());
                    // `.explorer-pane.inactive:hover` lifts the faded pane
                    // and its edge while the pointer is over it. A click
                    // makes the pane active under the pointer, and the
                    // transition starts from the hovered value, so the lift
                    // holds until the pane is lit rather than dipping first.
                    let h = &lt.split_hover;
                    let (lift, edge) = (h.opacity, h.border.map(|b| b.color));
                    let (under, tk) = (lt.app.color, *tk);
                    let was_lit = active || self.dimming.get() == Some(*id);
                    let lend = held.map(|_| self.reveal_panel.clone());
                    if self.dimming.get() == Some(*id) {
                        self.dimming.set(None);
                    }
                    // The box round a titled pane has no border of its own.
                    let (flat, pane_id) = (lt.flat_split, *id);
                    let whole = lit.border.filter(|_| title.is_none() && !flat);
                    let frame = self.pane_drop.record(frame, *id, whole, &tk);
                    let lit_group = SharedString::from(format!("pane-lift-{id}"));
                    crate::ui::motion::transition_from(
                        frame,
                        SharedString::from(format!("pane-activation-{id}")),
                        active,
                        was_lit,
                        move |frame, t| {
                            let p = inactive.mix(&lit, t);
                            if let Some(cell) = &lend {
                                *cell.borrow_mut() = Some(p.clone());
                            }
                            // What fades of a pane, and lifts under the
                            // pointer.
                            let dims = |d: Div| {
                                let to = lift.max(p.opacity);
                                d.when(p.opacity < 1., |d| d.opacity(p.opacity))
                                    .when(!active || t < 1., |d| {
                                        d.group_hover(lit_group.clone(), move |s| s.opacity(to))
                                    })
                            };
                            if flat {
                                // The title stays readable in a dimmed pane.
                                let fill = div().absolute().inset_0();
                                let edge = p.border.map_or(px(0.), |b| layout::len(&tk, b.width));
                                // Without a title to tell the focus, as an
                                // empty folder has nothing else that does.
                                let line = marks.then(|| {
                                    let line = div().absolute().top_0().left_0().right_0();
                                    let id = format!("pane-focus-line-{pane_id}");
                                    line.id(SharedString::from(id))
                                        .test_support()
                                        .h(tk.px(2.))
                                        .bg(tk.c(|c| c.accent))
                                        .opacity(t)
                                });
                                return frame
                                    .group(lit_group.clone())
                                    .flex()
                                    .flex_col()
                                    .p(edge)
                                    .child(dims(layout::panel(fill, &p, under, &tk)))
                                    .children(first)
                                    .child(dims(under_title(column)).children(kids))
                                    .children(line.filter(|_| t > 0.));
                            }
                            let square = px(0.);
                            let rest = edge.filter(|_| !active);
                            let frame = match &title {
                                Some(title) => title.boxed(frame, &p, under, held, rest, &tk),
                                None => layout::panel(frame, &p, under, &tk).when_some(
                                    held,
                                    |d, facing| match facing {
                                        (true, true) => d.rounded_tr(square).rounded_br(square),
                                        (true, false) => d.rounded_tl(square).rounded_bl(square),
                                        (false, true) => d.rounded_bl(square).rounded_br(square),
                                        (false, false) => d.rounded_tl(square).rounded_tr(square),
                                    },
                                ),
                            };
                            frame
                                .when(p.opacity < 1.0, |d| d.opacity(p.opacity))
                                .when(!active || t < 1.0, |d| {
                                    d.hover(move |s| {
                                        let s = s.opacity(lift.max(p.opacity));
                                        match rest {
                                            Some(c) => s.border_color(theme::hsla(c)),
                                            None => s,
                                        }
                                    })
                                })
                                .map(|d| match first {
                                    Some(first) => d
                                        .flex()
                                        .flex_col()
                                        .child(first)
                                        .child(under_title(column).children(kids)),
                                    None => d.children(kids),
                                })
                        },
                    )
                    .into_any_element()
                } else {
                    frame.children(kids).into_any_element()
                };
                match head.ring {
                    Some(ring) => div()
                        .relative()
                        .size_full()
                        .child(frame)
                        .child(ring)
                        .into_any_element(),
                    None => frame,
                }
            }
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                // `--pane-divider-size` between split panes
                // (`PaneContainer.svelte`, `LayoutTokens::pane_divider`): half
                // on each side of the divider, so nested splits keep the same
                // gutter. It is not `--layout-gap`, which Default sets to 0
                // (PIX-1213 g: the panes met 6px early).
                let half = tk.px(lt.pane_divider / 2.0);
                let row = *axis == Axis::Row;
                // The split a reveal runs in: (source first, eased share).
                // A tab dropped beside the source brings all its panes.
                let reveal = self
                    .reveal_frame
                    .get()
                    .and_then(
                        |(source, pane, eased, closing)| match (&**first, &**second) {
                            (Node::Leaf(a), b) if *a == source && b.contains(pane) => {
                                Some((true, eased, closing))
                            }
                            (a, Node::Leaf(b)) if *b == source && a.contains(pane) => {
                                Some((false, eased, closing))
                            }
                            _ => None,
                        },
                    );
                // A titled source's box starts under the room for its title,
                // or, at a raised corner, not as far down.
                let title = (self.reveal_frame.get())
                    .and_then(|(source, ..)| self.pane_title(source, lt, cx));
                if let Some((source_first, _, false)) = reveal {
                    self.reveal_facing.set(Some((row, source_first)));
                }
                let incoming = std::rc::Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>));
                let gap = half * 2.0;
                // The new pane draws (and takes the pointer) only where the
                // held source frame has uncovered it.
                let uncovered = |el: AnyElement, after: bool, eased: f32| {
                    let seen = incoming.clone();
                    crate::ui::clip::Clipped {
                        child: el,
                        clip: crate::ui::clip::Clip::Within(Box::new(move |b: Bounds<Pixels>| {
                            seen.set(Some(b));
                            let extent = if row { b.size.width } else { b.size.height };
                            let c = px(crate::domain::pane_reveal::covered(
                                f32::from(extent),
                                f32::from(gap),
                                eased,
                            ))
                            .min(extent);
                            let mut m = b;
                            match (row, after) {
                                (true, true) => m.origin.x += c,
                                (false, true) => m.origin.y += c,
                                _ => {}
                            }
                            if row {
                                m.size.width -= c;
                            } else {
                                m.size.height -= c;
                            }
                            m
                        })),
                    }
                    .into_any_element()
                };
                let first_node =
                    self.render_node(first, format!("{key}a"), owner, tk, lt, true, heads, cx);
                let second_node =
                    self.render_node(second, format!("{key}b"), owner, tk, lt, true, heads, cx);
                // A pane closing (USER-7): the survivor spans the split at
                // once, its entries in their places, and the
                // closing pane, still in its old box over it, is covered
                // from the divider's side until nothing of it shows.
                if let Some((survivor_first, eased, true)) = reveal {
                    let (survivor, closing) = if survivor_first {
                        (first_node, second_node)
                    } else {
                        (second_node, first_node)
                    };
                    let after = survivor_first;
                    let share = if after { 1.0 - *ratio } else { *ratio };
                    let closing_box = div()
                        .absolute()
                        .when(row, |d| d.top_0().bottom_0().w(relative(share)))
                        .when(!row, |d| d.left_0().right_0().h(relative(share)))
                        .when(row && after, |d| d.right_0().pl(half))
                        .when(row && !after, |d| d.left_0().pr(half))
                        .when(!row && after, |d| d.bottom_0().pt(half))
                        .when(!row && !after, |d| d.top_0().pb(half))
                        .child(uncovered(closing, after, eased));
                    return div()
                        .relative()
                        .size_full()
                        .child(div().size_full().child(survivor))
                        .child(closing_box)
                        .into_any_element();
                }
                let (first_node, second_node) = match reveal {
                    Some((true, eased, _)) => (first_node, uncovered(second_node, true, eased)),
                    Some((false, eased, _)) => (uncovered(first_node, false, eased), second_node),
                    None => (first_node, second_node),
                };
                let first_el = div()
                    .size_full()
                    .map(|d| match lt.cutout {
                        Some(c) => d
                            .when(row, |d| d.border_r(half))
                            .when(!row, |d| d.border_b(half))
                            .border_color(theme::hsla(c.frame)),
                        None => d.when(row, |d| d.pr(half)).when(!row, |d| d.pb(half)),
                    })
                    .child(first_node);
                let second_el = div()
                    .size_full()
                    .map(|d| match lt.cutout {
                        Some(c) => d
                            .when(row, |d| d.border_l(half))
                            .when(!row, |d| d.border_t(half))
                            .border_color(theme::hsla(c.frame)),
                        None => d.when(row, |d| d.pl(half)).when(!row, |d| d.pt(half)),
                    })
                    .child(second_node);
                let total = 1000.0;
                // The divider's drag state belongs to this split of this
                // tab at this ratio: another tab's split, a restored or
                // committed ratio, or a window blur (`epoch`) starts from
                // the model again, so a gesture they interrupt is dropped
                // (`PaneSplit.svelte`'s owner checks).
                let id = SharedString::from(format!(
                    "split-{}-{key}-{:08x}-{}",
                    owner.tab,
                    ratio.to_bits(),
                    owner.epoch
                ));
                let group = match axis {
                    Axis::Row => h_resizable(id),
                    Axis::Column => v_resizable(id),
                };
                // Releasing the divider commits its ratio to the tab, which
                // the session saves (`setSplitRatio`).
                let at: Vec<bool> = key.chars().skip(1).map(|c| c == 'b').collect();
                let (this, tab) = (owner.this.clone(), owner.tab);
                let group = group
                    .on_resize(move |state, _, cx| {
                        let sizes = state.read(cx).sizes();
                        let (Some(a), Some(b)) = (sizes.first(), sizes.get(1)) else {
                            return;
                        };
                        let whole = f32::from(*a) + f32::from(*b);
                        if whole > 0.0 {
                            let ratio = f32::from(*a) / whole;
                            this.update(cx, |ws, cx| ws.set_split_ratio(tab, &at, ratio, cx))
                                .ok();
                        }
                    })
                    .with_handle_appearance(layout::split_handle(
                        lt,
                        // Above a horizontal divider the focused pane's status
                        // notch may stand where the bulge would, and below it
                        // the address bar's does.
                        if row {
                            [
                                first.unbroken_edge(*axis, true),
                                second.unbroken_edge(*axis, false),
                            ]
                        } else {
                            let status = first.leaves().contains(&&self.model.active_pane());
                            [!status && first.unbroken_edge(*axis, true), false]
                        },
                        tk,
                    ))
                    .child(resizable_panel().size(px(total * ratio)).child(first_el))
                    .child(
                        resizable_panel()
                            .size(px(total * (1.0 - ratio)))
                            .child(second_el),
                    )
                    .into_any_element();
                match reveal {
                    Some((source_first, eased, _)) => div()
                        .relative()
                        .size_full()
                        .child(group)
                        .child(held_frame(
                            incoming,
                            (row, source_first),
                            gap,
                            eased,
                            self.reveal_panel.clone(),
                            lt.split_divider
                                .line
                                .map(|c| (c, lt.split_divider.rest_width)),
                            lt.app.color,
                            title.map_or(px(0.), |title| match (row, source_first) {
                                (true, false) => title.corner(tk),
                                _ => title.room(tk),
                            }),
                            *tk,
                        ))
                        .into_any_element(),
                    None => group,
                }
            }
        }
    }

    fn set_split_ratio(&mut self, tab: u64, at: &[bool], ratio: f32, cx: &mut Context<Self>) {
        if self.model.set_tab_ratio(tab, at, ratio) {
            self.persist_session(cx);
            cx.notify();
        }
    }

    /// Makes `id` the active pane (as a press inside it does), then gives
    /// it the keyboard.
    pub(super) fn activate_pane(
        &mut self,
        id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.model.active_pane() != id && self.panes.contains_key(&id) {
            self.close_filter(cx);
            self.end_address_edit(window, cx);
            self.model.focus_pane(id);
            // The pane the toolbar now acts on takes the keyboard too
            // (`focus_active` syncs the preview); an address press then
            // moves it on to the input.
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// The sidebar's resize handle's Tab stop (`ResizeHandle.svelte`).
    pub fn sidebar_handle(&self) -> &FocusHandle {
        self.sidebar_resize.focus_handle()
    }

    /// Pane `id`'s section stop (`<section class="explorer-pane"
    /// tabindex="0">`), placed ahead of its bar: a Tab stop only, as a
    /// press on the pane's chrome keeps the keyboard where it was. While it
    /// has keyboard focus its pane box draws the focus ring: `:focus-visible`'s
    /// 2px outline inset by its width, so on the box from its outer edge in
    /// (`edge`: the box's border, which the ring's parent sits inside), with
    /// the box's visible corners (`radius`).
    fn pane_section_stop(
        &self,
        id: PaneId,
        (radius, edge): (f32, f32),
        tk: &Tokens,
        window: &Window,
        cx: &App,
    ) -> (AnyElement, Option<AnyElement>) {
        let handle = self.panes[&id].read(cx).section_stop().clone();
        let ring = crate::ui::pane::FocusRing::focus_visible(&handle, window, cx).then(|| {
            div()
                .id("pane-section-ring")
                .test_support()
                .absolute()
                .top(-layout::len(tk, edge))
                .left(-layout::len(tk, edge))
                .right(-layout::len(tk, edge))
                .bottom(-layout::len(tk, edge))
                .rounded(layout::len(tk, radius))
                .border(tk.px(2.))
                .border_color(tk.c(|t| t.focus_stroke))
                .into_any_element()
        });
        let stop = div()
            .id(SharedString::from(format!("pane-section-{id}")))
            .absolute()
            .size_0()
            .track_focus(&handle)
            .into_any_element();
        (stop, ring)
    }

    /// A navigation button pressed (pointer, Enter, Space's release): a
    /// disabled one does nothing.
    fn press_nav(
        &mut self,
        enabled: bool,
        pane: PaneId,
        cmd: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if enabled {
            self.activate_pane(pane, window, cx);
            self.run(cmd, window, cx);
        }
    }

    /// Pane `id`'s navigation bar. Only the active pane's bar holds the
    /// address editor or the filter; another pane's bar shows its own
    /// folder, and a press on it activates that pane first.
    fn render_nav_bar(
        &self,
        id: PaneId,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane_id = id;
        let pane = self.panes[&id].clone();
        let active = id == self.model.active_pane();
        let measure = self.nav_measures.get(&id).cloned().unwrap_or_default();
        measure.crumb_boxes.borrow_mut().clear();
        let (path, can_back, can_fwd, can_up) = {
            let s = &pane.read(cx).state;
            (
                s.path().to_string(),
                s.can_go_back(),
                s.can_go_forward(),
                s.can_go_up(),
            )
        };
        let home = AppState::get(cx).home.clone();
        let hover = tk.c(|t| t.hover);
        let btn_size = lt.toolbar.button_size;
        let btn_radius = lt.toolbar.button_radius;
        let btn_border = lt.toolbar.button_border;
        // `.nav-btn`s are `<button>`s: Tab stops (the pane's own, so focus
        // there activates it) that Enter and Space press.
        let stops: Vec<FocusHandle> = (0..crate::ui::pane::NAV_BUTTONS)
            .map(|i| pane.read(cx).nav_focus(i).clone())
            .collect();
        let button = |id: &'static str,
                      icon: &'static str,
                      enabled: bool,
                      tip: String,
                      cmd: CommandId,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            let hover = tk.c(|t| t.hover);
            let history_slot = match cmd {
                CommandId::GoBack => Some(0),
                CommandId::GoForward => Some(1),
                _ => None,
            };
            let slot = match cmd {
                CommandId::GoBack => 0,
                CommandId::GoForward => 1,
                CommandId::GoUp => 2,
                _ => 3,
            };
            let stop = &stops[slot];
            let el = div()
                .id(id)
                .test_support()
                .relative()
                .flex_none()
                .size(tk.px(btn_size))
                .flex()
                .items_center()
                .justify_center()
                .rounded(tk.radius(btn_radius))
                .when_some(btn_border, |d, b| {
                    d.border(layout::len(tk, b.width))
                        .border_color(theme::hsla(b.color))
                })
                .text_color(tk.c(|t| t.text_primary))
                .when(enabled, move |d| {
                    d.hover(move |s| s.bg(hover)).cursor_pointer()
                })
                .unavailable(!enabled, 0.4)
                .when_some(history_slot, |d, slot| {
                    let anchors = measure.history_anchors.clone();
                    let held = anchors.clone();
                    d.child(
                        canvas(
                            move |bounds, _, _| {
                                let mut all = anchors.get();
                                all[slot] = Some(bounds);
                                anchors.set(all);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                            if let Some(at) = held.get()[slot] {
                                cx.stop_propagation();
                                this.open_history_menu(pane_id, at, w, cx);
                            }
                        }),
                    )
                })
                .gtk_tooltip(tip.clone());
            let el = match &tk.bevel {
                Some(b) => bevel::button(el, enabled, b, tk).child(bevel::glyph(icon, b, tk)),
                None => el.child(crate::ui::icons::artwork_image(
                    crate::ui::icons::glyph(icon, tk.t.text_primary),
                    f32::from(tk.px(16.)),
                )),
            };
            let key_stop = keyed::Stop {
                id: SharedString::from(format!("nav-{pane_id}-{id}")),
                radius: tk.px(btn_radius),
                keys: keyed::Keys::Button,
                click: true,
            };
            let press = keyed::press(cx, move |this, w, cx| {
                this.press_nav(enabled, pane_id, cmd, w, cx);
            });
            keyed::control_on(el, Some(stop), key_stop, press, tk, window, cx)
        };
        let back_tip = nav_tooltip(cx, CommandId::GoBack);
        let fwd_tip = nav_tooltip(cx, CommandId::GoForward);
        let up_tip = nav_tooltip(cx, CommandId::GoUp);
        let refresh_tip = nav_tooltip(cx, CommandId::Refresh);
        let shown = AppState::get(cx).settings.nav_bar_buttons;
        let filter = self.filter.as_ref().filter(|_| active);
        let address = self.address.as_ref().filter(|_| active);
        // `FilterBar.svelte`: a 220px pill after the address bar, which
        // stays (`NavigationBar.svelte` renders both).
        let chip =
            filter.and_then(|_| ai_filter::Chip::of(self.active_pane().read(cx).state.ai_filter()));
        let filter_pill: Option<AnyElement> = filter.map(|(input, _)| {
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let status = self.ai_filter_line(focused, cx);
            let has_text = !input.read(cx).value().is_empty();
            let chrome =
                field::pill_chrome((tk.t.address_bar, tk.t.address_bar_stroke), focused, &tk.t);
            // `.filter-bar.ai-error`, focused or not.
            let chrome = match chip {
                Some(ai_filter::Chip::Error) => field::PillChrome {
                    stroke: tk.t.critical,
                    ..chrome
                },
                _ => chrome,
            };
            // `flex-shrink: 0` in the CSS, which paints past a pane
            // narrower than the pill; here it gives way instead, once the
            // breadcrumbs are gone.
            let filter_pill = field::pill("filter-bar", field::FILTER_PILL, chrome, tk)
                .flex_shrink(1.)
                .w(tk.px(field::FILTER_WIDTH))
                .gap(tk.px(field::FILTER_GAP))
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    let m = &e.keystroke.modifiers;
                    if crate::domain::ai_filter::is_ai_filter_key(
                        &e.keystroke.key,
                        m.alt,
                        m.control,
                        m.shift,
                        m.platform,
                    ) {
                        this.run_ai_filter(cx);
                        cx.stop_propagation();
                    }
                }))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        this.close_filter(cx);
                        this.focus_active(w, cx);
                        cx.stop_propagation();
                    }
                }))
                // `.filter-bar.ai`: 280px with a 4px leading inset, the AI
                // chip in place of the search icon.
                .map(|d| match chip {
                    Some(chip) => {
                        let pane = self.active_pane().read(cx);
                        let query = pane.state.ai_filter().target().map(|t| t.query.as_str());
                        let title = format!("AI filter: {}", query.unwrap_or_default());
                        d.w(tk.px(280.)).pl(tk.px(4.)).child(chip.render(title, tk))
                    }
                    None => d.child(
                        Icon::new(IconName::Search)
                            .with_size(tk.px(14.))
                            .text_color(tk.c(|t| t.text_tertiary)),
                    ),
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(field::pill_input(input, tk, cx)),
                )
                // `.filter-clear`, shown once there is text: closes the bar.
                .when(has_text, |d| {
                    let clear = div()
                        .id("filter-clear")
                        .test_support()
                        .flex_none()
                        .size(tk.px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .relative()
                        .group("filter-clear")
                        .rounded(tk.radius(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        // The WebView's own 12px cross in
                        // `--text-tertiary`, `--text-primary` hovered.
                        .children(crate::ui::icons::hover_swap(
                            "filter-clear",
                            crate::ui::icons::glyph("filter-clear", tk.t.text_tertiary),
                            crate::ui::icons::glyph("filter-clear", tk.t.text_primary),
                            f32::from(tk.px(12.)),
                        ));
                    // A `<button>`, after the input in the page's order.
                    let stop = keyed::Stop {
                        id: "filter-clear".into(),
                        radius: tk.px(8.),
                        keys: keyed::Keys::Button,
                        click: true,
                    };
                    let close = keyed::press(cx, |this, w, cx| {
                        this.close_filter(cx);
                        this.focus_active(w, cx);
                    });
                    d.child(keyed::control(clear, stop, close, tk, window, cx))
                })
                // `.filter-ai-status`: floats 6px below the box, right
                // aligned, so showing it never shifts the toolbar or list;
                // an opaque card (#1789), critical text on `.ai-error`.
                .children(status.map(|line| {
                    let color = if matches!(chip, Some(ai_filter::Chip::Error)) {
                        tk.c(|t| t.critical)
                    } else {
                        tk.c(|t| t.text_secondary)
                    };
                    let body = match line {
                        ai_filter::AiLine::Status(text) => {
                            div().child(text.clone().test_text(text)).into_any_element()
                        }
                        // `.filter-ai-status kbd`: 11px, hairline-bordered.
                        ai_filter::AiLine::Hint => {
                            let key = crate::domain::ai_filter::HINT_KEY;
                            let rest = crate::domain::ai_filter::HINT
                                .strip_prefix(key)
                                .unwrap_or_default();
                            div()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .px(tk.px(4.))
                                        .border_1()
                                        .border_color(tk.c(|t| t.divider))
                                        .rounded(tk.radius(3.))
                                        .text_size(tk.text_px(11.))
                                        .text_color(tk.c(|t| t.text_primary))
                                        .child(key.test_text(key)),
                                )
                                .child(rest.test_text(rest))
                                .into_any_element()
                        }
                    };
                    div().absolute().top_full().right_0().child(deferred(
                        div()
                            .id("filter-ai-status")
                            .test_support()
                            .mt(tk.px(6.))
                            .max_w(tk.px(320.))
                            .px(tk.px(8.))
                            .py(tk.px(4.))
                            .border_1()
                            .border_color(tk.c(|t| t.divider))
                            .rounded(tk.radius(4.))
                            .bg(tk.c(|t| t.card.over(t.background)))
                            .shadow_md()
                            .text_size(tk.text_px(12.))
                            .line_height(relative(1.35))
                            .text_color(color)
                            .child(body),
                    ))
                }))
                .test_support();
            // `filterIn` (AUD-7).
            crate::ui::motion::fade_in(filter_pill, "filter-bar-in", crate::ui::motion::FILTER_FADE)
                .into_any_element()
        });
        let notch_nav =
            lt.placement.address_bar == crate::domain::layout::AddressBarPlace::TopLeftNotch;
        let center: AnyElement = if let Some((input, _)) = address {
            // `.breadcrumbs-container.editing`: the address bar's own pill
            // (the layout's height, radius and padding) around a
            // transparent `.path-input`, accent-edged while focused.
            let ab = &lt.address_bar;
            let rest = (
                ab.fill.unwrap_or(tk.t.address_bar),
                ab.border.map_or(tk.t.address_bar_stroke, |b| b.color),
            );
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let chrome = field::pill_chrome(rest, focused, &tk.t);
            let pill_box = field::PillBox {
                height: ab.height,
                radius: ab.radius,
                pad_x: ab.pad_x,
            };
            // The inset highlight, replaced by `:focus-within`'s glow.
            let highlight = ab.highlight.filter(|_| !focused);
            field::pill("address-bar-edit", pill_box, chrome, tk)
                .map(|d| {
                    if notch_nav {
                        d.w(tk.px(280.))
                    } else {
                        d.flex_1()
                    }
                })
                .when_some(highlight, |d, c| {
                    d.child(field::top_highlight(c, ab.radius, tk))
                })
                .when(ab.mono, |d| {
                    d.font_family(crate::ui::layout::mono_font(lt, cx))
                })
                .key_context(tab_keys::FIELD)
                .on_action(cx.listener(Self::address_tab))
                .capture_key_down(cx.listener(Self::address_key))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(field::pill_input(input, tk, cx)),
                )
                .when(!self.suggestions.is_empty(), |d| {
                    d.relative().child(
                        div().absolute().top_0().left_0().child(deferred(
                            anchored().snap_to_window_with_margin(px(8.)).child(
                                div()
                                    .mt(tk.px(ab.height + 4.))
                                    .w(tk.px(480.))
                                    .p(tk.px(4.))
                                    .rounded(px(8.))
                                    .bg(tk.c(|t| t.acrylic.over(t.background)))
                                    .border_1()
                                    .border_color(tk.c(|t| t.divider))
                                    .shadow_lg()
                                    .children(self.suggestions.iter().enumerate().map(|(i, s)| {
                                        let target = s.clone();
                                        div()
                                            .id(("suggestion", i))
                                            .test_support()
                                            .px(tk.px(8.))
                                            .py(tk.px(4.))
                                            .rounded(px(4.))
                                            .text_size(tk.text_px(13.))
                                            // `<button class="suggestion-item">`
                                            // (`BreadcrumbAutocomplete.svelte:153`).
                                            .letter_spacing(theme::FORM_CONTROL_TRACKING)
                                            .when(self.suggestion == Some(i), |d| {
                                                d.bg(tk.c(|t| t.selection().over(t.background)))
                                            })
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                let t = target.clone();
                                                this.end_address_edit(w, cx);
                                                this.navigate_active(&t, cx);
                                            }))
                                            .child(s.clone())
                                    })),
                            ),
                        )),
                    )
                })
                .test_support()
                .into_any_element()
        } else {
            let AddressBar {
                kind: anchor_kind,
                path: anchor_path,
                crumbs,
            } = address_bar(&path, Some(&home), &drives::address_mounts(cx));
            let widths: Vec<f32> = crumbs
                .iter()
                .map(|c| (c.label.chars().count() as f32 * 7.5 + 32.0) * tk.scale)
                .collect();
            let notch_mode = notch_nav;
            // A notch is as wide as its crumbs, so they are budgeted against
            // the room it may take, less the buttons and the anchor.
            let avail = if notch_mode {
                let width = measure.nav.get();
                let buttons = if paths::nav_controls_fit(width) {
                    130.0
                } else {
                    0.0
                };
                (width - buttons - 70.0) * tk.scale
            } else {
                measure.crumbs.get() - 40.0
            };
            let shown = paths::truncate_crumbs(&widths, avail);
            let measured = measure.crumbs.clone();
            let ab = &lt.address_bar;
            let hover = ab
                .crumb_hover_bg
                .map(theme::hsla)
                .unwrap_or_else(|| tk.c(|t| t.hover));
            let crumb_bg = ab.crumb_bg.map(theme::hsla);
            let crumb_active_bg = ab.crumb_active_bg.map(theme::hsla);
            let crumb_text = ab.crumb_text.map(theme::hsla);
            let crumb_radius = ab.crumb_radius;
            let crumb_sep = ab
                .crumb_separator
                .map(theme::hsla)
                .unwrap_or_else(|| tk.c(|t| t.text_tertiary));
            // `.caret-btn:hover` / `.caret-active`: `--subtle-fill-secondary`
            // / `-tertiary` behind the chevron in `--text-primary`.
            let (hover_fill, caret_active, caret_text) = (
                tk.c(|t| t.hover),
                tk.c(|t| t.pressed),
                tk.c(|t| t.text_primary),
            );
            // `.crumb`: 13px medium, 3px/8px, `--breadcrumb-radius` (8px,
            // 12px pills with Premium Theme Effects, 0px
            // Terminal); the current folder semibold in the accent.
            // A crumb's, the anchor's or a caret's Tab stop: each is a
            // `<button>` (`NavigationBar.svelte`), keyed by its pane.
            let crumb_stop = |id: &str, radius: f32| keyed::Stop {
                id: format!("{id}-{pane_id}").into(),
                radius: tk.px(radius),
                keys: keyed::Keys::Button,
                click: true,
            };
            // Activates the pane and opens `target` there.
            let open_crumb = |target: String, cx: &Context<Self>| {
                keyed::press(cx, move |this, w, cx| {
                    this.activate_pane(pane_id, w, cx);
                    this.navigate_active_exact(&target, cx);
                    this.focus_active(w, cx);
                })
            };
            let crumb = |id: String,
                         label: String,
                         target: String,
                         current: bool,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
                let el = div()
                    .id(SharedString::from(id.clone()))
                    .test_support()
                    .relative()
                    // `.crumb` is a `<button>`.
                    .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                    .px(tk.px(8.))
                    .py(tk.px(3.))
                    .rounded(tk.radius(crumb_radius))
                    .whitespace_nowrap()
                    .when(current, |d| d.min_w_0().truncate())
                    .cursor_pointer()
                    .on_prepaint({
                        let boxes = measure.crumb_boxes.clone();
                        move |b, _, _| boxes.borrow_mut().push(b)
                    })
                    .hover(move |s| s.bg(hover))
                    .map(|d| {
                        if current {
                            if ab.active_crumb_pill {
                                if active {
                                    d.bg(tk.c(|t| t.accent))
                                        .rounded_full()
                                        .px(tk.px(10.))
                                        .py(tk.px(2.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tk.c(|t| t.text_on_accent))
                                } else {
                                    d.font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tk.c(|t| t.text_primary))
                                }
                            } else {
                                d.when_some(crumb_active_bg, |d, c| d.bg(c))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tk.c(|t| t.accent))
                            }
                        } else {
                            d.when_some(crumb_bg, |d, c| d.bg(c))
                                .when_some(crumb_text, |d, c| d.text_color(c))
                                .font_weight(FontWeight::MEDIUM)
                        }
                    })
                    // `.crumb.drop-target`: `rgba(0, 120, 212, 0.2)` inside a
                    // 1px accent edge while an entry drag is over it.
                    .drag_over::<EntryDrag>(|s, _, _, cx| {
                        let tk = Tokens::get(cx);
                        s.bg(rgba(0x0078d433)).shadow(vec![BoxShadow {
                            color: tk.c(|t| t.accent),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                            inset: true,
                        }])
                    })
                    .on_drop(cx.listener({
                        let dest = target.clone();
                        move |this, drag: &EntryDrag, w, cx| {
                            cx.stop_propagation();
                            if let Some(pane) = this.panes.get(&pane_id).cloned() {
                                pane.update(cx, |p, cx| p.drop_on_breadcrumb(drag, &dest, w, cx));
                            }
                        }
                    }))
                    .child(label);
                let press = open_crumb(target, cx);
                keyed::control(el, crumb_stop(&id, crumb_radius), press, tk, window, cx)
            };
            // `.crumb.root`'s icon, its size and its button's name.
            let muted = tk.t.text_tertiary;
            let (anchor_icon, anchor_px, anchor_color, anchor_name) = match anchor_kind {
                AnchorKind::Home => ("anchor-home", 14., muted, "Home folder"),
                AnchorKind::WslHome => ("anchor-wsl-home", 16., muted, "WSL home folder"),
                AnchorKind::WslRoot => ("tux", 16., muted, "WSL distribution root"),
                AnchorKind::GoogleDrive => ("google-drive", 15., muted, "Google Drive"),
                AnchorKind::Removable => ("anchor-usb", 16., sidebar::DRIVE, "Removable drive"),
                AnchorKind::Trash => ("recycle-bin", 16., muted, "Recycle Bin"),
                AnchorKind::Root => ("anchor-root", 14., muted, "Root"),
            };
            let anchor_target = anchor_path.clone();
            let last = crumbs.len().saturating_sub(1);
            // `.breadcrumbs-container`: a 30px pill (24px Compact / Terminal,
            // 0px radius Terminal).
            let pill_hover = tk.c(|t| t.address_bar_hover);
            let stroke_hover = tk.c(|t| t.address_bar_stroke_hover);
            let bar_bg = ab
                .fill
                .map(theme::hsla)
                .unwrap_or_else(|| tk.c(|t| t.address_bar));
            let bar_stroke = ab
                .border
                .map(|b| theme::hsla(b.color))
                .unwrap_or_else(|| tk.c(|t| t.address_bar_stroke));
            let grip = self.pane_grip(pane_id, &cx.weak_entity(), cx);
            let bar_mono = ab.mono.then(|| crate::ui::layout::mono_font(lt, cx));
            div()
                .id("breadcrumbs")
                .test_support()
                .when(!notch_mode, |d| d.flex_1())
                .min_w_0()
                .h(tk.px(ab.height))
                .px(tk.px(ab.pad_x))
                .map(|d| {
                    if ab.radius >= 999.0 {
                        d.rounded_full()
                    } else {
                        d.rounded(tk.radius(ab.radius))
                    }
                })
                .when(!notch_mode, |d| {
                    d.bg(bar_bg)
                        .border_1()
                        .border_color(bar_stroke)
                        .when(tk.bevel.is_none(), |d| {
                            d.hover(move |s| s.bg(pill_hover).border_color(stroke_hover))
                        })
                })
                .flex()
                .items_center()
                .gap(tk.px(ab.crumb_gap))
                .text_size(tk.text_px(ab.crumb_font_size))
                .when_some(bar_mono, |d, f| d.font_family(f))
                .text_color(tk.c(|t| t.text_primary))
                .overflow_hidden()
                .cursor_text()
                .relative()
                .when_some(ab.highlight, |d, c| {
                    d.child(field::top_highlight(c, ab.radius, tk))
                })
                .when_some(tk.bevel, |d, b| {
                    d.border_0().bg(theme::hsla(b.well)).shadow(bevel::edge(
                        bevel::Edge::Sunken,
                        &b,
                        tk,
                    ))
                })
                .child(
                    canvas(
                        move |bounds, window, _| {
                            let width = f32::from(bounds.size.width);
                            if measured.replace(width) != width {
                                crate::ui::redraw_after_frame(window);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.activate_pane(pane_id, w, cx);
                    this.begin_address_edit(w, cx)
                }))
                .when_some(grip, |d, grip| grip.on(d))
                .child({
                    let el = div()
                        .id("crumb-anchor")
                        .test_support()
                        .relative()
                        .flex_none()
                        .px(tk.px(4.))
                        .py(tk.px(3.))
                        .rounded(tk.radius(crumb_radius))
                        .when_some(crumb_bg, |d, c| d.bg(c))
                        .text_color(tk.c(|t| t.text_tertiary))
                        // `.crumb { cursor: pointer }` (the anchor is one).
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .role(Role::Button)
                        .aria_label(anchor_name)
                        .child(crate::ui::icons::named_image(
                            anchor_icon,
                            anchor_color,
                            anchor_px,
                            tk,
                        ))
                        // `.anchor-wsl-home-tux`: 9px, centred in the house.
                        .when(anchor_kind == AnchorKind::WslHome, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left(tk.px(4. + 3.5))
                                    .top(tk.px(3. + 5.25))
                                    .child(crate::ui::icons::artwork_image(
                                        crate::ui::icons::glyph("tux", muted),
                                        f32::from(tk.px(9.)),
                                    )),
                            )
                        });
                    let press = open_crumb(anchor_target, cx);
                    keyed::control(
                        el,
                        crumb_stop("crumb-anchor", crumb_radius),
                        press,
                        tk,
                        window,
                        cx,
                    )
                })
                .children(shown.into_iter().map(|slot| {
                    match slot {
                        None => div().px_1().child("\u{2026}").into_any_element(),
                        Some(i) => div()
                            .flex()
                            .items_center()
                            // The current folder's name ellipsises last of all.
                            .when(i == last, |d| d.min_w_0())
                            .gap(tk.px(ab.crumb_gap))
                            .child({
                                // `.caret-btn`: lists the folder before this
                                // crumb (the anchor's before the first).
                                let parent = match i {
                                    0 => anchor_path.clone(),
                                    _ => crumbs[i - 1].path.clone(),
                                };
                                let open = self.caret_open(pane_id, &parent, cx);
                                let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
                                let drawn = bounds.clone();
                                let group = SharedString::from(format!("crumb-caret-{i}"));
                                let el = div()
                                    .id(("crumb-caret", i))
                                    .test_support()
                                    .group(group.clone())
                                    .relative()
                                    .on_prepaint(move |b, _, _| drawn.set(Some(b)))
                                    .px(tk.px(2.))
                                    .py(tk.px(4.))
                                    .rounded(tk.radius(3.))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_fill))
                                    .when(open, |d| d.bg(caret_active))
                                    .capture_any_mouse_down(cx.listener(|this, _, w, cx| {
                                        if this.close_caret_picker(w, cx) {
                                            cx.stop_propagation();
                                        }
                                    }))
                                    // `.chevron-icon`: the WebView's own path
                                    // (PIX-4(i)); `display: none` under a powerline
                                    // theme (`--breadcrumb-chevron-display`).
                                    .when(ab.chevron, |d| {
                                        d.child(
                                            svg()
                                                .data(CRUMB_CHEVRON.as_bytes())
                                                .flex_none()
                                                .size(tk.px(12.))
                                                .text_color(if open {
                                                    caret_text
                                                } else {
                                                    crumb_sep
                                                })
                                                .group_hover(group, move |s| {
                                                    s.text_color(caret_text)
                                                }),
                                        )
                                    });
                                let press = keyed::press(cx, move |this, w, cx| {
                                    if let Some(at) = bounds.get() {
                                        this.open_caret_picker(pane_id, parent.clone(), at, w, cx);
                                    }
                                });
                                let stop = crumb_stop(&format!("crumb-caret-{i}"), 3.);
                                keyed::control(el, stop, press, tk, window, cx)
                            })
                            .child(crumb(
                                format!("crumb-{i}"),
                                wire::display(&crumbs[i].label),
                                crumbs[i].path.clone(),
                                i == last,
                                window,
                                cx,
                            ))
                            .into_any_element(),
                    }
                }))
                .into_any_element()
        };
        let nav_width = measure.nav.get();
        let measured = measure.nav.clone();
        let scale = tk.scale;
        let nav_controls = paths::nav_controls_fit(nav_width).then(|| {
            let mut btns: Vec<AnyElement> = Vec::new();
            for (show, id, icon, enabled, tip, cmd) in [
                (
                    shown.back,
                    "back",
                    "nav-back",
                    can_back,
                    back_tip,
                    CommandId::GoBack,
                ),
                (
                    shown.forward,
                    "forward",
                    "nav-forward",
                    can_fwd,
                    fwd_tip,
                    CommandId::GoForward,
                ),
                (shown.up, "up", "nav-up", can_up, up_tip, CommandId::GoUp),
                (
                    shown.refresh,
                    "refresh",
                    "nav-refresh",
                    true,
                    refresh_tip,
                    CommandId::Refresh,
                ),
            ] {
                if show {
                    btns.push(button(id, icon, enabled, tip, cmd, window, cx).into_any_element());
                }
            }
            div()
                .id("nav-controls")
                .test_support()
                .flex()
                .flex_none()
                .items_center()
                .gap(tk.px(2.))
                .children(btns)
        });
        let bar = div()
            .id("nav-bar")
            .test_support()
            .relative()
            // A press anywhere on another pane's bar makes it the active
            // pane, as a press on that pane does.
            .on_click(cx.listener(move |this, _, w, cx| this.activate_pane(pane_id, w, cx)))
            // In a notch the bar hugs its contents: the room it may take is
            // measured (`OpeningNotches::top_left_room`).
            .when(!notch_nav, |d| {
                d.on_prepaint(move |b, window, _| {
                    crate::ui::record_width(&measured, b, scale, window)
                })
            })
            .flex()
            .map(|d| match notch_nav {
                true => d.min_w_0().overflow_x_hidden(),
                false => d.flex_none(),
            })
            .items_center()
            // `.navigation-bar`: 40px (Terminal 34px, Compact 32px).
            .gap(tk.px(6.))
            .when(tk.bevel.is_some(), |d| d.mb(tk.px(bevel::EDGE)))
            .h(tk.px(lt.toolbar.height))
            .px(tk.px(lt.toolbar.pad_x))
            .py(tk.px(lt.toolbar.pad_y))
            .bg(theme::hsla(lt.toolbar.fill))
            .when_some(lt.toolbar.rule, |d, rule| {
                d.border_b_1().border_color(theme::hsla(rule))
            })
            .children(nav_controls)
            .child(center)
            .children(filter_pill);
        match &lt.frame {
            Some(frame) if frame.bevel.is_none() => {
                let text = FrameText {
                    title: "Path".into(),
                    flush: true,
                    ..Default::default()
                };
                layout::framed(bar, frame, text, tk, cx)
                    .flex_none()
                    .into_any_element()
            }
            _ => bar.into_any_element(),
        }
    }

    /// `FileRecoveryNotice.svelte`: a `<button>` that opens File recovery,
    /// in the status bar or, with the bar hidden, in its own strip.
    fn recovery_notice(
        &self,
        notice: String,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let el = div()
            .id("file-recovery-notice")
            .test_support()
            .relative()
            .cursor_pointer()
            // A <button>: letter-spacing: normal (UA stylesheet).
            .letter_spacing(theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.caution))
            .child(notice.clone().test_text(notice));
        let stop = keyed::Stop {
            id: "file-recovery-notice".into(),
            radius: tk.px(4.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let open = keyed::press(cx, |this, window, cx| {
            this.run(CommandId::FileRecovery, window, cx)
        });
        keyed::control(el, stop, open, tk, window, cx)
    }

    /// `.recovery-attention` (`+page.svelte`): with the status bar hidden,
    /// recovery that needs attention keeps its notice in a right-aligned
    /// strip under the content, 3px 12px, on the card fill over a hairline.
    fn render_recovery_attention(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let notice = AppState::get(cx).recovery.notice()?;
        Some(
            div()
                .id("recovery-attention")
                .test_support()
                .flex()
                .flex_none()
                .justify_end()
                .px(tk.px(12.))
                .py(tk.px(3.))
                .bg(tk.c(|t| t.card_secondary.over(t.background)))
                .border_t_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
                .text_size(tk.text_px(12.))
                .child(self.recovery_notice(notice, tk, window, cx))
                .into_any_element(),
        )
    }

    /// Compact status bar for the focused pane's bottom-right cutout notch
    /// (`Placement::status_bar == FocusedPaneBottomRightNotch`).
    fn render_status_notch(
        &self,
        show_path: bool,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = self.active_pane();
        let view = pane.read(cx);
        let s = &view.state;
        let (listed, chosen) = (s.listing_counts(), s.selection_counts());
        let listing = listing_summary(&listed);
        let selected = selection_summary(&chosen);
        let home = self.at_home(cx);
        let path = if home { "" } else { s.path() }.to_string();
        let recovery = AppState::get(cx).recovery.notice();
        let detail = tk.c(|t| t.text_tertiary);
        let status_mono = lt
            .status_bar
            .mono
            .then(|| crate::ui::layout::mono_font(lt, cx));
        div()
            .id("status-bar")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(12.))
            .h(tk.px(lt.status_bar.height))
            .text_size(tk.text_px(lt.status_bar.font_size))
            .when_some(status_mono, |d, f| d.font_family(f))
            .text_color(tk.c(|t| t.text_secondary))
            .whitespace_nowrap()
            .max_w_full()
            // In a narrow pane the counts' details give way first.
            .when(!home, |d| {
                d.child(
                    div()
                        .flex()
                        .min_w_0()
                        .child(listing.head.clone().test_text(listing.head))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(detail)
                                .child(listing.detail.clone().test_text(listing.detail)),
                        ),
                )
            })
            .children(selected.map(|sel| {
                let accent = tk.c(|t| t.accent);
                status_item(sel, accent)
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accent)
            }))
            .children(recovery.map(|notice| self.recovery_notice(notice, tk, window, cx)))
            .when(show_path && !path.is_empty(), |d| {
                d.child(status_path(&path, tk))
            })
            .into_any_element()
    }

    fn render_status(
        &self,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = self.active_pane();
        let view = pane.read(cx);
        let s = &view.state;
        let (listed, chosen) = (s.listing_counts(), s.selection_counts());
        let listing = listing_summary(&listed);
        let selected = selection_summary(&chosen);
        let home = self.at_home(cx);
        let path = if home { "" } else { s.path() }.to_string();
        let recovery = AppState::get(cx).recovery.notice();
        let names_hidden =
            s.view == crate::domain::navigation::ViewMode::Tiles && !s.tile_layout.show_names;
        let status_mono = lt
            .status_bar
            .mono
            .then(|| crate::ui::layout::mono_font(lt, cx));
        let sunk = tk.bevel;
        // On the raised face, tertiary text would be too faint.
        let detail = sunk.map_or_else(|| tk.c(|t| t.text_tertiary), |_| tk.c(|t| t.text_secondary));
        let cell = |d: Div| match &sunk {
            Some(b) => bevel::cell(b, tk).child(d),
            None => d,
        };
        let counts = div()
            .flex()
            .items_center()
            .gap(tk.px(if sunk.is_some() { 3. } else { 8. }))
            .flex_none()
            .whitespace_nowrap()
            .when(!home, |d| d.child(cell(status_item(listing, detail))))
            .children(selected.map(|sel| {
                if sunk.is_some() {
                    return cell(status_item(sel, detail));
                }
                div()
                    .flex()
                    .gap(tk.px(8.))
                    .child(
                        div()
                            .text_color(tk.c(|t| t.text_tertiary))
                            .opacity(0.5)
                            .child("|"),
                    )
                    .child(
                        // `.selected-info`: accent; its details stay
                        // `.status-detail` tertiary.
                        status_item(sel, tk.c(|t| t.text_tertiary)).text_color(tk.c(|t| t.accent)),
                    )
            }));
        // The path gives way to the hints only where the path bar shows it.
        let hints = lt.status_bar.hints && self.effective_settings(cx).show_address_bar;
        let (counts, trailing) = if hints {
            (self.key_hints(tk, cx), counts.into_any_element())
        } else {
            (counts.into_any_element(), status_path(&path, tk))
        };
        div()
            .id("status-bar")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            // `.status-bar`: 28px (Floating Islands 18px, Terminal 24px, Compact 20px/16px).
            .h(tk.px(lt.status_bar.height))
            .px(tk.px(lt.status_bar.pad_x))
            .gap(tk.px(if sunk.is_some() { 3. } else { 16. }))
            .text_size(tk.text_px(lt.status_bar.font_size))
            .when_some(status_mono, |d, f| d.font_family(f))
            .text_color(tk.c(|t| t.text_secondary))
            .relative()
            // Over the window body as the browser paints it: Floating
            // Islands' transparent bar lets the islands' shadows show.
            .bg(theme::hsla(lt.status_bar.fill))
            // `box-shadow: 0 -1px 0 var(--divider)`: a hairline above the
            // bar, over whatever ends there (the file list or the
            // terminal), outside the bar's own height. A layout may drop it.
            .children(lt.status_bar.rule.map(|rule| {
                div()
                    .id("status-bar-rule")
                    .test_support()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(-tk.px(1.))
                    .h(tk.px(1.))
                    .bg(theme::hsla(rule))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .children(names_hidden.then(|| self.names_hidden_hint(tk, window, cx)))
                    .child(counts)
                    .when(!hints, |d| d.flex_none())
                    .when(hints, |d| d.min_w_0().overflow_hidden())
                    .when_some(sunk, |d, b| {
                        d.when(hints, |d| d.flex_1())
                            .h(tk.px(20.))
                            .when(hints, |d| {
                                d.px(tk.px(8.))
                                    .shadow(bevel::edge(bevel::Edge::ThinSunken, &b, tk))
                            })
                    })
                    .whitespace_nowrap()
                    // `FileRecoveryNotice.svelte`: a `<button>` that opens
                    // File recovery.
                    .children(recovery.map(|notice| self.recovery_notice(notice, tk, window, cx))),
            )
            .child(trailing)
            .into_any_element()
    }

    /// The status bar's key hints (Terminal): a few everyday commands and the
    /// keys they have now; an unbound one is left out.
    fn key_hints(&self, tk: &Tokens, cx: &App) -> AnyElement {
        const HINTS: [(CommandId, &str); 4] = [
            (CommandId::QuickOpen, "open"),
            (CommandId::CommandPalette, "commands"),
            (CommandId::Rename, "rename"),
            (CommandId::TogglePreviewPane, "preview"),
        ];
        let hints = HINTS.iter().filter_map(|(id, what)| {
            let keys = crate::domain::commands::shortcut_label(&actions::shortcut(cx, *id)?);
            Some(
                div()
                    .flex()
                    .flex_none()
                    .gap(tk.px(6.))
                    .pr(tk.px(16.))
                    .child(
                        div()
                            .text_color(tk.c(|t| t.accent))
                            .child(keys.clone().test_text(keys)),
                    )
                    .child((*what).test_text(*what)),
            )
        });
        div()
            .id("status-hints")
            .test_support()
            .flex()
            // One line high: a hint without room wraps out of sight whole,
            // the first one too, after an empty item.
            .flex_wrap()
            .h(tk.text_px(18.))
            .line_height(tk.text_px(18.))
            .min_w_0()
            .overflow_hidden()
            .child(div().h_full())
            .children(hints)
            .into_any_element()
    }

    /// `.names-hidden` (`StatusBar.svelte`, #2262): a `?` circle at the far
    /// left of the status bar whose hover/click card explains that names are
    /// hidden and offers "Show names".
    fn names_hidden_hint(
        &self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover = tk.c(|t| t.pressed);
        let primary = tk.c(|t| t.text_primary);
        let open = self.names_hint_open;
        let btn = div()
            .id("status-names-hidden")
            .test_support()
            .relative()
            .flex_none()
            .size(tk.px(16.))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(tk.c(|t| t.control_stroke))
            .rounded_full()
            .when(open, |d| d.bg(hover).text_color(primary))
            .when(!open, |d| d.text_color(tk.c(|t| t.text_secondary)))
            .text_size(tk.text_px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(relative(1.0))
            .cursor_pointer()
            .hover(move |d| d.bg(hover).text_color(primary))
            .child("?".test_text("?"));
        let stop = keyed::Stop {
            id: "status-names-hidden".into(),
            radius: tk.px(8.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let open_card = keyed::press(cx, |this, _, cx| {
            this.names_hint_open = true;
            cx.notify();
        });
        let trigger = keyed::control(btn, stop, open_card, tk, window, cx);
        let card = open.then(|| {
            let show_hover = tk.c(|t| t.pressed);
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("status-names-hidden-card")
                            .test_support()
                            .occlude()
                            .mb(tk.px(24.))
                            .on_mouse_down_out(crate::ui::modal::outside_press(cx.listener(
                                |this, _, _, cx| {
                                    this.names_hint_open = false;
                                    cx.notify();
                                },
                            )))
                            .flex()
                            .items_center()
                            .gap(tk.px(12.))
                            .py(tk.px(8.))
                            .pl(tk.px(12.))
                            .pr(tk.px(8.))
                            .border_1()
                            .border_color(tk.c(|t| t.surface_stroke))
                            .rounded(tk.radius(12.))
                            .bg(tk.c(|t| t.background))
                            .shadow(vec![BoxShadow {
                                color: theme::hsla(crate::domain::theme::Rgba::with_alpha(
                                    0x000000, 0.2,
                                )),
                                offset: point(px(0.), tk.px(4.)),
                                blur_radius: tk.px(8.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                            .whitespace_nowrap()
                            .text_color(primary)
                            .child("File names are hidden".test_text("File names are hidden"))
                            .child(
                                div()
                                    .id("status-names-show")
                                    .test_support()
                                    .flex_none()
                                    .h(tk.px(24.))
                                    .px(tk.px(10.))
                                    .flex()
                                    .items_center()
                                    .border_1()
                                    .border_color(tk.c(|t| t.control_stroke))
                                    .rounded(tk.radius(8.))
                                    .bg(tk.c(|t| t.hover))
                                    .text_color(primary)
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(show_hover))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.names_hint_open = false;
                                        AppState::update_settings(cx, |s| s.tile_names = true);
                                        cx.notify();
                                    }))
                                    .child("Show names".test_text("Show names")),
                            ),
                    ),
            )
            .with_priority(1)
        });
        div()
            .id("status-names-hidden-wrap")
            .relative()
            .flex()
            .flex_none()
            .on_hover(cx.listener(|this, &over, _, cx| {
                if over && !this.names_hint_open {
                    this.names_hint_open = true;
                    cx.notify();
                }
            }))
            .child(trigger)
            .children(card)
    }
}

/// The folder's path at the status bar's right. It keeps its tail: it
/// truncates at the start (`direction: rtl` in the WebView).
fn status_path(path: &str, tk: &Tokens) -> AnyElement {
    let path = wire::display(path);
    let shown = crate::domain::status::rtl_path(&path);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .child(
            div()
                .id("status-path")
                .gtk_tooltip(path)
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .text_color(tk.c(|t| t.text_tertiary))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .child(shown.clone().test_text(shown)),
                ),
        )
        .into_any_element()
}

/// A status-bar item: its head in the inherited colour, its details in
/// `.status-detail`'s `detail` colour, on one line as the inline spans run.
fn status_item(item: StatusItem, detail: Hsla) -> Div {
    let StatusItem { head, detail: rest } = item;
    div()
        .flex()
        .child(div().child(head.clone().test_text(head)))
        .when(!rest.is_empty(), |d| {
            d.child(div().text_color(detail).child(rest.clone().test_text(rest)))
        })
}

impl WorkspaceView {
    /// The width or height the preview's box asks for docked at `position`,
    /// and what parts it from the panes.
    fn dock_size(
        &self,
        position: DockPosition,
        settings: &Settings,
        tk: &Tokens,
        lt: &LayoutTokens,
        cx: &App,
    ) -> (Pixels, Pixels) {
        let size = tk.px(preview::current_dock_size(
            self.preview.read(cx),
            settings,
            position,
        ));
        // `.preview-island` is sized by the dock inside it, so the layout's
        // border adds to the dock's size (Floating Islands: 2px).
        let size = size + layout::len(tk, lt.preview.border.map_or(0.0, |b| b.width)) * 2.;
        // A frame adds its own edges, and above and below its titles' room.
        let size = match (&lt.frame, position.is_vertical()) {
            (Some(frame), true) => size + layout::frame_extra(frame, tk).1,
            (Some(frame), false) => size + layout::frame_extra(frame, tk).0,
            (None, _) => size,
        };
        // Stacked frames stand apart by their titles' reach.
        let reaches = lt.frame.is_some_and(|f| layout::frame_reach(&f) > 0.0);
        let gap = if reaches && position.is_vertical() {
            0.0
        } else {
            lt.gap
        };
        (size, tk.px(gap))
    }

    /// The file area with the preview docked at its edge. While the preview
    /// is fullscreen its slot stays as an empty spacer, so the panes keep
    /// their size, and the preview itself is returned for the overlay.
    #[allow(clippy::too_many_arguments)]
    fn render_preview_dock(
        &self,
        files: AnyElement,
        single_tab_controls: Option<AnyElement>,
        settings: &Settings,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<Entity<PreviewView>>) {
        let fullscreen = self.preview.read(cx).is_fullscreen();
        let over = fullscreen.then(|| self.preview.clone());
        if !settings.show_preview_pane {
            return (
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(files)
                    .into_any_element(),
                over,
            );
        }
        let position = preview::dock_position(settings, window);
        let (size, gap) = self.dock_size(position, settings, tk, lt, cx);
        // A top or bottom dock keeps its preferred height but yields to the
        // file list's 120px floor in a short window (`min(preferred,
        // max(4px, 100% - 120px))`, #699): it shrinks in the flex layout, so
        // nothing feeds back into the saved height.
        let place = |d: Div| {
            if position.is_vertical() {
                d.h(size).w_full().flex_shrink(1.).min_h(tk.px(DOCK_LEAST))
            } else {
                d.flex_none().w(size).h_full()
            }
        };
        let slot = if let Some(cutout) = lt.cutout {
            let preview_notch = (lt.placement.preview_header
                == crate::domain::layout::PreviewHeaderPlace::TopLeftNotch
                && !fullscreen)
                .then(|| self.preview.read(cx).notch_header(tk))
                .flatten();
            let controls_notch = matches!(position, DockPosition::Right | DockPosition::Top)
                .then_some(single_tab_controls)
                .flatten();
            let inner = div()
                .id("preview-dock")
                .test_support()
                .size_full()
                .when(!fullscreen, |d| d.child(self.preview.clone()))
                .into_any_element();
            let open = crate::ui::cutout::opening(
                "preview-cutout",
                cutout,
                false,
                lt.app.color,
                crate::ui::cutout::OpeningNotches {
                    top_left: preview_notch,
                    top_right: controls_notch,
                    bottom_right: None,
                    top_left_room: None,
                },
                crate::ui::cutout::NotchHints {
                    pad_x: 6.0,
                    ..Default::default()
                },
                inner,
                tk,
            );
            place(div().child(open)).into_any_element()
        } else {
            let slot = if lt.frame.is_some() {
                div().size_full()
            } else {
                place(div())
            };
            let slot = slot
                .id("preview-dock")
                .test_support()
                .when(!fullscreen, |d| d.child(self.preview.clone()));
            // `.preview-island`: the layout's preview box.
            let slot = layout::panel(slot, &lt.preview, lt.app.color, tk);
            match &lt.frame {
                Some(frame) => {
                    let text = FrameText {
                        title: "Preview".into(),
                        icon: Some(Picture::Image),
                        grip: Some(PaneGrip::preview(cx.weak_entity())),
                        ..Default::default()
                    };
                    place(layout::framed(slot, frame, text, tk, cx))
                        .id("preview-box")
                        .test_support()
                        .into_any_element()
                }
                None => slot.into_any_element(),
            }
        };
        let files = if position.is_vertical() {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h(tk.px(DOCK_FILE_FLOOR))
                .child(files)
                .into_any_element()
        } else {
            files
        };
        let row = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(lt.cutout.is_none(), |d| d.gap(gap));
        let row = self.pane_drop.record_dock_room(row);
        let spacer = lt.cutout.map(|c| {
            div()
                .flex_none()
                .when(position.is_vertical(), |d| d.h(gap).w_full())
                .when(!position.is_vertical(), |d| d.w(gap).h_full())
                .bg(theme::hsla(c.frame))
        });
        let body = match position {
            DockPosition::Right => row.child(files).children(spacer).child(slot),
            DockPosition::Bottom => row.flex_col().child(files).children(spacer).child(slot),
            DockPosition::Top => row.flex_col().child(slot).children(spacer).child(files),
        };
        (body.into_any_element(), over)
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Quick Open's recent list (`recentFilesStore.add`); the sidebar's Recent
/// ranks only folders where files were opened (`4bf441b63`). The Recycle
/// Bin is not a folder to revisit (L:1893).
fn record_visit(path: &str, cx: &mut App) {
    if !crate::model::trash::is_location(path) {
        AppState::update_history(cx, crate::model::history::opened(path, true));
    }
}

/// `:focus-visible` modality (`domain::focus_ring`): a pointer press
/// anywhere in the window hides the keyboard ring, as in a browser, whatever
/// is on top (key presses: `ui::init`). One window-wide capture listener,
/// registered as this frame paints, with no hitbox: an element's
/// `capture_any_mouse_down` fires only while its own hitbox is hovered, and
/// an overlay (Settings, a dialog) occludes the workspace's (KIT-B-R7). A
/// right press is the row's own (`PaneView::row_mouse_down`): on the row
/// that already has focus it moves no focus.
fn pointer_modality() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && e.button != MouseButton::Right {
                    let client = window.window_handle().window_id().as_u64();
                    crate::ui::pane::FocusRing::apply(client, RowFocusRing::pointer_press, cx)
                }
            });
            // The OS drag this window handed out (an entry drag that left
            // it) ended: dropped in another app, refused or cancelled.
            // Nothing of ours is in flight any more (AUD-5).
            window.on_mouse_event(|e: &FileDropEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && matches!(e, FileDropEvent::Ended) {
                    crate::ui::mutations::drag_ended(cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Open Windows windows follow the Translucency setting live (#1923);
        // macOS keeps the material it was built with (#1757).
        let state = AppState::get(cx);
        let platform_material = state.platform_material;
        if crate::ui::translucency::changes_while_open(platform_material) {
            let wanted = state
                .settings
                .translucency
                .then_some(platform_material)
                .flatten();
            if layout::window_material(window, cx) != wanted {
                let window_id = window.window_handle().window_id().as_u64();
                layout::set_window_material(window_id, wanted, cx);
                window.set_background_appearance(crate::ui::translucency::background(
                    platform_material,
                    wanted.is_some(),
                ));
            }
        }
        self.settle_lifted_tab(window, cx);
        let tk = Tokens::in_window(window, cx);
        window.set_rem_size(tk.px(16.));
        let lt = layout::tokens(window, cx);
        let settings = self.effective_settings(cx);
        if !settings.show_preview_pane {
            // A hidden preview does not render: drop the pictures it let go.
            self.preview.update(cx, |p, cx| p.evict_images(window, cx));
        }
        let tab = self.model.active_tab().clone();
        let pane_ids = tab.panes();
        let split = pane_ids.len() > 1;
        let active_id = self.model.active_pane();
        for id in &pane_ids {
            self.nav_measures.entry(*id).or_default();
        }
        // Every pane has its own navigation bar (`ExplorerPane.svelte`),
        // which shows the commit graph in place of the bar, not under it.
        let mut navs: HashMap<PaneId, AnyElement> = HashMap::new();
        for id in &pane_ids {
            let graph_shown = self.panes[id].read(cx).graph().is_some();
            if !graph_shown && self.shows_address_bar(*id, cx) {
                let bar = self.render_nav_bar(*id, &tk, &lt, window, cx);
                navs.insert(*id, bar);
            }
        }
        // A lone pane's bar heads the pane column; a split's sit in their panes.
        let nav = if split { None } else { navs.remove(&active_id) };
        let mut tabs = match self.render_picker_header(&tk, window, cx) {
            Some(header) => Some(header),
            None => self.render_title_bar(&tk, window, cx),
        };
        let status_in_notch = lt.placement.status_bar
            == crate::domain::layout::StatusBarPlace::FocusedPaneBottomRightNotch
            && lt.cutout.is_some();
        let vw_css = f32::from(window.viewport_size().width) / tk.scale.max(0.01);
        let mut notch_status = (status_in_notch
            && settings.show_status_bar
            && (!self.at_home(cx) || AppState::get(cx).recovery.notice().is_some()))
        .then(|| {
            let show_path = !split && !settings.show_preview_pane && vw_css >= 900.0;
            self.render_status_notch(show_path, &tk, &lt, window, cx)
        });
        let single_tab_controls = (tabs.is_none()
            && self.file_picker.is_none()
            && lt.placement.single_tab_controls
                == crate::domain::layout::SingleTabControlsPlace::TopRightNotch
            && lt.cutout.is_some())
        .then(|| crate::ui::window_chrome::controls(&tk, window, cx))
        .flatten();
        let preview_takes_controls = settings.show_preview_pane
            && !self.preview.read(cx).is_fullscreen()
            && matches!(
                preview::dock_position(&settings, window),
                DockPosition::Right | DockPosition::Top
            );
        let (preview_controls, mut pane_controls) = if preview_takes_controls {
            (single_tab_controls, None)
        } else {
            (None, single_tab_controls)
        };
        let tr_pane = top_right_pane(&tab.root);
        let owner_view = cx.entity().downgrade();
        let dialog_pane = self.dialog_pane(cx);
        let mut heads: HashMap<PaneId, PaneHead> = if split {
            pane_ids
                .iter()
                .map(|id| {
                    // The split pane's own box (`render_node`'s frame).
                    let p = if *id == active_id {
                        &lt.split_active
                    } else {
                        &lt.split_pane
                    };
                    // Its ring lies over the frame, from its outer edge.
                    let (stop, ring) =
                        self.pane_section_stop(*id, (p.radius, 0.0), &tk, window, cx);
                    let nav_el = navs.remove(id);
                    let title_notch = if nav_el.is_none() {
                        self.title_notch(*id, &owner_view, *id == active_id, &tk, &lt, cx)
                    } else {
                        None
                    };
                    let head = PaneHead {
                        body: self.render_home(*id, &tk, &lt, window, cx),
                        section: Some(stop),
                        ring,
                        nav: nav_el,
                        title_notch,
                        controls: (*id == tr_pane).then(|| pane_controls.take()).flatten(),
                        status: (*id == active_id).then(|| notch_status.take()).flatten(),
                        dialog: self
                            .overlay
                            .as_ref()
                            .filter(|_| dialog_pane == Some(*id))
                            .map(|o| pane_dialog(*id, o.view.clone(), cx)),
                    };
                    (*id, head)
                })
                .collect()
        } else {
            let body = self.render_home(active_id, &tk, &lt, window, cx);
            let head = PaneHead {
                body,
                ..PaneHead::default()
            };
            HashMap::from([(active_id, head)])
        };
        let this = cx.weak_entity();
        let owner = SplitOwner {
            this: this.clone(),
            tab: tab.id,
            epoch: self.split_epoch,
            captions: pane_ids
                .iter()
                .map(|id| {
                    // The count in a frame's foot is the status bar's kind
                    // of detail, and goes with it.
                    let foot = self.panes[id].read(cx).cursor_place();
                    let title = match self.titles_pane(*id, cx) {
                        true => self.pane_name(*id, cx),
                        false => SharedString::default(),
                    };
                    let foot = foot.filter(|_| settings.show_status_bar);
                    (*id, (title, foot, self.pane_grip(*id, &this, cx)))
                })
                .collect(),
        };
        let now = cx.background_executor().now();
        let reveal = match self.reveal.as_mut() {
            Some(r) if r.running(now) => {
                window.request_animation_frame();
                Some((r.source, r.pane, r.eased(now), r.closing))
            }
            // A closing pane stays covered until it leaves the model.
            Some(r) if r.closing => Some((r.source, r.pane, 0.0, true)),
            _ => None,
        };
        if reveal.is_none() {
            self.reveal = None;
        }
        self.reveal_frame.set(reveal);
        self.pane_drop.begin_frame();
        self.reveal_facing.set(None);
        let tree = self.render_node(
            &tab.root,
            "r".into(),
            &owner,
            &tk,
            &lt,
            split,
            &mut heads,
            cx,
        );
        let sidebar_el = settings
            .show_sidebar
            .then(|| sidebar::render(self, &tk, window, cx));
        // Floating Islands hoists a lone pane's Miller columns into their
        // own left island (`millerHoistedToIsland`, #434, #2634); a split
        // keeps them inline in each pane (#1699).
        let hoist = lt.hoists_miller && !split && !self.at_home(cx);
        for id in &pane_ids {
            let active = *id == active_id;
            let graph_shown = self.panes[id].read(cx).graph().is_some();
            let has_top = (!graph_shown && self.shows_address_bar(*id, cx))
                || (lt.placement.pane_title == crate::domain::layout::PaneTitlePlace::TopLeftNotch
                    && self.titles_itself(*id, &lt, cx));
            let has_bottom = status_in_notch
                && settings.show_status_bar
                && active
                && (!self.at_home(cx) || AppState::get(cx).recovery.notice().is_some());
            self.panes[id].update(cx, |p, _| {
                p.active = active;
                p.miller_hoisted = hoist && active;
                p.cutout_inline = lt.cutout.is_some();
                p.cutout_has_top = has_top;
                p.cutout_has_bottom = has_bottom;
            });
        }
        let status = if status_in_notch {
            if settings.show_status_bar {
                None
            } else {
                self.render_recovery_attention(&tk, window, cx)
            }
        } else if settings.show_status_bar {
            Some(self.render_status(&tk, &lt, window, cx))
        } else {
            self.render_recovery_attention(&tk, window, cx)
        };
        let picker_footer = self.render_picker_footer(&tk, window, cx);
        let picker = self.picker.as_ref().map(|(p, _)| p.clone());
        let theme_picker = self.theme_picker.as_ref().map(|(p, _)| p.clone());
        let option_picker = self.option_picker.as_ref().map(|(p, _)| p.clone());
        let overlay = self.overlay.as_ref().filter(|_| dialog_pane.is_none());
        let overlay = overlay.map(|o| o.view.clone());
        let confirm = crate::ui::modal::top(self.client, cx);
        let notice = self.render_notice(&tk, cx);
        let update_notice = self.render_update_notice(&tk, cx);
        let toasts = self.render_toasts(&tk, &lt, window, cx.entity().downgrade(), cx);
        let history_menu = self.render_history_menu(&tk, window, cx);
        let jobs = crate::ui::jobs_panel::render(&tk, self.client, window, cx);
        // The navigation bar belongs to the pane column, as in the WebView
        // (`ExplorerPane` holds its `NavigationBar`): a right preview dock
        // runs the window's full height beside it, and a top dock sits
        // above it.
        // A lone pane's container is the layout's pane box (`[data-region=
        // "panes"]`: Floating Islands' island); a split's panes are each
        // their own box (`render_node`) and the column steps aside.
        let files = div()
            .id("pane-column")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0();
        // Inside it, a lone `.explorer-pane`'s 1px transparent border
        // frames the bar and the list together, as in the WebView.
        let (section, ring) = if split {
            (None, None)
        } else {
            // A lone pane's box is square inside its 1px border; the pane
            // container's rounded clip (its padding box) cuts its corners.
            let clip = lt.panes.radius - lt.panes.border.map_or(0.0, |b| b.width);
            let edge = if lt.frame.is_some() { 0.0 } else { 1.0 };
            let (stop, ring) =
                self.pane_section_stop(active_id, (clip.max(0.0), edge), &tk, window, cx);
            (Some(stop), ring)
        };
        let title = self.pane_title(active_id, &lt, cx).filter(|_| !split);
        let first = (self.title_row(active_id, &owner_view, true, &tk, &lt, cx)).filter(|_| !split);
        let lone_cutout = (!split).then_some(lt.cutout).flatten();
        let (lone_nav_notch, nav_in_flow) = if lone_cutout.is_some()
            && lt.placement.address_bar == crate::domain::layout::AddressBarPlace::TopLeftNotch
        {
            (
                nav.or_else(|| self.title_notch(active_id, &owner_view, true, &tk, &lt, cx)),
                None,
            )
        } else {
            (None, nav)
        };
        let pane = div()
            .id("explorer-pane")
            .test_support()
            .when(!split, |d| d.key_context(actions::PANE))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            // Framed panels line up with the sidebar's instead.
            // Under a title nothing parts them from it.
            .when(!split && lt.frame.is_none() && lone_cutout.is_none(), |d| {
                d.border_1()
                    .border_color(transparent_black())
                    .when(title.is_some(), |d| d.border_t_0())
            })
            .children(section)
            .children(first)
            .children(nav_in_flow)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(tree),
            )
            // An outline paints over the box's content.
            .children(ring);
        let framed = tk.bevel.filter(|_| !split);
        let titled = self.titles_pane(active_id, cx);
        // Untitled, a lone pane needs no other mark of the focus.
        let pane = match framed.zip(owner.frame_text(active_id, titled)) {
            Some((b, text)) => bevel::window(pane, text, &b, &tk)
                .flex_1()
                .into_any_element(),
            None => pane.into_any_element(),
        };
        let files = if split {
            files.child(pane)
        } else if let Some(cutout) = lone_cutout {
            let pane_ent = self.panes[&active_id].clone();
            let inline = !self.at_home(cx) && pane_ent.read(cx).has_inline_left(cx);
            let tl = lone_nav_notch;
            let tr = pane_controls.take();
            let br = notch_status.take();
            let open = if inline {
                let (tl_m, tr_m, br_m) = {
                    let p = pane_ent.read(cx);
                    (
                        p.cutout_tl.clone(),
                        p.cutout_tr.clone(),
                        p.cutout_br.clone(),
                    )
                };
                crate::ui::cutout::overlay_notches(
                    "lone-pane-cutout",
                    cutout,
                    pane,
                    crate::ui::cutout::OpeningNotches {
                        top_left: tl,
                        top_right: tr,
                        bottom_right: br,
                        top_left_room: self.nav_room(active_id),
                    },
                    tl_m,
                    tr_m,
                    br_m,
                    &tk,
                )
            } else {
                crate::ui::cutout::opening(
                    "lone-pane-cutout",
                    cutout,
                    true,
                    lt.app.color,
                    crate::ui::cutout::OpeningNotches {
                        top_left: tl,
                        top_right: tr,
                        bottom_right: br,
                        top_left_room: self.nav_room(active_id),
                    },
                    crate::ui::cutout::NotchHints {
                        pad_x: 6.0,
                        ..Default::default()
                    },
                    pane,
                    &tk,
                )
            };
            let files = self.pane_drop.record(files, active_id, None, &tk);
            files.child(open)
        } else {
            let whole = lt.panes.border.filter(|_| title.is_none());
            let files = self.pane_drop.record(files, active_id, whole, &tk);
            match title {
                Some(title) => {
                    let content = div().flex().flex_col().flex_1().min_h_0().min_w_0();
                    let content = title.content(content, &lt.panes, &tk).child(pane);
                    let label = title.label(self.title_name(active_id, &owner_view, true, cx), &tk);
                    (title
                        .boxed(files, &lt.panes, lt.app.color, None, None, &tk)
                        .relative())
                    .child(content)
                    .child(label)
                }
                None => layout::panel(files, &lt.panes, lt.app.color, &tk).child(pane),
            }
        }
        .into_any_element();
        let (body, fullscreen) =
            self.render_preview_dock(files, preview_controls, &settings, &tk, &lt, window, cx);
        let body = div().flex().flex_col().flex_1().min_w_0().child(body);
        let body = match hoist {
            true => self.beside_miller_island(active_id, body, &settings, window, cx),
            false => body,
        };
        let terminal = self.render_terminal(&tk, &lt, cx);
        // GPUI clips to rectangles, so the root and the layers in it round
        // themselves to the client-side frame's corners (zero when tiled or
        // server-decorated).
        let has_terminal = terminal.is_some();
        let sidebar_gap = (sidebar_el.is_some() && lt.cutout.is_some()).then(|| {
            let frame = lt.cutout.unwrap().frame;
            div()
                .flex_none()
                .w(tk.px(lt.gap))
                .h_full()
                .bg(theme::hsla(frame))
        });
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let radii = match lt.cutout {
            Some(c) if radii.top_left > px(0.) && !window.is_maximized() => {
                Corners::all(tk.px(c.window_radius))
            }
            _ => radii,
        };
        let backdrop = layout::body(&lt, radii);
        // The frame's own top corners: under the tab strip, curved where the
        // strip wraps round them (`TabStripShape::in_frame`); else the window's.
        let frame_top = match (&lt.cutout, &tabs) {
            (Some(c), Some(_)) if self.file_picker.is_none() => {
                let curve = tk.px(c.surface_radius);
                let first = self.model.active_index() == 0 || self.integrated_title_bar;
                let tight = Self::strip_stops_at_last_tab(&lt, window, cx);
                [
                    if first { px(0.) } else { curve },
                    if tight { radii.top_right } else { curve },
                ]
            }
            _ => [radii.top_left, radii.top_right],
        };
        let frame_drag = lt.cutout.is_some() && tabs.is_none();
        let frame_move = window.use_keyed_state("frame-window-move", cx, |_, _| false);
        let (f_down, f_up, f_out) = (frame_move.clone(), frame_move.clone(), frame_move.clone());
        div()
            .id("workspace")
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .key_context(WORKSPACE)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .relative()
            // The window body (`[data-region="app"]`): the layout's colour,
            // and its gradients drawn first under everything. A wallpaper
            // or animation lies between the window's base colour and the
            // (then translucent) body.
            .bg(theme::hsla(if lt.backdrop.shown() {
                lt.backdrop.base
            } else {
                lt.app.color
            }))
            .child(pointer_modality())
            .child(Self::history_buttons(cx.weak_entity()))
            .child(self.backdrop.clone())
            .children(backdrop)
            .text_color(tk.c(|t| t.text_primary))
            .font_family(theme::ui_font_family(cx))
            // `body`: 1.5 line height (GPUI's default is 1.618, which made
            // every unstyled line 1.6px taller than the WebView's).
            .line_height(relative(1.5))
            // `body { letter-spacing: -0.01em }` at 14px: -0.14px under
            // every element but a form control (`PS-2`).
            .letter_spacing(tk.body_tracking())
            // No button held: no drag of ours is still in flight.
            .on_mouse_move(|e: &MouseMoveEvent, _, cx| {
                if e.pressed_button.is_none() {
                    crate::ui::mutations::pointer_released(cx);
                }
            })
            .on_drag_move::<PaneGrip>(cx.listener(Self::pane_dragged))
            // Alt turns what a release does over the panes into a link.
            .on_modifiers_changed(cx.listener(|_, _, _, cx| {
                if cx.has_active_drag() {
                    cx.notify();
                }
            }))
            // `executeCommand`: a command whose `when` is false does not
            // run, wherever in the window it would be handled (a pane's
            // file-list commands included) and however it was started.
            // The recent-actions trail (#1688) records, by its WebView id
            // only, every command `executeCommand` runs: the palette's and
            // keyboard routing's, not a menu's (PICK2-R3). A command the
            // rename box keeps (an exclusive field) is not run, so not
            // recorded either. The palette's command history records where
            // a command runs ([`Run::taken`]), for the same origins.
            .capture_action(cx.listener(|this, a: &Run, window, cx| {
                // A picker's Escape (the list's ClearSelection) closes its
                // filter, else cancels (`FilePicker.svelte`'s keydown).
                if a.0 == CommandId::ClearSelection && this.file_picker.is_some() {
                    cx.stop_propagation();
                    this.picker_escape(window, cx);
                    return;
                }
                if a.0 == CommandId::OpenSelected && this.file_picker.is_some() {
                    cx.stop_propagation();
                    this.picker_enter(window, cx);
                    return;
                }
                if !this.admits(a.0, cx) {
                    cx.stop_propagation();
                    return;
                }
                if a.1.records_use()
                    && !this.modal_open(cx)
                    && !this.active_pane().read(cx).edit_focused(window, cx)
                {
                    explorer_platform::recent_actions::record(
                        crate::domain::commands::spec(a.0).key,
                    )
                }
            }))
            // An open dialog or picker owns the keyboard
            // (`admitsCommandDestination`, `resolveWindowKey`'s modal
            // "pass"): no window command runs, the palette's key included,
            // until it closes. A dialog's own use of a command (Settings'
            // Filter key) is handled before it bubbles here.
            .on_action(cx.listener(|this, a: &Run, w, cx| {
                if !this.modal_open(cx) {
                    a.taken(cx);
                    this.run(a.0, w, cx);
                }
            }))
            .on_action(cx.listener(|this, a: &TabAction, w, cx| this.run_tab(a.clone(), w, cx)))
            // A picker's Escape where no binding took it (the sidebar, a
            // header button, the name field).
            .when(self.file_picker.is_some(), |d| {
                d.on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" && !this.modal_open(cx) {
                        cx.stop_propagation();
                        this.picker_escape(w, cx);
                    }
                }))
            })
            .on_action(
                cx.listener(|this, a: &ShowToast, _, cx| this.show_toast(a.0, a.1.clone(), cx)),
            )
            .on_action(
                cx.listener(|this, a: &crate::ui::sidebar::SidebarAction, window, cx| {
                    match a {
                        crate::ui::sidebar::SidebarAction::MountDrive(device) => {
                            this.mount_drive(device, window, cx)
                        }
                        crate::ui::sidebar::SidebarAction::EmptyTrash => {
                            let pane = this.active_pane();
                            pane.update(cx, |p, cx| p.empty_trash(window, cx));
                        }
                        // Once the menu has given the keyboard back: these take it.
                        crate::ui::sidebar::SidebarAction::NewBookmarkFolder(parent) => {
                            let parent = parent.clone();
                            cx.defer_in(window, move |this, window, cx| {
                                this.new_bookmark_folder(parent.as_deref(), window, cx)
                            });
                        }
                        crate::ui::sidebar::SidebarAction::RenameBookmarkFolder(name) => {
                            let name = name.clone();
                            cx.defer_in(window, move |this, window, cx| {
                                this.rename_bookmark_folder(&name, window, cx)
                            });
                        }
                        crate::ui::sidebar::SidebarAction::DeleteBookmarkFolder(name) => {
                            let name = name.clone();
                            cx.defer_in(window, move |this, window, cx| {
                                this.delete_bookmark_folder(&name, window, cx)
                            });
                        }
                        _ => crate::ui::sidebar::handle(a, cx),
                    }
                    cx.notify();
                }),
            )
            .on_action(cx.listener(|this, a: &crate::ui::menus::RunPlugin, w, cx| {
                if !this.dialog_blocks(cx) {
                    this.run_plugin(&a.0, w, cx);
                }
            }))
            .on_action(cx.listener(|this, a: &crate::ui::menus::OpenWith, w, cx| {
                this.open_with(a.0.clone(), w, cx)
            }))
            .on_action(cx.listener(Self::copy_folder_path))
            .on_action(cx.listener(|this, a: &NavigateTo, w, cx| {
                this.sidebar_card.close();
                this.navigate_active(&a.0, cx);
                this.focus_active(w, cx);
            }))
            .on_action(cx.listener(|this, a: &caret_picker::NavigateExact, w, cx| {
                this.navigate_active_exact(&a.0, cx);
                this.focus_active(w, cx);
            }))
            // Lay out `tabs` above the body, but in cutout layouts paint `tabs`
            // after the body (`flex_col_reverse`) so the glass strip's curved
            // corner wraps (`surface_radius`) draw cleanly over the frame's
            // top corners.
            .child(
                div()
                    .flex()
                    .when(lt.cutout.is_some(), |d| d.flex_col_reverse())
                    .when(lt.cutout.is_none(), |d| d.flex_col())
                    .flex_1()
                    .min_h_0()
                    .when(lt.cutout.is_none(), |d| d.children(tabs.take()))
                    .child(
                        div()
                            .flex()
                            .flex_col_reverse()
                            .flex_1()
                            .min_h_0()
                            .children(terminal)
                            .child(
                                div()
                                    .id("main-content")
                                    .test_support()
                                    .relative()
                                    .flex()
                                    .flex_1()
                                    .min_h_0()
                                    .map(|d| match lt.cutout {
                                        Some(c) => d
                                            .border_t(tk.px(lt.inset[0]))
                                            .border_r(tk.px(lt.inset[1]))
                                            .when(!has_terminal, |d| d.border_b(tk.px(lt.inset[2])))
                                            .border_l(tk.px(lt.inset[3]))
                                            .rounded_tl(frame_top[0])
                                            .rounded_tr(frame_top[1])
                                            .when(!has_terminal, |d| {
                                                d.rounded_bl(radii.bottom_left)
                                                    .rounded_br(radii.bottom_right)
                                            })
                                            .border_color(theme::hsla(c.frame)),
                                        None => d
                                            .pt(tk.px(lt.inset[0]))
                                            .pr(tk.px(lt.inset[1]))
                                            .pb(tk.px(lt.inset[2]))
                                            .pl(tk.px(lt.inset[3]))
                                            .gap(tk.px(lt.gap)),
                                    })
                                    // Dedicated top-border drag strip when the tab
                                    // strip is hidden: never wraps panes, so file
                                    // drags and marquee selection stay untouched.
                                    .when(frame_drag, |d| {
                                        d.child(
                                            div()
                                                .id("frame-drag-strip")
                                                .absolute()
                                                .top(-tk.px(lt.inset[0]))
                                                .left_0()
                                                .right_0()
                                                .h(tk.px(lt.inset[0]))
                                                .window_control_area(WindowControlArea::Drag)
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    move |_, window, cx| {
                                                        let take = !window.default_prevented();
                                                        f_down.update(cx, |m, _| *m = take);
                                                    },
                                                )
                                                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                                                    f_up.update(cx, |m, _| *m = false);
                                                })
                                                .on_mouse_down_out(move |_, _, cx| {
                                                    f_out.update(cx, |m, _| *m = false);
                                                })
                                                .on_mouse_move(
                                                    move |e: &MouseMoveEvent, window, cx| {
                                                        if e.pressed_button
                                                            != Some(MouseButton::Left)
                                                            || !*frame_move.read(cx)
                                                        {
                                                            return;
                                                        }
                                                        frame_move.update(cx, |m, _| *m = false);
                                                        window.start_window_move();
                                                    },
                                                ),
                                        )
                                    })
                                    .children(sidebar_el)
                                    .children(sidebar_gap)
                                    .child(body),
                            ),
                    )
                    .when(lt.cutout.is_some(), |d| d.children(tabs)),
            )
            .children(picker_footer)
            .children(status)
            .children(fullscreen.map(|p| {
                // The overlay owns the pointer: a press must never fall
                // through to the file list hidden under it.
                let overlay = div()
                    .id("preview-overlay")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .occlude();
                let overlay = if p.read(cx).is_card() {
                    preview::large_card(overlay, p, &tk, window, cx)
                } else {
                    overlay.child(p).into_any_element()
                };
                deferred(overlay).with_priority(1)
            }))
            // Every `Modal` layer traps Tab (`Modal.svelte`'s `trapTab`);
            // `ThemePicker.svelte` and `OptionPicker.svelte` are none, and
            // Tab leaves them.
            .children(picker.map(|p| modal_layer("picker", p, 1)))
            .children(
                theme_picker
                    .map(|p| deferred(div().absolute().inset_0().child(p)).with_priority(1)),
            )
            .children(
                option_picker
                    .map(|p| deferred(div().absolute().inset_0().child(p)).with_priority(1)),
            )
            .children(overlay.map(|o| modal_layer("overlay", o, 2)))
            // A confirmation (`ui::modal`) sits over any dialog, under the
            // progress panel and toasts (`--z-modal` < `--z-progress`).
            .children(confirm.map(|m| modal_layer("confirm", m, 3)))
            .children(notice.map(|n| deferred(n).with_priority(3)))
            .children(update_notice.map(|u| deferred(u).with_priority(3)))
            .children(jobs.map(|j| deferred(j).with_priority(3)))
            .children(toasts.map(|t| deferred(t).with_priority(4)))
            .children(history_menu)
            .child(self.caret.host())
            .child(self.title_menu.clone())
            .child(self.pane_drop_layer(cx))
    }
}

/// A modal over the window: drawn above it at `priority`, with Tab and
/// Shift+Tab kept among its own controls (`tab_keys::modal`).
fn modal_layer(layer: &'static str, view: impl IntoElement, priority: usize) -> Deferred {
    deferred(tab_keys::modal(div().absolute().inset_0(), layer).child(view)).with_priority(priority)
}

/// A dialog over pane `id` alone. A press on it makes the pane active, as a
/// press on the pane does.
fn pane_dialog(id: PaneId, view: AnyView, cx: &mut Context<WorkspaceView>) -> AnyElement {
    tab_keys::modal(div().absolute().inset_0(), "pane-dialog")
        .id("pane-dialog")
        .test_support()
        .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
            this.activate_pane(id, window, cx);
        }))
        .child(view)
        .into_any_element()
}

/// What an open option picker's choice sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptionPurpose {
    ListColumns,
    TileSize,
    Workspace,
}

impl WorkspaceView {
    /// AI Columns' "Add AI column…" dialog.
    pub fn open_ai_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Overlay::AiColumn, AiColumnView::new, window, cx);
    }

    /// Settings, for a feature that needs a language model.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Overlay::Settings, SettingsView::new, window, cx);
    }

    fn current_plugin_ui_context(
        &self,
        cx: &Context<Self>,
    ) -> explorer_platform::installed_plugins::ui_protocol::UiContext {
        crate::ui::plugins::invocation_ui_context(&self.plugin_invocation(cx))
    }

    /// What a plugin acts on: the active pane's folder and selection, and
    /// what was picked in every pane of the tab, in the order it was picked.
    fn plugin_invocation(&self, cx: &Context<Self>) -> crate::ui::plugins::Invocation {
        let active = self.model.active_pane();
        let state = |id: &PaneId| &self.panes[id].read(cx).state;
        let selection = state(&active).picked_entries();
        let others = self.model.active_tab().panes().into_iter();
        let others = others.filter(|id| *id != active);
        let picks = crate::domain::selection::in_pick_order(
            std::iter::once(selection.clone()).chain(others.map(|id| state(&id).picked_entries())),
        );
        crate::ui::plugins::Invocation {
            folder: state(&active).path().to_string(),
            selection: crate::domain::selection::in_pick_order([selection]),
            picks,
            workspace: cx.entity().downgrade(),
        }
    }

    /// Runs a declarative SDK v4 [`CommandAction`] on behalf of `package_id`.
    pub fn run_plugin_action(
        &mut self,
        package_id: String,
        action: explorer_platform::installed_plugins::ui_protocol::CommandAction,
        mut context: explorer_platform::installed_plugins::ui_protocol::UiContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use explorer_platform::installed_plugins::ui_protocol::CommandAction;
        match action {
            CommandAction::ToggleEntryLineage { lineage_id } => {
                let pane = self.active_pane();
                pane.update(cx, |p, cx| p.toggle_plugin_lineage(&lineage_id, cx));
            }
            CommandAction::OpenDialog { dialog_id, params } => {
                context.params = params;
                self.open_plugin_dialog(&dialog_id, context, window, cx);
            }
            CommandAction::Invoke { method, params } => {
                context.params = params;
                let payload = serde_json::to_value(context).unwrap_or(serde_json::Value::Null);
                let origin = crate::ui::mutations::session(window, cx).client.to_string();
                let call =
                    AppState::get(cx)
                        .packages
                        .invoke(origin, package_id.clone(), method, payload);
                cx.spawn_in(window, async move |this, cx| {
                    let result = call.await;
                    let _ = this.update_in(cx, |this, window, cx| match result {
                        Ok(val) => {
                            if let Ok(reply) = serde_json::from_value::<
                                explorer_platform::installed_plugins::ui_protocol::UiReply,
                            >(val)
                            {
                                this.apply_plugin_effects(package_id, reply.effects, window, cx);
                            }
                        }
                        Err(err) => {
                            crate::ui::plugins::report_failure(&package_id, &err, window, cx);
                        }
                    });
                })
                .detach();
            }
            CommandAction::OpenSettings { .. } => self.open_settings(window, cx),
            CommandAction::OpenImageEditor { tool_id } => {
                self.open_image_editor_for(None, Some(tool_id), window, cx);
            }
            CommandAction::ToggleFileView { view_id } => {
                let pane = self.active_pane();
                pane.update(cx, |p, cx| p.toggle_file_view(view_id, cx));
            }
        }
    }

    /// Closes the dialog on screen. One it covered comes back, told so with
    /// `"__host.resume"` as what it shows may have changed (connections just
    /// configured); else focus returns.
    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opener = self.overlay.take().and_then(|open| {
            open.release(window, cx);
            open.opener?.upgrade()
        });
        // A dialog can close while covered (a reply or push that was under
        // way); brought back, it would answer nothing.
        self.overlay = std::iter::from_fn(|| self.covered.pop()).find(
            |open| !matches!(&open.dialog, Overlay::PluginSurface(v) if v.read(cx).is_closed()),
        );
        let surface = match self.overlay() {
            Some(Overlay::PluginSurface(v)) => Some(v.clone()),
            Some(Overlay::ImageEditor(v)) => v.read(cx).tool_surface().cloned(),
            _ => None,
        };
        if let Some(surface) = surface {
            surface.update(cx, |v, cx| {
                v.focus_handle(cx).focus(window, cx);
                v.send_action("__host.resume", serde_json::Value::Null, window, cx);
            });
        } else if self.overlay.is_none() {
            match opener {
                Some(opener) => opener.focus(window, cx),
                None => self.focus_active(window, cx),
            }
        }
        cx.notify();
    }

    /// Opens an SDK v4 plugin dialog resolved by `dialog_id` across enabled
    /// installed packages. With `stack_parent`, the plugin dialog or image
    /// editor on screen waits under it and comes back when it closes.
    fn open_plugin_dialog_inner(
        &mut self,
        dialog_id: &str,
        context: explorer_platform::installed_plugins::ui_protocol::UiContext,
        stack_parent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use explorer_platform::installed_plugins::ui_protocol::DialogScope;
        let Some((package_id, package_name, decl)) = crate::ui::plugins::find_dialog(dialog_id, cx)
        else {
            self.show_toast(
                crate::domain::toast::ToastKind::Error,
                format!("No enabled plugin provides dialog '{dialog_id}'."),
                cx,
            );
            return;
        };
        // One opened by another dialog covers as much as that one.
        let pane = match (&self.overlay, stack_parent, decl.scope) {
            (Some(parent), true, _) => parent.pane,
            (_, _, DialogScope::Pane) => Some(self.model.active_pane()),
            (_, _, DialogScope::Window) => None,
        };
        let mut covered = Vec::new();
        if stack_parent && self.covered.len() < 4 {
            let waits = |open: &mut OpenOverlay| {
                matches!(
                    open.dialog,
                    Overlay::PluginSurface(_) | Overlay::ImageEditor(_)
                )
            };
            if let Some(parent) = self.overlay.take_if(waits) {
                covered = std::mem::take(&mut self.covered);
                covered.push(parent);
            }
        }
        let origin = crate::ui::mutations::session(window, cx).client.to_string();
        self.open_dialog(
            Overlay::PluginSurface,
            move |w, cx| {
                PluginSurfaceView::new(package_id, package_name, decl, origin, context, w, cx)
            },
            window,
            cx,
        );
        // None when nothing was stacked here: what `open_dialog` kept stays.
        if !covered.is_empty() {
            self.covered = covered;
        }
        if let Some(open) = &mut self.overlay {
            open.pane = pane;
        }
    }

    /// Opens an SDK v4 plugin dialog resolved by `dialog_id` across enabled
    /// installed packages.
    pub fn open_plugin_dialog(
        &mut self,
        dialog_id: &str,
        context: explorer_platform::installed_plugins::ui_protocol::UiContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_plugin_dialog_inner(dialog_id, context, false, window, cx);
    }

    /// Executes host side effects returned by an SDK v4 plugin surface or
    /// backend action.
    pub fn apply_plugin_effects(
        &mut self,
        package_id: String,
        effects: Vec<explorer_platform::installed_plugins::ui_protocol::UiEffect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use explorer_platform::installed_plugins::ui_protocol::{Tone, UiEffect};
        for effect in effects {
            match effect {
                UiEffect::Close => self.close_overlay(window, cx),
                UiEffect::Toast { tone, message } => {
                    let kind = match tone {
                        Tone::Critical => crate::domain::toast::ToastKind::Error,
                        Tone::Accent => crate::domain::toast::ToastKind::Success,
                        _ => crate::domain::toast::ToastKind::Info,
                    };
                    self.show_toast(kind, message, cx);
                }
                UiEffect::OpenDialog { dialog_id, params } => {
                    let mut ctx = self.current_plugin_ui_context(cx);
                    ctx.params = params;
                    self.open_plugin_dialog_inner(&dialog_id, ctx, true, window, cx);
                }
                UiEffect::OpenSettings { .. } => self.open_settings(window, cx),
                UiEffect::RevealFile { path } => {
                    if crate::domain::paths::parent(&path).is_some_and(|p| !p.is_empty()) {
                        self.reveal_job_output(path, window, cx);
                    }
                }
                UiEffect::OpenFolder { path } => {
                    self.open_plugin_folder(&package_id, path, window, cx)
                }
                UiEffect::OpenImageEditor { path, tool_id } => {
                    let tool = (!tool_id.is_empty()).then_some(tool_id);
                    self.open_image_editor_for(Some(path), tool, window, cx);
                }
                UiEffect::RefreshDirectories { paths } => {
                    crate::ui::mutations::publish(paths, cx);
                }
                // A surface starts its own jobs, to hold itself meanwhile.
                UiEffect::StartJobs { .. } => {
                    log::warn!("plugin {package_id} asked for a job outside a dialog");
                }
                // The pane that sent the event asks (`ui::pane::file_view`).
                UiEffect::PickSaveFile { .. } => {
                    log::warn!("plugin {package_id} asked for a file outside a file view");
                }
                UiEffect::RefreshJobs => {
                    let client = crate::ui::mutations::session(window, cx).client;
                    crate::ui::jobs::refresh_packages(client, cx);
                }
            }
        }
    }

    /// A plugin's `openFolder`: shows the folder at `path` in the pane that is
    /// active now, or says why not and leaves the pane alone.
    fn open_plugin_folder(
        &mut self,
        package_id: &str,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = format!("pkg:{package_id}");
        if crate::ui::plugins::ui_protocol_of(package_id, cx) < Some(4) {
            let error = "openFolder requires uiProtocol 4";
            return crate::ui::plugins::report_failure(&owner, error, window, cx);
        }
        // Off the UI thread: the folder can sit on a hung mount.
        let is_dir = AppState::spawn_blocking(cx, {
            let native = wire::native(&path);
            move || native.is_absolute() && native.is_dir()
        });
        let from = self.active_pane().read(cx).state.path().to_string();
        let pane = self.active_pane().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let is_dir = is_dir.await;
            let _ = cx.update(|window, cx| {
                if !is_dir {
                    let error = format!("{} is not a folder", wire::display(&path));
                    return crate::ui::plugins::report_failure(&owner, &error, window, cx);
                }
                let _ = pane.update(cx, |pane, cx| {
                    // The user went elsewhere while the folder was slow.
                    if pane.state.path() == from {
                        pane.hide_graph(window, cx);
                        let path = paths::normalize_input(&path, None);
                        pane.navigate_exact(&path, cx);
                    }
                });
            });
        })
        .detach();
    }

    /// "Crop Image…" for the active pane's one croppable image.
    pub fn open_image_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_image_editor_for(None, None, window, cx);
    }

    /// Opens the Image Editor for `path` (or the active pane's croppable image)
    /// optionally activating a contributed SDK v4 tool tab.
    pub fn open_image_editor_for(
        &mut self,
        path: Option<String>,
        tool: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = path.or_else(|| self.crop_target(cx)) else {
            return;
        };
        let new = move |w: &mut Window, cx: &mut Context<_>| {
            ImageEditorView::new_with_tool(source, tool, w, cx)
        };
        self.open_dialog(Overlay::ImageEditor, new, window, cx);
    }

    /// `selectedCropImage`: exactly one selected file the crop encoder
    /// keeps, in a real folder.
    fn crop_target(&self, cx: &App) -> Option<String> {
        let pane = self.active_pane().read(cx);
        if pane.in_bin() || pane.graph().is_some() {
            return None;
        }
        let selected = pane.state.selected_entries();
        let [(path, false)] = selected.as_slice() else {
            return None;
        };
        (!path.contains("://")
            && crate::domain::image_crop::croppable(&wire::display(paths::basename(path))))
        .then(|| path.clone())
    }

    /// Closes the Jobs dialog (if open) and reveals `path` in the active pane
    /// (`JobsPanel.svelte:115`, "Show image").
    pub fn reveal_job_output(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay(), Some(Overlay::Jobs(_))) {
            self.overlay = None;
            self.focus_active(window, cx);
        }
        // A pane already on the folder shows it, the active one first
        // (`findRevealPane`).
        let dir = paths::parent(&path);
        let on_folder = |id: &PaneId| {
            let pane = self.panes.get(id).map(|p| p.read(cx));
            pane.is_some_and(|p| Some(p.state.path()) == dir.as_deref())
        };
        let active = self.model.active_pane();
        let shown = std::iter::once(active)
            .chain(self.model.all_panes())
            .find(|id| on_folder(id));
        if let Some(id) = shown {
            self.activate_pane(id, window, cx);
        }
        let pane = self.active_pane();
        pane.update(cx, |p, cx| {
            p.hide_graph(window, cx);
            p.reveal_entry(path, cx)
        });
        cx.notify();
    }
}

/// A navigation button's tooltip (`NavigationBar.svelte`'s titles): its
/// name and the effective, possibly rebound, shortcut as the WebView shows
/// it ("Back (Ctrl+Alt+\u{2190}) — right-click for history"), or the name
/// alone when unbound. Back and Forward carry the history-menu suffix
/// (`ST-R4`).
pub fn nav_tooltip(cx: &App, id: CommandId) -> String {
    let label = match id {
        CommandId::GoBack => "Back",
        CommandId::GoForward => "Forward",
        CommandId::GoUp => "Up",
        CommandId::Refresh => "Refresh",
        other => crate::domain::commands::spec(other).label,
    };
    let suffix = match id {
        CommandId::GoBack | CommandId::GoForward => " \u{2014} right-click for history",
        _ => "",
    };
    match actions::shortcut(cx, id) {
        Some(keys) => format!(
            "{label} ({}){suffix}",
            crate::domain::commands::shortcut_label(&keys)
        ),
        None => format!("{label}{suffix}"),
    }
}

/// Leaving the window ends a started chord (`window-keyboard.spec.ts`; the
/// WebView resets its chord on `blur`), so "Alt+M", another window, then
/// "T" on return does not open the terminal. A chord with no binding of
/// its own first step never times out, and GPUI ends pending input only
/// when focus changes, with no public way to drop it; deactivation sends
/// focus-out events but keeps the window's focus, so the input survives.
/// Focus therefore leaves and returns to the same element, GPUI's own way
/// to end it, and only while a chord is pending. (A focused terminal
/// tracks its toggle chord itself and resets it on that focus-out.)
fn end_pending_chord(window: &mut Window, cx: &mut App) {
    if !window.has_pending_keystrokes() {
        return;
    }
    let focused = window.focused(cx);
    window.blur(cx);
    if let Some(focused) = focused {
        focused.focus(window, cx);
    }
}

/// A split pane's room for all but its title; `column` stacks a navigation
/// bar on the files.
fn under_title(column: bool) -> Div {
    let el = div().relative().flex_1().min_h_0().w_full();
    el.when(column, |d| d.flex().flex_col())
}

/// The held part of a split's source frame (RN-11,
/// `pane-creation-motion.ts`): from the source's final edge to where its
/// edge has moved back to so far, over the new pane's room, drawn with the
/// source's fill and its edges across the split (its far edge is cut by
/// the clip, as the WebView's `clip-path` cuts it), and the divider's line
/// travelling with that edge. `incoming` is the new pane's frame, placed
/// this frame; `facing` is (the split is a row, the source comes first).
/// `room` is what the source's title keeps above its box.
#[allow(clippy::too_many_arguments)]
fn held_frame(
    incoming: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    (row, source_first): (bool, bool),
    gap: Pixels,
    eased: f32,
    panel: std::rc::Rc<std::cell::RefCell<Option<crate::domain::layout::Panel>>>,
    line: Option<(crate::domain::theme::Rgba, f32)>,
    under: crate::domain::theme::Rgba,
    room: Pixels,
    tk: Tokens,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let (Some(mut i), Some(p)) = (incoming.get(), panel.borrow().clone()) else {
                return;
            };
            if row {
                i.origin.y += room;
                i.size.height -= room;
            }
            let (start, extent) = if row {
                (i.origin.x, i.size.width)
            } else {
                (i.origin.y, i.size.height)
            };
            let c = px(crate::domain::pane_reveal::covered(
                f32::from(extent),
                f32::from(gap),
                eased,
            ));
            if c <= px(0.) {
                return;
            }
            let bw = p.border.map_or(px(0.), |b| layout::len(&tk, b.width));
            // Along the split: the held part and the divider's gap.
            let ((a, b), divider) = if source_first {
                let edge = start - gap + c;
                ((start - gap - bw, edge), edge)
            } else {
                let edge = start + extent + gap - c;
                ((edge, start + extent + gap + room + bw), edge - gap)
            };
            let span = |lo: Pixels, hi: Pixels| {
                if row {
                    Bounds::new(
                        point(lo, i.origin.y),
                        size((hi - lo).max(px(0.)), i.size.height),
                    )
                } else {
                    Bounds::new(
                        point(i.origin.x, lo),
                        size(i.size.width, (hi - lo).max(px(0.))),
                    )
                }
            };
            let fade = |c: crate::domain::theme::Rgba| {
                let mut h = theme::hsla(c);
                h.a *= p.opacity;
                h
            };
            let body = if under.3 < 255 {
                p.fill
            } else {
                crate::domain::layout::over_any(p.fill, under)
            };
            let edges = if row {
                Edges {
                    top: bw,
                    bottom: bw,
                    ..Default::default()
                }
            } else {
                Edges {
                    left: bw,
                    right: bw,
                    ..Default::default()
                }
            };
            let border = p
                .border
                .map_or(gpui_kit::transparent_black(), |b| fade(b.color));
            window.paint_quad(quad(
                span(a, b),
                px(0.),
                fade(body),
                edges,
                border,
                BorderStyle::Solid,
            ));
            if let Some((colour, width)) = line {
                let w = px(width * tk.scale);
                let mid = divider + gap / 2.0 - w / 2.0;
                window.paint_quad(fill(span(mid, mid + w), theme::hsla(colour)));
            }
        },
    )
    .absolute()
    .inset_0()
}
